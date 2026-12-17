//! Le parcours de toute la machine : les disques, pas les pseudo-systèmes ni le réseau ; ni deux
//! fois le même dossier, ni les instantanés ; et jamais un secret.
use crate::index::{Builder, Index, NO_PARENT, flags};
use crate::{Class, key};
use fouine_core::{paths, volumes::{self, Mount}};
use fouine_crawl::{Rule, exclusions, exclusions::Markers, spread};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// Où aller et où s'arrêter. Se déduit des montages.
#[derive(Debug, Clone, Default)]
pub struct Plan {
    pub starts: Vec<PathBuf>,
    /// Dossiers nommés, jamais ouverts.
    pub closed: HashSet<PathBuf>,
    pub home: PathBuf,
}

#[derive(Debug, Clone, Copy, Default, serde::Serialize)]
pub struct Report { pub entries: usize, pub dirs: usize, pub unreadable: usize, pub secrets: usize, pub snapshots: usize }

const DISKS: &[&str] = &["btrfs", "ext2", "ext3", "ext4", "xfs", "f2fs", "bcachefs", "zfs", "jfs", "nilfs2", "vfat", "exfat", "msdos",
    "ntfs", "ntfs3", "fuseblk", "hfsplus", "hfs", "apfs", "udf", "iso9660", "reiserfs"];

impl Plan {
    pub fn now() -> Self { Self::from_mounts(&volumes::mounts(), paths::home()) }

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
        }).map(|m| m.mount.clone()).collect();
        Self { starts, closed, home: home.canonicalize().unwrap_or(home) }
    }

    /// À l'utilisateur : son dossier, et les disques branchés.
    fn class(&self, path: &Path) -> Class {
        let external = ["/run/media", "/media", "/mnt"].iter().any(|p| path.starts_with(p) && path != Path::new(p));
        if external || path.starts_with(&self.home) { Class::User }
        else if ["/tmp", "/var/tmp", "/var/cache", "/nix/store"].iter().any(|p| path.starts_with(p)) { Class::Cache }
        else { Class::System }
    }

    /// `threads` : 1 pour un travail de fond. `None` si `stop` l'a interrompu.
    pub fn walk(&self, threads: usize, stop: &(dyn Fn() -> bool + Sync)) -> Option<(Index, Report)> {
        let built_at = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let next = AtomicU32::new(self.starts.len() as u32);
        let jobs = self.starts.iter().enumerate().map(|(i, p)| Job { id: i as u32, path: p.clone(), class: self.class(p), dev: 0 }).collect();
        let parts = spread(jobs, threads, |part: &mut Part, job| if stop() { vec![] } else { self.list(part, job, &next) });
        if stop() { return None }

        // Chaque dossier, puis ses entrées : les parents d'abord.
        let mut listed: Vec<Option<(usize, usize, usize)>> = vec![None; next.into_inner() as usize];
        let mut report = Report::default();
        for (k, p) in parts.iter().enumerate() {
            for (id, first, count) in &p.dirs { listed[*id as usize] = Some((k, *first, *count)); }
            report.dirs += p.dirs.len();
            report.unreadable += p.report.unreadable;
            report.secrets += p.report.secrets;
            report.snapshots += p.report.snapshots;
        }
        let mut b = Builder::default();
        let mut queue = std::collections::VecDeque::new();
        for (i, p) in self.starts.iter().enumerate() {
            let fold = p.file_name().map(|n| key(&n.to_string_lossy())).unwrap_or_default();
            let id = b.push(NO_PARENT, p.as_os_str().as_bytes(), fold.as_bytes(), 0, flags(true, self.class(p), 0));
            queue.push_back((i as u32, id, 1));
        }
        while let Some((dir, parent, depth)) = queue.pop_front() {
            let Some((k, first, count)) = listed[dir as usize] else { continue };
            let p = &parts[k];
            for e in &p.entries[first..first + count] {
                let (name, fold) = (&p.raw[e.raw.0..e.raw.1], &p.fold[e.fold.0..e.fold.1]);
                let id = b.push(parent, name, fold, e.mtime, flags(e.is_dir, e.class, depth));
                if e.child != NO_PARENT { queue.push_back((e.child, id, depth + 1)); }
            }
        }
        report.entries = b.parent.len();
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
        let here = if verdict.is_some() { Class::Cache } else { job.class };
        let parent = job.path.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
        let (first, mut children) = (part.entries.len(), vec![]);
        for (e, is_dir, name, lower) in seen {
            let class = match exclusions::by_name(&lower, is_dir, &parent) {
                Some(Rule::Secret) => { part.report.secrets += 1; continue }
                Some(Rule::Hidden) => here.max(Class::Hidden),
                Some(_) => Class::Cache,
                None if is_dir && markers.is_build(&lower) => Class::Cache,
                None => here,
            };
            let Ok(m) = e.metadata() else { continue };
            let mut child = NO_PARENT;
            if is_dir {
                let path = e.path();
                // Les couches de conteneurs répètent un système entier.
                let layers = matches!(lower.as_str(), "overlay" | "overlay2" | "vfs") && matches!(parent.as_str(), "storage" | "docker");
                if self.closed.contains(&path) || layers {}
                else if is_snapshot(&path, &lower, &m, job.dev) { part.report.snapshots += 1; }
                else {
                    child = next.fetch_add(1, Ordering::Relaxed);
                    let class = if class == Class::System { self.class(&path) } else { class };
                    children.push(Job { id: child, path, class, dev: m.dev() });
                }
            }
            let fold = key(&name.to_string_lossy());
            let (raw_at, fold_at) = (part.raw.len(), part.fold.len());
            part.raw.extend_from_slice(name.as_bytes());
            part.fold.extend_from_slice(fold.as_bytes());
            part.entries.push(Entry { raw: (raw_at, part.raw.len()), fold: (fold_at, part.fold.len()), mtime: m.mtime().clamp(0, u32::MAX as i64) as u32,
                                      is_dir, class, child });
        }
        part.dirs.push((job.id, first, part.entries.len() - first));
        children
    }

    /// Un petit index de quelques chemins apparus depuis le dernier parcours. Un dossier y entre avec
    /// son contenu, sous les mêmes règles.
    pub fn patch(&self, fresh: &[PathBuf]) -> Index {
        let (mut b, mut known) = (Builder::default(), HashMap::new());
        for p in fresh { self.add(&mut b, &mut known, p); }
        b.finish(0)
    }

    fn add(&self, b: &mut Builder, known: &mut HashMap<PathBuf, u32>, path: &Path) -> Option<u32> {
        if let Some(id) = known.get(path) { return Some(*id) }
        let m = path.symlink_metadata().ok()?;
        if exclusions::is_secret_path(path, m.is_dir()) || self.closed.contains(path) { return None }
        let parent = match path.parent() { Some(p) => self.add(b, known, p)?, None => NO_PARENT };
        let name = path.file_name().unwrap_or(path.as_os_str());
        let lower = name.to_string_lossy().to_lowercase();
        let hidden = path.components().any(|c| c.as_os_str().as_bytes().starts_with(b"."));
        let class = if hidden { Class::Hidden } else { self.class(path) };
        // La racine n'a pas de nom à chercher ; « / » suffit à reconstruire les chemins.
        let fold = if parent == NO_PARENT { String::new() } else { key(&lower) };
        let id = b.push(parent, name.as_bytes(), fold.as_bytes(), m.mtime().clamp(0, u32::MAX as i64) as u32,
                        flags(m.is_dir(), class, path.components().count() as u32 - 1));
        known.insert(path.into(), id);
        Some(id)
    }
}

struct Job { id: u32, path: PathBuf, class: Class, dev: u64 }
struct Entry { raw: (usize, usize), fold: (usize, usize), mtime: u32, is_dir: bool, class: Class, child: u32 }
#[derive(Default)]
struct Part { raw: Vec<u8>, fold: Vec<u8>, entries: Vec<Entry>, /// Numéro, première entrée, nombre.
    dirs: Vec<(u32, usize, usize)>, report: Report }

/// La racine d'un sous-volume btrfs porte l'inode 256 ; celui d'un instantané a un parent.
fn is_snapshot(path: &Path, lower: &str, m: &std::fs::Metadata, around: u64) -> bool {
    if matches!(lower, ".snapshots" | "timeshift-btrfs" | ".btrfs" | ".zfs" | ".beeshome") { return true }
    m.ino() == 256 && m.dev() != around && around != 0 && subvolume_has_parent(path)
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
