//! Les dossiers lus, leurs exclusions, et la passe. Un seul fil de l'application écrit dans
//! l'index : un ordre reçu pendant une passe l'arrête proprement, s'exécute, puis elle reprend.
//!
//! Quand `fouined` sert cet index, lui seul y écrit : les ordres lui sont confiés, et un second fil
//! ([`suit`]) traduit ce qu'il publie. Le démon peut arriver ou partir à tout moment.
use fouine_core::settings;
use fouine_daemon::protocol::{Added, Client, Failure, Phase, Request, Status};
use fouine_core::{DocState, DocumentFilter, FouineError, LockRole, Result, RootRecord, Store, volumes};
use fouine_crawl::{Crawler, IgnoreRules, RuleSource, StoredRules, exclusions, policy};
use fouine_extract::{ExtractOptions, WorkerPool, supported_extensions};
use fouine_index::{Event, Options, Pass, Reading};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

pub struct Dossier {
    pub id: i64, pub nom: String, pub chemin: String, pub docs: i64, pub attente: i64, pub refuses: i64,
    /// Pourquoi il ne se lit pas en ce moment : une clé du catalogue.
    pub souci: Option<&'static str>,
    /// Vrai : gardée par Fouine, donc retirable. Faux : écrite dans le `.fouineignore` du dossier.
    pub regles: Vec<(String, bool)>,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Etape { Parcours, Lecture, Rangement, /// Un autre programme écrit dans l'index.
    Attente }
#[derive(Clone, Copy, PartialEq)]
pub struct Avancement { pub etape: Etape, pub fait: usize, pub total: usize }

/// Ce que le fil des dossiers raconte à la fenêtre.
pub enum Annonce { Dossiers(Vec<Dossier>), Avancement(Option<Avancement>),
    /// `fouined` sert-il cet index ?
    Demon(bool), /// L'index a changé sans nous.
    Grandi, Erreur(String) }

pub enum Ordre { /// Relire la liste, et l'index s'il n'a plus personne pour le tenir à jour.
    Veille, Passe, Arret, Ajoute(Vec<PathBuf>), Retire(i64), Exclus(i64, String), Inclus(i64, String) }

#[derive(Clone)]
pub struct Dossiers { ordres: Sender<Ordre>, attente: Arc<AtomicUsize> }

impl Dossiers {
    pub fn demarre(base: PathBuf, envoie: impl Fn(Annonce) + Send + Clone + 'static) -> Self {
        let (ordres, recus) = channel();
        let attente = Arc::new(AtomicUsize::new(0));
        let demon = Arc::new(AtomicBool::new(false));
        let d = Self { ordres, attente: attente.clone() };
        let (a, b, c, e) = (base.clone(), d.clone(), demon.clone(), envoie.clone());
        std::thread::Builder::new().name("demon".into()).spawn(move || suit(&a, &b, &c, &e)).expect("fil");
        let fil = Fil { base, envoie: Box::new(envoie), attente, demon };
        std::thread::Builder::new().name("dossiers".into()).spawn(move || fil.tourne(recus)).expect("fil");
        d
    }
    pub fn ordonne(&self, o: Ordre) {
        self.attente.fetch_add(1, Ordering::Relaxed);
        let _ = self.ordres.send(o);
    }
}

struct Fil { base: PathBuf, envoie: Box<dyn Fn(Annonce) + Send>, attente: Arc<AtomicUsize>, demon: Arc<AtomicBool> }

impl Fil {
    fn tourne(&self, recus: Receiver<Ordre>) {
        // Rien n'est créé tant qu'aucun dossier n'est choisi.
        let mut store = None;
        if self.base.exists() {
            match Store::open(&self.base) { Ok(s) => store = Some(s), Err(e) => return self.dit(&e) }
        }
        self.montre(store.as_ref());
        if let Some(s) = &store { self.passe(s, true); }
        for ordre in recus {
            self.attente.fetch_sub(1, Ordering::Relaxed);
            if store.is_none() {
                if !matches!(ordre, Ordre::Ajoute(_)) && !self.base.exists() { continue }
                match Store::open(&self.base) { Ok(s) => store = Some(s), Err(e) => { self.dit(&e); continue } }
            }
            let s = store.as_ref().expect("ouvert");
            let (encore, discret) = (!matches!(ordre, Ordre::Arret), matches!(ordre, Ordre::Veille));
            let confie = Client::connect(&self.base).map(|mut c| confie(&mut c, s, &ordre));
            match confie {
                Some(Ok(())) => {}
                // Mort en route ? Chaque ordre peut se refaire sans dommage : l'application s'en charge.
                Some(Err(f)) if fouine_daemon::is_running(&self.base) => (self.envoie)(Annonce::Erreur(f.message)),
                _ => if let Err(e) = execute(s, ordre) { self.dit(&e); },
            }
            self.montre(store.as_ref());
            if encore { self.passe(s, discret); }
        }
    }
    fn dit(&self, e: &FouineError) { (self.envoie)(Annonce::Erreur(e.to_string())); }
    fn montre(&self, store: Option<&Store>) {
        match store.map_or(Ok(vec![]), liste) { Ok(d) => (self.envoie)(Annonce::Dossiers(d)), Err(e) => self.dit(&e) }
    }

    /// `discret` : la passe du lancement ne se montre que si elle trouve quelque chose à lire.
    fn passe(&self, store: &Store, discret: bool) {
        if fouine_daemon::is_running(&self.base) { return }
        let montre = |a| (self.envoie)(Annonce::Avancement(a));
        if !discret { montre(Some(Avancement { etape: Etape::Parcours, fait: 0, total: 0 })); }
        let (attente, demon) = (&self.attente, &self.demon);
        // Un démon qui arrive prend la suite : on ne lit jamais à deux.
        let fin = met_a_jour(store, &|| attente.load(Ordering::Relaxed) > 0 || demon.load(Ordering::Relaxed), &mut |a| montre(Some(a)));
        // C'est alors lui qui raconte.
        if !demon.load(Ordering::Relaxed) { montre(None); }
        match fin {
            // Un autre programme tient déjà l'index à jour : ce n'est pas une panne.
            Err(e) if (discret || demon.load(Ordering::Relaxed)) && fouine_core::is_busy(&e) => {}
            Err(e) => self.dit(&e),
            Ok(()) => {}
        }
        self.montre(Some(store));
    }
}

/// LE point par où l'application met elle-même l'index à jour, quand aucun démon ne le fait.
fn met_a_jour(store: &Store, stop: &(dyn Fn() -> bool + Sync), raconte: &mut dyn FnMut(Avancement)) -> Result<()> {
    let roots: Vec<RootRecord> = store.roots()?.into_iter().filter(|r| r.enabled).collect();
    if roots.is_empty() { return Ok(()) }
    let Reading { options: lecture, extensions, jobs, pinned, .. } = Reading::load(store, &settings::EXTRACT_JOBS);
    let options = Options { crawl: true, extract: true, only: None, jobs, deadline: None, consolidate: true, pinned_roots: pinned, role: LockRole::App };
    let readers = WorkerPool::new(Path::new("/proc/self/exe"), jobs, lecture)?;
    let (mut total, mut dernier) = (0, Instant::now());
    Pass { store, extensions: &extensions, readers: &readers, stop }.run(&roots, &options, &mut |e| match e {
        Event::ExtractionStarts { total: n } => { total = n; if n > 0 { raconte(Avancement { etape: Etape::Lecture, fait: 0, total }) } }
        Event::Document { counters, .. } if dernier.elapsed() > Duration::from_millis(100) || counters.done == total => {
            dernier = Instant::now();
            raconte(Avancement { etape: Etape::Lecture, fait: counters.done, total });
        }
        Event::Consolidating => raconte(Avancement { etape: Etape::Rangement, fait: total, total }),
        _ => {}
    })?;
    Ok(())
}

/// Attente avant de remplacer un démon disparu : le service se relance de lui-même.
const RELANCE: Duration = Duration::from_secs(if cfg!(debug_assertions) { 10 } else { 40 });

/// Le fil qui écoute le démon, et guette son retour quand il n'est pas là.
fn suit(base: &Path, dossiers: &Dossiers, demon: &AtomicBool, envoie: &impl Fn(Annonce)) {
    let mut parti: Option<Instant> = None;
    loop {
        if let Some(mut c) = Client::connect(base) {
            demon.store(true, Ordering::Relaxed);
            envoie(Annonce::Demon(true));
            let (mut dernier, mut bilan) = (None, None);
            let _ = c.follow::<()>(|s| {
                let a = avancement(&s);
                if dernier != Some(a) { dernier = Some(a); envoie(Annonce::Avancement(a)); }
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
            envoie(Annonce::Demon(false));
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
        Phase::Waiting => a(Etape::Attente),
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
        Ordre::Veille => Ok(()),
        Ordre::Passe => c.ask::<serde_json::Value>(&Request::Index { roots: vec![], crawl: true, extract: true, only: None }).map(drop),
        Ordre::Arret => c.ask::<serde_json::Value>(&Request::Stop).map(drop),
        Ordre::Ajoute(v) => v.iter().try_for_each(|p| c.ask::<Added>(&Request::AddRoot { path: p.clone(), label: None }).map(drop)),
        Ordre::Retire(id) => c.ask::<serde_json::Value>(&Request::RemoveRoot { id: *id, purge: true }).map(drop),
        Ordre::Exclus(id, r) => regle(c, *id, &|g| g.add(r).map_err(FouineError::Usage)),
        Ordre::Inclus(id, r) => regle(c, *id, &|g| Ok(g.remove(r))),
    }
}

fn execute(s: &Store, o: Ordre) -> Result<()> {
    match o {
        Ordre::Veille | Ordre::Passe | Ordre::Arret => Ok(()),
        Ordre::Ajoute(v) => v.iter().try_for_each(|p| s.add_root(p, None).map(|_| ())),
        Ordre::Retire(id) => s.remove_root(id),
        Ordre::Exclus(id, r) => regles(s, id, |g| g.add(&r).map_err(FouineError::Usage)),
        Ordre::Inclus(id, r) => regles(s, id, |g| Ok(g.remove(&r))),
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
    s.roots()?.into_iter().filter(|r| r.enabled).map(|r| {
        let chemin = volumes::absolute(&r.vol_uuid, &r.rel_path).ok();
        let compte = |states| s.count_documents(&DocumentFilter { folder: Some(r.label.clone()), states, ..Default::default() });
        let souci = match parcours.probe(&r) {
            Ok(()) => None,
            Err(FouineError::VolumeNotMounted { .. }) => Some(cle!("Its disk is not plugged in. What was read from it can still be searched.")),
            Err(_) => Some(cle!("This folder is gone or cannot be read.")),
        };
        let (gardees, _) = StoredRules::decode(s.ignore_rules_json(r.id)?.as_deref());
        let toutes = IgnoreRules::load(chemin.as_deref().unwrap_or(Path::new("/dev/null")), &gardees);
        Ok(Dossier {
            docs: compte(None)?, attente: compte(Some(vec![DocState::Discovered]))?, refuses: compte(Some(vec![DocState::Failed, DocState::Skipped]))?, souci,
            regles: toutes.entries.iter().map(|e| (e.rule.clone(), e.source == RuleSource::Settings)).collect(),
            chemin: chemin.map_or_else(|| r.rel_path.clone(), |p| policy::display(&p)), id: r.id, nom: r.label,
        })
    }).collect()
}

/// Le chemin réel d'un dossier permis, ou la raison du refus.
pub fn permis(p: &Path) -> std::result::Result<PathBuf, String> {
    policy::check(p).map_err(|_| {
        let nom = policy::display(p);
        if !p.is_dir() { t!("{name} cannot be found.", name = nom) }
        else if exclusions::is_secret_path(p, true) { t!("{name} holds keys or passwords: Fouine never reads them.", name = nom) }
        else if std::fs::read_dir(p).is_err() { t!("{name} cannot be read.", name = nom) }
        else { t!("{name} is a system folder, with no documents in it.", name = nom) }
    })
}

/// Ce qu'on propose au premier lancement, et si c'est coché : les dossiers de documents d'un
/// bureau, puis le dossier personnel entier.
pub fn proposes() -> Vec<(PathBuf, bool)> {
    let home = fouine_core::paths::home();
    let config = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".config"));
    let noms = std::fs::read_to_string(config.join("user-dirs.dirs")).unwrap_or_default();
    let mut out: Vec<(PathBuf, bool)> = vec![];
    for (cle, defaut) in [("DOCUMENTS", "Documents"), ("DESKTOP", "Desktop"), ("DOWNLOAD", "Downloads")] {
        let p = dossier_xdg(&noms, cle, &home).unwrap_or_else(|| home.join(defaut));
        if p != home && p.is_dir() && !out.iter().any(|x| x.0 == p) { out.push((p, cle == "DOCUMENTS")); }
    }
    out.push((home, false));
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
        execute(&s, Ordre::Exclus(id, "*.log".into())).unwrap();
        assert!(execute(&s, Ordre::Exclus(id, "!x".into())).is_err());
        assert_eq!(liste(&s).unwrap()[0].regles, [("vieux/".into(), false), ("*.log".into(), true)]);
        execute(&s, Ordre::Inclus(id, "*.log".into())).unwrap();
        assert_eq!(liste(&s).unwrap()[0].regles.len(), 1);
        execute(&s, Ordre::Retire(id)).unwrap();
        assert!(liste(&s).unwrap().is_empty());
    }
}
