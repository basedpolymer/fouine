//! Ce qui se fait quand il n'y a plus rien à indexer : lire les scans et, si on le lui demande
//! (`agent.transcribe`), écouter les enregistrements. Par lots d'`agent.ocrBudgetMinutes` au plus,
//! conditions décidées de nouveau avant chaque lot ; un fichier qui change passe devant, à la page près.
use crate::conditions::{Policy, Probe, Verdict, evaluate};
use crate::journal;
use crate::presence::Presence;
use crate::protocol::Phase;
use crate::state::Daemon;
use fouine_core::settings::{self, Settings};
use fouine_core::{AgentPhase, AgentStatus, LockRole, OcrFilter, Result, is_busy, volumes};
use fouine_engine::machine::Machine;
#[cfg(not(target_os = "macos"))]
use fouine_engine::machine::busctl;
use fouine_engine::{Speech, models};
use fouine_extract::{MEDIA_EXTENSIONS, WorkerPool};
use fouine_index::{Reading, Recognition, RecognitionEvent, RecognitionOptions, RecognitionSummary};
use std::time::{Duration, Instant};

/// Ce que le fil des passes fait ensuite.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Rest {
    /// Un lot s'est arrêté avant la fin de la file : on revoit tout, puis le suivant.
    More,
    /// La file est vide, ou ce qui reste ne se peut pas pour l'instant.
    Idle,
    /// Une condition manque ; l'état le dit déjà.
    Waiting,
}

#[derive(Default)]
pub(crate) struct Scans {
    /// La dernière chose dite au journal, pour ne la redire qu'au changement.
    said: Option<String>,
}

impl Scans {
    pub fn work(&mut self, d: &Daemon, presence: &Presence) -> Rest {
        let rest = self.read(d, presence);
        // Plus rien à lire : la demande est servie, la prochaine page attendra comme les autres.
        if rest == Rest::Idle { d.update(|s| s.reading_now = false); }
        rest
    }

    fn read(&mut self, d: &Daemon, presence: &Presence) -> Rest {
        let s = Settings::load(Some(&d.store));
        let policy = if d.reads_now() { Policy::from(&s).now() } else { Policy::from(&s) };
        let filter = match self.filter(d, &s) { Ok(f) => f, Err(e) => { self.note(&format!("cannot read the OCR queue: {e}"), None); return Rest::Idle } };
        let total = d.store.pending_ocr_count(&filter).unwrap_or(0).max(0) as usize;
        if total == 0 { return Rest::Idle }

        let verdict = conditions(d, &policy, presence);
        if !verdict.ok() {
            let reason = verdict.reason();
            self.note(&format!("OCR waiting — {reason}"), Some(format!("OCR waiting — {}", verdict.signature())));
            self.wait(d, &reason, total);
            return Rest::Waiting;
        }
        // Sans modèle pour ce qui attend, pas de lot : l'attente se dit une fois, jusqu'à l'installation.
        if let Some(why) = absent(d, &s, &filter) {
            self.note(&format!("OCR waiting — {why}"), None);
            self.wait(d, &why, total);
            return Rest::Waiting;
        }
        self.note("OCR: the conditions are met", None);
        match self.batch(d, &s, &policy, presence, total) {
            Ok(sum) => self.after(d, &s, sum, total),
            Err(e) if is_busy(&e) => {
                let why = e.to_string();
                self.note(&format!("OCR waiting — {why}"), None);
                self.wait(d, why.trim_start_matches("database: "), total);
                Rest::Waiting
            }
            Err(e) => { journal::error(&format!("OCR: {e}")); Rest::Idle }
        }
    }

    /// Les pages que l'agent prend : pas les enregistrements sans `agent.transcribe`, pas celles d'un
    /// disque débranché.
    fn filter(&self, d: &Daemon, s: &Settings) -> Result<OcrFilter> {
        let mut filter = OcrFilter::default();
        if !s.agent_transcribes() { filter.not_ext = MEDIA_EXTENSIONS.iter().map(|e| (*e).to_owned()).collect(); }
        filter.not_volumes = d.store.volumes()?.into_iter().map(|v| v.uuid).filter(|u| volumes::mount_point(u).is_none()).collect();
        Ok(filter)
    }

    fn wait(&self, d: &Daemon, reason: &str, total: usize) {
        let queue = d.store.ocr_queue_length().unwrap_or(0);
        d.update(|st| {
            // Pas de barre : rien n'avance. Ce qui attend est dans `ocr_queue`.
            (st.phase, st.pass, st.done, st.total, st.ocr_queue) = (Phase::Waiting, None, 0, 0, queue);
            st.detail = format!("OCR waiting — {reason}");
        });
        // Le battement : un état qui ne bouge plus depuis cinq minutes passe pour arrêté.
        d.publish(&AgentStatus { total: total as i64, ..AgentStatus::new(AgentPhase::Waiting, reason) });
    }

    fn batch(&mut self, d: &Daemon, s: &Settings, policy: &Policy, presence: &Presence, total: usize) -> Result<RecognitionSummary> {
        let minutes = s.int(&settings::AGENT_OCR_BUDGET_MINUTES).max(1) as u64;
        let options = RecognitionOptions {
            only: None, first: None, jobs: s.int(&settings::OCR_JOBS).max(1) as usize,
            threads: std::thread::available_parallelism().map_or(4, |n| n.get().div_ceil(2)),
            deadline: Some(Instant::now() + Duration::from_secs(minutes * 60)),
            languages: s.list(&settings::OCR_LANGUAGES), transcribe: s.agent_transcribes(), role: LockRole::Daemon,
        };
        let reading = Reading::load(&d.store, &settings::AGENT_EXTRACT_JOBS);
        let readers = WorkerPool::new(&d.program, options.jobs, reading.options)?;
        let busy = d.begin();
        journal::info(&format!("OCR: batch of {minutes} min at {} job(s), {total} page(s) waiting", options.jobs));
        d.update(|st| { (st.phase, st.pass, st.done, st.total) = (Phase::Ocr, None, 0, total); st.detail.clear(); });
        d.publish(&AgentStatus { total: total as i64, ..AgentStatus::new(AgentPhase::Ocr, format!("pages-queued({total})")) });
        // Qui revient au clavier reprend la machine à la page près ; une demande aussi.
        let stop = || d.must_stop() || d.has_work() || policy.pause_while_in_use && presence.in_use() == Some(true);
        let mut told = Instant::now();
        let end = Recognition { store: &d.store, readers: &readers, stop: &stop }.run(&options, &mut |e| match e {
            RecognitionEvent::Ready { what, device } => journal::info(&format!("OCR: {what} on the {device}")),
            RecognitionEvent::Warning(w) => journal::warn(&format!("OCR: {w}")),
            RecognitionEvent::Thermal(t) => journal::info(t),
            RecognitionEvent::Waiting(w) => journal::info(&format!("OCR: {w}")),
            RecognitionEvent::Done { page, counters: c } | RecognitionEvent::Failed { page, counters: c, .. } => {
                let done = c.pages + c.recordings + c.failed;
                d.update(|st| { st.done = done; st.detail = page.rel_path.rsplit('/').next().unwrap_or_default().into(); });
                if told.elapsed() >= Duration::from_secs(2) {
                    told = Instant::now();
                    let left = total.saturating_sub(done);
                    d.publish(&AgentStatus { done: done as i64, total: total as i64,
                                                                      ..AgentStatus::new(AgentPhase::Ocr, format!("pages-left({left})")) });
                }
            }
        });
        drop(busy);
        drop(readers);
        crate::give_memory_back();
        end
    }

    fn after(&mut self, d: &Daemon, s: &Settings, sum: RecognitionSummary, total: usize) -> Rest {
        let c = sum.counters;
        if c.pages + c.recordings + c.failed > 0 {
            journal::info(&format!("OCR: {} page(s) read, {} part(s) of recordings written down, {} failure(s), {} character(s)",
                                   c.pages, c.recordings, c.failed, c.characters));
        }
        if sum.paused >= Duration::from_secs(1) { journal::info(&format!("OCR: thermal pause of {:.0} s", sum.paused.as_secs_f64())); }
        let nothing = c.pages + c.recordings + c.failed == 0;
        if sum.cancelled { return Rest::More }
        if sum.out_of_time {
            journal::info("OCR: batch budget reached, queue intact — the conditions will be decided again for the next batch");
            return Rest::More;
        }
        // Un modèle absent : ce qui reste attend qu'on l'installe, et l'état le dit.
        if let Some(why) = sum.blocked.first().filter(|_| nothing) {
            let why = why.to_string();
            self.note(&format!("OCR waiting — {why}"), None);
            self.wait(d, &why, total);
            return Rest::Waiting;
        }
        for e in &sum.blocked { journal::warn(&format!("OCR: {e} — its pages stay in the queue")); }
        let left = self.filter(d, s).and_then(|f| d.store.pending_ocr_count(&f)).unwrap_or(1);
        if left == 0 && !nothing {
            journal::info("OCR: queue empty");
            if s.bool(&settings::NOTIFY_QUEUE_DRAINED) { notify_queue_drained(); }
        }
        if left > 0 && !nothing { Rest::More } else { Rest::Idle }
    }

    /// Une attente ne se dit qu'une fois tant que sa nature ne change pas.
    fn note(&mut self, message: &str, key: Option<String>) {
        let key = key.unwrap_or_else(|| message.to_owned());
        if self.said.as_ref() == Some(&key) { return }
        self.said = Some(key);
        journal::info(message);
    }
}

/// Les modèles qui manquent à tout ce qui attend, s'il en manque. Ne lit que la taille des fichiers.
fn absent(d: &Daemon, s: &Settings, filter: &OcrFilter) -> Option<String> {
    let media: Vec<String> = MEDIA_EXTENSIONS.iter().map(|e| (*e).to_owned()).collect();
    let waits = |f: OcrFilter| d.store.pending_ocr_count(&f).unwrap_or(1) > 0;
    let scans = OcrFilter { not_ext: media.clone(), ..filter.clone() };
    let sounds = OcrFilter { only_ext: media, ..filter.clone() };
    let ocr = (!models::OCR.installed(&models::dir())).then(|| models::OCR.missing());
    let mut missing = vec![];
    for (lacking, pages, wanted) in [(ocr, scans, true), (Speech::missing(), sounds, s.agent_transcribes())] {
        if !wanted || !waits(pages) { continue }
        // Un modèle est là pour une partie de ce qui attend : un lot a de quoi faire.
        missing.push(lacking?.to_string());
    }
    (!missing.is_empty()).then(|| missing.join("; "))
}

/// Les conditions, telles qu'elles sont en ce moment.
pub(crate) fn conditions(d: &Daemon, policy: &Policy, presence: &Presence) -> Verdict {
    evaluate(policy, &probe(d, policy, presence))
}

pub(crate) fn probe(d: &Daemon, policy: &Policy, presence: &Presence) -> Probe {
    Probe::read(policy, &Machine::default(), || presence.in_use(), d.store.lock_status(), unreadable(d))
}

/// Les racines branchées qu'on ne peut pas lire. Un disque débranché n'en fait pas partie : ses pages
/// attendent son retour sans gêner celles des autres.
fn unreadable(d: &Daemon) -> Vec<String> {
    let Ok(roots) = d.store.roots() else { return vec![] };
    roots.into_iter().filter(|r| r.enabled).filter(|r| {
        volumes::absolute(&r.vol_uuid, &r.rel_path).is_ok_and(|p| p.exists() && std::fs::read_dir(&p).is_err())
    }).map(|r| r.label).collect()
}

const DRAINED: [&str; 2] = ["Fouine — text recognition finished", "Every scanned page has been read: all your scanned documents are searchable now."];

/// La notification de fin. `UNUserNotificationCenter` abat un programme qui n'est pas l'exécutable
/// principal d'un paquet : `osascript` la montre à sa place, sous le nom de l'Éditeur de script.
#[cfg(target_os = "macos")]
fn notify_queue_drained() {
    let script = format!("display notification \"{}\" with title \"{}\"", DRAINED[1], DRAINED[0]);
    let sent = std::process::Command::new("/usr/bin/osascript").args(["-e", &script]).stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status();
    if !sent.is_ok_and(|s| s.success()) { journal::warn("the notification could not be sent"); }
}

/// La notification de fin, par le service de notifications du bureau.
#[cfg(not(target_os = "macos"))]
fn notify_queue_drained() {
    let sent = busctl(&["--user", "call", "org.freedesktop.Notifications", "/org/freedesktop/Notifications", "org.freedesktop.Notifications", "Notify",
                        "susssasa{sv}i", "Fouine", "0", "io.github.basedpolymer.fouine", DRAINED[0], DRAINED[1], "0", "0", "-1"]);
    if sent.is_none() { journal::warn("the notification could not be sent: no notification service answers"); }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Un arrêt passé ne laisse pas « Lire les scans » allumé quand il n'y a rien à lire.
    #[test]
    fn une_demande_sans_rien_a_lire_s_eteint_meme_apres_un_arret() {
        let dir = tempfile::tempdir().unwrap();
        let d = crate::state::tests::daemon(&dir);
        let pass = d.begin();
        d.stop();
        drop(pass);
        d.read_now(true);
        assert_eq!(Scans::default().work(&d, &Presence::start()), Rest::Idle);
        assert!(!d.reads_now());
    }
}
