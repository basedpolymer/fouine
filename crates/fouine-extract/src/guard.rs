//! Ce qu'on vérifie d'un fichier avant de l'ouvrir.
use fouine_core::{FouineError, Result};
#[cfg(target_os = "linux")]
use std::os::fd::AsRawFd;
use std::{fs, io::{Read, Write}, path::{Path, PathBuf}};

pub fn io_error(e: std::io::Error) -> FouineError { FouineError::Extraction(format!("cannot read the file: {e}")) }

/// Taille sous le plafond, et fichier ordinaire : ouvrir un tube nommé bloquerait pour toujours.
pub fn check(path: &Path, max: u64) -> Result<u64> {
    let meta = fs::metadata(path).map_err(io_error)?;
    let bytes = if meta.is_dir() { package_size(path, max) } else if meta.is_file() { meta.len() } else {
        return Err(FouineError::Extraction("not a regular file".into()));
    };
    if bytes > max { Err(FouineError::FileTooLarge { bytes }) } else { Ok(bytes) }
}

/// Un document peut être un dossier (`.pages`, `.rtfd`, `.mbox`). Les liens ne sont pas suivis.
fn package_size(root: &Path, stop_above: u64) -> u64 {
    let (mut total, mut todo) = (0u64, vec![root.to_path_buf()]);
    while let Some(dir) = todo.pop() {
        for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
            let Ok(meta) = entry.metadata() else { continue };
            if meta.is_dir() { todo.push(entry.path()); } else if meta.is_file() { total = total.saturating_add(meta.len()); }
            if total > stop_above { return total; }
        }
    }
    total
}

/// Des octets vus comme un fichier, sans rien écrire sur le disque : rien ne reste si le lecteur est tué.
/// Le chemin vaut tant que le fichier rendu est gardé, y compris pour un outil externe.
#[cfg(target_os = "linux")]
pub fn in_memory(data: &[u8]) -> Result<(fs::File, PathBuf)> {
    let mut file = fs::File::from(rustix::fs::memfd_create("fouine", rustix::fs::MemfdFlags::CLOEXEC).map_err(|e| io_error(e.into()))?);
    file.write_all(data).map_err(io_error)?;
    let path = format!("/proc/{}/fd/{}", std::process::id(), file.as_raw_fd()).into();
    Ok((file, path))
}

/// Ailleurs, un fichier anonyme n'a pas de chemin qu'un outil externe puisse ouvrir : un fichier privé
/// du dossier temporaire, retiré dès qu'on le lâche. Un lecteur tué ne lâche rien : [`sweep`] passe après lui.
#[cfg(not(target_os = "linux"))]
pub fn in_memory(data: &[u8]) -> Result<(Kept, PathBuf)> {
    use std::{os::unix::fs::OpenOptionsExt, sync::atomic::{AtomicU32, Ordering}};
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let new = || {
        let path = std::env::temp_dir().join(format!("{}{}", kept_prefix(std::process::id()), NEXT.fetch_add(1, Ordering::Relaxed)));
        fs::File::options().write(true).create_new(true).mode(0o600).open(&path).map(|f| (f, path))
    };
    // Un nom déjà pris : le reste d'un processus de même numéro, d'avant une panne de courant.
    let (mut file, path) = (0..64).map(|_| new()).find(|r| !r.as_ref().is_err_and(|e| e.kind() == std::io::ErrorKind::AlreadyExists))
        .unwrap_or_else(new).map_err(io_error)?;
    let kept = Kept(path.clone());
    file.write_all(data).map_err(io_error)?;
    Ok((kept, path))
}

#[cfg(not(target_os = "linux"))]
pub struct Kept(PathBuf);
#[cfg(not(target_os = "linux"))]
impl Drop for Kept { fn drop(&mut self) { let _ = fs::remove_file(&self.0); } }

#[cfg(not(target_os = "linux"))]
fn kept_prefix(pid: u32) -> String { format!("fouine-{pid}-") }

/// Efface ce qu'un processus tué a laissé de [`in_memory`] : une pièce jointe, une image d'archive.
pub fn sweep(pid: u32) {
    #[cfg(not(target_os = "linux"))]
    for e in fs::read_dir(std::env::temp_dir()).into_iter().flatten().flatten() {
        let kept = e.file_name().to_str().and_then(|n| n.strip_prefix(&kept_prefix(pid))).is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit()));
        if kept { let _ = fs::remove_file(e.path()); }
    }
    #[cfg(target_os = "linux")]
    let _ = pid;
}

/// Les clients de téléchargement réservent la place d'avance : un fichier inachevé commence par des zéros.
pub fn starts_empty(path: &Path) -> bool { read_up_to(path, 4096).is_ok_and(|(head, _)| head.len() == 4096 && head.iter().all(|b| *b == 0)) }

/// Les `max` premiers octets ; le booléen dit si le fichier en avait davantage.
pub fn read_up_to(path: &Path, max: usize) -> Result<(Vec<u8>, bool)> {
    let mut data = Vec::new();
    fs::File::open(path).and_then(|f| f.take(max as u64 + 1).read_to_end(&mut data)).map_err(io_error)?;
    let more = data.len() > max;
    data.truncate(max);
    Ok((data, more))
}
