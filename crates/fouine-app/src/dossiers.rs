//! Les dossiers lus, leurs exclusions, et la passe. Un seul fil de l'application écrit dans
//! l'index : un ordre reçu pendant une passe l'arrête proprement, s'exécute, puis elle reprend.
use crate::moteur::Nouvelle;
use fouine_core::settings::{self, Settings};
use fouine_core::{DocState, DocumentFilter, FouineError, LockRole, Result, RootRecord, Store, volumes};
use fouine_crawl::{Crawler, IgnoreRules, RuleSource, StoredRules, exclusions, policy};
use fouine_extract::{ExtractOptions, WorkerPool, supported_extensions};
use fouine_index::{Event, Options, Pass};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

pub struct Dossier {
    pub id: i64, pub nom: String, pub chemin: String, pub docs: i64, pub attente: i64, pub refuses: i64,
    /// Pourquoi il ne se lit pas en ce moment.
    pub souci: Option<&'static str>,
    /// Vrai : gardée par Fouine, donc retirable. Faux : écrite dans le `.fouineignore` du dossier.
    pub regles: Vec<(String, bool)>,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Etape { Parcours, Lecture, Rangement }
#[derive(Clone, Copy, PartialEq)]
pub struct Avancement { pub etape: Etape, pub fait: usize, pub total: usize }

pub enum Ordre { Passe, Arret, Ajoute(Vec<PathBuf>), Retire(i64), Exclus(i64, String), Inclus(i64, String) }

#[derive(Clone)]
pub struct Dossiers { ordres: Sender<Ordre>, attente: Arc<AtomicUsize> }

impl Dossiers {
    pub fn demarre(base: PathBuf, envoie: impl Fn(Nouvelle) + Send + 'static) -> Self {
        let (ordres, recus) = channel();
        let attente = Arc::new(AtomicUsize::new(0));
        let fil = Fil { base, envoie: Box::new(envoie), attente: attente.clone() };
        std::thread::Builder::new().name("dossiers".into()).spawn(move || fil.tourne(recus)).expect("fil");
        Self { ordres, attente }
    }
    pub fn ordonne(&self, o: Ordre) {
        self.attente.fetch_add(1, Ordering::Relaxed);
        let _ = self.ordres.send(o);
    }
}

struct Fil { base: PathBuf, envoie: Box<dyn Fn(Nouvelle) + Send>, attente: Arc<AtomicUsize> }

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
                if !matches!(ordre, Ordre::Ajoute(_)) { continue }
                match Store::open(&self.base) { Ok(s) => store = Some(s), Err(e) => { self.dit(&e); continue } }
            }
            let s = store.as_ref().expect("ouvert");
            let encore = !matches!(ordre, Ordre::Arret);
            if let Err(e) = execute(s, ordre) { self.dit(&e); }
            self.montre(store.as_ref());
            if encore { self.passe(s, false); }
        }
    }
    fn dit(&self, e: &FouineError) { (self.envoie)(Nouvelle::Erreur(e.to_string())); }
    fn montre(&self, store: Option<&Store>) {
        match store.map_or(Ok(vec![]), liste) { Ok(d) => (self.envoie)(Nouvelle::Dossiers(d)), Err(e) => self.dit(&e) }
    }

    /// `discret` : la passe du lancement ne se montre que si elle trouve quelque chose à lire.
    fn passe(&self, store: &Store, discret: bool) {
        let montre = |a| (self.envoie)(Nouvelle::Avancement(a));
        if !discret { montre(Some(Avancement { etape: Etape::Parcours, fait: 0, total: 0 })); }
        let attente = &self.attente;
        let fin = met_a_jour(store, &|| attente.load(Ordering::Relaxed) > 0, &mut |a| montre(Some(a)));
        montre(None);
        match fin {
            // Un autre programme tient déjà l'index à jour : ce n'est pas une panne.
            Err(e) if discret && fouine_core::store::is_busy(&e) => {}
            Err(e) => self.dit(&e),
            Ok(()) => {}
        }
        self.montre(Some(store));
    }
}

/// LE point par où l'application met l'index à jour. Pour confier ce travail au démon, il suffit
/// de remplacer ce corps : lui demander une passe, et traduire ce qu'il publie en `Avancement`.
fn met_a_jour(store: &Store, stop: &(dyn Fn() -> bool + Sync), raconte: &mut dyn FnMut(Avancement)) -> Result<()> {
    let roots: Vec<RootRecord> = store.roots()?.into_iter().filter(|r| r.enabled).collect();
    if roots.is_empty() { return Ok(()) }
    let s = Settings::load(Some(store));
    let lecture = ExtractOptions { images: s.bool(&settings::EXTRACT_IMAGES), media: s.bool(&settings::EXTRACT_MEDIA), ..Default::default() };
    let extensions = supported_extensions(&lecture);
    let jobs = s.int(&settings::EXTRACT_JOBS) as usize;
    let options = Options { crawl: true, extract: true, only: None, jobs, deadline: None, consolidate: true, pinned_roots: s.ids(&settings::PINNED_ROOTS), role: LockRole::App };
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

fn execute(s: &Store, o: Ordre) -> Result<()> {
    match o {
        Ordre::Passe | Ordre::Arret => Ok(()),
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
            Err(FouineError::VolumeNotMounted { .. }) => Some("Son disque n’est pas branché. Ce qui en a été lu se cherche quand même."),
            Err(_) => Some("Ce dossier a disparu ou ne se laisse pas lire."),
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
        if !p.is_dir() { format!("{nom} est introuvable.") }
        else if exclusions::is_secret_path(p, true) { format!("{nom} contient des clés ou des mots de passe : Fouine ne les lit jamais.") }
        else if std::fs::read_dir(p).is_err() { format!("{nom} ne se laisse pas lire.") }
        else { format!("{nom} est un dossier du système, sans documents.") }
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
