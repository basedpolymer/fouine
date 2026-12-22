//! Ce que seul le système du Mac sait dire : ses volumes, la mémoire d'un processus, l'application
//! d'un document. Tous les appels au système du cœur sont ici.
use std::ffi::{CStr, CString, OsStr, OsString, c_void};
use std::mem::{size_of, zeroed};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

fn text(field: &[libc::c_char]) -> OsString {
    let bytes: Vec<u8> = field.iter().map(|c| *c as u8).take_while(|b| *b != 0).collect();
    OsString::from_vec(bytes)
}

/// Un montage tel que le noyau le donne. `local` : pas un partage de réseau.
pub struct Mount { pub source: String, pub mount: PathBuf, pub fstype: String, pub local: bool, pub hidden: bool }

/// Sans attendre un serveur qui ne répond plus (`MNT_NOWAIT`).
pub fn mounts() -> Vec<Mount> {
    // SAFETY: un tampon nul demande le nombre de montages, rien n'est écrit.
    let count = unsafe { libc::getfsstat(std::ptr::null_mut(), 0, libc::MNT_NOWAIT) };
    // Un disque peut être branché entre les deux appels.
    let mut all: Vec<libc::statfs> = Vec::with_capacity(count.max(0) as usize + 8);
    let room = (all.capacity() * size_of::<libc::statfs>()) as libc::c_int;
    // SAFETY: le noyau n'écrit pas plus de `room` octets et rend le nombre de structures remplies.
    unsafe {
        let n = libc::getfsstat(all.as_mut_ptr(), room, libc::MNT_NOWAIT);
        all.set_len((n.max(0) as usize).min(all.capacity()));
    }
    all.iter().map(|m| Mount {
        source: text(&m.f_mntfromname).to_string_lossy().into_owned(), mount: text(&m.f_mntonname).into(),
        fstype: text(&m.f_fstypename).to_string_lossy().into_owned(),
        local: m.f_flags & libc::MNT_LOCAL as u32 != 0, hidden: m.f_flags & libc::MNT_DONTBROWSE as u32 != 0,
    }).collect()
}

/// Un attribut du volume qui porte `path`, tel que le noyau le range.
fn volume_attribute(path: &Path, attribute: u32) -> Option<Vec<u8>> {
    let path = CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut out = vec![0u8; 2048];
    // SAFETY: la structure et le tampon vivent pendant l'appel, dont la taille est donnée.
    let done = unsafe {
        let mut list: libc::attrlist = zeroed();
        list.bitmapcount = libc::ATTR_BIT_MAP_COUNT;
        list.volattr = libc::ATTR_VOL_INFO | attribute;
        libc::getattrlist(path.as_ptr(), (&raw mut list).cast(), out.as_mut_ptr().cast(), out.len(), 0)
    };
    if done != 0 { return None }
    // Une longueur sur quatre octets précède ce qui a été rendu.
    let len = u32::from_ne_bytes(out[..4].try_into().ok()?) as usize;
    out.truncate(len.min(out.len()));
    out.drain(..4.min(out.len()));
    Some(out)
}

/// L'UUID du volume, celui que `diskutil info` montre. `None` : ce système de fichiers n'en a pas.
pub fn volume_uuid(path: &Path) -> Option<String> {
    let b = volume_attribute(path, libc::ATTR_VOL_UUID).filter(|b| b.len() >= 16 && b[..16] != [0; 16])?;
    let hex: String = b[..16].iter().map(|b| format!("{b:02X}")).collect();
    Some([&hex[..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..]].join("-"))
}

pub fn volume_name(path: &Path) -> Option<String> {
    let b = volume_attribute(path, libc::ATTR_VOL_NAME)?;
    // Une référence : où commence le nom, compté depuis elle, puis sa longueur, zéro final compris.
    let at = i32::from_ne_bytes(b.get(..4)?.try_into().ok()?) as usize;
    let name = CStr::from_bytes_until_nul(b.get(at..)?).ok()?.to_string_lossy().into_owned();
    Some(name).filter(|n| !n.is_empty())
}

fn usage(pid: u32) -> Option<libc::rusage_info_v4> {
    // SAFETY: `RUSAGE_INFO_V4` remplit exactement cette structure.
    unsafe {
        let mut info: libc::rusage_info_v4 = zeroed();
        (libc::proc_pid_rusage(pid as i32, libc::RUSAGE_INFO_V4, (&raw mut info).cast()) == 0).then_some(info)
    }
}

/// La mémoire que ce processus coûte à la machine, compressée comprise : celle du Moniteur d'activité.
pub fn footprint(pid: u32) -> Option<u64> { usage(pid).map(|u| u.ri_phys_footprint) }

/// La même, à son plus haut.
pub fn peak_footprint(pid: u32) -> Option<u64> { usage(pid).map(|u| u.ri_lifetime_max_phys_footprint) }

/// Les programmes que ce processus a lancés.
pub fn children() -> Vec<u32> {
    let mut pids = [0i32; 256];
    // SAFETY: la taille du tampon est donnée en octets.
    let n = unsafe { libc::proc_listchildpids(std::process::id() as i32, pids.as_mut_ptr().cast(), size_of_val(&pids) as i32) };
    pids.iter().take(n.max(0) as usize).filter(|p| **p > 0).map(|p| *p as u32).collect()
}

/// Rend au système ce que l'allocateur garde de libre.
pub fn give_memory_back() {
    unsafe extern "C" { fn malloc_zone_pressure_relief(zone: *mut c_void, goal: usize) -> usize; }
    // SAFETY: une zone nulle veut dire toutes les zones, un but nul autant que possible.
    unsafe { malloc_zone_pressure_relief(std::ptr::null_mut(), 0); }
}

/// Un programme est-il en route depuis ce fichier ?
pub fn is_running(program: &Path) -> bool {
    // SAFETY: les tailles des tampons sont données en octets.
    unsafe {
        let n = libc::proc_listallpids(std::ptr::null_mut(), 0).max(0) as usize + 64;
        let mut pids = vec![0i32; n];
        let n = libc::proc_listallpids(pids.as_mut_ptr().cast(), (n * size_of::<i32>()) as i32).max(0) as usize;
        let mut path = [0u8; 4096];
        pids.iter().take(n).any(|p| {
            let len = libc::proc_pidpath(*p, path.as_mut_ptr().cast(), path.len() as u32);
            len > 0 && Path::new(OsStr::from_bytes(&path[..len as usize])) == program
        })
    }
}

/// L'application qui ouvre ce document d'ordinaire.
pub struct Application { pub id: String, pub bundle: PathBuf, pub program: PathBuf }

type Ref = *const c_void;
#[link(name = "CoreServices", kind = "framework")]
unsafe extern "C" {
    fn LSCopyDefaultApplicationURLForURL(url: Ref, roles: u32, error: *mut Ref) -> Ref;
}
#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFURLCreateFromFileSystemRepresentation(allocator: Ref, bytes: *const u8, len: isize, is_dir: u8) -> Ref;
    fn CFURLGetFileSystemRepresentation(url: Ref, absolute: u8, out: *mut u8, room: isize) -> u8;
    fn CFBundleCreate(allocator: Ref, url: Ref) -> Ref;
    fn CFBundleGetIdentifier(bundle: Ref) -> Ref;
    fn CFBundleCopyExecutableURL(bundle: Ref) -> Ref;
    fn CFStringGetCString(string: Ref, out: *mut libc::c_char, room: isize, encoding: u32) -> u8;
    fn CFRelease(object: Ref);
}

/// Un objet de CoreFoundation à nous, rendu à la fin.
struct Owned(Ref);
impl Owned {
    fn new(r: Ref) -> Option<Self> { (!r.is_null()).then_some(Self(r)) }
}
// SAFETY: seules des références non nulles qu'une fonction « Create » ou « Copy » a données.
impl Drop for Owned { fn drop(&mut self) { unsafe { CFRelease(self.0) } } }

pub fn default_application(document: &Path) -> Option<Application> {
    const ALL_ROLES: u32 = u32::MAX;
    const UTF8: u32 = 0x0800_0100;
    let path_of = |url: &Owned| {
        let mut out = [0u8; 4096];
        // SAFETY: la taille du tampon est donnée ; un succès le termine par un zéro.
        let done = unsafe { CFURLGetFileSystemRepresentation(url.0, 1, out.as_mut_ptr(), out.len() as isize) };
        (done != 0).then(|| CStr::from_bytes_until_nul(&out).ok()).flatten().map(|c| PathBuf::from(OsStr::from_bytes(c.to_bytes())))
    };
    let bytes = document.as_os_str().as_bytes();
    // SAFETY: chaque objet créé est gardé par un `Owned` ; l'identifiant appartient au paquet, qui vit encore.
    unsafe {
        let url = Owned::new(CFURLCreateFromFileSystemRepresentation(std::ptr::null(), bytes.as_ptr(), bytes.len() as isize, 0))?;
        let app = Owned::new(LSCopyDefaultApplicationURLForURL(url.0, ALL_ROLES, std::ptr::null_mut()))?;
        let bundle = Owned::new(CFBundleCreate(std::ptr::null(), app.0))?;
        let program = Owned::new(CFBundleCopyExecutableURL(bundle.0))?;
        let id = CFBundleGetIdentifier(bundle.0);
        let mut name = [0 as libc::c_char; 512];
        if id.is_null() || CFStringGetCString(id, name.as_mut_ptr(), name.len() as isize, UTF8) == 0 { return None }
        Some(Application { id: text(&name).into_string().ok()?, bundle: path_of(&app)?, program: path_of(&program)? })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn la_memoire_de_ce_processus() {
        let me = std::process::id();
        let before = footprint(me).unwrap();
        let held = vec![7u8; 64 << 20];
        assert!(footprint(me).unwrap() >= before + (48 << 20), "{}", held.len());
        assert!(peak_footprint(me).unwrap() >= before && footprint(u32::MAX >> 1).is_none());
    }

    #[test]
    fn les_programmes_lances() {
        let mut child = std::process::Command::new("/bin/sleep").arg("30").spawn().unwrap();
        assert!(children().contains(&child.id()) && is_running(Path::new("/bin/sleep")));
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(!is_running(Path::new("/bin/aucun-programme")));
    }

    #[test]
    fn l_application_d_un_document() {
        let d = tempfile::tempdir().unwrap();
        let page = d.path().join("a.txt");
        std::fs::write(&page, "x").unwrap();
        let app = default_application(&page).expect("un Mac sait toujours ouvrir un texte");
        assert!(app.id.contains('.') && app.bundle.is_dir() && app.program.is_file());
    }
}
