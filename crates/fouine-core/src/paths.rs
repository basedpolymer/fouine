//! Où Fouine range ses fichiers.
use std::path::{Path, PathBuf};

pub fn home() -> PathBuf { std::env::home_dir().unwrap_or_else(|| PathBuf::from("/")) }

fn var(name: &str) -> Option<PathBuf> {
    let v = std::env::var_os(name).filter(|v| !v.is_empty())?;
    let p = PathBuf::from(v);
    Some(match p.strip_prefix("~") { Ok(r) => home().join(r), Err(_) => p })
}

/// `FOUINE_DB` (chemin complet du `.db`), sinon `$XDG_DATA_HOME/fouine/fouine.db`.
/// Les tests posent TOUJOURS `FOUINE_DB` : ils n'écrivent jamais dans l'index réel.
pub fn database() -> PathBuf { var("FOUINE_DB").unwrap_or_else(|| data_dir().join("fouine.db")) }

/// Sur le Mac, pas `Fouine` tout court : ce dossier-là est celui de l'application Swift, et le premier
/// programme d'ici qui écrirait dans son index le viderait (schéma plus ancien).
#[cfg(target_os = "macos")]
const MAC_DIR: &str = "io.github.basedpolymer.fouine";

pub fn data_dir() -> PathBuf {
    #[cfg(target_os = "macos")]
    { home().join("Library/Application Support").join(MAC_DIR) }
    #[cfg(not(target_os = "macos"))]
    var("XDG_DATA_HOME").unwrap_or_else(|| home().join(".local/share")).join("fouine")
}

/// Où le démon pose sa prise. `XDG_RUNTIME_DIR` d'abord (Linux, et les essais partout). Le Mac n'a pas de
/// dossier de session : ses caches, un chemin court (une prise tient en 104 octets), que rien ne balaie.
pub fn runtime_dir() -> Option<PathBuf> {
    let asked = var("XDG_RUNTIME_DIR").map(|d| d.join("fouine"));
    #[cfg(target_os = "macos")]
    { asked.or_else(|| Some(home().join("Library/Caches").join(MAC_DIR))) }
    #[cfg(not(target_os = "macos"))]
    {
        let uid = rustix::process::getuid().as_raw();
        asked.or_else(|| Some(PathBuf::from(format!("/run/user/{uid}"))).filter(|p| p.is_dir()).map(|d| d.join("fouine")))
    }
}

/// Le verrou d'écriture suit le nom de la base : `copie.db` → `copie.lock`.
pub fn lock(database: &Path) -> PathBuf {
    match database.file_stem() {
        Some(s) if !s.is_empty() => { let mut n = s.to_owned(); n.push(".lock"); database.with_file_name(n) }
        _ => database.join("fouine.lock"),
    }
}

/// Le carnet suit la base : `fouine.db` → `carnet.db`, `copie.db` → `copie.carnet.db`.
pub fn notebook(database: &Path) -> PathBuf {
    match database.file_stem().and_then(|s| s.to_str()) {
        None | Some("" | "fouine") => database.with_file_name("carnet.db"),
        Some(s) => database.with_file_name(format!("{s}.carnet.db")),
    }
}

pub fn log() -> PathBuf {
    if let Some(p) = var("FOUINE_AGENT_LOG") { return p; }
    #[cfg(target_os = "macos")]
    { home().join("Library/Logs").join(MAC_DIR).join("fouine.log") }
    #[cfg(not(target_os = "macos"))]
    var("XDG_STATE_HOME").unwrap_or_else(|| home().join(".local/state")).join("fouine/fouine.log")
}

/// L'exécutable, même remplacé par une mise à jour pendant qu'il tourne : Linux en garde un lien.
pub fn this_program() -> PathBuf {
    let same = Path::new("/proc/self/exe");
    if same.is_file() { same.into() } else { std::env::current_exe().unwrap_or_else(|_| same.into()) }
}
