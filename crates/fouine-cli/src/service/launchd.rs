//! Le service sur le Mac : un LaunchAgent, `~/Library/LaunchAgents/io.github.basedpolymer.fouined.plist`.
use crate::{say, usage};
use fouine_core::{FouineError, Result, paths};
use fouine_daemon::socket_path;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const AGENT: &str = include_str!("../../../../Packaging/macos/io.github.basedpolymer.fouined.plist");
/// Pas celui de l'agent de l'application Swift (`io.github.basedpolymer.fouine.agent`).
const LABEL: &str = "io.github.basedpolymer.fouined";
pub const RESTART: &str = "launchctl kickstart -k gui/$(id -u)/io.github.basedpolymer.fouined";
/// launchd tue au bout de 20 s celui qui ne part pas.
const LEAVING: Duration = Duration::from_secs(25);

pub fn file() -> Option<PathBuf> { Some(paths::home().join("Library/LaunchAgents").join(format!("{LABEL}.plist"))) }

pub fn installed() -> bool { file().is_some_and(|p| p.is_file()) }

/// La dernière ligne du journal : launchd ne garde pas la sortie d'erreur, le démon écrit le sien.
pub fn last_log_line() -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(paths::log()).ok()?;
    let end = f.metadata().ok()?.len();
    f.seek(SeekFrom::Start(end.saturating_sub(8192))).ok()?;
    let mut tail = vec![];
    f.read_to_end(&mut tail).ok()?;
    String::from_utf8_lossy(&tail).lines().map(str::trim).rfind(|l| !l.is_empty()).map(crate::out::plain)
}

fn xml(p: &Path) -> Result<String> {
    let text = p.to_str().filter(|t| !t.chars().any(char::is_control))
        .ok_or_else(|| FouineError::Usage(format!("launchd cannot use the path {}", p.display())))?;
    Ok(text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;"))
}

fn agent(program: &Path) -> Result<String> {
    let mut variables = String::new();
    // L'agent n'hérite pas de ce terminal : ce qui désigne l'index, sa prise ou PDFium doit y être écrit.
    for name in ["HOME", "XDG_RUNTIME_DIR", "FOUINE_DB", "FOUINE_PDFIUM"] {
        let Some(v) = std::env::var_os(name).filter(|v| !v.is_empty()) else { continue };
        let v = std::path::absolute(PathBuf::from(&v)).map_err(|e| FouineError::Usage(format!("{name}: {e}")))?;
        variables += &format!("\t\t<key>{name}</key>\n\t\t<string>{}</string>\n", xml(&v)?);
    }
    Ok(AGENT.replace("@FOUINED@", &xml(program)?).replace("@VARIABLES@\n", &variables))
}

fn domain() -> Result<String> {
    use std::os::unix::fs::MetadataExt;
    // Le propriétaire du dossier personnel, sauf sous `sudo`, qui n'a pas de session à lui.
    let home = paths::home();
    let uid = std::fs::metadata(&home).map_err(|e| FouineError::Usage(format!("{}: {e}", home.display())))?.uid();
    Ok(format!("gui/{uid}"))
}

pub fn install(print: bool) -> Result<()> {
    let program = super::program()?;
    let text = agent(&program)?;
    let path = file().expect("un dossier personnel");
    let domain = domain()?;
    if print {
        say!("{text}\n<!-- {path}\n     then: launchctl bootstrap {domain} {path} -->", path = path.display());
        return Ok(());
    }
    socket_path(&paths::database())?;
    let fail = |e: std::io::Error| FouineError::Usage(format!("cannot write {}: {e}", path.display()));
    std::fs::create_dir_all(path.parent().expect("un dossier")).map_err(fail)?;
    std::fs::write(&path, text).map_err(fail)?;
    // Une mise à jour remplace aussi celui qui tourne ; launchd refuse le nouveau tant que l'ancien part.
    leave(&domain)?;
    let bootstrap = || launchctl(&["bootstrap".as_ref(), domain.as_ref(), path.as_os_str()]);
    if bootstrap().is_err() {
        // Désactivé un jour à la main, il le reste jusqu'à ce qu'on le dise.
        launchctl(&["enable".as_ref(), format!("{domain}/{LABEL}").as_ref()])?;
        bootstrap()?;
    }
    say!("fouined starts with your session from now on\n  service  {}\n  log      {}\n  undo     fouine daemon uninstall", path.display(), paths::log().display());
    Ok(())
}

pub fn uninstall() -> Result<()> {
    let Some(path) = file().filter(|p| p.is_file()) else { return usage("the fouined service is not installed") };
    leave(&domain()?)?;
    std::fs::remove_file(&path).map_err(|e| FouineError::Usage(format!("cannot remove {}: {e}", path.display())))?;
    say!("fouined stopped and removed; the index stays at {}", paths::database().display());
    Ok(())
}

/// Fait partir l'agent s'il est chargé, et attend qu'il soit parti.
fn leave(domain: &str) -> Result<()> {
    let target = format!("{domain}/{LABEL}");
    let loaded = || Command::new("launchctl").args(["print", &target]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success());
    if !loaded() { return Ok(()) }
    // Son code ne dit rien d'utile : « en cours » (36) quand la page en lecture finit.
    let _ = Command::new("launchctl").args(["bootout", &target]).stdin(Stdio::null()).stderr(Stdio::null()).status();
    let end = Instant::now() + LEAVING;
    while loaded() {
        if Instant::now() > end { return usage(format!("fouined does not stop: `launchctl bootout {target}` says why")) }
        std::thread::sleep(Duration::from_millis(100));
    }
    Ok(())
}

fn launchctl(args: &[&std::ffi::OsStr]) -> Result<()> {
    let said = || args.iter().map(|a| a.to_string_lossy()).collect::<Vec<_>>().join(" ");
    match Command::new("launchctl").args(args).stdin(Stdio::null()).output() {
        Ok(o) if o.status.success() => Ok(()),
        Ok(o) => usage(format!("`launchctl {}` failed ({}): {}", said(), o.status, String::from_utf8_lossy(&o.stderr).trim())),
        Err(e) => usage(format!("cannot run launchctl: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn un_chemin_bizarre_reste_un_seul_mot() {
        let a = agent(Path::new("/a b/<R&D>/fouined")).unwrap();
        assert!(a.contains("<string>/a b/&lt;R&amp;D&gt;/fouined</string>") && !a.contains('@'), "{a}");
        assert!(xml(Path::new("/a\nb")).is_err());
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("a.plist"), a).unwrap();
        assert!(Command::new("/usr/bin/plutil").arg("-lint").arg(d.path().join("a.plist")).output().unwrap().status.success());
    }
    #[test]
    fn les_commandes_montrees_nomment_l_agent() { for c in [fouine_daemon::START, RESTART] { assert!(c.ends_with(LABEL)); } }
}
