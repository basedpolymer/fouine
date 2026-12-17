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

pub fn data_dir() -> PathBuf {
    if cfg!(target_os = "macos") { return home().join("Library/Application Support/Fouine"); }
    var("XDG_DATA_HOME").unwrap_or_else(|| home().join(".local/share")).join("fouine")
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
    if cfg!(target_os = "macos") { return home().join("Library/Logs/Fouine/fouine.log"); }
    var("XDG_STATE_HOME").unwrap_or_else(|| home().join(".local/state")).join("fouine/fouine.log")
}
