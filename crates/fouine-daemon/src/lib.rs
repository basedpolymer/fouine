//! Le démon `fouined` et sa prise.
//!
//! Trois fils de fond et un par client :
//! - `passe` (basse priorité) pose la surveillance, puis parcourt et lit ; lui seul indexe ;
//! - `noms` (basse priorité) tient l'index des noms de la machine ;
//! - la surveillance ne fait que dire ce qui a bougé ;
//! - chaque client a son fil, à priorité normale : une recherche n'attend jamais une passe.
mod clients;
mod idle;
mod names;
mod pass;
pub mod protocol;
mod state;

pub use protocol::{Client, Request, Status, socket_path};

use fouine_core::{AgentPhase, AgentStatus, FouineError, Result, Store};
use state::Daemon;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// `program` : l'exécutable qui sait être un lecteur ([`fouine_extract::WORKER_ARG`]).
/// Revient quand un signal d'arrêt est reçu.
pub fn run(database: &Path, program: PathBuf) -> Result<()> {
    let fail = |what: &str, e: std::io::Error| FouineError::Usage(format!("{what}: {e}"));
    let mut signals = signal_hook::iterator::Signals::new([signal_hook::consts::SIGTERM, signal_hook::consts::SIGINT, signal_hook::consts::SIGHUP])
        .map_err(|e| fail("cannot listen to signals", e))?;
    // Avant la prise : son nom vient du chemin réel de la base, qui doit exister.
    let store = Arc::new(Store::open(database)?);
    let path = socket_path(database)?;
    let dir = path.parent().expect("un dossier");
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir).map_err(|e| fail("cannot create the socket folder", e))?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).map_err(|e| fail("cannot protect the socket folder", e))?;
    // Le verrou vaut mieux que la prise : celle d'un démon tué reste, et deux démarrages se croisent.
    let single = std::fs::OpenOptions::new().create(true).append(true).mode(0o600).open(path.with_extension("lock"))
        .map_err(|e| fail("cannot create the lock of fouined", e))?;
    if rustix::fs::flock(&single, rustix::fs::FlockOperation::NonBlockingLockExclusive).is_err() {
        return Err(FouineError::Usage("fouined is already running for this index".into()));
    }
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(&path).map_err(|e| fail("cannot create the socket", e))?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).map_err(|e| fail("cannot protect the socket", e))?;

    let d = Arc::new(Daemon::new(store, program));
    let thread = |name: &str, f: fn(&Arc<Daemon>)| {
        let d = d.clone();
        std::thread::Builder::new().name(name.into()).spawn(move || f(&d)).map_err(|e| fail("cannot start a thread", e))
    };
    let work = [thread("passe", pass::run)?, thread("noms", names::run)?];
    {
        let d = d.clone();
        std::thread::Builder::new().name("prise".into()).spawn(move || clients::accept(&d, &listener)).map_err(|e| fail("cannot start a thread", e))?;
    }
    log(&format!("started, pid {}", std::process::id()));

    let signal = signals.forever().next();
    log(&format!("stopping (signal {})", signal.unwrap_or_default()));
    d.quit();
    for t in work { let _ = t.join(); }
    let _ = std::fs::remove_file(&path);
    let _ = d.store.write_agent_status(&AgentStatus::new(AgentPhase::Stopped, ""));
    Ok(())
}

/// Le journal de systemd. Ni chemin ni nom de document : il se colle dans un rapport de bogue.
fn log(message: &str) { eprintln!("fouined: {message}"); }

/// Le fil courant, et ceux qu'il lancera, passent après tout le reste.
fn lower_priority() {
    let _ = rustix::process::setpriority_process(None, 19);
    const THIS_THREAD: libc::c_int = 1;
    const IDLE: libc::c_int = 3 << 13;
    // SAFETY: deux entiers en argument, aucun pointeur ; un refus ne change rien.
    unsafe { libc::syscall(libc::SYS_ioprio_set, THIS_THREAD, 0, IDLE) };
}

/// Rend au système la mémoire d'un gros travail fini.
fn give_memory_back() {
    #[cfg(target_env = "gnu")]
    // SAFETY: aucun argument à respecter ; l'allocateur se protège lui-même.
    unsafe { libc::malloc_trim(0); }
}

/// Un démon répond-il déjà pour cette base ?
pub fn is_running(database: &Path) -> bool { socket_path(database).is_ok_and(|p| UnixStream::connect(p).is_ok()) }
