//! Le fil des noms : servir ceux d'hier tout de suite, reparcourir, puis suivre ce qui apparaît.
use crate::protocol::NamesState;
use crate::state::Daemon;
use crate::{give_memory_back, log, lower_priority};
use fouine_core::FouineError;
use fouine_names::{Names, path_for};
use std::os::unix::fs::MetadataExt;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Ce qui n'est pas surveillé (le système, les caches) se revoit à ce rythme.
const REVIEW: Duration = Duration::from_secs(6 * 3600);
/// Entre deux parcours que personne n'a demandés.
const AT_LEAST: Duration = Duration::from_secs(600);
const TICK: Duration = Duration::from_secs(60);

/// Leurs dates changent quand un logiciel s'installe ou s'en va : quatre `stat` par minute au lieu
/// de 85 000 dossiers du système surveillés.
const SYSTEM: [&str; 4] = ["/usr/bin", "/usr/lib", "/usr/share", "/opt"];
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
            match Names::walk(1, &|| d.is_quitting()).and_then(|(n, r)| { n.save(&file)?; Ok((Names::open(&file).unwrap_or(n), r)) }) {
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
