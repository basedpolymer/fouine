//! Le fil qui indexe : poser la surveillance, puis parcourir, puis lire.
use crate::protocol::{Failure, Phase, Report, RootReport, Watch};
use crate::state::{Daemon, Job};
use crate::idle::{Rest, Scans};
use crate::{give_memory_back, journal, log, lower_priority};
use fouine_core::settings::{self, Settings};
use fouine_core::{AgentPhase, AgentStatus, FouineError, LockRole, Result, RootRecord, is_busy, volumes};
use fouine_crawl::Watcher;
use fouine_extract::WorkerPool;
use fouine_index::{Event, Options, Pass, Reading};
use fouine_names::Names;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Calme attendu avant de croire qu'une rafale de changements est finie.
const LATENCY: Duration = Duration::from_secs(3);
/// Une longue passe rend la main à ce rythme : un fichier enregistré n'attend pas la fin d'un
/// premier index qui dure des heures.
const SLICE: Duration = Duration::from_secs(600);
/// Tout revoir de temps en temps : un événement a pu se perdre.
const REVIEW: Duration = Duration::from_secs(6 * 3600);
/// Plus souvent quand le noyau refuse de tout surveiller.
const BLIND_REVIEW: Duration = Duration::from_secs(1800);
/// Fusionner l'index relit toute la base : pas après chaque fichier enregistré.
const OPTIMIZE_EVERY: Duration = Duration::from_secs(24 * 3600);
const OPTIMIZE_AFTER: usize = 500;
/// La fusion d'un index de 2 Go bloque l'écriture une vingtaine de secondes : elle attend qu'aucun
/// document n'ait été lu depuis une minute, sinon un fichier enregistré pendant ce temps l'attend.
const OPTIMIZE_CALM: Duration = Duration::from_secs(60);
/// Les passes automatiques ne prennent pas plus d'un dixième du temps.
const REST: u32 = 10;
const LONGEST_REST: Duration = Duration::from_secs(300);

/// Une racine telle qu'on la surveille : où elle est montée, et ses exclusions gardées.
#[derive(Debug, Clone, PartialEq)]
struct Place { root: RootRecord, path: Option<PathBuf>, rules: Option<String> }

#[derive(Default)]
struct Memory {
    places: Vec<Place>,
    extensions: BTreeSet<&'static str>,
    elsewhere: Vec<PathBuf>,
    watcher: Option<Watcher>,
    reviewed: Option<Instant>,
    /// Pas de passe automatique avant.
    rest_until: Option<Instant>,
    optimized: Option<Instant>,
    /// Documents lus depuis la dernière fusion, et quand le dernier l'a été.
    read: usize,
    last_read: Option<Instant>,
    scans: Scans,
    /// Pourquoi une racine ne se lit pas, dit au journal quand ça change. `None` : pas encore regardé.
    unreachable: Option<BTreeMap<i64, String>>,
}

pub(crate) fn run(d: &Arc<Daemon>) {
    lower_priority();
    let mut m = Memory::default();
    while !d.is_quitting() {
        d.wake(|t| t.reload = false);
        let settings = Settings::load(Some(&d.store));
        let poll = Duration::from_secs(settings.int(&settings::AGENT_POLL_SECONDS) as u64);
        if let Err(e) = m.look(d) {
            log(&format!("cannot prepare the watch: {e}"));
            d.sleep(poll, |t| t.reload);
            continue;
        }
        let Some(job) = m.next(d) else {
            if m.optimize_is_due() && m.optimize(d) { continue }
            match m.scans.work(d, &d.presence) {
                Rest::More => continue,
                Rest::Waiting => {}
                Rest::Idle => m.rest(d),
            }
            // Un repos fini n'abrège plus rien : il ferait tourner ce fil sans fin.
            let left = m.rest_until.map(|t| t.saturating_duration_since(Instant::now())).filter(|l| !l.is_zero());
            let resting = left.is_some();
            d.sleep(left.unwrap_or(poll).min(poll), |t| t.reload || !t.jobs.is_empty() || !t.quick.is_empty() || !resting && !t.moved.is_empty());
            continue;
        };
        let number = job.number;
        match m.pass(d, job) {
            Ok(()) => {}
            Err((job, e)) if is_busy(&e) => {
                // La commande ou l'application écrit : attendre son tour.
                d.update(|s| { (s.phase, s.pass) = (Phase::Waiting, None); s.detail = e.to_string(); });
                d.wake(|t| t.jobs.push_front(*job));
                d.sleep(Duration::from_secs(5), |_| false);
            }
            Err((job, e)) => {
                log(&format!("pass {number} failed: {}", Failure::from(e.clone()).code));
                d.report(Report { pass: job.number, roots: job.crawled, documents: job.documents, error: Some(e.into()), ..Default::default() });
            }
        }
        d.publish_queue();
    }
}

impl Memory {
    /// Racines, montages, exclusions, formats : si quelque chose a changé, la surveillance se repose
    /// AVANT que ce qui a changé soit reparcouru.
    fn look(&mut self, d: &Arc<Daemon>) -> Result<()> {
        let rules = d.store.ignore_rules_by_root()?;
        let places: Vec<Place> = d.store.roots()?.into_iter().filter(|r| r.enabled).map(|root| Place {
            path: volumes::absolute(&root.vol_uuid, &root.rel_path).ok().filter(|p| p.is_dir()), rules: rules.get(&root.id).cloned(), root,
        }).collect();
        self.tell_unreachable(&places);
        let refused = places.iter().filter(|p| p.path.as_ref().is_some_and(|p| std::fs::read_dir(p).is_err())).map(|p| p.root.label.clone()).collect();
        d.update(|s| s.unreadable = refused);
        let extensions = Reading::load(&d.store, &settings::AGENT_EXTRACT_JOBS).extensions;
        let elsewhere = Names::places_to_watch();
        if self.watcher.is_some() && (&self.places, &self.extensions, &self.elsewhere) == (&places, &extensions, &elsewhere) { return Ok(()) }

        // L'ancienne s'en va d'abord : les deux compteraient ensemble dans la limite du noyau.
        self.watcher = None;
        let here: Vec<RootRecord> = places.iter().filter(|p| p.path.is_some()).map(|p| p.root.clone()).collect();
        let hear = d.clone();
        let watcher = Watcher::start(d.store.clone(), extensions.clone(), &here, &elsewhere, LATENCY, move |b| {
            hear.wake(|t| {
                match b.quick {
                    Some(q) => if !t.quick.contains(&q) { t.quick.push_back(q) },
                    None => t.moved.extend(b.roots),
                }
                t.paths.extend(b.paths);
                t.walk |= b.overflow;
            });
        })?;
        // Tout ce qui a pu bouger pendant que personne n'écoutait.
        let moved: Vec<i64> = here.iter().map(|r| r.id).collect();
        let watch = Watch { folders: watcher.dirs(), complete: watcher.is_complete() };
        if !watch.complete { log(&format!("{}: regular passes make up for it", crate::PARTLY_WATCHED)); }
        d.update(|s| s.watch = watch);
        d.wake(|t| { t.moved.extend(moved); t.watching = true; });
        self.watcher = Some(watcher);
        (self.places, self.extensions, self.elsewhere) = (places, extensions, elsewhere);
        self.rest_until = None;
        Ok(())
    }

    /// Une racine qui ne se lit plus, ou de nouveau : au démarrage, puis à chaque changement.
    fn tell_unreachable(&mut self, places: &[Place]) {
        let now: BTreeMap<i64, String> = places.iter().filter_map(|p| {
            let why = match &p.path {
                None => "its disk is not connected, or the folder is gone: its documents stay in the index".to_owned(),
                Some(path) => match std::fs::read_dir(path).err()?.kind() {
                    k @ std::io::ErrorKind::PermissionDenied if cfg!(target_os = "macos") => format!("{k}. {}", fouine_core::PRIVACY_GUIDANCE),
                    k => k.to_string(),
                },
            };
            Some((p.root.id, why))
        }).collect();
        let before = self.unreachable.replace(now.clone()).unwrap_or_default();
        let label = |id: &i64| places.iter().find(|p| p.root.id == *id).map_or_else(|| id.to_string(), |p| p.root.label.clone());
        for (id, why) in now.iter().filter(|(id, why)| before.get(id) != Some(why)) {
            journal::warn(&format!("root “{}” IGNORED — {why}", label(id)));
        }
        for id in before.keys().filter(|id| !now.contains_key(id) && places.iter().any(|p| p.root.id == **id)) {
            journal::info(&format!("root “{}” readable again", label(id)));
        }
    }

    fn is_resting(&self) -> bool { self.rest_until.is_some_and(|t| Instant::now() < t) }

    /// Une demande d'abord, puis ce qui a bougé, puis la revue régulière.
    fn next(&mut self, d: &Daemon) -> Option<Job> {
        let complete = self.watcher.as_ref().is_some_and(Watcher::is_complete);
        let folders = self.watcher.as_ref().map_or(0, Watcher::dirs);
        d.update(|s| (s.watch.complete, s.watch.folders) = (complete, folders));
        let late = self.reviewed.is_some_and(|t| t.elapsed() > if complete { REVIEW } else { BLIND_REVIEW });
        let resting = self.is_resting();
        let mut moved = {
            let mut t = d.todo();
            // Même au repos : un dossier se reparcourt en un instant. La passe de toute la racine,
            // si elle est due, reste due.
            while let Some((root, dir)) = t.quick.pop_front() {
                if !self.places.iter().any(|p| p.root.id == root) { continue }
                return Some(Job { roots: vec![root], below: Some(dir), crawl: true, extract: true, ..Default::default() });
            }
            if late { t.moved.extend(self.places.iter().filter(|p| p.path.is_some()).map(|p| p.root.id)); }
            // Une suite de longue passe laisse passer ce qui vient de bouger.
            let fresh = t.jobs.front().is_none_or(|j| j.documents.total > 0);
            if !fresh || resting || t.moved.is_empty() {
                let job = t.jobs.pop_front()?;
                if job.roots.is_empty() && job.crawl { t.moved.clear(); } else if job.crawl { for id in &job.roots { t.moved.remove(id); } }
                drop(t);
                return Some(job);
            }
            std::mem::take(&mut t.moved)
        };
        if late { self.reviewed = None; }
        moved.retain(|id| self.places.iter().any(|p| p.root.id == *id));
        if moved.is_empty() { return None }
        Some(Job { roots: moved.into_iter().collect(), crawl: true, extract: true, ..Default::default() })
    }

    /// Une tranche de passe. `Err` rend la demande : elle est à refaire, ou à déclarer perdue.
    fn pass(&mut self, d: &Daemon, mut job: Job) -> Result<(), (Box<Job>, FouineError)> {
        let start = Instant::now();
        // Une passe qui s'écarte pour une autre écriture la laisse passer.
        while d.must_stop() && !d.is_quitting() && !d.is_cancelled() { std::thread::sleep(Duration::from_millis(5)); }
        let busy = d.begin();
        let requested = job.number != 0;
        d.update(|s| { (s.phase, s.pass) = (Phase::Crawl, requested.then_some(job.number)); (s.done, s.total) = (0, 0); s.detail.clear(); });
        let done = self.slice(d, &mut job);
        drop(busy);
        let sum = match done { Ok(s) => s, Err(e) => return Err((Box::new(job), e)) };

        self.read += sum.counters.extracted;
        if sum.counters.extracted > 0 { self.last_read = Some(Instant::now()); }
        job.documents = job.documents.plus(&sum.counters);
        self.reviewed.get_or_insert_with(Instant::now);
        let stepped_aside = sum.cancelled && !d.is_cancelled() && !d.is_quitting();
        if stepped_aside || sum.counters.left > 0 {
            job.crawl &= stepped_aside;
            d.wake(|t| if stepped_aside { t.jobs.push_front(job) } else { t.jobs.push_back(job) });
            return Ok(());
        }
        if !requested && job.below.is_none() {
            let rest = (start.elapsed() * REST).min(LONGEST_REST);
            self.rest_until = Some(Instant::now() + rest);
        }
        d.update(|s| s.pass = None);
        // Une passe automatique qui n'a rien trouvé ne pousse pas dehors un bilan attendu.
        let c = job.documents;
        if requested || c.total > 0 {
            d.report(Report { pass: job.number, roots: job.crawled, documents: c, stopped: sum.cancelled, ..Default::default() });
        }
        if c.total > 0 { log(&format!("{} document(s) read, {} failed, {} skipped, {} page(s)", c.extracted, c.failed, c.skipped, c.pages)); }
        if !self.optimize_is_due() { give_memory_back(); }
        Ok(())
    }

    fn slice(&self, d: &Daemon, job: &mut Job) -> Result<fouine_index::Summary> {
        let reading = Reading::load(&d.store, &settings::AGENT_EXTRACT_JOBS);
        for w in &reading.warnings { log(w); }
        let roots: Vec<RootRecord> = d.store.roots()?.into_iter().filter(|r| r.enabled && (job.roots.is_empty() || job.roots.contains(&r.id))).collect();
        let readers = WorkerPool::new(&d.program, reading.jobs, reading.options)?;
        let options = Options { crawl: job.crawl, extract: job.extract, only: job.only, jobs: reading.jobs, deadline: Some(Instant::now() + SLICE),
                                consolidate: false, pinned_roots: reading.pinned, role: LockRole::Daemon };
        let before = job.documents;
        let mut told = Told::default();
        let mut crawled: HashMap<String, RootReport> = HashMap::new();
        let pass = Pass { store: &d.store, extensions: &reading.extensions, readers: &readers, stop: &|| d.must_stop() };
        let mut observe = |e: Event| match e {
            Event::Crawled { root, summary } => { crawled.insert(root.label.clone(), RootReport::new(&root.label, summary)); }
            Event::RootFailed { root, error } => {
                crawled.entry(root.label.clone()).or_insert_with(|| RootReport { label: root.label.clone(), ..Default::default() }).error = Some(error.clone().into());
            }
            Event::Warning(_) => log("a root has an unreadable exclusion rule: see `fouine root ignore list`"),
            Event::ExtractionStarts { total } => {
                d.update(|s| { s.phase = Phase::Extract; (s.done, s.total) = (before.done, before.done + total); });
                told.write(d, true);
            }
            Event::Reading { rel_path } => d.update(|s| s.detail = rel_path.rsplit('/').next().unwrap_or_default().into()),
            Event::Document { counters, .. } => {
                d.update(|s| s.done = before.done + counters.done);
                told.write(d, false);
            }
            Event::Note(n) => log(n),
            _ => {}
        };
        let sum = match (&job.below, roots.first()) {
            (Some(dir), Some(root)) => pass.run_below(root, dir, &options, &mut observe)?,
            _ => pass.run(&roots, &options, &mut observe)?,
        };
        for r in &roots {
            let Some(new) = crawled.remove(&r.label) else { continue };
            match job.crawled.iter_mut().find(|o| o.label == new.label) { Some(old) if old.error.is_none() && new.seen == 0 => old.error = new.error, Some(old) => *old = new, None => job.crawled.push(new) }
        }
        Ok(sum)
    }

    fn optimize_is_due(&self) -> bool {
        let wanted = self.read >= OPTIMIZE_AFTER || self.read > 0 && self.optimized.is_none_or(|t| t.elapsed() > OPTIMIZE_EVERY);
        wanted && self.last_read.is_none_or(|t| t.elapsed() >= OPTIMIZE_CALM)
    }

    /// Rend faux si elle n'a pas pu se faire ; elle reste due.
    fn optimize(&mut self, d: &Daemon) -> bool {
        let busy = d.begin();
        d.update(|s| { s.phase = Phase::Optimize; s.detail.clear(); });
        let options = Options { crawl: false, extract: false, only: None, jobs: 1, deadline: None, consolidate: true, pinned_roots: BTreeSet::new(),
                                role: LockRole::Daemon };
        let nothing = BTreeSet::new();
        let done = WorkerPool::new(&d.program, 1, Default::default())
            .and_then(|readers| Pass { store: &d.store, extensions: &nothing, readers: &readers, stop: &|| d.must_stop() }.run(&[], &options, &mut |_| {}));
        drop(busy);
        if done.is_ok() { (self.read, self.optimized) = (0, Some(Instant::now())); }
        give_memory_back();
        done.is_ok()
    }

    /// Plus rien à faire. L'état s'écrit en base à chaque tour : c'est le battement qui distingue
    /// un démon au repos d'un démon mort.
    fn rest(&self, d: &Daemon) {
        if d.is_quitting() { return }
        let queue = d.store.ocr_queue_length().unwrap_or(0);
        d.update(|s| { (s.phase, s.pass, s.done, s.total, s.ocr_queue) = (Phase::Idle, None, 0, 0, queue); s.detail.clear(); });
        d.publish(&AgentStatus::new(AgentPhase::Idle, if queue == 0 { "queue-drained" } else { "" }));
    }
}

/// L'état recopié en base, pour qui la lit sans passer par la prise.
#[derive(Default)]
struct Told(Option<Instant>);
impl Told {
    fn write(&mut self, d: &Daemon, now: bool) {
        if !now && self.0.is_some_and(|t| t.elapsed() < Duration::from_secs(2)) { return }
        self.0 = Some(Instant::now());
        let s = d.status();
        d.publish(&AgentStatus { done: s.done as i64, total: s.total as i64, ..AgentStatus::new(AgentPhase::Extract, "") });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::state::tests::daemon;

    /// Un changement de phase s'écrit tout de suite ; la progression, au plus toutes les deux
    /// secondes : cinquante documents lus d'affilée coûtent une écriture, pas cinquante.
    #[test]
    fn l_etat_en_base_suit_les_phases_et_borne_la_progression() {
        let dir = tempfile::tempdir().unwrap();
        let d = daemon(&dir);
        let read = || d.store.agent_status().unwrap().unwrap();
        let mut told = Told::default();
        d.update(|s| (s.done, s.total) = (0, 50));
        told.write(&d, true);
        assert_eq!((read().phase, read().done, read().total), (AgentPhase::Extract, 0, 50));
        for n in 1..=50 { d.update(|s| s.done = n); told.write(&d, false); }
        assert_eq!(read().done, 0, "dans les deux secondes : rien d'écrit");
        told.0 = Some(Instant::now() - Duration::from_secs(3));
        told.write(&d, false);
        assert_eq!(read().done, 50);
        // L'arrêt s'écrit, même juste après une autre écriture.
        d.publish(&AgentStatus::new(AgentPhase::Stopped, "signal-received(SIGTERM)"));
        assert_eq!((read().phase, read().detail.as_str()), (AgentPhase::Stopped, "signal-received(SIGTERM)"));
    }

    /// La fusion attend une minute sans document lu : un fichier enregistré juste après un autre
    /// n'attend pas vingt secondes qu'elle finisse.
    #[test]
    fn la_fusion_attend_le_calme() {
        let mut m = Memory { read: 1, last_read: Some(Instant::now()), ..Default::default() };
        assert!(!m.optimize_is_due(), "un document vient d'être lu");
        m.last_read = Some(Instant::now() - OPTIMIZE_CALM);
        assert!(m.optimize_is_due(), "jamais fusionné depuis le démarrage, et calme");
        m.optimized = Some(Instant::now());
        assert!(!m.optimize_is_due(), "fusionné il y a moins d'un jour, moins de 500 documents");
        m.read = OPTIMIZE_AFTER;
        assert!(m.optimize_is_due());
    }

    /// Une demande passe devant ce qui a bougé ; ce qui a bougé devant la revue ; une suite de
    /// longue passe laisse passer ce qui vient de bouger.
    #[test]
    fn l_ordre_du_travail() {
        let dir = tempfile::tempdir().unwrap();
        let d = daemon(&dir);
        let root = |id: i64| Place { root: RootRecord { id, vol_uuid: "V".into(), rel_path: format!("r{id}"), label: format!("R{id}"), enabled: true },
                                     path: Some(dir.path().into()), rules: None };
        let mut m = Memory { places: vec![root(1), root(2)], ..Default::default() };
        assert!(m.next(&d).is_none(), "rien à faire");
        d.wake(|t| { t.moved.insert(2); t.moved.insert(9); });
        let asked = d.ask(Job { roots: vec![1], crawl: true, extract: true, ..Default::default() });
        let first = m.next(&d).unwrap();
        assert_eq!((first.number, &first.roots[..]), (asked, &[1][..]), "la demande d'abord");
        let then = m.next(&d).unwrap();
        assert_eq!((then.number, &then.roots[..]), (0, &[2][..]), "puis ce qui a bougé, sans racine inconnue");
        assert!(m.next(&d).is_none());
        // Une longue passe coupée en tranches : ce qui vient de bouger passe entre deux.
        let mut long = Job { number: 7, crawl: false, extract: true, ..Default::default() };
        long.documents.total = 1_000;
        d.wake(|t| { t.jobs.push_back(long); t.moved.insert(1); });
        assert_eq!(m.next(&d).unwrap().number, 0);
        assert_eq!(m.next(&d).unwrap().number, 7);
        // Au repos forcé, une passe automatique attend ; une demande, non.
        m.rest_until = Some(Instant::now() + Duration::from_secs(60));
        d.wake(|t| { t.moved.insert(1); });
        assert!(m.next(&d).is_none());
        let asked = d.ask(Job { roots: vec![], crawl: true, extract: true, ..Default::default() });
        assert_eq!(m.next(&d).unwrap().number, asked);
        assert!(d.todo().moved.is_empty(), "une passe de toutes les racines emporte ce qui avait bougé");
        // Un fichier enregistré passe devant, même au repos : son dossier seul. Une racine inconnue
        // s'oublie ; la racine entière attend la fin du repos.
        let saved = dir.path().join("x");
        d.wake(|t| { t.moved.insert(1); t.quick.push_back((9, dir.path().into())); t.quick.push_back((1, saved.clone())); });
        let quick = m.next(&d).unwrap();
        assert_eq!((&quick.roots[..], quick.below.as_deref(), quick.number), (&[1][..], Some(saved.as_path()), 0));
        assert!(m.next(&d).is_none());
        assert!(d.todo().moved.contains(&1));
    }
}
