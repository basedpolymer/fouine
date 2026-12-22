//! Quel volume porte un chemin, et où il est monté.
//!
//! L'identifiant est l'UUID du système de fichiers, suivi de la racine du montage quand
//! ce n'est pas « / » : deux sous-volumes btrfs (`/@`, `/@home`) ont le même UUID et des
//! chemins relatifs différents.
//!
//! Sur le Mac, « / » est un système scellé et tout ce que l'utilisateur écrit est sur un second volume,
//! monté sur `/System/Volumes/Data` et cousu dans l'arbre par des « firmlinks » (`/Users`, `/Volumes`…).
//! Les deux n'en font qu'un ici : monté sur « / », avec l'UUID du second, comme le Finder les montre.
use crate::{FouineError, Result, relpath};
#[cfg(not(target_os = "macos"))]
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Volume { pub uuid: String, pub label: String, pub mount: PathBuf, pub fstype: String }

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolved { pub volume: Volume, /// Relatif au montage, NFC, sans « / » initial.
    pub rel_path: String }

#[cfg(target_os = "macos")]
const PSEUDO: &[&str] = &["devfs", "autofs", "nullfs", "bindfs", "synthfs", "fdesc", "procfs", "volfs"];
/// Systèmes de fichiers du noyau ou éphémères de session : jamais des volumes de documents.
/// `tmpfs` est gardé, les tests y vivent.
#[cfg(not(target_os = "macos"))]
const PSEUDO: &[&str] = &["proc", "sysfs", "devtmpfs", "devpts", "cgroup", "cgroup2", "securityfs", "pstore",
    "efivarfs", "bpf", "autofs", "mqueue", "debugfs", "tracefs", "fusectl", "configfs", "hugetlbfs", "binfmt_misc",
    "overlay", "nsfs", "ramfs", "squashfs", "fuse.portal", "rpc_pipefs", "selinuxfs"];

/// Les inodes y sont-ils stables d'un montage à l'autre ? Sinon, ne pas s'en servir pour
/// reconnaître un fichier déplacé.
pub fn stable_inodes(fstype: &str) -> bool {
    !matches!(fstype, "vfat" | "exfat" | "msdos" | "ntfs3" | "fuseblk" | "cifs" | "smb3" | "9p"
        // Les noms du Mac : `lifs` porte les clés USB depuis macOS 13.
        | "ntfs" | "lifs" | "smbfs" | "afpfs" | "webdav" | "ftp" | "macfuse" | "osxfuse" | "fuse-t")
        && !fstype.starts_with("fuse.")
}

/// Le volume des données du Mac, sous son vrai point de montage.
#[cfg(target_os = "macos")]
const DATA: &str = "/System/Volumes/Data";

/// Le chemin tel que l'utilisateur le connaît : `/Users/a`, pas `/System/Volumes/Data/Users/a`.
#[cfg(target_os = "macos")]
fn visible(path: PathBuf) -> PathBuf {
    use std::os::unix::fs::MetadataExt;
    let Ok(inside) = path.strip_prefix(DATA) else { return path };
    let same = |a: &Path, b: &Path| a.symlink_metadata().ok().zip(b.symlink_metadata().ok()).is_some_and(|(a, b)| (a.dev(), a.ino()) == (b.dev(), b.ino()));
    // Le dossier cousu est le premier ou le deuxième (`/usr/local`) : inutile d'aller plus bas, où un
    // serveur muet ferait attendre.
    let sewn = inside.ancestors().filter(|a| !a.as_os_str().is_empty() && a.components().count() <= 3)
        .any(|a| same(&Path::new(DATA).join(a), &Path::new("/").join(a)));
    if sewn { Path::new("/").join(inside) } else { path }
}

/// Le chemin réel : liens suivis et, sur le Mac, casse et accents tels que le disque les écrit.
pub fn real(path: &Path) -> std::io::Result<PathBuf> {
    #[cfg(target_os = "macos")]
    { path.canonicalize().map(visible) }
    #[cfg(not(target_os = "macos"))]
    path.canonicalize()
}

#[cfg(target_os = "macos")]
pub fn mounted() -> Vec<Volume> {
    use crate::macos;
    let all = macos::mounts();
    let data = all.iter().any(|m| m.mount == Path::new(DATA));
    let mut out: Vec<Volume> = Vec::new();
    for m in all {
        // Le reste de `/System/Volumes` : démarrage, mémoire virtuelle, mises à jour.
        if PSEUDO.contains(&m.fstype.as_str()) || m.mount.starts_with("/System/Volumes") { continue }
        let named = if data && m.mount == Path::new("/") { Path::new(DATA) } else { &m.mount };
        // Un serveur muet bloquerait la question : un partage se reconnaît à son adresse, sans le nom
        // ni le mot de passe de qui s'y connecte.
        let uuid = m.local.then(|| macos::volume_uuid(named)).flatten().unwrap_or_else(|| {
            if m.source.contains('/') { format!("{}:{}", m.fstype, anonymous(&m.source)) } else { format!("{}:{}", m.fstype, m.mount.display()) }
        });
        let label = m.local.then(|| macos::volume_name(&m.mount)).flatten().unwrap_or_else(|| {
            m.mount.file_name().map_or_else(|| "/".into(), |n| n.to_string_lossy().into_owned())
        });
        let v = Volume { uuid, label, mount: visible(m.mount), fstype: m.fstype };
        out.retain(|o| o.mount != v.mount);
        out.push(v);
    }
    out
}

/// `//moi:secret@serveur/partage` → `//serveur/partage`.
#[cfg(target_os = "macos")]
fn anonymous(source: &str) -> String {
    let Some(rest) = source.strip_prefix("//") else { return source.into() };
    let (host, share) = rest.split_once('/').unwrap_or((rest, ""));
    format!("//{}/{share}", host.rsplit('@').next().unwrap_or(host))
}

#[cfg(not(target_os = "macos"))]
pub fn mounted() -> Vec<Volume> {
    let text = std::fs::read_to_string("/proc/self/mountinfo").unwrap_or_default();
    parse(&text, &links("/dev/disk/by-uuid"), &links("/dev/disk/by-label"))
}

#[cfg(not(target_os = "macos"))]
/// périphérique réel → nom du lien (UUID ou étiquette).
fn links(dir: &str) -> HashMap<PathBuf, String> {
    std::fs::read_dir(dir).into_iter().flatten().flatten()
        .filter_map(|e| Some((e.path().canonicalize().ok()?, unescape(e.file_name().to_str()?, "\\x", 16)))).collect()
}

/// `\040` (mountinfo, octal) ou `\x20` (udev, hexadécimal) → l'octet.
fn unescape(s: &str, mark: &str, radix: u32) -> String {
    let len = if radix == 8 { 3 } else { 2 };
    let (mut out, b, mut i) = (Vec::new(), s.as_bytes(), 0);
    while i < b.len() {
        let code = b[i..].starts_with(mark.as_bytes())
            .then(|| s.get(i + mark.len()..i + mark.len() + len)).flatten()
            .and_then(|d| u8::from_str_radix(d, radix).ok());
        match code { Some(c) => { out.push(c); i += mark.len() + len } None => { out.push(b[i]); i += 1 } }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Un montage tel que le noyau le donne. `root` : le dossier du système de fichiers monté là
/// (`/@home` pour un sous-volume btrfs, `/` d'ordinaire).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mount { pub source: String, pub root: String, pub mount: PathBuf, pub fstype: String }

/// Tous les montages, pseudo-systèmes compris, dans l'ordre du noyau.
#[cfg(target_os = "macos")]
pub fn mounts() -> Vec<Mount> {
    crate::macos::mounts().into_iter().map(|m| Mount { source: m.source, root: "/".into(), mount: visible(m.mount), fstype: m.fstype }).collect()
}
#[cfg(not(target_os = "macos"))]
pub fn mounts() -> Vec<Mount> { parse_mounts(&std::fs::read_to_string("/proc/self/mountinfo").unwrap_or_default()) }

pub fn parse_mounts(text: &str) -> Vec<Mount> {
    text.lines().filter_map(|line| {
        let (left, right) = line.split_once(" - ")?;
        let (l, r): (Vec<_>, Vec<_>) = (left.split(' ').collect(), right.split(' ').collect());
        if l.len() < 5 || r.len() < 2 { return None }
        let field = |s| unescape(s, "\\", 8);
        Some(Mount { source: field(r[1]), root: field(l[3]), mount: field(l[4]).into(), fstype: r[0].into() })
    }).collect()
}

#[cfg(not(target_os = "macos"))]
fn parse(text: &str, uuids: &HashMap<PathBuf, String>, labels: &HashMap<PathBuf, String>) -> Vec<Volume> {
    let mut out: Vec<Volume> = Vec::new();
    for Mount { source, root, mount, fstype } in parse_mounts(text) {
        if PSEUDO.contains(&fstype.as_str()) { continue }
        let dev = Path::new(&source).canonicalize().unwrap_or_else(|_| PathBuf::from(&source));
        // Sans UUID (réseau, tmpfs) : la source, et le montage pour départager deux tmpfs.
        let mut uuid = uuids.get(&dev).cloned().unwrap_or_else(|| {
            if source.contains('/') { format!("{fstype}:{source}") } else { format!("{fstype}:{}", mount.display()) }
        });
        if root != "/" { uuid = format!("{uuid}:{root}"); }
        let label = labels.get(&dev).cloned().unwrap_or_else(|| {
            mount.file_name().map_or_else(|| "/".into(), |n| n.to_string_lossy().into_owned())
        });
        let v = Volume { uuid, label, mount, fstype };
        // Un montage en recouvre un autre au même endroit : le dernier gagne.
        out.retain(|o| o.mount != v.mount);
        out.push(v);
    }
    out
}

/// Le volume qui contient `path`, par préfixe de montage le plus long.
pub fn resolve(path: &Path) -> Result<Resolved> {
    let refuse = |reason: String| FouineError::RootUnreadable { path: path.display().to_string(), reason };
    let target = real(path).map_err(|e| refuse(e.to_string()))?;
    let volume = mounted().into_iter().filter(|v| target.starts_with(&v.mount))
        .max_by_key(|v| v.mount.as_os_str().len())
        .ok_or_else(|| refuse("no mounted volume holds this path".into()))?;
    let rel = target.strip_prefix(&volume.mount).unwrap().to_str()
        .ok_or_else(|| refuse("the path is not valid UTF-8".into()))?;
    Ok(Resolved { rel_path: relpath::normalized(rel), volume })
}

/// Où ce volume est monté. Un même volume monté deux fois : le chemin le plus court.
pub fn mount_point(uuid: &str) -> Option<PathBuf> {
    mounted().into_iter().filter(|v| v.uuid == uuid).map(|v| v.mount).min_by_key(|m| m.as_os_str().len())
}

pub fn absolute(uuid: &str, rel_path: &str) -> Result<PathBuf> {
    let m = mount_point(uuid).ok_or_else(|| FouineError::VolumeNotMounted { uuid: uuid.into() })?;
    Ok(if rel_path.is_empty() { m } else { relpath::resolve(&m, rel_path) })
}

/// Les montages lus une fois, pour résoudre toute une liste.
pub struct Mounts(Vec<Volume>);
impl Mounts {
    pub fn now() -> Self { Self(mounted()) }
    /// `None` quand le volume n'est pas monté. Le fichier, lui, peut avoir disparu.
    pub fn absolute(&self, uuid: &str, rel_path: &str) -> Option<PathBuf> {
        let m = self.0.iter().filter(|v| v.uuid == uuid).map(|v| &v.mount).min_by_key(|m| m.as_os_str().len())?;
        Some(if rel_path.is_empty() { m.clone() } else { relpath::resolve(m, rel_path) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn le_volume_du_mac() {
        let home = resolve(Path::new("/Users")).unwrap();
        assert_eq!((home.rel_path.as_str(), home.volume.mount.as_path()), ("Users", Path::new("/")));
        assert_eq!(Some(&home.volume.uuid), crate::macos::volume_uuid(Path::new("/Users")).as_ref(), "celui des données, pas celui du système");
        assert_eq!(resolve(Path::new("/System/Volumes/Data/Users")).unwrap(), home);
        assert_eq!(resolve(Path::new("/uSERS")).unwrap(), home, "la casse du disque");
        assert_eq!(resolve(Path::new("/tmp")).unwrap().rel_path, "private/tmp");
        assert_eq!(real(Path::new("/System/Volumes/Data/usr/local")).unwrap(), Path::new("/usr/local"));
        assert!(mounted().iter().all(|v| !v.mount.starts_with("/System") && !v.uuid.is_empty()));
        assert_eq!(anonymous("//moi:se%40cret@nas._smb._tcp.local/Livres"), "//nas._smb._tcp.local/Livres");
        assert_eq!(anonymous("/dev/disk4s1"), "/dev/disk4s1");
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn sous_volumes_et_noms_echappes() {
        let t = "42 1 0:35 /@ / rw - btrfs /dev/nada rw\n66 42 0:35 /@home /home rw - btrfs /dev/nada rw\n\
                 51 42 0:26 / /proc rw - proc proc rw\n70 42 8:17 / /run/media/a/Mes\\040Livres rw - exfat /dev/nadb rw\n\
                 71 42 0:59 / /tmp rw - tmpfs tmpfs rw";
        let u = HashMap::from([(PathBuf::from("/dev/nada"), "U1".to_string()), ("/dev/nadb".into(), "U2".into())]);
        let v = parse(t, &u, &HashMap::new());
        let ids: Vec<_> = v.iter().map(|v| (v.uuid.as_str(), v.mount.to_str().unwrap(), v.label.as_str())).collect();
        assert_eq!(ids, [("U1:/@", "/", "/"), ("U1:/@home", "/home", "home"),
            ("U2", "/run/media/a/Mes Livres", "Mes Livres"), ("tmpfs:/tmp", "/tmp", "tmp")]);
    }
    #[test]
    fn aller_retour() {
        let d = tempfile::tempdir().unwrap();
        let r = resolve(d.path()).unwrap();
        assert_eq!(absolute(&r.volume.uuid, &r.rel_path).unwrap(), real(d.path()).unwrap());
    }
}
