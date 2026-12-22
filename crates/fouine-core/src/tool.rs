//! Les outils externes qui ne sont pas toujours là (`bsdtar`, `ffmpeg`, `ffprobe`, `ddjvu`), et le motif de
//! saut qu'on écrit quand l'un manque. Un seul endroit : la lecture refuse sans l'outil, le parcours
//! doit revenir sur ce refus dès qu'il apparaît, et `doctor` le dit.
use std::path::{Path, PathBuf};

/// Les dossiers du système, jamais le `PATH` hérité : sous systemd il n'est pas celui du terminal.
/// Sur le Mac, ceux de Homebrew (puces Apple, puis Intel) et de MacPorts : launchd ne les connaît pas.
pub const SEARCH_PATHS: &[&str] = if cfg!(target_os = "macos") {
    &["/usr/bin", "/opt/homebrew/bin", "/usr/local/bin", "/opt/local/bin", "/bin"]
} else { &["/usr/bin", "/usr/local/bin", "/bin"] };

/// Ceux dont l'absence fait sauter des documents sans que rien d'autre ne le dise.
pub const OPTIONAL: [(&str, &str); 4] = [
    ("bsdtar", "archives other than ZIP (cbr, cb7)"),
    ("ffprobe", "audio and video files"),
    ("ffmpeg", "the speech of recordings, and pictures in HEIC, AVIF or PSD"),
    ("ddjvu", "the pages of a DjVu book, shown, or read when they have no text layer (djvulibre)"),
];

/// `FOUINE_<OUTIL>` : chemin complet, pour en choisir un autre que celui du système.
pub fn override_variable(name: &str) -> String { format!("FOUINE_{}", name.to_uppercase()) }

pub fn find(name: &str) -> Option<PathBuf> {
    let dirs: Vec<&Path> = SEARCH_PATHS.iter().map(Path::new).collect();
    find_in(name, &dirs, std::env::var_os(override_variable(name)).as_deref())
}

/// `find`, les dossiers et la valeur de la variable donnés. Posée, la variable compte seule : qui la
/// pose veut cet outil-là, ou aucun. Seulement un fichier exécutable.
pub fn find_in(name: &str, dirs: &[&Path], forced: Option<&std::ffi::OsStr>) -> Option<PathBuf> {
    if let Some(p) = forced.filter(|v| !v.is_empty()) { return Some(PathBuf::from(p)).filter(|p| runnable(p)) }
    dirs.iter().map(|d| d.join(name)).find(|p| runnable(p))
}

pub fn is_installed(name: &str) -> bool { find(name).is_some() }

fn runnable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

pub const MISSING_PREFIX: &str = "missing-tool:";

/// La phrase de `docs.err` : « ffmpeg is missing (missing-tool:ffmpeg) ».
pub fn missing(name: &str) -> String { format!("{name} is missing ({MISSING_PREFIX}{name})") }

/// L'outil réclamé par un motif de saut.
pub fn missing_in(reason: &str) -> Option<&str> {
    let rest = &reason[reason.find(MISSING_PREFIX)? + MISSING_PREFIX.len()..];
    let end = rest.find(|c: char| !(c.is_alphanumeric() || c == '-' || c == '_')).unwrap_or(rest.len());
    Some(&rest[..end]).filter(|n| !n.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn motifs_et_recherche() {
        assert_eq!(missing_in(&format!("djvu: {}", missing("djvused"))), Some("djvused"));
        assert_eq!(missing_in("missing-tool:"), None);
        assert_eq!(missing_in("encrypted PDF"), None);
        assert_eq!(override_variable("ffmpeg"), "FOUINE_FFMPEG");
        assert!(find("sh").is_some() && find("aucun-outil-de-ce-nom").is_none());
        assert!(!runnable(Path::new("/etc/hosts")) && !runnable(Path::new("/usr/bin")));
    }
}
