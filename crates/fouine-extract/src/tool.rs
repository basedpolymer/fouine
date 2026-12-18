//! Les rares outils externes : sortie plafonnée, environnement fixé, aucun d'eux obligatoire.
use fouine_core::{FouineError, Result};
use std::{ffi::OsStr, io::Read, path::PathBuf, process::{Command, Stdio}};

/// Les dossiers du système, puis `FOUINE_<OUTIL>` : jamais le `PATH` hérité.
pub fn find(name: &str) -> Option<PathBuf> { fouine_core::tool::find(name) }

/// La sortie standard. L'échéance et la mort du lecteur emportent l'outil : il est de son groupe.
pub fn run<A: AsRef<OsStr>>(name: &str, args: impl IntoIterator<Item = A>, max: usize) -> Result<Vec<u8>> {
    let program = find(name).ok_or_else(|| FouineError::Skipped(fouine_core::tool::missing(name)))?;
    let fail = |e: std::io::Error| FouineError::Extraction(format!("cannot run {name}: {e}"));
    let mut child = Command::new(program).args(args).env_clear().env("PATH", "/usr/bin:/bin").env("LC_ALL", "C.UTF-8")
        .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(fail)?;
    let mut out = Vec::new();
    let read = child.stdout.take().expect("sortie captée").take(max as u64 + 1).read_to_end(&mut out);
    if read.is_err() || out.len() > max { let _ = child.kill(); }
    let status = child.wait().map_err(fail)?;
    read.map_err(fail)?;
    if out.len() > max { return Err(FouineError::Extraction(format!("{name}: more than {} MiB of output", max >> 20))); }
    // Un fichier abîmé rend parfois l'essentiel malgré un code d'erreur.
    if !status.success() && out.is_empty() { return Err(FouineError::Extraction(format!("{name} cannot read this file"))); }
    Ok(out)
}
