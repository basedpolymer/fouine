//! Le parcours de toute la machine : les disques, pas les pseudo-systèmes ni le réseau ; ni deux
//! fois le même dossier, ni les instantanés ; et jamais un secret.
//!
//! Sur le Mac, ouvrir certains dossiers fait paraître une demande d'autorisation, ou lit les données d'une
//! autre application. Un parcours que personne n'a demandé n'en ouvre aucun (voir [`Plan::on_a_mac`]).
use crate::index::{Builder, Index, NO_PARENT, flags};
use crate::{Class, key};
use fouine_core::{local::{self, LocalOnly}, paths, volumes::{self, Mount}};
use fouine_crawl::{Rule, exclusions, exclusions::Markers, spread};
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::fs::File;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// Où aller et où s'arrêter. Se déduit des montages.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Plan {
    pub starts: Vec<PathBuf>,
    /// Dossiers nommés, jamais ouverts.
    pub closed: HashSet<PathBuf>,
    /// Montages suivis : un `/home` restauré depuis un instantané en garde la marque.
    pub mounts: HashSet<PathBuf>,
    pub home: PathBuf,
}

#[derive(Debug, Clone, Copy, Default, serde::Serialize, serde::Deserialize)]
pub struct Report { pub entries: usize, pub dirs: usize, pub unreadable: usize, pub secrets: usize, pub snapshots: usize }

/// Le système du Mac et ses outils : rien que l'utilisateur ait nommé. Les applications livrées avec, à part.
const MAC_SYSTEM: &[&str] = &["/System", "/Library", "/private", "/usr", "/opt", "/bin", "/sbin", "/dev", "/cores", "/Volumes", "/Network"];
const MAC_APPLICATIONS: &str = "/System/Applications";
/// Dans le dossier personnel, ce que macOS garde derrière une demande d'autorisation.
const MAC_ASKED: &[&str] = &["Desktop", "Documents", "Downloads", "Music", "Movies/TV", ".Trash"];

const DISKS: &[&str] = &["btrfs", "ext2", "ext3", "ext4", "xfs", "f2fs", "bcachefs", "zfs", "jfs", "nilfs2", "vfat", "exfat", "msdos",
    "ntfs", "ntfs3", "fuseblk", "hfsplus", "hfs", "apfs", "udf", "iso9660", "reiserfs"];

impl Plan {
    #[cfg(not(target_os = "macos"))]
    pub fn now() -> Self { Self::from_mounts(&volumes::mounts(), paths::home()) }

    #[cfg(target_os = "macos")]
    pub fn now() -> Self {
        use fouine_core::{Store, macos};
        let home = volumes::real(&paths::home()).unwrap_or_else(|_| paths::home());
        // Les dossiers donnés à Fouine : l'autorisation a été demandée en les ajoutant.
        let given: Vec<PathBuf> = Store::open_read_only(&paths::database()).and_then(|s| s.roots()).unwrap_or_default().into_iter()
            .filter(|r| r.enabled).filter_map(|r| volumes::absolute(&r.vol_uuid, &r.rel_path).ok())
            .filter_map(|p| volumes::real(&p).ok()).collect();
        // Seul l'accès complet au disque laisse ouvrir ce fichier ; le refus, lui, ne fait rien paraître.
        let full = File::open(home.join("Library/Application Support/com.apple.TCC/TCC.db")).is_ok();
        let disks: Vec<PathBuf> = macos::mounts().into_iter().filter(|m| m.local && !m.hidden && DISKS.contains(&m.fstype.as_str()))
            .map(|m| m.mount).collect();
        Self::on_a_mac(&home, &disks, &volumes::mounts(), &given, full)
    }

    /// Ce que macOS garde derrière une demande (Bureau, Documents, Téléchargements, Musique, disques branchés)
    /// ne s'ouvre que si l'utilisateur l'a donné à Fouine comme dossier, ou si elle a l'accès complet au disque.
    /// `~/Library` et les partages de réseau, jamais ; une photothèque ou une application se nomme sans s'ouvrir.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    fn on_a_mac(home: &Path, disks: &[PathBuf], mounts: &[Mount], given: &[PathBuf], full: bool) -> Self {
        let opened = |p: &Path| full || given.iter().any(|g| p.starts_with(g));
        let mut closed: HashSet<PathBuf> = MAC_SYSTEM.iter().map(PathBuf::from).collect();
        closed.extend(mounts.iter().map(|m| m.mount.clone()).filter(|m| m != Path::new("/")));
        closed.insert(home.join("Library"));
        closed.extend(MAC_ASKED.iter().map(|n| home.join(n)).filter(|p| !opened(p)));
        let mut starts = vec![PathBuf::from("/"), MAC_APPLICATIONS.into(), home.to_path_buf()];
        if full { starts.extend(disks.iter().filter(|d| *d != Path::new("/")).cloned()); }
        // Un dossier donné à l'intérieur d'un dossier fermé ; sur un partage de réseau, il se tait.
        let holds = |p: &Path| mounts.iter().map(|m| &m.mount).filter(|m| p.starts_with(m)).max_by_key(|m| m.as_os_str().len());
        starts.extend(given.iter().filter(|g| holds(g).is_none_or(|m| disks.contains(m)) && !g.starts_with(home.join("Library"))).cloned());
        starts.sort();
        starts.dedup();
        // Trié : ce qui contient vient avant ce qu'il contient, et le visite, sauf derrière un dossier fermé.
        let mut kept: Vec<PathBuf> = vec![];
        for s in starts {
            let around = kept.iter().filter(|k| s.starts_with(k)).max_by_key(|k| k.as_os_str().len());
            let visited = around.is_some_and(|k| !s.ancestors().take_while(|a| a != k).any(|a| closed.contains(a)));
            if !visited && !exclusions::is_secret_path(&s, true) { closed.remove(&s); kept.push(s); }
        }
        Self { mounts: HashSet::new(), starts: kept, closed, home: home.to_path_buf() }
    }

    #[cfg_attr(target_os = "macos", allow(dead_code))]
    fn from_mounts(all: &[Mount], home: PathBuf) -> Self {
        // Un montage en recouvre un autre au même endroit : le dernier gagne.
        let top: Vec<&Mount> = all.iter().enumerate()
            .filter(|(i, m)| !all[i + 1..].iter().any(|o| o.mount == m.mount)).map(|x| x.1).collect();
        let disks: Vec<&Mount> = top.iter().copied().filter(|m| DISKS.contains(&m.fstype.as_str())).collect();
        // Le même dossier monté deux fois : le chemin le plus court.
        let kept: Vec<&Mount> = disks.iter().copied().filter(|m| !disks.iter().any(|o| (&o.source, &o.root) == (&m.source, &m.root)
            && (o.mount.as_os_str().len(), &o.mount) < (m.mount.as_os_str().len(), &m.mount))).collect();
        let mut closed: HashSet<PathBuf> = top.iter().filter(|m| !kept.contains(m)).map(|m| m.mount.clone()).collect();
        // Un disque monté en entier à côté de ses sous-volumes les montrerait une seconde fois.
        for m in &kept {
            for o in kept.iter().filter(|o| o.source == m.source) {
                if let Ok(inside) = Path::new(&o.root).strip_prefix(&m.root) && !inside.as_os_str().is_empty() {
                    let twice = m.mount.join(inside);
                    if twice != o.mount { closed.insert(twice); }
                }
            }
        }
        // `/run/media/…` : le montage qui le contient n'est pas parcouru, il faut y aller exprès.
        let starts = kept.iter().filter(|m| {
            let around = top.iter().filter(|o| o.mount != m.mount && m.mount.starts_with(&o.mount)).max_by_key(|o| o.mount.as_os_str().len());
            around.is_none_or(|o| !kept.contains(o)) || closed.iter().any(|c| m.mount != *c && m.mount.starts_with(c))
        }).map(|m| m.mount.clone()).filter(|p| !exclusions::is_secret_path(p, true)).collect();
        let mounts = kept.iter().map(|m| m.mount.clone()).collect();
        Self { starts, closed, mounts, home: home.canonicalize().unwrap_or(home) }
    }

    /// À l'utilisateur : son dossier, et les disques branchés.
    fn class(&self, path: &Path) -> Class {
        let external = ["/run/media", "/media", "/mnt", "/Volumes"].iter().any(|p| path.starts_with(p) && path != Path::new(p));
        if external || path.starts_with(&self.home) { Class::User }
        else if ["/tmp", "/var/tmp", "/var/cache", "/nix/store"].iter().any(|p| path.starts_with(p)) { Class::Cache }
        else { Class::System }
    }

    pub fn user_places(&self) -> Vec<PathBuf> {
        let mut out: Vec<PathBuf> = self.mounts.iter().chain(if cfg!(target_os = "macos") { &self.starts[..] } else { &[] }).filter(|m| self.class(m) == Class::User)
            // Sur le Mac, une seule surveillance suit tout le dossier personnel.
            .filter(|m| !cfg!(target_os = "macos") || !m.starts_with(&self.home)).cloned().collect();
        if !out.iter().any(|m| self.home.starts_with(m)) { out.push(self.home.clone()); }
        out.sort();
        out
    }

    /// `threads` : 1 pour un travail de fond. `None` si `stop` l'a interrompu.
    pub fn walk(&self, threads: usize, stop: &(dyn Fn() -> bool + Sync)) -> Option<(Index, Report)> {
        let built_at = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let next = AtomicU32::new(self.starts.len() as u32);
        let jobs = self.starts.iter().enumerate().map(|(i, p)| Job { id: i as u32, path: p.clone(), class: self.class(p), dev: device(p) }).collect();
        let parts = spread(jobs, threads, |part: &mut Part, job| if stop() { vec![] } else { self.list(part, job, &next) });
        if stop() { return None }

        let mut b = Builder::default();
        let starts = self.starts.iter().enumerate().map(|(i, p)| {
            let fold = || p.file_name().map(|n| key(&n.to_string_lossy())).unwrap_or_default();
            (i as u32, b.push(NO_PARENT, p.as_os_str().as_bytes(), fold, 0, flags(true, self.class(p), 0)), 1)
        }).collect();
        let report = assemble(&mut b, &parts, next.into_inner(), starts);
        // Le fichier s'écrit à côté de ce qui a servi à le faire : autant le libérer d'abord.
        drop(parts);
        Some((b.finish(built_at), report))
    }

    fn list(&self, part: &mut Part, job: Job, next: &AtomicU32) -> Vec<Job> {
        let Ok(reader) = std::fs::read_dir(&job.path) else { part.report.unreadable += 1; return vec![] };
        let (mut seen, mut markers) = (vec![], Markers::default());
        for e in reader.flatten() {
            let Ok(kind) = e.file_type() else { continue };
            let name = e.file_name();
            let lower = name.to_string_lossy().to_lowercase();
            markers.see(&lower);
            seen.push((e, kind.is_dir(), name, lower));
        }
        let verdict = markers.verdict(false);
        if verdict == Some(Rule::Secret) { part.report.secrets += seen.len(); return vec![] }
        let here = if verdict.is_some() { job.class.max(Class::Cache) } else { job.class };
        let parent = job.path.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
        let (first, mut children) = (part.entries.len(), vec![]);
        for (e, is_dir, name, lower) in seen {
            let Some(class) = classify(&lower, is_dir, &parent, markers, here) else { part.report.secrets += 1; continue };
            if is_key(&e.path(), &lower, is_dir) { part.report.secrets += 1; continue }
            let Ok(m) = e.metadata() else { continue };
            let mut child = NO_PARENT;
            if is_dir {
                let path = e.path();
                // Les couches de conteneurs répètent un système entier.
                let layers = matches!(lower.as_str(), "overlay" | "overlay2" | "vfs") && matches!(parent.as_str(), "storage" | "docker");
                let mounted = self.mounts.contains(&path);
                if !mounted && is_snapshot(&path, &lower, &m, job.dev) { part.report.snapshots += 1; }
                else if !layers && !self.closed.contains(&path) && !is_sealed(&lower) {
                    child = next.fetch_add(1, Ordering::Relaxed);
                    let class = if class == Class::System { self.class(&path) } else { class };
                    children.push(Job { id: child, path, class, dev: m.dev() });
                }
            }
            let raw_at = part.raw.len() as u32;
            part.raw.extend_from_slice(name.as_bytes());
            part.entries.push(Entry { raw: (raw_at, part.raw.len() as u32), mtime: stamp(&m), is_dir, class, child });
        }
        part.dirs.push((job.id, first, part.entries.len() - first));
        children
    }

    /// Un petit index de quelques chemins apparus depuis le dernier parcours. Un dossier y entre avec
    /// son contenu, sous les mêmes règles.
    pub fn patch(&self, fresh: &BTreeSet<PathBuf>) -> Index {
        let _local = LocalOnly::thread();
        let (mut b, mut known, mut starts, mut jobs) = (Builder::default(), HashMap::new(), vec![], vec![]);
        let mut inside: Option<&Path> = None;
        for p in fresh {
            // Trié : ce que contient un dossier neuf le suit, et vient avec lui.
            if inside.is_some_and(|d| p.starts_with(d)) { continue }
            let Some((id, class)) = self.add(&mut b, &mut known, p) else { continue };
            let Ok(m) = p.symlink_metadata() else { continue };
            if !m.is_dir() || self.closed.contains(p) || p.file_name().is_some_and(|n| is_sealed(&n.to_string_lossy().to_lowercase())) { continue }
            starts.push((jobs.len() as u32, id, p.components().count() as u32));
            jobs.push(Job { id: jobs.len() as u32, path: p.clone(), class, dev: m.dev() });
            inside = Some(p);
        }
        let next = AtomicU32::new(jobs.len() as u32);
        let parts = spread(jobs, 1, |part: &mut Part, job| self.list(part, job, &next));
        assemble(&mut b, &parts, next.into_inner(), starts);
        b.finish(0)
    }

    /// Ce chemin est-il un dossier fermé, ou dessous, sans départ entre les deux ?
    pub(crate) fn is_closed(&self, path: &Path) -> bool {
        path.ancestors().find_map(|a| if self.closed.contains(a) { Some(true) } else { self.starts.iter().any(|s| s == a).then_some(false) }).unwrap_or(false)
    }

    /// Ce chemin et ceux qui le contiennent. `None` : absent, ou secret.
    fn add(&self, b: &mut Builder, known: &mut HashMap<PathBuf, Option<Place>>, path: &Path) -> Option<(u32, Class)> {
        if let Some(p) = known.get(path) { return p.as_ref().map(|p| (p.id, p.class)) }
        let place = self.locate(b, known, path);
        let out = place.as_ref().map(|p| (p.id, p.class));
        known.insert(path.into(), place);
        out
    }

    fn locate(&self, b: &mut Builder, known: &mut HashMap<PathBuf, Option<Place>>, path: &Path) -> Option<Place> {
        let m = path.symlink_metadata().ok()?;
        // Un départ derrière un dossier fermé : rien ne se lit au-dessus de lui.
        if self.starts.iter().any(|s| s == path) && self.is_closed(path.parent().unwrap_or(path)) {
            let class = self.class(path);
            let fold = || path.file_name().map(|n| key(&n.to_string_lossy())).unwrap_or_default();
            return Some(Place { id: b.push(NO_PARENT, path.as_os_str().as_bytes(), fold, stamp(&m), flags(true, class, 0)), class, markers: None })
        }
        let name = path.file_name().unwrap_or(path.as_os_str());
        let lower = name.to_string_lossy().to_lowercase();
        let (parent, class) = match path.parent() {
            None => (NO_PARENT, self.class(path)),
            Some(up) => {
                // Un dossier fermé, ou présenté comme un fichier, ne se lit pas non plus pour un nom neuf.
                if self.closed.contains(up) || up.file_name().is_some_and(|n| is_sealed(&n.to_string_lossy().to_lowercase())) { return None }
                self.add(b, known, up)?;
                let place = known.get_mut(up)?.as_mut()?;
                // Un profil de navigateur ne se trahit que par ce qui l'entoure.
                let markers = *place.markers.get_or_insert_with(|| markers(up));
                let verdict = markers.verdict(false);
                if verdict == Some(Rule::Secret) { return None }
                let here = if verdict.is_some() { Class::Cache } else { place.class };
                let around = up.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
                let class = classify(&lower, m.is_dir(), &around, markers, here)?;
                if is_key(path, &lower, m.is_dir()) { return None }
                (place.id, if class == Class::System { self.class(path) } else { class })
            }
        };
        // La racine n'a pas de nom à chercher ; « / » suffit à reconstruire les chemins.
        let fold = || if parent == NO_PARENT { String::new() } else { key(&lower) };
        let id = b.push(parent, name.as_bytes(), fold, stamp(&m), flags(m.is_dir(), class, path.components().count() as u32 - 1));
        Some(Place { id, class, markers: None })
    }
}

/// Un dossier déjà entré dans un petit index.
struct Place { id: u32, class: Class, markers: Option<Markers> }

/// Un dossier que le Mac présente comme un fichier : des milliers de fichiers dans une application, et une
/// demande d'autorisation dans une photothèque.
fn is_sealed(lower: &str) -> bool { cfg!(target_os = "macos") && exclusions::is_package(exclusions::ext(lower)) }

fn markers(dir: &Path) -> Markers {
    let mut out = Markers::default();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() { out.see(&e.file_name().to_string_lossy().to_lowercase()); }
    out
}

/// `None` : un secret. `here` : la classe du dossier qui contient l'entrée.
fn classify(lower: &str, is_dir: bool, parent: &str, markers: Markers, here: Class) -> Option<Class> {
    Some(match exclusions::by_name(lower, is_dir, parent) {
        Some(Rule::Secret) => return None,
        Some(Rule::Hidden) => here.max(Class::Hidden),
        Some(_) => Class::Cache,
        None if is_dir && markers.is_build(lower) => Class::Cache,
        None => here,
    })
}

/// « .key » : une clé (PEM, DER, hexadécimal…), ou une présentation Keynote, qui est un zip. Seul
/// le début du fichier les distingue ; un fichier illisible passe pour une clé.
pub(crate) fn is_key(path: &Path, lower: &str, is_dir: bool) -> bool {
    use std::io::Read;
    if is_dir || !lower.ends_with(".key") { return false }
    // Resté dans un nuage : l'ouvrir pour savoir le ferait venir.
    if path.symlink_metadata().is_ok_and(|m| local::is_dataless(&m)) { return true }
    let mut start = [0; 4];
    File::open(path).and_then(|mut f| f.read_exact(&mut start)).map_or(true, |()| start != *b"PK\x03\x04")
}

fn stamp(m: &std::fs::Metadata) -> u32 { m.mtime().clamp(0, u32::MAX as i64) as u32 }
fn device(p: &Path) -> u64 { p.symlink_metadata().map_or(0, |m| m.dev()) }

/// Range les dossiers lus en désordre : chacun, puis ses entrées, les parents d'abord.
/// `starts` : numéro du dossier, son entrée, la profondeur de ce qu'il contient.
fn assemble(b: &mut Builder, parts: &[Part], dirs: u32, starts: Vec<(u32, u32, u32)>) -> Report {
    let mut listed: Vec<Option<(usize, usize, usize)>> = vec![None; dirs as usize];
    let mut report = Report::default();
    for (k, p) in parts.iter().enumerate() {
        for (id, first, count) in &p.dirs { listed[*id as usize] = Some((k, *first, *count)); }
        report.dirs += p.dirs.len();
        report.unreadable += p.report.unreadable;
        report.secrets += p.report.secrets;
        report.snapshots += p.report.snapshots;
    }
    let mut queue = VecDeque::from(starts);
    while let Some((dir, parent, depth)) = queue.pop_front() {
        let Some((k, first, count)) = listed[dir as usize] else { continue };
        let p = &parts[k];
        for e in &p.entries[first..first + count] {
            // La forme repliée se calcule ici, pour les seuls noms neufs : les parties ne la portent pas.
            let name = &p.raw[e.raw.0 as usize..e.raw.1 as usize];
            let id = b.push(parent, name, || key(&String::from_utf8_lossy(name)), e.mtime, flags(e.is_dir, e.class, depth));
            if e.child != NO_PARENT { queue.push_back((e.child, id, depth + 1)); }
        }
    }
    report.entries = b.parent.len();
    report
}

struct Job { id: u32, path: PathBuf, class: Class, dev: u64 }
struct Entry { raw: (u32, u32), mtime: u32, is_dir: bool, class: Class, child: u32 }
#[derive(Default)]
struct Part { raw: Vec<u8>, entries: Vec<Entry>, /// Numéro, première entrée, nombre.
    dirs: Vec<(u32, usize, usize)>, report: Report }

/// La racine d'un sous-volume btrfs porte l'inode 256 ; celui d'un instantané a un parent.
fn is_snapshot(path: &Path, lower: &str, m: &std::fs::Metadata, around: u64) -> bool {
    if matches!(lower, ".snapshots" | "timeshift-btrfs" | ".btrfs" | ".zfs" | ".beeshome") { return true }
    cfg!(target_os = "linux") && m.ino() == 256 && m.dev() != around && around != 0 && subvolume_has_parent(path)
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SubvolumeInfo { id: u64, name: [u8; 256], numbers: [u64; 4], uuid: [u8; 16], parent_uuid: [u8; 16], rest: [u8; 176] }

fn subvolume_has_parent(path: &Path) -> bool {
    use rustix::ioctl::{Getter, ioctl, opcode};
    const GET_SUBVOL_INFO: rustix::ioctl::Opcode = opcode::read::<SubvolumeInfo>(0x94, 60);
    let Ok(f) = File::open(path) else { return false };
    // SAFETY: BTRFS_IOC_GET_SUBVOL_INFO remplit une structure de 504 octets, celle-ci ; un autre
    // système de fichiers refuse l'appel sans y toucher.
    unsafe { ioctl(&f, Getter::<GET_SUBVOL_INFO, SubvolumeInfo>::new()) }.is_ok_and(|i| i.parent_uuid != [0; 16])
}
const _: () = assert!(size_of::<SubvolumeInfo>() == 504);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sur_un_mac_rien_qui_demande() {
        let mount = |p: &str, fstype: &str| Mount { source: p.into(), root: "/".into(), mount: p.into(), fstype: fstype.into() };
        let mounts = [mount("/", "apfs"), mount("/dev", "devfs"), mount("/Volumes/USB", "exfat"), mount("/Volumes/nas", "smbfs")];
        let (home, disks) = (Path::new("/Users/a"), [PathBuf::from("/"), "/Volumes/USB".into()]);
        let plan = |given: &[&str], full| Plan::on_a_mac(home, &disks, &mounts, &given.iter().map(PathBuf::from).collect::<Vec<_>>(), full);
        let starts = |p: &Plan| p.starts.iter().map(|s| s.to_str().unwrap().to_owned()).collect::<Vec<_>>();

        let alone = plan(&[], false);
        assert_eq!(starts(&alone), ["/", "/System/Applications"]);
        for p in ["Documents/a.txt", "Desktop/x", "Downloads/x", "Music/x", "Library/Mail", "Movies/TV/x"] { assert!(alone.is_closed(&home.join(p)), "{p}"); }
        for p in ["Livres/a.pdf", "Movies/a.mov", "Pictures/a.jpg"] { assert!(!alone.is_closed(&home.join(p)), "{p}"); }
        assert!(alone.is_closed(Path::new("/Volumes/USB/a")) && alone.is_closed(Path::new("/usr/bin/ls")) && !alone.is_closed(Path::new("/Applications/a.app")));

        // Un dossier donné s'ouvre, seul ; un partage de réseau et `~/Library` jamais.
        let some = plan(&["/Users/a/Documents/Cours", "/Users/a/Music", "/Volumes/USB/Livres", "/Volumes/nas/docs", "/Users/a/Library/x"], false);
        assert_eq!(starts(&some), ["/", "/System/Applications", "/Users/a/Documents/Cours", "/Volumes/USB/Livres"]);
        assert!(!some.is_closed(&home.join("Documents/Cours/a.pdf")) && some.is_closed(&home.join("Documents/a.pdf")) && !some.is_closed(&home.join("Music/x")));

        // Le dossier personnel donné : ce qu'il contient l'est aussi. L'accès complet : les disques avec.
        assert!(!plan(&["/Users/a"], false).is_closed(&home.join("Documents/a.pdf")));
        let full = plan(&[], true);
        assert_eq!(starts(&full), ["/", "/System/Applications", "/Volumes/USB"]);
        assert!(!full.is_closed(&home.join("Documents/a")) && full.is_closed(&home.join("Library/Mail")) && full.is_closed(Path::new("/Volumes/nas/x")));

        // Un dossier personnel d'essai, rangé sous un dossier du système.
        let away = Plan::on_a_mac(Path::new("/private/var/h"), &disks, &mounts, &[], false);
        assert_eq!(starts(&away), ["/", "/System/Applications", "/private/var/h"]);
    }

    #[test]
    fn montages_suivis_et_fermes() {
        let t = "1 0 0:1 /@ / rw - btrfs /dev/a rw\n2 1 0:1 /@home /home rw - btrfs /dev/a rw\n3 1 0:2 / /proc rw - proc proc rw\n\
                 4 1 0:3 / /run rw - tmpfs tmpfs rw\n5 4 0:4 / /run/media/u/Livres rw - exfat /dev/b rw\n6 1 0:1 / /mnt/tout rw - btrfs /dev/a rw\n\
                 7 1 0:5 / /mnt/nas rw - nfs4 nas:/x rw\n8 1 0:4 / /mnt/encore rw - exfat /dev/b rw\n9 2 0:1 /@home/u/D /home/u/lien rw - btrfs /dev/a rw";
        let p = Plan::from_mounts(&volumes::parse_mounts(t), "/nulle/part".into());
        let sorted = |v: Vec<PathBuf>| { let mut v: Vec<_> = v.iter().map(|p| p.to_str().unwrap().to_owned()).collect(); v.sort(); v };
        assert_eq!(sorted(p.starts), ["/"]);
        assert_eq!(sorted(p.closed.into_iter().collect()), ["/home/u/D", "/mnt/nas", "/mnt/tout/@", "/mnt/tout/@home", "/mnt/tout/@home/u/D",
                                                            "/proc", "/run", "/run/media/u/Livres"]);
    }

    #[test]
    fn un_disque_branche_sous_run() {
        let t = "1 0 0:1 / / rw - ext4 /dev/a rw\n4 1 0:3 / /run rw - tmpfs tmpfs rw\n5 4 0:4 / /run/media/u/L rw - exfat /dev/b rw";
        assert_eq!(Plan::from_mounts(&volumes::parse_mounts(t), "/x".into()).starts, [PathBuf::from("/"), "/run/media/u/L".into()]);
    }
}
