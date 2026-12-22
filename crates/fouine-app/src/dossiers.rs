//! Les dossiers lus, leurs exclusions, et la passe. Un seul fil de l'application écrit dans
//! l'index : un ordre reçu pendant une passe l'arrête proprement, s'exécute, puis elle reprend.
//!
//! Quand `fouined` sert cet index, lui seul y écrit : les ordres lui sont confiés, et un second fil
//! ([`suit`]) traduit ce qu'il publie. Le démon peut arriver ou partir à tout moment.
use fouine_core::{Settings, settings};
use fouine_daemon::protocol::{Added, Client, Failure, Phase, Request, Status};
use crate::sante::{Recompte, Service, Souci};
use crate::service;
use crate::systeme::{self, Action};
use fouine_core::deeplink::Target;
use fouine_core::settings::Spec;
use fouine_core::{DocState, DocumentFilter, FouineError, LockRole, LockStatus, Result, RootRecord, Stats, Store, volumes};
use fouine_crawl::{Crawler, IgnoreRules, RuleSource, StoredRules, exclusions, policy};
use fouine_extract::{ExtractOptions, WorkerPool, supported_extensions};
use fouine_index::{Event, Options, Pass, Reading};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

pub struct Dossier {
    pub id: i64, pub nom: String, /// Pour l'œil (`~/Livres`) ; `reel`, pour le système.
    pub chemin: String, pub reel: String, pub docs: i64, pub attente: i64, pub refuses: i64,
    /// Pages de scans déjà reconnues : ce que l'oublier coûterait.
    pub scans: i64,
    /// Pourquoi il ne se lit pas en ce moment.
    pub souci: Option<Souci>,
    /// Vrai : gardée par Fouine, donc retirable. Faux : écrite dans le `.fouineignore` du dossier.
    pub regles: Vec<(String, bool)>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Etape { Parcours, Lecture, Rangement, /// Un autre programme écrit dans l'index.
    Attente }
#[derive(Clone, Copy, PartialEq)]
pub struct Avancement { pub etape: Etape, pub fait: usize, pub total: usize }

/// Ce que le fil des dossiers raconte à la fenêtre.
pub enum Annonce { /// Les dossiers, et les réglages écrits dans l'index.
    Dossiers(Vec<Dossier>, Option<Settings>), Avancement(Option<Avancement>),
    /// Ce que publie `fouined`, s'il sert cet index.
    Demon(Option<Box<Status>>), /// L'index a changé sans nous.
    Grandi, Erreur(String), Index(Box<Comptes>), Lien(Action),
    /// Ce qu'a répondu un geste sur la mise à jour automatique.
    Service(Result<bool, String>) }

/// Ce que la carte de l'index montre, relu de temps en temps.
/// `sans_lecteur` : le modèle qui lit les scans n'est pas installé, la file attend pour rien.
pub struct Comptes { pub stats: Option<Stats>, pub derniere: Option<f64>, pub verrou: LockStatus, pub libre: Option<u64>, pub service: Service, pub sans_lecteur: bool }

pub enum Ordre { /// Relire la liste, et l'index s'il n'a plus personne pour le tenir à jour.
    Veille, Passe, Arret, /// Lire les scans sans attendre que l'ordinateur soit libre.
    LireScans, Ajoute(Vec<PathBuf>), Retire(i64), Exclus(i64, String), Inclus(i64, String),
    /// Allumer ou éteindre la mise à jour automatique, la relancer.
    Automatique(bool), Relance, /// Relire les comptes et l'état des dossiers.
    Recompte, /// Un réglage de l'index.
    Reglage(&'static Spec, String), /// Chercher le document d'un lien `fouine://`.
    Lien(String), /// Une nouvelle étiquette pour un dossier lu (celle du filtre `dossier:`).
    Renomme(i64, String), /// Recopier les paquets d'Anki pour les chercher, ou les oublier.
    Anki(bool) }

#[derive(Clone)]
pub struct Dossiers { ordres: Sender<Ordre>, attente: Arc<AtomicUsize> }

impl Dossiers {
    pub fn demarre(base: PathBuf, envoie: impl Fn(Annonce) + Send + Clone + 'static) -> Self {
        let (ordres, recus) = channel();
        let attente = Arc::new(AtomicUsize::new(0));
        let (demon, travaille) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
        let d = Self { ordres, attente: attente.clone() };
        let (a, b, c, e, f) = (base.clone(), d.clone(), demon.clone(), envoie.clone(), travaille.clone());
        std::thread::Builder::new().name("demon".into()).spawn(move || suit(&a, &b, &c, &f, &e)).expect("fil");
        let fil = Fil { base, envoie: Box::new(envoie), attente, demon, travaille };
        std::thread::Builder::new().name("dossiers".into()).spawn(move || fil.tourne(recus)).expect("fil");
        d
    }
    /// Une seconde fenêtre ne touche pas à l'index : rien n'écoute.
    pub fn muet() -> Self { Self { ordres: channel().0, attente: Arc::default() } }
    pub fn ordonne(&self, o: Ordre) {
        self.attente.fetch_add(1, Ordering::Relaxed);
        let _ = self.ordres.send(o);
    }
}

struct Fil { base: PathBuf, envoie: Box<dyn Fn(Annonce) + Send>, attente: Arc<AtomicUsize>, demon: Arc<AtomicBool>,
    /// Une passe tourne, ici ou chez le démon : les comptes se relisent plus souvent.
    travaille: Arc<AtomicBool> }

/// Un tour de lecture au repos : un dossier débranché, un service tombé, la place qui manque.
const TOUR: Duration = Duration::from_secs(30);
fn maintenant() -> f64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0., |d| d.as_secs_f64()) }

impl Fil {
    fn tourne(&self, recus: Receiver<Ordre>) {
        // Rien n'est créé tant qu'aucun dossier n'est choisi.
        let mut store = None;
        if self.base.exists() {
            match Store::open(&self.base) { Ok(s) => store = Some(s), Err(e) => return self.dit(&e) }
        }
        self.montre(store.as_ref());
        // Sans service, l'index ne se met à jour au lancement que si on l'a demandé.
        // Une passe qu'un ordre a interrompue (un recompte, un lien, le service) : si elle était discrète.
        let mut reprise = None;
        if let Some(s) = &store && crate::reglages::Preferences::lues().au_lancement { reprise = self.passe(s, true).then_some(true); }
        let mut recompte = Recompte::default();
        let mut tour = Instant::now() - TOUR;
        loop {
            // Elle reprend dès que plus aucun ordre n'attend : sans cela, ouvrir les réglages arrêtait la lecture.
            if let (Some(discret), Some(s)) = (reprise, store.as_ref()) && self.attente.load(Ordering::Relaxed) == 0 {
                reprise = self.passe(s, discret).then_some(discret);
            }
            let ordre = match recus.recv_timeout(Duration::from_secs(2)) {
                Ok(o) => o,
                Err(RecvTimeoutError::Timeout) => {
                    // Pendant un travail, au plus toutes les dix secondes ; au repos, un tour de temps en temps.
                    let travaille = self.travaille.load(Ordering::Relaxed);
                    if recompte.faut_il(travaille, maintenant()) || tour.elapsed() > TOUR { tour = Instant::now(); self.compte(store.as_ref()); }
                    continue
                }
                Err(RecvTimeoutError::Disconnected) => return,
            };
            self.attente.fetch_sub(1, Ordering::Relaxed);
            match ordre {
                Ordre::Automatique(oui) => { let r = if oui { service::allume() } else { service::eteint() }; (self.envoie)(Annonce::Service(r.map(|()| oui))); self.compte(store.as_ref()); continue }
                Ordre::Relance => { let r = service::relance(); (self.envoie)(Annonce::Service(r.map(|()| true))); self.compte(store.as_ref()); continue }
                Ordre::Recompte => { self.montre(store.as_ref()); self.compte(store.as_ref()); continue }
                Ordre::Lien(url) => {
                    let racines: Vec<PathBuf> = store.as_ref().and_then(|s| s.roots().ok()).unwrap_or_default().iter().filter(|r| r.enabled)
                        .filter_map(|r| volumes::absolute(&r.vol_uuid, &r.rel_path).ok()).collect();
                    let a = match &store { Some(s) => lien(s, &url, &racines), None => systeme::action(&url, &|_| None, &|_| None, &racines) };
                    (self.envoie)(Annonce::Lien(a));
                    continue
                }
                _ => {}
            }
            if store.is_none() {
                if !matches!(ordre, Ordre::Ajoute(_)) && !self.base.exists() { continue }
                match Store::open(&self.base) { Ok(s) => store = Some(s), Err(e) => { self.dit(&e); continue } }
            }
            let s = store.as_ref().expect("ouvert");
            let (encore, discret) = (!matches!(ordre, Ordre::Arret | Ordre::LireScans), matches!(ordre, Ordre::Veille));
            // Une exclusion déjà couverte ne s'ajoute pas ; sinon on dit ce qu'elle retire.
            if let Ordre::Exclus(id, r) = &ordre && let Some(deja) = deja_exclu(s, *id, r) { (self.envoie)(Annonce::Erreur(deja)); continue }
            if let Ordre::Anki(true) = ordre && let Some(non) = anki_absent() { (self.envoie)(Annonce::Erreur(non)); continue }
            let suite = match &ordre {
                Ordre::Exclus(id, r) => Some(consequence(s, *id, r)),
                Ordre::Inclus(..) => Some(t!("What you no longer skip comes back at the next update.").into()),
                _ => None,
            };
            let confie = Client::connect(&self.base).map(|mut c| confie(&mut c, s, &ordre));
            match confie {
                Some(Ok(())) => {}
                // Mort en route ? Chaque ordre peut se refaire sans dommage : l'application s'en charge.
                Some(Err(f)) if fouine_daemon::is_running(&self.base) => (self.envoie)(Annonce::Erreur(f.message)),
                _ => if let Err(e) = execute(s, ordre) { self.dit(&e); },
            }
            if let Some(m) = suite { (self.envoie)(Annonce::Erreur(m)); }
            self.montre(store.as_ref());
            self.compte(store.as_ref());
            // « Arrêter » ne reprend pas ; un autre ordre relance la passe, qui reprend où la précédente s'est arrêtée.
            reprise = if encore { self.passe(s, discret).then_some(discret) } else { None };
        }
    }
    fn dit(&self, e: &FouineError) { (self.envoie)(Annonce::Erreur(e.to_string())); }
    /// Les comptes de l'index, sa place, qui l'écrit, et le service.
    fn compte(&self, store: Option<&Store>) {
        let libre = self.base.parent().and_then(fouine_core::disk::free_bytes);
        let (derniere, _) = store.and_then(|s| s.index_freshness().ok()).unwrap_or((None, 0));
        (self.envoie)(Annonce::Index(Box::new(Comptes {
            stats: store.and_then(|s| s.stats().ok()), derniere, verrou: store.map_or(LockStatus::Free, Store::lock_status), libre, service: service::etat(),
            sans_lecteur: !fouine_engine::models::OCR.installed(&fouine_engine::models::dir()),
        })));
    }
    fn montre(&self, store: Option<&Store>) {
        match store.map_or(Ok(vec![]), liste) { Ok(d) => (self.envoie)(Annonce::Dossiers(d, store.map(|s| Settings::load(Some(s))))), Err(e) => self.dit(&e) }
    }

    /// `discret` : la passe du lancement ne se montre que si elle trouve quelque chose à lire.
    /// Rend vrai si un ordre l'a interrompue avant la fin : elle est à reprendre.
    fn passe(&self, store: &Store, discret: bool) -> bool {
        if fouine_daemon::is_running(&self.base) { return false }
        let montre = |a: Option<Avancement>| { self.travaille.store(a.is_some(), Ordering::Relaxed); (self.envoie)(Annonce::Avancement(a)) };
        if !discret { montre(Some(Avancement { etape: Etape::Parcours, fait: 0, total: 0 })); }
        let (attente, demon) = (&self.attente, &self.demon);
        // Un démon qui arrive prend la suite : on ne lit jamais à deux.
        let fin = met_a_jour(store, &|| attente.load(Ordering::Relaxed) > 0 || demon.load(Ordering::Relaxed), &mut |a| montre(Some(a)));
        // C'est alors lui qui raconte.
        if !demon.load(Ordering::Relaxed) { montre(None); }
        let interrompue = match fin {
            // Un autre programme tient déjà l'index à jour : ce n'est pas une panne.
            Err(e) if (discret || demon.load(Ordering::Relaxed)) && fouine_core::is_busy(&e) => false,
            Err(e) => { self.dit(&e); false }
            Ok(arretee) => arretee && !demon.load(Ordering::Relaxed),
        };
        self.montre(Some(store));
        interrompue
    }
}

/// LE point par où l'application met elle-même l'index à jour, quand aucun démon ne le fait. Rend
/// vrai si `stop` l'a arrêtée avant la fin.
fn met_a_jour(store: &Store, stop: &(dyn Fn() -> bool + Sync), raconte: &mut dyn FnMut(Avancement)) -> Result<bool> {
    let roots: Vec<RootRecord> = store.roots()?.into_iter().filter(|r| r.enabled).collect();
    if roots.is_empty() { return Ok(false) }
    let Reading { options: lecture, extensions, jobs, pinned, .. } = Reading::load(store, &settings::EXTRACT_JOBS);
    let options = Options { crawl: true, extract: true, only: None, jobs, deadline: None, consolidate: true, pinned_roots: pinned, role: LockRole::App };
    let readers = WorkerPool::new(&fouine_core::paths::this_program(), jobs, lecture)?;
    let (mut total, mut dernier) = (0, Instant::now());
    let fin = Pass { store, extensions: &extensions, readers: &readers, stop }.run(&roots, &options, &mut |e| match e {
        Event::ExtractionStarts { total: n } => { total = n; if n > 0 { raconte(Avancement { etape: Etape::Lecture, fait: 0, total }) } }
        Event::Document { counters, .. } if dernier.elapsed() > Duration::from_millis(100) || counters.done == total => {
            dernier = Instant::now();
            raconte(Avancement { etape: Etape::Lecture, fait: counters.done, total });
        }
        Event::Consolidating => raconte(Avancement { etape: Etape::Rangement, fait: total, total }),
        _ => {}
    })?;
    Ok(fin.cancelled)
}

/// Attente avant de remplacer un démon disparu : le service se relance de lui-même.
const RELANCE: Duration = Duration::from_secs(if cfg!(debug_assertions) { 10 } else { 40 });

/// Le fil qui écoute le démon, et guette son retour quand il n'est pas là.
fn suit(base: &Path, dossiers: &Dossiers, demon: &AtomicBool, travaille: &AtomicBool, envoie: &impl Fn(Annonce)) {
    let mut parti: Option<Instant> = None;
    loop {
        if let Some(mut c) = Client::connect(base) {
            demon.store(true, Ordering::Relaxed);
            let (mut dernier, mut bilan, mut vu) = (None, None, None::<Status>);
            let _ = c.follow::<()>(|s| {
                let a = avancement(&s);
                travaille.store(a.is_some() || s.phase == Phase::Ocr, Ordering::Relaxed);
                if dernier != Some(a) { dernier = Some(a); envoie(Annonce::Avancement(a)); }
                // Ce que la carte en montre : la phase, le document, les comptes.
                let court = |x: &Status| (x.phase, x.detail.clone(), x.done, x.total, x.pass, x.ocr_queue, x.reading_now);
                if vu.as_ref().map(court) != Some(court(&s)) { vu = Some(s.clone()); envoie(Annonce::Demon(Some(Box::new(s.clone())))); }
                let b = s.reports.last().map(|r| (r.pass, r.finished_at));
                if bilan != Some(b) {
                    // Une passe finie, ou un démon qu'on découvre : l'index et les dossiers ont pu changer.
                    bilan = Some(b);
                    envoie(Annonce::Grandi);
                    dossiers.ordonne(Ordre::Veille);
                    if let Some(e) = s.reports.last().filter(|r| r.pass > 0).and_then(|r| r.error.as_ref()) { envoie(Annonce::Erreur(e.message.clone())); }
                }
                None
            });
            demon.store(false, Ordering::Relaxed);
            travaille.store(false, Ordering::Relaxed);
            envoie(Annonce::Demon(None));
            envoie(Annonce::Avancement(None));
            parti = Some(Instant::now());
        } else if parti.is_some_and(|t| t.elapsed() > RELANCE) {
            parti = None;
            dossiers.ordonne(Ordre::Veille);
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}

/// Ce que le démon publie, dans les mots de la fenêtre. Ses passes automatiques ne se montrent que
/// lorsqu'elles ont quelque chose à lire.
fn avancement(s: &Status) -> Option<Avancement> {
    let a = |etape| Some(Avancement { etape, fait: s.done, total: s.total });
    match s.phase {
        Phase::Crawl if s.pass.is_some() => a(Etape::Parcours),
        Phase::Extract if s.total > 0 => a(Etape::Lecture),
        Phase::Optimize => a(Etape::Rangement),
        // Avec une file, ce sont les scans qui attendent un ordinateur libre : rien n'est en cours.
        Phase::Waiting if s.ocr_queue == 0 => a(Etape::Attente),
        _ => None,
    }
}

fn confie(c: &mut Client, s: &Store, o: &Ordre) -> std::result::Result<(), Failure> {
    let regle = |c: &mut Client, id: i64, f: &dyn Fn(&mut StoredRules) -> Result<bool>| {
        let (mut g, _) = StoredRules::decode(s.ignore_rules_json(id)?.as_deref());
        if f(&mut g)? { c.ask::<serde_json::Value>(&Request::SetRules { id, rules: g.json() })?; }
        Ok(())
    };
    match o {
        Ordre::Veille | Ordre::Automatique(_) | Ordre::Relance | Ordre::Recompte | Ordre::Lien(_) => Ok(()),
        // Le réglage s'écrit dans la base ; le démon le relit aussitôt au lieu d'attendre son tour.
        Ordre::Reglage(spec, v) => { s.set_setting(spec.key, v)?; c.ask::<serde_json::Value>(&Request::Reload).map(drop) }
        // Le démon n'a pas de demande pour cela : l'étiquette s'écrit dans la base, entre deux de ses écritures.
        Ordre::Renomme(id, nom) => s.set_root_label(*id, nom).map(drop).map_err(Into::into),
        Ordre::Passe => c.ask::<serde_json::Value>(&Request::Index { roots: vec![], crawl: true, extract: true, only: None }).map(drop),
        Ordre::LireScans => c.ask::<serde_json::Value>(&Request::ReadScans { now: true }).map(drop),
        Ordre::Arret => c.ask::<serde_json::Value>(&Request::Stop).map(drop),
        Ordre::Ajoute(v) => v.iter().try_for_each(|p| c.ask::<Added>(&Request::AddRoot { path: p.clone(), label: None }).map(drop)),
        Ordre::Retire(id) => c.ask::<serde_json::Value>(&Request::RemoveRoot { id: *id, purge: true }).map(drop),
        Ordre::Exclus(id, r) => regle(c, *id, &|g| g.add(r).map_err(FouineError::Usage)),
        Ordre::Inclus(id, r) => regle(c, *id, &|g| Ok(g.remove(r))),
        // Comme `fouine sources` : le réglage et les copies ici, puis le démon relit et recopie.
        Ordre::Anki(oui) => {
            anki(s, *oui)?;
            c.ask::<serde_json::Value>(&Request::Reload)?;
            if *oui { c.ask::<serde_json::Value>(&Request::Index { roots: vec![], crawl: true, extract: true, only: None })?; }
            Ok(())
        }
    }
}

/// Anki absent, ou ses cartes illisibles : pourquoi la case ne s'allume pas.
fn anki_absent() -> Option<String> {
    use fouine_index::sources::{Presence, Source};
    match Source::Anki.place().map(|p| p.presence()) {
        Some(Presence::Ready) => None,
        Some(Presence::Denied) => Some(t!("Fouine cannot read Anki’s cards (permission denied).").into()),
        _ => Some(t!("Anki is not installed on this computer: there are no cards to read.").into()),
    }
}

/// Le réglage, et sans Anki, la racine des copies retirée et les copies effacées.
fn anki(s: &Store, oui: bool) -> Result<()> {
    use fouine_index::sources::{self, Place, Source};
    s.set_setting(fouine_core::settings::SOURCES_ANKI.key, if oui { "true" } else { "false" })?;
    if oui { return Ok(()) }
    let place = Source::Anki.place().unwrap_or(Place { source: Source::Anki, store: Default::default(), scratch: std::env::temp_dir() });
    match sources::disable(s, &place, &sources::directory(), &mut |_| {}).error { Some(e) => Err(FouineError::Usage(e)), None => Ok(()) }
}

fn execute(s: &Store, o: Ordre) -> Result<()> {
    match o {
        Ordre::Veille | Ordre::Passe | Ordre::Arret | Ordre::Automatique(_) | Ordre::Relance | Ordre::Recompte | Ordre::Lien(_) => Ok(()),
        // Le service est parti entre l'affichage et le clic.
        Ordre::LireScans => Err(FouineError::Usage(t!("Automatic index updates have stopped: nothing can read the scans.").into())),
        Ordre::Reglage(spec, v) => s.set_setting(spec.key, &v).map(drop),
        Ordre::Ajoute(v) => v.iter().try_for_each(|p| s.add_root(p, None).map(|_| ())),
        Ordre::Retire(id) => s.remove_root(id),
        Ordre::Renomme(id, nom) => s.set_root_label(id, &nom).map(drop),
        Ordre::Exclus(id, r) => regles(s, id, |g| g.add(&r).map_err(FouineError::Usage)),
        Ordre::Inclus(id, r) => regles(s, id, |g| Ok(g.remove(&r))),
        Ordre::Anki(oui) => anki(s, oui),
    }
}
fn regles(s: &Store, id: i64, f: impl FnOnce(&mut StoredRules) -> Result<bool>) -> Result<()> {
    let (mut g, _) = StoredRules::decode(s.ignore_rules_json(id)?.as_deref());
    if f(&mut g)? { s.set_ignore_rules_json(id, g.json().as_deref())?; }
    Ok(())
}

fn liste(s: &Store) -> Result<Vec<Dossier>> {
    let extensions = supported_extensions(&ExtractOptions { images: true, media: true, ..Default::default() });
    let parcours = Crawler::new(s, &extensions);
    let scans = s.recognised_pages()?;
    s.roots()?.into_iter().filter(|r| r.enabled).map(|r| {
        let chemin = volumes::absolute(&r.vol_uuid, &r.rel_path).ok();
        let compte = |states| s.count_documents(&DocumentFilter { folder: Some(r.label.clone()), states, ..Default::default() });
        let souci = match parcours.probe(&r) {
            Ok(()) => None,
            Err(FouineError::VolumeNotMounted { .. }) => Some(Souci::Debranche),
            Err(_) if chemin.as_ref().is_none_or(|c| !c.exists()) => Some(Souci::Introuvable),
            Err(_) => Some(Souci::Illisible),
        };
        let (gardees, _) = StoredRules::decode(s.ignore_rules_json(r.id)?.as_deref());
        let toutes = IgnoreRules::load(chemin.as_deref().unwrap_or(Path::new("/dev/null")), &gardees);
        Ok(Dossier {
            docs: compte(None)?, attente: compte(Some(vec![DocState::Discovered]))?, refuses: compte(Some(vec![DocState::Failed, DocState::Skipped]))?,
            scans: scans.get(&r.label).copied().unwrap_or(0), souci,
            regles: toutes.entries.iter().map(|e| (e.rule.clone(), e.source == RuleSource::Settings)).collect(),
            reel: chemin.as_ref().map_or_else(String::new, |p| p.to_string_lossy().into_owned()),
            chemin: chemin.map_or_else(|| r.rel_path.clone(), |p| policy::display(&p)), id: r.id, nom: r.label,
        })
    }).collect()
}

/// Une règle que les exclusions gardées, ou le `.fouineignore` du dossier, couvrent déjà.
fn deja_exclu(s: &Store, id: i64, regle: &str) -> Option<String> {
    let (gardees, _) = StoredRules::decode(s.ignore_rules_json(id).ok()?.as_deref());
    let sonde = |r: &IgnoreRules| r.matches(regle.trim_end_matches('/'), regle.ends_with('/')).is_some() || r.contains(regle, RuleSource::Settings) || r.contains(regle, RuleSource::File);
    if gardees.stored(regle).is_some() || sonde(&IgnoreRules::load(Path::new("/dev/null"), &gardees)) { return Some(t!("Fouine already skips this.").into()) }
    let racine = s.roots().ok()?.into_iter().find(|r| r.id == id)?;
    let fichier = IgnoreRules::load_file(&volumes::absolute(&racine.vol_uuid, &racine.rel_path).ok()?)?;
    sonde(&fichier).then(|| t!("The .fouineignore file in this folder already skips this.").into())
}

/// Ce que la règle va retirer de l'index, dit avant la passe qui le fera.
fn consequence(s: &Store, id: i64, regle: &str) -> String {
    let compte = (|| {
        let racine = s.roots().ok()?.into_iter().find(|r| r.id == id)?;
        let mut seule = StoredRules::default();
        seule.add(regle).ok()?;
        Some(IgnoreRules::load(Path::new("/dev/null"), &seule).count_matching(&s.docs_under_root(id).ok()?, &racine.rel_path))
    })();
    match compte {
        Some(0) => t!("No document in the index is affected. Your files are not touched.").into(),
        Some(n) => tn!(n, "About {n} document will leave the index at the next update. Your files are not touched.", "About {n} documents will leave the index at the next update. Your files are not touched."),
        None => t!("Some documents may leave the index at the next update. Your files are not touched.").into(),
    }
}

/// Le document d'un lien : par son identifiant, ou par son chemin sur son volume.
fn lien(s: &Store, url: &str, racines: &[PathBuf]) -> Action {
    let trouve = |t: &Target| match t {
        Target::Doc(d) => s.doc_row(*d).ok().flatten().map(|r| r.id),
        Target::Path(p) => volumes::resolve(Path::new(p)).ok().and_then(|r| s.doc_id(&r.volume.uuid, &r.rel_path).ok().flatten()),
    };
    systeme::action(url, &trouve, &|d| s.doc_row(d).ok().flatten().map(|r| r.record.n_pages.max(0) as u32), racines)
}

/// Le chemin réel d'un dossier permis, ou la raison du refus.
pub fn permis(p: &Path) -> std::result::Result<PathBuf, String> {
    #[cfg(target_os = "macos")]
    if crate::macos::refuse(p) {
        return Err(t!("macOS does not let Fouine read {name}. Allow it in System Settings › Privacy & Security › Files and Folders › Fouine, then add it again.", name = policy::display(p)))
    }
    policy::check(p).map_err(|_| {
        let nom = policy::display(p);
        if !p.is_dir() { t!("{name} cannot be found.", name = nom) }
        else if exclusions::is_secret_path(p, true) { t!("{name} holds keys or passwords: Fouine never reads them.", name = nom) }
        else if std::fs::read_dir(p).is_err() { t!("{name} cannot be read.", name = nom) }
        else { t!("{name} is a system folder, with no documents in it.", name = nom) }
    })
}

/// Ce qu'on propose au premier lancement, et si c'est coché : le dossier personnel entier, coché
/// d'office (les caches, les dépendances et les secrets n'y sont jamais lus), puis les dossiers de
/// documents d'un bureau, pour qui préfère n'en lire qu'une part.
pub fn proposes() -> Vec<(PathBuf, bool)> {
    let home = fouine_core::paths::home();
    let config = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".config"));
    proposes_dans(&home, &std::fs::read_to_string(config.join("user-dirs.dirs")).unwrap_or_default())
}
fn proposes_dans(home: &Path, noms: &str) -> Vec<(PathBuf, bool)> {
    let mut out: Vec<(PathBuf, bool)> = vec![(home.to_path_buf(), true)];
    for (cle, defaut) in [("DOCUMENTS", "Documents"), ("DESKTOP", "Desktop"), ("DOWNLOAD", "Downloads")] {
        let p = dossier_xdg(noms, cle, home).unwrap_or_else(|| home.join(defaut));
        if p.is_dir() && !out.iter().any(|x| x.0 == p) { out.push((p, false)); }
    }
    out
}
fn dossier_xdg(noms: &str, cle: &str, home: &Path) -> Option<PathBuf> {
    let v = noms.lines().find_map(|l| l.trim().strip_prefix("XDG_")?.strip_prefix(cle)?.strip_prefix("_DIR="))?.trim_matches('"');
    Some(match v.strip_prefix("$HOME") { Some(r) => home.join(r.trim_start_matches('/')), None => PathBuf::from(v) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dossiers_du_bureau() {
        let noms = "# commentaire\nXDG_DESKTOP_DIR=\"$HOME/Bureau\"\nXDG_DOCUMENTS_DIR=\"/data/docs\"\n";
        let h = Path::new("/home/a");
        assert_eq!(dossier_xdg(noms, "DESKTOP", h), Some("/home/a/Bureau".into()));
        assert_eq!(dossier_xdg(noms, "DOCUMENTS", h), Some("/data/docs".into()));
        assert_eq!(dossier_xdg(noms, "DOWNLOAD", h), None);
    }
    #[test]
    fn le_dossier_personnel_coche_d_office() {
        let d = tempfile::tempdir().unwrap();
        for n in ["Documents", "Bureau"] { std::fs::create_dir(d.path().join(n)).unwrap(); }
        let v = proposes_dans(d.path(), "XDG_DESKTOP_DIR=\"$HOME/Bureau\"\nXDG_DOWNLOAD_DIR=\"$HOME/Absent\"\n");
        assert_eq!(v, [(d.path().to_path_buf(), true), (d.path().join("Documents"), false), (d.path().join("Bureau"), false)]);
    }
    #[test]
    fn ce_que_dit_le_demon() {
        let s = |phase, total, pass| avancement(&Status { phase, total, pass, ..Default::default() }).map(|a| a.etape as u8);
        assert_eq!(s(Phase::Crawl, 0, None), None);
        assert_eq!(s(Phase::Crawl, 0, Some(1)), Some(Etape::Parcours as u8));
        assert_eq!((s(Phase::Extract, 3, None), s(Phase::Extract, 0, None)), (Some(Etape::Lecture as u8), None));
        assert_eq!((s(Phase::Idle, 0, None), s(Phase::Starting, 0, None)), (None, None));
    }
    #[test]
    fn ajouter_exclure_retirer() {
        let d = tempfile::tempdir().unwrap();
        let cours = d.path().join("Cours");
        std::fs::create_dir(&cours).unwrap();
        std::fs::write(cours.join(".fouineignore"), "vieux/\n").unwrap();
        let s = Store::open(&d.path().join("fouine.db")).unwrap();
        execute(&s, Ordre::Ajoute(vec![cours])).unwrap();
        let id = liste(&s).unwrap()[0].id;
        // Avant la règle, ce qu'elle retirera ; après, qu'elle est déjà là (ou dans le fichier du dossier).
        let r = s.roots().unwrap()[0].clone();
        for (i, nom) in ["a.log", "b.log", "c.txt"].iter().enumerate() {
            s.upsert_doc(&fouine_core::DocRecord { vol_uuid: r.vol_uuid.clone(), rel_path: format!("{}/{nom}", r.rel_path), ext: nom[2..].into(), top_folder: "Cours".into(),
                size: 1, mtime: i as f64, n_pages: 1, state: fouine_core::DocState::Extracted, ocr_state: fouine_core::OcrState::NotNeeded, lang: None, err: None, inode: 0, doc_date: None }).unwrap();
        }
        assert_eq!(consequence(&s, id, "*.log"), tn!(2, "About {n} document will leave the index at the next update. Your files are not touched.", "About {n} documents will leave the index at the next update. Your files are not touched."));
        assert_eq!(consequence(&s, id, "*.zzz"), t!("No document in the index is affected. Your files are not touched."));
        assert_eq!(deja_exclu(&s, id, "*.log"), None);
        execute(&s, Ordre::Exclus(id, "*.log".into())).unwrap();
        assert_eq!(deja_exclu(&s, id, "*.log").as_deref(), Some(t!("Fouine already skips this.")));
        assert_eq!(deja_exclu(&s, id, "vieux/").as_deref(), Some(t!("The .fouineignore file in this folder already skips this.")));
        assert!(execute(&s, Ordre::Exclus(id, "!x".into())).is_err());
        assert_eq!(liste(&s).unwrap()[0].regles, [("vieux/".into(), false), ("*.log".into(), true)]);
        execute(&s, Ordre::Inclus(id, "*.log".into())).unwrap();
        assert_eq!(liste(&s).unwrap()[0].regles.len(), 1);
        execute(&s, Ordre::Retire(id)).unwrap();
        assert!(liste(&s).unwrap().is_empty());
    }
}
