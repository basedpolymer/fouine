//! Les rares outils externes : sortie plafonnée, environnement fixé, aucun d'eux obligatoire.
use fouine_core::{FouineError, Result};
use std::{ffi::OsStr, io::Read, path::{Path, PathBuf}, process::{Command, Stdio}, time::Duration};

/// Les dossiers du système, puis `FOUINE_<OUTIL>` : jamais le `PATH` hérité.
pub fn find(name: &str) -> Option<PathBuf> { fouine_core::tool::find(name) }

/// Le nom du fichier, pour les messages.
pub fn name(path: &Path) -> String { path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default() }

/// Ce qu'un outil dit sur sa sortie d'erreur suffit à un message.
const MAX_STDERR: u64 = 64 << 10;

/// Ce qu'un outil peut prendre avant d'être tué (`Subprocess.defaultTimeout` du Swift).
const TIMEOUT: Duration = Duration::from_secs(60);

/// L'environnement des outils, figé : ni le `PATH` ni la langue de l'utilisateur. Les noms
/// d'entrées accentués d'une archive n'en sortent lisibles qu'en UTF-8 (`C.UTF-8` n'est pas sur tous les Mac).
pub const ENVIRONMENT: [(&str, &str); 3] = [("PATH", "/usr/bin:/bin:/usr/sbin:/sbin"), ("LANG", UTF8), ("LC_ALL", UTF8)];
const UTF8: &str = if cfg!(target_os = "macos") { "en_US.UTF-8" } else { "C.UTF-8" };

/// La sortie standard. `what` nomme le fichier dans les messages, comme le Swift
/// (« output too large (a.cbr!p1.png): … »).
pub fn run<A: AsRef<OsStr>>(name: &str, what: &str, args: impl IntoIterator<Item = A>, max: usize) -> Result<Vec<u8>> {
    let program = find(name).ok_or_else(|| FouineError::Skipped(fouine_core::tool::missing(name)))?;
    run_program(&program, what, args, max, TIMEOUT)
}

/// `run`, l'outil donné par son chemin et le délai au choix.
pub fn run_program<A: AsRef<OsStr>>(program: &Path, what: &str, args: impl IntoIterator<Item = A>, max: usize, timeout: Duration) -> Result<Vec<u8>> {
    let name = program.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let fail = |e: std::io::Error| FouineError::Extraction(format!("cannot run {name} ({what}): {e}"));
    let mut child = Command::new(program).args(args).env_clear().envs(ENVIRONMENT)
        .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(fail)?;
    // Lue à part : un outil bloqué sur une sortie d'erreur pleine n'écrirait plus l'autre.
    let mut err = child.stderr.take().expect("erreur captée");
    let said = std::thread::spawn(move || {
        let mut text = Vec::new();
        let _ = (&mut err).take(MAX_STDERR).read_to_end(&mut text);
        let _ = std::io::copy(&mut err, &mut std::io::sink());
        text
    });
    // Le chien de garde tue l'outil à l'échéance : SIGKILL, qu'aucun `trap` n'arrête. Il est
    // rappelé avant que l'outil soit ramassé, son numéro ne peut donc servir à un autre.
    let (done, until) = std::sync::mpsc::channel::<()>();
    let pid = rustix::process::Pid::from_child(&child);
    let watchdog = std::thread::spawn(move || {
        let late = until.recv_timeout(timeout) == Err(std::sync::mpsc::RecvTimeoutError::Timeout);
        if late { let _ = rustix::process::kill_process(pid, rustix::process::Signal::KILL); }
        late
    });
    let mut out = Vec::new();
    let read = child.stdout.take().expect("sortie captée").take(max as u64 + 1).read_to_end(&mut out);
    if read.is_err() || out.len() > max { let _ = child.kill(); }
    let _ = done.send(());
    let late = watchdog.join().unwrap_or(false);
    let status = child.wait().map_err(fail)?;
    let said = said.join().unwrap_or_default();
    if late {
        return Err(FouineError::Extraction(format!("{name} did not return within {} s ({what}): process terminated", timeout.as_secs())));
    }
    read.map_err(fail)?;
    if out.len() > max {
        return Err(FouineError::Extraction(format!("output too large ({what}): {name} went past {} MiB and was terminated", max >> 20)));
    }
    // Un fichier abîmé rend parfois l'essentiel malgré un code d'erreur : on le garde.
    if !status.success() && out.is_empty() {
        let message = String::from_utf8_lossy(&said).trim().to_string();
        let code = status.code().map_or_else(|| "killed".to_string(), |c| c.to_string());
        return Err(FouineError::Extraction(format!("{name} failed ({what}, code {code}): {}",
                                                   if message.is_empty() { "no message" } else { &message })));
    }
    Ok(out)
}
