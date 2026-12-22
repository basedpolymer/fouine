//! Le démon `fouined` et sa prise.
//!
//! Trois fils de fond et un par client :
//! - `passe` (basse priorité) pose la surveillance, puis parcourt et lit ; lui seul indexe, et au
//!   repos il lit les scans ;
//! - `noms` (basse priorité) tient l'index des noms de la machine ;
//! - la surveillance ne fait que dire ce qui a bougé, `présence` si quelqu'un se sert de l'ordinateur ;
//! - chaque client a son fil, à priorité normale : une recherche n'attend jamais une passe.
mod clients;
mod conditions;
mod idle;
mod journal;
mod names;
mod pass;
#[cfg_attr(target_os = "macos", path = "presence_mac.rs")]
mod presence;
pub mod protocol;
mod state;

pub use names::{WALK_ARG as NAMES_WALK_ARG, walk_main as names_walk_main};
pub use protocol::{Client, Request, Status, socket_path};

use fouine_core::settings::{self, Origin, Settings};
use fouine_core::{AgentPhase, AgentStatus, FouineError, Result, Store, paths};
use state::Daemon;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// `program` : l'exécutable qui sait être un lecteur ([`fouine_extract::WORKER_ARG`]) et le parcours des
/// noms ([`NAMES_WALK_ARG`]).
/// Revient quand un signal d'arrêt est reçu.
pub fn run(database: &Path, program: PathBuf) -> Result<()> {
    journal::open(&paths::log());
    // Au journal aussi : launchd ne garde pas la sortie d'erreur.
    serve(database, program).inspect_err(|e| journal::error(&e.to_string()))
}

fn serve(database: &Path, program: PathBuf) -> Result<()> {
    #[cfg(target_os = "macos")]
    fouine_extract::process::keep_children_behind();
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

    let d = Arc::new(Daemon::new(store, program, presence::Presence::start()));
    d.publish(&AgentStatus::new(AgentPhase::Idle, "starting"));
    let thread = |name: &str, f: fn(&Arc<Daemon>)| {
        let d = d.clone();
        std::thread::Builder::new().name(name.into()).spawn(move || f(&d)).map_err(|e| fail("cannot start a thread", e))
    };
    let work = [thread("passe", pass::run)?, thread("noms", names::run)?];
    {
        let d = d.clone();
        std::thread::Builder::new().name("prise".into()).spawn(move || clients::accept(&d, &listener)).map_err(|e| fail("cannot start a thread", e))?;
    }
    log(&format!("——— fouined {} started (pid {}) ———", env!("CARGO_PKG_VERSION"), std::process::id()));
    announce(&d);

    let signal = signals.forever().next().unwrap_or_default();
    let name = match signal { signal_hook::consts::SIGTERM => "SIGTERM", signal_hook::consts::SIGINT => "SIGINT", _ => "SIGHUP" };
    log(&format!("{name} received — shutting down"));
    // Tout de suite : l'application doit lire « arrêté » à la seconde, pas au bout de cinq minutes.
    let stopped = AgentStatus::new(AgentPhase::Stopped, format!("signal-received({name})"));
    d.publish(&stopped);
    d.quit();
    // Une page en cours a le temps de finir ; au-delà, on sort quand même : une page est une
    // transaction, celle qui est coupée sera reprise.
    let end = std::time::Instant::now() + grace();
    while !work.iter().all(std::thread::JoinHandle::is_finished) && std::time::Instant::now() < end {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    if work.iter().all(std::thread::JoinHandle::is_finished) {
        for t in work { let _ = t.join(); }
    } else {
        journal::warn(&format!("work still in flight after {} s — exiting now; the page in progress will be picked up again", grace().as_secs()));
    }
    let _ = std::fs::remove_file(&path);
    // Et encore à la fin : un fil qui finissait son tour a pu écrire par-dessus.
    d.publish(&stopped);
    log("stopped");
    Ok(())
}

/// Le délai laissé au travail en cours après le signal d'arrêt : 15 s, sous les 20 s que l'unité
/// accorde avant de tuer (`FOUINE_AGENT_GRACE_SECONDS`, de 1 à 19).
fn grace() -> std::time::Duration {
    let asked = std::env::var("FOUINE_AGENT_GRACE_SECONDS").ok().and_then(|v| v.trim().parse::<u64>().ok());
    std::time::Duration::from_secs(asked.unwrap_or(15).clamp(1, 19))
}

/// Ce qui explique, au démarrage, ce que le démon fera : réglages, ce que l'environnement impose,
/// conditions de la reconnaissance désarmées, et leur état en ce moment.
fn announce(d: &Daemon) {
    log(&format!("database: {}", d.store.path().display()));
    let s = Settings::load(Some(&d.store));
    for w in &s.warnings { journal::warn(w); }
    log(&format!("settings: extraction {} job(s) · OCR {} job(s) in batches of {} min · polling every {} s · transcription by the agent {} · languages {}",
                 s.int(&settings::AGENT_EXTRACT_JOBS), s.int(&settings::OCR_JOBS), s.int(&settings::AGENT_OCR_BUDGET_MINUTES),
                 s.int(&settings::AGENT_POLL_SECONDS), if s.agent_transcribes() { "on" } else { "off" }, s.list(&settings::OCR_LANGUAGES).join(", ")));
    let forced: Vec<String> = settings::ALL.iter().filter_map(|spec| {
        let (value, origin) = s.get(spec);
        (origin == Origin::Environment).then(|| format!("{}={value}", spec.env))
    }).collect();
    if !forced.is_empty() { journal::warn(&format!("settings forced by the environment (they take priority over `fouine config`): {}", forced.join(" · "))); }
    let policy = conditions::Policy::from(&s);
    if !policy.relaxed().is_empty() { journal::warn(&format!("OCR conditions TURNED OFF by the settings: {}", policy.relaxed().join(" · "))); }
    let all = conditions::Policy { require_ac: true, pause_on_low_power: true, pause_on_thermal: true, pause_while_in_use: true };
    let p = idle::probe(d, &all, &d.presence);
    let verdict = conditions::evaluate(&policy, &p);
    let or = |v: Option<String>| v.unwrap_or_else(|| "unknown".into());
    log(&format!("OCR conditions: AC power {} · power saver {} · CPU speed limit {} · temperature {} · in use {} ({}) · load {} → {}",
                 if p.on_ac { "yes" } else { "no" }, or(p.power_saver.map(|b| if b { "on" } else { "off" }.into())), or(p.speed.map(|s| format!("{s}%"))),
                 or(p.heat.as_ref().map(ToString::to_string)), or(p.in_use.map(|b| if b { "yes" } else { "no" }.into())), d.presence.source(),
                 or(p.load.map(|l| format!("{l:.2} per processor"))),
                 if verdict.ok() { "met".into() } else { format!("waiting ({})", verdict.reason()) }));
}

/// Le journal (`journal`). Ni chemin de document ni nom : il se colle dans un rapport de bogue.
fn log(message: &str) { journal::info(message); }

/// Le fil courant, et ce qu'il lancera, passent après tout le reste.
fn lower_priority() {
    // `nice` n'y change rien sur le Mac : c'est la classe de service d'un fil qui fait son rang. `UTILITY` et
    // non `BACKGROUND`, qui sur une machine chargée n'avance plus du tout.
    #[cfg(target_os = "macos")]
    {
        unsafe extern "C" { fn setiopolicy_np(kind: libc::c_int, scope: libc::c_int, policy: libc::c_int) -> libc::c_int; }
        const DISK: libc::c_int = 0;
        const THIS_THREAD: libc::c_int = 1;
        const THROTTLE: libc::c_int = 3;
        // SAFETY: des nombres en argument, pour le fil courant seul ; un refus ne change rien.
        unsafe {
            libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_UTILITY, 0);
            setiopolicy_np(DISK, THIS_THREAD, THROTTLE);
        }
    }
    #[cfg(target_os = "linux")]
    {
        let _ = rustix::process::setpriority_process(None, 19);
        const THIS_THREAD: libc::c_int = 1;
        const IDLE: libc::c_int = 3 << 13;
        // SAFETY: deux entiers en argument, aucun pointeur ; un refus ne change rien.
        unsafe { libc::syscall(libc::SYS_ioprio_set, THIS_THREAD, 0, IDLE) };
    }
}

/// Le fil courant répond à quelqu'un qui attend.
fn answer_first() {
    #[cfg(target_os = "macos")]
    // SAFETY: deux valeurs en argument, pour le fil courant seul.
    unsafe { libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_USER_INITIATED, 0) };
}

/// Rend au système la mémoire d'un gros travail fini.
fn give_memory_back() {
    #[cfg(target_env = "gnu")]
    // SAFETY: aucun argument à respecter ; l'allocateur se protège lui-même.
    unsafe { libc::malloc_trim(0); }
    #[cfg(target_os = "macos")]
    {
        unsafe extern "C" { fn malloc_zone_pressure_relief(zone: *mut libc::c_void, goal: libc::size_t) -> libc::size_t; }
        // SAFETY: toutes les zones, sans objectif chiffré.
        unsafe { malloc_zone_pressure_relief(std::ptr::null_mut(), 0); }
    }
}

/// Ce qu'on dit quand [`protocol::Watch::complete`] est faux.
pub const PARTLY_WATCHED: &str = if cfg!(target_os = "macos") { "macOS does not report the changes of every folder" }
    else { "the system refuses to watch more folders (fs.inotify.max_user_watches)" };

/// Relancer le service qu'installe `fouine daemon install`.
pub const START: &str = if cfg!(target_os = "macos") { "launchctl kickstart gui/$(id -u)/io.github.basedpolymer.fouined" } else { "systemctl --user start fouined" };

/// Un démon répond-il déjà pour cette base ?
pub fn is_running(database: &Path) -> bool { socket_path(database).is_ok_and(|p| UnixStream::connect(p).is_ok()) }
