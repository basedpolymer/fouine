//! Le parcours : plusieurs fils, une pile de dossiers partagée, un `stat` par document seulement.
use crate::exclusions::{self, Markers, Rule};
use crate::ignore::IgnoreRules;
use fouine_core::{FouineError, READ_DENIED, ROOT_MISSING, Result, local::{self, LocalOnly}, relpath, volumes};
use std::collections::{BTreeSet, HashSet, VecDeque};
use std::fs::File;
use std::io::{ErrorKind, Read};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex, PoisonError};

/// Au-delà, les fils se disputent le cache du noyau.
const MAX_THREADS: usize = 12;

/// Ce qu'il faut savoir pour juger une entrée.
pub struct Scan<'a> {
    /// Chemin réel, sans lien symbolique.
    pub root: &'a Path,
    pub home: &'a Path,
    pub ignore: &'a IgnoreRules,
    pub extensions: &'a BTreeSet<&'static str>,
    /// Racines inscrites plus bas : leurs documents sont à elles.
    pub other_roots: HashSet<PathBuf>,
    /// Volumes montés plus bas : débranchés, leurs documents passeraient pour supprimés.
    pub mounts: HashSet<PathBuf>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    /// Relatif à la racine, NFC.
    pub sub: String,
    pub ext: String,
    pub size: i64,
    pub mtime: f64,
    pub inode: i64,
    /// Son contenu n'est pas sur le disque : le Mac le dit ; ailleurs, aucun bloc pour un fichier
    /// qui a une taille, « en ligne seulement » pour un client de synchronisation.
    pub hollow: bool,
}

/// En dessous, un système de fichiers peut ranger le contenu dans ses métadonnées (btrfs, ext4).
const HOLLOW_FROM: u64 = 64 << 10;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts([usize; Rule::ALL.len()]);
impl Counts {
    pub fn add(&mut self, r: Rule) { self.0[r as usize] += 1; }
    pub fn get(&self, r: Rule) -> usize { self.0[r as usize] }
    /// Ce que « skipped » annonce.
    pub fn reported(&self) -> usize { Rule::ALL.iter().filter(|r| r.is_reported()).map(|r| self.get(*r)).sum() }
    fn merge(&mut self, o: &Self) { for (a, b) in self.0.iter_mut().zip(o.0) { *a += b; } }
}

#[derive(Debug, Default)]
pub struct Walked {
    /// Par `sub` croissant, sans doublon.
    pub files: Vec<Found>,
    pub dirs: usize,
    pub entries: usize,
    pub counts: Counts,
    /// Dossiers qu'on n'a pas pu lister, relatifs : ce qu'ils contenaient n'est pas « disparu ».
    pub unreadable: Vec<String>,
    pub stopped: bool,
}

/// Le contexte d'un dossier ouvert.
pub(crate) struct Dir<'a> { pub path: &'a Path, pub sub: &'a str, pub lower: &'a str, pub markers: Markers }

pub(crate) fn join(sub: &str, name: &str) -> String {
    if sub.is_empty() { relpath::normalized(name) } else { format!("{sub}/{}", relpath::normalized(name)) }
}

impl Scan<'_> {
    /// Tous les documents de la racine.
    pub fn walk(&self, stop: &(dyn Fn() -> bool + Sync)) -> Walked {
        self.walk_from(self.root.to_path_buf(), String::new(), &|_| {}, stop)
    }

    /// Lit VRAIMENT un octet d'un document : un dossier peut se lister et refuser ses fichiers.
    /// Borné, et sous les mêmes exclusions que le parcours : jamais un secret n'est ouvert ici.
    /// `files` faux : la liste seulement. Sur un nuage monté, lire un octet téléchargerait le fichier.
    pub(crate) fn probe(&self, files: bool) -> Result<()> {
        let refuse = |e: std::io::Error| {
            let reason = match e.kind() {
                ErrorKind::PermissionDenied => READ_DENIED.into(),
                ErrorKind::NotFound => ROOT_MISSING.into(),
                _ => e.to_string(),
            };
            FouineError::RootUnreadable { path: self.root.display().to_string(), reason }
        };
        std::fs::read_dir(self.root).map_err(refuse)?;
        if !files { return Ok(()) }
        let mut queue = VecDeque::from([(self.root.to_path_buf(), String::new())]);
        let (mut out, mut tried, mut denied) = (Walked::default(), 0, None);
        for _ in 0..64 {
            let Some((dir, sub)) = queue.pop_front() else { break };
            queue.extend(self.list(&dir, &sub, &mut out));
            // Un fichier creux se téléchargerait à la lecture : la sonde ne l'ouvre pas plus que la passe.
            for f in out.files.drain(..).filter(|f| !exclusions::is_package(&f.ext) && !f.hollow) {
                match File::open(relpath::resolve(self.root, &f.sub)).and_then(|mut f| f.read(&mut [0])) {
                    Err(e) if e.kind() == ErrorKind::PermissionDenied => denied = Some(e),
                    _ => return Ok(()),
                }
                tried += 1;
                if tried >= 32 { break }
            }
            if tried >= 32 { break }
        }
        denied.map_or(Ok(()), |e| Err(refuse(e)))
    }

    /// `enter` est appelé AVANT de lister chaque dossier : une surveillance posée là ne rate rien
    /// de ce qui arrive ensuite.
    pub(crate) fn walk_from(&self, start: PathBuf, sub: String, enter: &(dyn Fn(&Path) + Sync),
                            stop: &(dyn Fn() -> bool + Sync)) -> Walked {
        let parts = spread(vec![(start, sub)], usize::MAX, |mine: &mut Walked, (path, sub)| {
            if mine.stopped || stop() { mine.stopped = true; return vec![] }
            enter(&path);
            self.list(&path, &sub, mine)
        });
        let mut out = Walked::default();
        for one in parts {
            out.files.extend(one.files);
            out.unreadable.extend(one.unreadable);
            out.dirs += one.dirs;
            out.entries += one.entries;
            out.counts.merge(&one.counts);
            out.stopped |= one.stopped;
        }
        out.files.sort_unstable_by(|a, b| a.sub.cmp(&b.sub));
        // « é » composé et décomposé côte à côte : une seule ligne est possible en base.
        out.files.dedup_by(|b, a| a.sub == b.sub);
        out
    }

    fn list(&self, path: &Path, sub: &str, out: &mut Walked) -> Vec<(PathBuf, String)> {
        let Ok(reader) = std::fs::read_dir(path) else { out.unreadable.push(sub.to_owned()); return vec![] };
        let (mut entries, mut markers) = (vec![], Markers::default());
        for e in reader {
            // Une lecture interrompue (disque arraché) : la liste est incomplète.
            let Ok(e) = e else { out.unreadable.push(sub.to_owned()); break };
            let Ok(kind) = e.file_type() else { continue };
            let name = e.file_name();
            out.entries += 1;
            let Some(name) = name.to_str() else { out.counts.add(Rule::Name); continue };
            let lower = name.to_lowercase();
            markers.see(&lower);
            entries.push((e, kind, name.to_owned(), lower));
        }
        out.dirs += 1;
        if let Some(rule) = markers.verdict(sub.is_empty()) { out.counts.add(rule); return vec![] }
        let parent = path.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
        let dir = Dir { path, sub, lower: &parent, markers };
        let mut children = vec![];
        for (e, kind, name, lower) in entries {
            if let Some(rule) = self.judge(&dir, &name, &lower, kind) { out.counts.add(rule); continue }
            let ext = exclusions::ext(&lower);
            if kind.is_dir() && !exclusions::is_package(ext) { children.push((e.path(), join(sub, &name))); continue }
            let Ok(m) = e.metadata() else { continue };
            out.files.push(Found { sub: join(sub, &name), ext: ext.to_owned(), size: m.len() as i64,
                mtime: m.mtime() as f64 + m.mtime_nsec() as f64 / 1e9, inode: m.ino() as i64,
                hollow: is_hollow(&m) });
        }
        children
    }

    /// Le seul endroit qui décide : le parcours, la surveillance et `fouine why` passent ici.
    pub(crate) fn judge(&self, dir: &Dir, name: &str, lower: &str, kind: std::fs::FileType) -> Option<Rule> {
        if kind.is_dir() { return self.judge_folder(dir, name, lower) }
        if let Some(rule) = exclusions::by_name(lower, false, dir.lower) { return Some(rule) }
        if kind.is_symlink() { return Some(Rule::Link) }
        if !self.ignore.is_empty() && self.ignore.matches(&join(dir.sub, name), false).is_some() { return Some(Rule::User) }
        let ext = exclusions::ext(lower);
        if !kind.is_file() || !self.extensions.contains(ext) { return Some(Rule::Format) }
        // Resté dans un nuage, il ne s'ouvre pas : il est noté comme tel, et jugé une fois arrivé.
        (ext == "key" && {
            let path = dir.path.join(name);
            !path.symlink_metadata().is_ok_and(|m| local::is_dataless(&m)) && exclusions::is_private_key_file(&path)
        }).then_some(Rule::Secret)
    }

    /// Le même verdict pour un dossier, qui peut avoir disparu depuis : la surveillance du Mac en juge aussi.
    pub(crate) fn judge_folder(&self, dir: &Dir, name: &str, lower: &str) -> Option<Rule> {
        if let Some(rule) = exclusions::by_name(lower, true, dir.lower) { return Some(rule) }
        if !self.ignore.is_empty() && self.ignore.matches(&join(dir.sub, name), true).is_some() { return Some(Rule::User) }
        let ext = exclusions::ext(lower);
        if dir.markers.is_build(lower) { return Some(Rule::Build) }
        if exclusions::is_package(ext) {
            let document = exclusions::is_document_package(ext) && self.extensions.contains(ext);
            return (!document).then_some(Rule::Package);
        }
        let path = dir.path.join(name);
        if self.other_roots.contains(&path) { return Some(Rule::OtherRoot) }
        if self.mounts.contains(&path) { return Some(Rule::Mount) }
        let home = path.strip_prefix(self.home).ok().and_then(Path::to_str);
        home.is_some_and(exclusions::is_home_dependency).then_some(Rule::Dependency)
    }
}

fn is_hollow(m: &std::fs::Metadata) -> bool {
    local::is_dataless(m) || m.is_file() && m.blocks() == 0 && m.len() >= HOLLOW_FROM && !local::is_compressed(m)
}

/// Visite `start` et tout ce que `visit` en tire, sur plusieurs fils. Chacun remplit son `T`.
pub fn spread<J: Send, T: Default + Send>(start: Vec<J>, threads: usize, visit: impl Fn(&mut T, J) -> Vec<J> + Sync) -> Vec<T> {
    let queue = Queue { state: Mutex::new((start, 0)), ready: Condvar::new() };
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).min(MAX_THREADS).min(threads.max(1));
    std::thread::scope(|s| {
        let work = || {
            // Lister un dossier resté dans un nuage le ferait venir.
            let _local = LocalOnly::thread();
            let mut mine = T::default();
            while let Some(job) = queue.take() {
                let _done = Done(&queue);
                queue.give(visit(&mut mine, job));
            }
            mine
        };
        let handles: Vec<_> = (0..threads).map(|_| s.spawn(work)).collect();
        handles.into_iter().map(|h| h.join().unwrap_or_else(|p| std::panic::resume_unwind(p))).collect()
    })
}

/// Travaux à faire, et nombre de ceux en cours.
struct Queue<J> { state: Mutex<(Vec<J>, usize)>, ready: Condvar }

impl<J> Queue<J> {
    fn lock(&self) -> std::sync::MutexGuard<'_, (Vec<J>, usize)> { self.state.lock().unwrap_or_else(PoisonError::into_inner) }
    fn take(&self) -> Option<J> {
        let mut s = self.lock();
        loop {
            if let Some(job) = s.0.pop() { s.1 += 1; return Some(job) }
            if s.1 == 0 { return None }
            s = self.ready.wait(s).unwrap_or_else(PoisonError::into_inner);
        }
    }
    fn give(&self, jobs: Vec<J>) {
        if jobs.is_empty() { return }
        let many = jobs.len() > 1;
        self.lock().0.extend(jobs);
        if many { self.ready.notify_all() } else { self.ready.notify_one() }
    }
}

/// Rendu même si la visite panique : sinon les autres fils attendraient sans fin.
struct Done<'a, J>(&'a Queue<J>);
impl<J> Drop for Done<'_, J> {
    fn drop(&mut self) {
        let mut s = self.0.lock();
        s.1 -= 1;
        if s.1 == 0 && s.0.is_empty() { self.0.ready.notify_all() }
    }
}

/// Points de montage sous `root`, tous systèmes de fichiers confondus.
pub fn mounts_below(root: &Path) -> HashSet<PathBuf> {
    volumes::mounts().into_iter().map(|m| m.mount).filter(|p| p != root && p.starts_with(root)).collect()
}
