//! Le fil des noms : servir ceux d'hier tout de suite, reparcourir, puis suivre ce qui apparaît.
use crate::protocol::NamesState;
use crate::state::Daemon;
use crate::{give_memory_back, log, lower_priority};
use fouine_core::{FouineError, Result};
use fouine_names::{Names, Report, path_for};
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// L'argument qui fait de `fouined` le parcours des noms, dans un processus à part : ses quelque
/// 250 Mo s'en vont avec lui, au lieu de rester morcelés dans le tas du démon (de 28 à 51 Mo
/// gardés au repos selon les fois).
pub const WALK_ARG: &str = "--walk-names";

/// Le processus du parcours : il écrit le fichier, dit son bilan sur la sortie, et s'en va.
pub fn walk_main(file: &Path) -> ! {
    // Le démon parti (tué net), le parcours n'a plus de raison d'être.
    // SAFETY: deux entiers en argument, aucun pointeur.
    #[cfg(target_os = "linux")]
    unsafe { libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM) };
    // Le noyau du Mac n'a pas ce signal : un orphelin est adopté par le processus 1.
    #[cfg(not(target_os = "linux"))]
    std::thread::spawn(|| loop {
        if rustix::process::getppid().is_none_or(|p| p.as_raw_nonzero().get() == 1) { std::process::exit(1) }
        std::thread::sleep(Duration::from_secs(1));
    });
    let done = Names::walk(1, &|| false).and_then(|(n, r)| { n.save(file)?; Ok(r) });
    match done {
        Ok(r) => { println!("{}", serde_json::to_string(&r).unwrap_or_default()); std::process::exit(0) }
        Err(e) => { eprintln!("{e}"); std::process::exit(1) }
    }
}

/// Le parcours dans son processus. L'arrêt du démon le tue : le fichier ne se remplace qu'une
/// fois écrit en entier.
fn walk_apart(d: &Daemon, file: &Path) -> Result<(Names, Report)> {
    let fail = |m: String| FouineError::Database(format!("names walk: {m}"));
    let mut child = fouine_extract::process::command(&d.program).arg(WALK_ARG).arg(file).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null())
        .spawn().map_err(|e| fail(e.to_string()))?;
    let status = loop {
        if d.is_quitting() {
            let _ = child.kill();
            let _ = child.wait();
            // Tué pendant qu'il écrivait : son fichier partiel resterait.
            let _ = std::fs::remove_file(file.with_extension(format!("partial-{}", child.id())));
            return Err(FouineError::Cancelled)
        }
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) => std::thread::sleep(Duration::from_millis(200)),
            Err(e) => return Err(fail(e.to_string())),
        }
    };
    let out = child.wait_with_output().map_err(|e| fail(e.to_string()))?.stdout;
    if !status.success() { return Err(fail(format!("ended with {status}"))) }
    let report: Report = serde_json::from_slice(&out).map_err(|e| fail(e.to_string()))?;
    Ok((Names::open(file).ok_or_else(|| fail("unreadable file".into()))?, report))
}

/// Ce qui n'est pas surveillé (le système, les caches) se revoit à ce rythme.
const REVIEW: Duration = Duration::from_secs(6 * 3600);
/// Entre deux parcours que personne n'a demandés.
const AT_LEAST: Duration = Duration::from_secs(600);
const TICK: Duration = Duration::from_secs(60);

/// Leurs dates changent quand un logiciel s'installe ou s'en va : quatre `stat` par minute au lieu
/// de 85 000 dossiers du système surveillés.
#[cfg(not(target_os = "macos"))]
const SYSTEM: [&str; 4] = ["/usr/bin", "/usr/lib", "/usr/share", "/opt"];
/// Une application posée dans son dossier, une formule d'Homebrew (Intel, puis puce Apple). Le système
/// lui-même est scellé.
#[cfg(target_os = "macos")]
const SYSTEM: [&str; 4] = ["/Applications", "/usr/local/bin", "/usr/local/Cellar", "/opt/homebrew/Cellar"];
fn system() -> [i64; 4] { SYSTEM.map(|p| std::fs::metadata(p).map_or(0, |m| m.mtime())) }

pub(crate) fn run(d: &Arc<Daemon>) {
    lower_priority();
    let file = path_for(d.store.path());
    if let Some(n) = Names::open(&file) { *d.names_mut() = Some(n); tell(d, true); }
    // Parcourir avant d'écouter perdrait ce qui arrive entre les deux.
    while !d.is_quitting() && !d.todo().watching { d.sleep(TICK, |t| t.watching); }

    let (mut walked, mut seen, mut due) = (None::<Instant>, system(), true);
    while !d.is_quitting() {
        due |= std::mem::take(&mut d.todo().walk);
        if due {
            due = false;
            seen = system();
            tell(d, true);
            match walk_apart(d, &file) {
                Ok((n, r)) => {
                    log(&format!("{} names in {} folders", r.entries, r.dirs));
                    *d.names_mut() = Some(n);
                }
                Err(FouineError::Cancelled) => return,
                Err(e) => log(&format!("names: {e}")),
            }
            walked = Some(Instant::now());
            give_memory_back();
            tell(d, false);
        }
        let paths = std::mem::take(&mut d.todo().paths);
        let since = walked.map_or(Duration::MAX, |t| t.elapsed());
        if !paths.is_empty() {
            let crowded = d.names_mut().as_mut().is_some_and(|n| n.note(paths));
            tell(d, false);
            due |= crowded && since > AT_LEAST;
        }
        let outdated = d.names().as_ref().is_none_or(Names::is_outdated);
        // `seen` n'est pas repris ici : un changement trop tôt après un parcours reste dû.
        due |= since > REVIEW || since > AT_LEAST && (outdated || system() != seen);
        if !due { d.sleep(TICK, |t| t.walk || !t.paths.is_empty()); }
    }
}

fn tell(d: &Daemon, walking: bool) {
    let state = d.names().as_ref().map(|n| NamesState { entries: n.len(), recent: n.recent(), built_at: n.built_at(), walking });
    d.update(|s| s.names = state.or(walking.then(|| NamesState { walking, ..Default::default() })));
}
