//! Surveillance : dire quelles racines ont bougé, pour les reparcourir.
//!
//! Elle se pose AVANT le premier parcours, sinon ce qui change entre les deux est perdu. Sous Linux,
//! inotify veut une surveillance par dossier : seuls les dossiers retenus par le parcours en ont une,
//! les caches et les dépendances n'en coûtent pas. Des dossiers hors de toute racine peuvent s'y
//! ajouter, pour les noms seulement.
//!
//! Sur le Mac, FSEvents suit un arbre entier d'une seule demande, sans rien lister (ni déclencher de
//! demande d'autorisation), mais parle alors de TOUT ce qu'il contient : [`Walked`] écarte ce que le
//! parcours n'aurait pas visité.
use crate::crawl::{Crawler, Place};
use crate::exclusions::Markers;
use crate::walk::Dir;
use crate::{IgnoreRules, exclusions, ignore};
use fouine_core::{FouineError, Result, RootRecord, Store};
use notify::event::{AccessKind, AccessMode, EventKind, EventKindMask, MetadataKind, ModifyKind, RemoveKind, RenameMode};
use notify::{Config, Event, RecommendedWatcher, RecursiveMode, Watcher as _};
use std::collections::{BTreeSet, HashMap};
use std::ops::Bound;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// Des changements, regroupés.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Batch {
    /// Racines à reparcourir.
    pub roots: BTreeSet<i64>,
    /// Entrées apparues ou renommées, de tout format : pour l'index des noms.
    pub paths: BTreeSet<PathBuf>,
    /// Le noyau a perdu des événements : tout est à revoir.
    pub overflow: bool,
    /// Quelques fichiers d'un seul dossier d'une racine, écrits puis fermés : `(racine, dossier)`.
    /// Ce dossier seul est à reparcourir, et le lot est parti sans attendre le calme.
    pub quick: Option<(i64, PathBuf)>,
}

/// Un fichier seul, écrit puis fermé, part après ce court silence de sa racine plutôt qu'après le
/// calme : le temps de voir venir le renommage d'un enregistrement atomique, ou d'autres fichiers.
/// Le reste de la machine, que les noms surveillent, ne compte pas : il n'est jamais muet.
const QUICK: Duration = Duration::from_millis(150);
/// Au-delà, c'est une rafale.
const QUICK_FILES: usize = 4;

/// Ce que dit le lot en cours : rien encore, quelques fichiers d'un même dossier, ou plus.
#[derive(Default)]
enum Lone { #[default] Nothing, Files { root: i64, dir: PathBuf, files: BTreeSet<PathBuf>, written: bool, last: Instant }, Burst }

impl Lone {
    /// `exists` : le chemin est encore là. Un renommage du Mac ne dit pas s'il en part ou s'il y arrive.
    fn see(&mut self, root: i64, path: &Path, is_dir: bool, exists: bool, e: &Event) {
        let kind = &e.kind;
        let file = !is_dir && matches!(kind, EventKind::Create(_) | EventKind::Access(_) | EventKind::Remove(_)
            | EventKind::Modify(ModifyKind::Name(_) | ModifyKind::Data(_) | ModifyKind::Metadata(_)));
        // La fin d'une écriture, ou le renommage qui l'achève. Le noyau du Mac ne dit un contenu changé
        // qu'à la fermeture du fichier ; une copie par clonage (le Finder, `cp`) n'écrit rien du tout.
        let written = matches!(kind, EventKind::Access(AccessKind::Close(AccessMode::Write))
            | EventKind::Modify(ModifyKind::Name(RenameMode::To | RenameMode::Both)))
            || cfg!(target_os = "macos") && exists && (matches!(kind, EventKind::Modify(ModifyKind::Data(_) | ModifyKind::Name(_))) || e.info() == Some("is: clone"));
        let Some(parent) = path.parent().filter(|_| file) else { *self = Self::Burst; return };
        match self {
            Self::Nothing => *self = Self::Files { root, dir: parent.into(), files: BTreeSet::from([path.into()]), written, last: Instant::now() },
            Self::Files { root: r, dir, files, written: w, last } if *r == root && dir == parent => {
                files.insert(path.into());
                *w |= written;
                *last = Instant::now();
                if files.len() > QUICK_FILES { *self = Self::Burst }
            }
            _ => *self = Self::Burst,
        }
    }
    /// Ce qui reste à attendre avant de partir, si le lot peut partir vite.
    fn due(&self) -> Option<Duration> {
        match self { Self::Files { written: true, last, .. } => Some(QUICK.saturating_sub(last.elapsed())), _ => None }
    }
}

enum Message { Event(notify::Result<Event>), Stop }

pub struct Watcher { send: Sender<Message>, threads: Vec<std::thread::JoinHandle<()>>, partial: Arc<AtomicBool>, stopping: Arc<AtomicBool>,
                     watched: Watched }

type Watched = Arc<Mutex<BTreeSet<PathBuf>>>;

impl Watcher {
    /// Revient quand chaque dossier des racines est surveillé : le parcours peut commencer. Les
    /// événements arrivent après `latency` de calme, au plus tard dix fois cette durée.
    /// `names` : les dossiers hors racine, dont seuls les noms comptent. Ceux-là se couvrent ensuite,
    /// sur un fil à part, sans retenir ni la passe ni les événements des racines : un disque externe
    /// en exFAT demande des dizaines de secondes.
    pub fn start(store: Arc<Store>, extensions: BTreeSet<&'static str>, roots: &[RootRecord], names: &[PathBuf], latency: Duration,
                 on_batch: impl Fn(Batch) + Send + 'static) -> Result<Self> {
        let (send, receive) = channel();
        let forward = send.clone();
        // La fin d'écriture plutôt que chaque écriture : un téléchargement en ferait des milliers.
        // Le Mac dit `MODIFY_META` d'une date changée, et d'un fichier arrivé d'un nuage.
        let content = if cfg!(target_os = "linux") { EventKindMask::ACCESS_CLOSE } else { EventKindMask::MODIFY_DATA | EventKindMask::MODIFY_META };
        let config = Config::default().with_follow_symlinks(false).with_event_kinds(
            EventKindMask::CREATE | EventKindMask::REMOVE | EventKindMask::MODIFY_NAME | content);
        let inner = RecommendedWatcher::new(move |e| { let _ = forward.send(Message::Event(e)); }, config)
            .map_err(|e| FouineError::RootUnreadable { path: String::new(), reason: format!("cannot watch folders: {e}") })?;
        let (partial, stopping, watched) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)), Watched::default());
        let mut state = State { store, extensions, inner: Arc::new(Mutex::new(inner)), watched: watched.clone(), places: vec![], names: names.to_vec(),
                                partial: partial.clone(), stopping: stopping.clone(), home: home() };
        state.cover_roots(roots)?;
        let names = State { places: state.names_places(), names: vec![], inner: state.inner.clone(), watched: watched.clone(), store: state.store.clone(),
                            extensions: state.extensions.clone(), partial: partial.clone(), stopping: stopping.clone(), home: home() };
        let spawn = |name: &str, f: Box<dyn FnOnce() + Send>| std::thread::Builder::new().name(name.into()).spawn(f)
            .map_err(|e| FouineError::RootUnreadable { path: String::new(), reason: e.to_string() });
        let mut me = Self { send, threads: vec![], partial, stopping, watched };
        me.threads.push(spawn("fouine-watch", Box::new(move || state.run(&receive, latency, &on_batch)))?);
        me.threads.push(spawn("fouine-watch-n", Box::new(move || names.cover_names()))?);
        Ok(me)
    }

    /// Faux quand le noyau refuse d'autres surveillances (`fs.inotify.max_user_watches`) : il faut
    /// alors reparcourir périodiquement.
    pub fn is_complete(&self) -> bool { !self.partial.load(Ordering::Relaxed) }
    /// Dossiers surveillés.
    pub fn dirs(&self) -> usize { self.watched.lock().unwrap_or_else(PoisonError::into_inner).len() }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::Relaxed);
        let _ = self.send.send(Message::Stop);
        for t in self.threads.drain(..) { let _ = t.join(); }
    }
}

/// Aucune racine en base ne porte ce numéro.
const NAMES_ONLY: i64 = 0;

struct State {
    store: Arc<Store>,
    extensions: BTreeSet<&'static str>,
    inner: Arc<Mutex<RecommendedWatcher>>,
    watched: Watched,
    places: Vec<Place>,
    names: Vec<PathBuf>,
    partial: Arc<AtomicBool>,
    /// La surveillance s'en va : une couverture en cours s'arrête.
    stopping: Arc<AtomicBool>,
    home: PathBuf,
}

impl State {
    fn watched(&self) -> std::sync::MutexGuard<'_, BTreeSet<PathBuf>> { self.watched.lock().unwrap_or_else(PoisonError::into_inner) }

    fn cover_roots(&mut self, roots: &[RootRecord]) -> Result<()> {
        let all = self.store.roots()?;
        let crawler = Crawler::new(&self.store, &self.extensions);
        // Une racine absente n'empêche pas de surveiller les autres.
        self.places = roots.iter().filter_map(|r| crawler.place(r, &all).ok().map(|(p, _)| p)).collect();
        for p in &self.places { self.cover(p, &p.path); }
        let names = self.names_places();
        self.places.extend(names);
        Ok(())
    }

    /// Les dossiers de `names` hors des racines, chacun sans les racines qu'il contient.
    fn names_places(&self) -> Vec<Place> {
        let known: Vec<PathBuf> = self.places.iter().filter(|p| p.root.id != NAMES_ONLY).map(|p| p.path.clone()).collect();
        self.names.iter().filter(|n| !known.iter().any(|k| n.starts_with(k))).map(|path| Place {
            root: RootRecord { id: NAMES_ONLY, vol_uuid: String::new(), rel_path: String::new(), label: String::new(), enabled: true },
            path: path.clone(), stable_inodes: false, ignore: IgnoreRules::default(),
            others: known.iter().filter(|k| k.starts_with(path)).cloned().collect(), below: None, online: None,
        }).collect()
    }

    fn cover_names(&self) {
        for p in self.places.iter().filter(|p| p.root.id == NAMES_ONLY) { self.cover(p, &p.path); }
    }

    /// Surveille `from` et ce qu'il contient, chaque dossier AVANT d'être listé.
    fn cover(&self, place: &Place, from: &Path) {
        if cfg!(target_os = "macos") {
            // Tout l'arbre d'une seule demande : un dossier neuf y est déjà.
            if from == place.path { self.watch(from, RecursiveMode::Recursive); }
            return
        }
        let scan = place.scan(&self.home, &self.extensions);
        let sub = from.strip_prefix(&place.path).ok().and_then(Path::to_str).unwrap_or_default();
        scan.walk_from(from.to_path_buf(), fouine_core::relpath::normalized(sub), &|dir| self.watch(dir, RecursiveMode::NonRecursive),
                       &|| self.stopping.load(Ordering::Relaxed));
    }

    fn watch(&self, dir: &Path, mode: RecursiveMode) {
        if !self.watched().insert(dir.to_owned()) { return }
        let added = self.inner.lock().unwrap_or_else(PoisonError::into_inner).watch(dir, mode);
        if let Err(e) = added {
            self.watched().remove(dir);
            // Un dossier disparu entre-temps n'est pas un trou.
            if !matches!(e.kind, notify::ErrorKind::PathNotFound) && dir.exists() { self.partial.store(true, Ordering::Relaxed); }
        }
    }

    /// Un dossier parti ou renommé : sa surveillance suit l'inode et parlerait sous l'ancien nom.
    fn forget(&self, path: &Path) {
        // FSEvents suit un chemin : une racine qui revient (disque rebranché, dossier remis) reparle.
        if cfg!(target_os = "macos") { return }
        let mut watched = self.watched();
        let gone: Vec<_> = watched.range::<Path, _>((Bound::Included(path), Bound::Unbounded))
            .take_while(|p| p.starts_with(path)).cloned().collect();
        let mut inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        for p in gone { let _ = inner.unwatch(&p); watched.remove(&p); }
    }

    fn run(&mut self, receive: &Receiver<Message>, latency: Duration, on_batch: &dyn Fn(Batch)) {
        let (mut batch, mut since, mut rules_changed) = (Batch::default(), None::<Instant>, false);
        let (mut lone, mut quick_at, mut walked) = (Lone::Nothing, None::<Instant>, Walked::default());
        loop {
            // Pas deux lots rapides de suite : une suite d'enregistrements attend le calme.
            let quick = lone.due().filter(|_| !batch.overflow && !rules_changed && quick_at.is_none_or(|t| t.elapsed() >= latency));
            let message = match since {
                None => receive.recv().map_err(|_| RecvTimeoutError::Disconnected),
                Some(t) if t.elapsed() >= latency * 10 => Err(RecvTimeoutError::Timeout),
                Some(_) if quick.is_some_and(|d| d.is_zero()) => Err(RecvTimeoutError::Timeout),
                Some(_) => receive.recv_timeout(quick.unwrap_or(latency)),
            };
            match message {
                Ok(Message::Stop) | Err(RecvTimeoutError::Disconnected) => return,
                Ok(Message::Event(Ok(e))) => {
                    rules_changed |= self.places.iter().any(|p| e.paths.contains(&p.path.join(ignore::FILE_NAME)));
                    self.see(&e, &mut batch, &mut lone, &mut walked);
                }
                Ok(Message::Event(Err(_))) => batch.overflow = true,
                Err(RecvTimeoutError::Timeout) => {
                    if quick.is_some() && let Lone::Files { root, dir, .. } = std::mem::take(&mut lone) {
                        batch.quick = Some((root, dir));
                        quick_at = Some(Instant::now());
                    }
                    lone = Lone::Nothing;
                    if batch.overflow || std::mem::take(&mut rules_changed) {
                        // Des dossiers ont pu apparaître sans qu'on le sache, ou cesser d'être exclus.
                        let roots: Vec<_> = self.places.iter().filter(|p| p.root.id != NAMES_ONLY).map(|p| p.root.clone()).collect();
                        self.watched().clear();
                        let _ = self.cover_roots(&roots);
                        self.cover_names();
                        if batch.overflow { batch.roots = roots.iter().map(|r| r.id).collect(); }
                    }
                    on_batch(std::mem::take(&mut batch));
                    since = None;
                    continue;
                }
            }
            if batch != Batch::default() { since.get_or_insert_with(Instant::now); }
        }
    }

    /// Un renommage arrive en trois événements : `From`, `To`, puis `Both`. Regarder le DISQUE à
    /// chacun, dans l'ordre, rend les trois idempotents ; et l'ancien nom est oublié avant que le
    /// nouveau soit surveillé.
    fn see(&self, e: &Event, batch: &mut Batch, lone: &mut Lone, walked: &mut Walked) {
        if e.need_rescan() {
            if cfg!(target_os = "macos") { self.missed(e, batch, lone) } else { batch.overflow = true }
            return
        }
        // Un attribut étendu ou une étiquette du Finder : lire un document en change déjà.
        if matches!(e.kind, EventKind::Modify(ModifyKind::Metadata(k)) if k != MetadataKind::Any) { return }
        for path in &e.paths {
            let Some(place) = self.places.iter().filter(|p| path.starts_with(&p.path))
                .max_by_key(|p| p.path.as_os_str().len()) else { continue };
            // Avant tout regard sur le disque : `~/Library` ne se tait jamais.
            if cfg!(target_os = "macos") && !self.plain(place, path) { continue }
            let is_dir = match path.symlink_metadata() {
                Ok(m) => m.is_dir(),
                Err(_) => {
                    let known = self.watched().contains(path);
                    if known { self.forget(path); }
                    // Le Mac ne dit pas qu'un nom parti était celui d'un dossier : l'index s'en souvient.
                    let renamed = cfg!(target_os = "macos") && matches!(e.kind, EventKind::Modify(ModifyKind::Name(_)));
                    known || matches!(e.kind, EventKind::Remove(RemoveKind::Folder)) || renamed && self.held_documents(place, path)
                }
            };
            let exists = path.symlink_metadata().is_ok();
            let appeared = exists && matches!(e.kind, EventKind::Create(_) | EventKind::Modify(ModifyKind::Name(_)));
            if appeared && named(path, is_dir) { batch.paths.insert(path.clone()); }
            if !self.concerns(place, path, is_dir) { continue }
            if place.root.id != NAMES_ONLY {
                // Déjà à revoir en entier : rien de plus à apprendre, et juger coûte des lectures de dossiers.
                let settled = batch.roots.contains(&place.root.id) && matches!(lone, Lone::Burst);
                if cfg!(target_os = "macos") && !settled && !walked.reaches(self, place, path, is_dir) { continue }
                batch.roots.insert(place.root.id);
                lone.see(place.root.id, path, is_dir, exists, e);
            }
            if is_dir && appeared { self.cover(place, path); }
        }
    }

    /// FSEvents a renoncé au détail sous un dossier. Des événements perdus font tout revoir ; un simple
    /// regroupement (une archive qu'on ouvre), les racines qu'il touche seulement.
    fn missed(&self, e: &Event, batch: &mut Batch, lone: &mut Lone) {
        let lost = e.info().is_some_and(|i| i.contains("dropped"));
        let Some(at) = e.paths.first().filter(|_| !lost) else { batch.overflow = true; return };
        for p in &self.places {
            if !p.path.starts_with(at) && !(at.starts_with(&p.path) && self.plain(p, at)) { continue }
            if p.root.id != NAMES_ONLY { batch.roots.insert(p.root.id); *lone = Lone::Burst; }
            // Un dossier neuf vient avec ce qu'il contient ; tout un disque, par un parcours.
            else if p.path.starts_with(at) { batch.overflow = true }
            else if at.is_dir() { batch.paths.insert(at.clone()); }
        }
    }

    /// Les dossiers entre la surveillance et ce chemin, à en croire leurs seuls noms : aucun que le
    /// parcours refuserait. Rien n'est lu.
    fn plain(&self, place: &Place, path: &Path) -> bool {
        let Ok(below) = path.strip_prefix(&place.path) else { return false };
        let library = |p: &Path| p.strip_prefix(&self.home).ok().and_then(Path::to_str).is_some_and(exclusions::is_home_dependency);
        !library(path) && below.ancestors().skip(1).filter(|a| !a.as_os_str().is_empty()).all(|a| {
            let dir = place.path.join(a);
            let name = dir.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
            let ext = exclusions::ext(&name);
            named(&dir, true) && !library(&dir) && (!exclusions::is_package(ext) || exclusions::is_document_package(ext))
        })
    }

    fn held_documents(&self, place: &Place, path: &Path) -> bool {
        let Some(sub) = path.strip_prefix(&place.path).ok().and_then(Path::to_str) else { return false };
        let rel = if place.root.rel_path.is_empty() { sub.to_owned() } else { format!("{}/{sub}", place.root.rel_path) };
        place.root.id != NAMES_ONLY && self.store.has_docs_below(&place.root.vol_uuid, &rel).unwrap_or(true)
    }

    fn concerns(&self, place: &Place, path: &Path, is_dir: bool) -> bool {
        if path == place.path { return true }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else { return false };
        if name == ignore::FILE_NAME { return true }
        if cfg!(target_os = "macos") && in_document(place, path) { return true }
        if !named(path, is_dir) { return false }
        let lower = name.to_lowercase();
        let sub = path.strip_prefix(&place.path).ok().and_then(Path::to_str).unwrap_or_default();
        place.ignore.matches(sub, is_dir).is_none() && (is_dir || self.extensions.contains(exclusions::ext(&lower)))
    }
}

/// Ni secret, ni caché, ni cache, à en croire son nom.
fn named(path: &Path, is_dir: bool) -> bool {
    let lower = |p: Option<&Path>| p.and_then(Path::file_name).map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    exclusions::by_name(&lower(Some(path)), is_dir, &lower(path.parent())).is_none()
}

fn home() -> PathBuf {
    let home = fouine_core::paths::home();
    fouine_core::volumes::real(&home).unwrap_or(home)
}

/// Dans un document qui est un dossier (`.pages`, `.rtfd`) : c'est lui qui a changé.
fn in_document(place: &Place, path: &Path) -> bool {
    path.strip_prefix(&place.path).is_ok_and(|below| below.ancestors().skip(1).any(|a|
        a.file_name().is_some_and(|n| exclusions::is_document_package(exclusions::ext(&n.to_string_lossy().to_lowercase())))))
}

/// Ce que le parcours visiterait, jugé dossier par dossier comme lui : `target` à côté d'un `Cargo.toml`,
/// un profil de navigateur, une règle de l'utilisateur. Les réponses se gardent un instant : une compilation
/// écrit des milliers de fichiers au même endroit.
#[derive(Default)]
struct Walked { since: Option<Instant>, folders: HashMap<PathBuf, (bool, Markers)> }

const REMEMBERED: Duration = Duration::from_secs(2);

impl Walked {
    fn reaches(&mut self, state: &State, place: &Place, path: &Path, is_dir: bool) -> bool {
        if path == place.path || in_document(place, path) { return true }
        if self.since.is_none_or(|t| t.elapsed() > REMEMBERED) { *self = Self { since: Some(Instant::now()), folders: HashMap::new() }; }
        let (Some(parent), Some(name)) = (path.parent(), path.file_name().and_then(|n| n.to_str())) else { return false };
        let scan = place.scan(&state.home, &state.extensions);
        self.visits(&scan, place, parent) && (!is_dir || self.admits(&scan, place, parent, name))
    }

    /// Le parcours entre-t-il dans ce dossier, et y reste-t-il après l'avoir listé ?
    fn visits(&mut self, scan: &crate::Scan, place: &Place, dir: &Path) -> bool {
        if let Some((yes, _)) = self.folders.get(dir) { return *yes }
        let is_root = dir == place.path;
        let mut markers = Markers::default();
        let entered = is_root || dir.parent().zip(dir.file_name().and_then(|n| n.to_str()))
            .is_some_and(|(up, name)| self.visits(scan, place, up) && self.admits(scan, place, up, name));
        if entered {
            for e in std::fs::read_dir(dir).into_iter().flatten().flatten() { markers.see(&e.file_name().to_string_lossy().to_lowercase()); }
        }
        let yes = entered && markers.verdict(is_root).is_none();
        self.folders.insert(dir.into(), (yes, markers));
        yes
    }

    fn admits(&self, scan: &crate::Scan, place: &Place, parent: &Path, name: &str) -> bool {
        let markers = self.folders.get(parent).map(|f| f.1).unwrap_or_default();
        let sub = parent.strip_prefix(&place.path).ok().and_then(Path::to_str).unwrap_or_default();
        let around = parent.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
        let dir = Dir { path: parent, sub: &fouine_core::relpath::normalized(sub), lower: &around, markers };
        scan.judge_folder(&dir, name, &name.to_lowercase()).is_none()
    }
}

#[cfg(test)]
mod tests;
