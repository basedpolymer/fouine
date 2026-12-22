//! `fouined` lancé avec la session : systemd sous Linux, launchd sur le Mac. Chacun dit où est son fichier
//! ([`file`]), s'il est installé, et par quelle commande on le relance.
#[cfg_attr(target_os = "macos", path = "launchd.rs")]
#[cfg_attr(not(target_os = "macos"), path = "systemd.rs")]
mod system;
pub use fouine_daemon::START;
pub use system::{RESTART, file, install, installed, last_log_line, uninstall};

use crate::usage;
use fouine_core::{FouineError, Result};
use std::path::PathBuf;

/// Le `fouined` à côté de cette commande.
fn program() -> Result<PathBuf> {
    let here = std::env::current_exe().and_then(|p| p.canonicalize()).map_err(|e| FouineError::Usage(format!("cannot find the fouine program: {e}")))?;
    let program = here.with_file_name("fouined");
    if program.is_file() { Ok(program) } else { usage(format!("fouined is not next to fouine: {} is missing", program.display())) }
}
