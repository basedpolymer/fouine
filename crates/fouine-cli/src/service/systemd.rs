//! Le service sous Linux : une unité systemd de l'utilisateur.
use crate::{say, usage};
use fouine_core::{FouineError, Result, paths};
use fouine_daemon::socket_path;
use std::path::{Path, PathBuf};
use std::process::Command;

const UNIT: &str = include_str!("../../../../Packaging/linux/fouined.service");
const NAME: &str = "fouined.service";
pub const RESTART: &str = "systemctl --user restart fouined";

pub fn installed() -> bool { file().is_some_and(|p| p.is_file()) || packaged(None).is_some() }

/// La dernière ligne de fouined dans le journal : le seul endroit où un incident se voit.
pub fn last_log_line() -> Option<String> {
    let out = Command::new("journalctl").args(["--user", "-u", "fouined", "-n", "1", "-o", "cat", "--no-pager", "-q"])
        .stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null()).output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    text.lines().map(str::trim).rfind(|l| !l.is_empty()).map(crate::out::plain)
}

pub fn file() -> Option<PathBuf> {
    let config = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()).map_or_else(|| paths::home().join(".config"), PathBuf::from);
    config.is_absolute().then(|| config.join("systemd/user").join(NAME))
}

/// Un chemin dans une ligne `ExecStart` : entre guillemets, `%` et `$` doublés.
fn quoted(p: &Path) -> Result<String> {
    let text = p.to_str().filter(|t| !t.chars().any(char::is_control))
        .ok_or_else(|| FouineError::Usage(format!("systemd cannot start a program from {}", p.display())))?;
    Ok(format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\"").replace('%', "%%").replace('$', "$$")))
}

fn unit(program: &Path) -> Result<String> {
    let mut text = UNIT.replace("@FOUINED@", &quoted(program)?);
    // Le service n'hérite pas de ce terminal : ce qui désigne l'index ou PDFium doit y être écrit.
    for name in ["FOUINE_DB", "FOUINE_PDFIUM"] {
        if let Some(v) = std::env::var_os(name).filter(|v| !v.is_empty()) {
            let v = std::path::absolute(PathBuf::from(&v)).map_err(|e| FouineError::Usage(format!("{name}: {e}")))?;
            let v = quoted(&v)?;
            text = text.replace("ExecStart=", &format!("Environment=\"{name}={}\nExecStart=", v[1..].replace("$$", "$")));
        }
    }
    Ok(text)
}

/// L'unité posée par un paquet, pour ce programme-là (ou n'importe lequel). L'activer suffit : une
/// copie dans `~/.config` la masquerait aux mises à jour du paquet.
fn packaged(program: Option<&Path>) -> Option<PathBuf> {
    let data = std::env::var("XDG_DATA_DIRS").ok().filter(|v| !v.is_empty()).unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    let dirs = data.split(':').map(|d| Path::new(d).join("systemd/user"))
        .chain(["/etc/systemd/user", "/usr/local/lib/systemd/user", "/usr/lib/systemd/user"].map(PathBuf::from));
    dirs.map(|d| d.join(NAME)).find(|p| std::fs::read_to_string(p).is_ok_and(|t| t.lines().any(|l| {
        l.strip_prefix("ExecStart=").is_some_and(|e| program.is_none_or(|p| e.trim().trim_matches('"') == p.to_string_lossy()))
    })))
}

pub fn install(print: bool) -> Result<()> {
    let program = super::program()?;
    let custom = ["FOUINE_DB", "FOUINE_PDFIUM"].iter().any(|v| std::env::var_os(v).is_some_and(|v| !v.is_empty()));
    if let Some(unit) = packaged(Some(&program)).filter(|_| !custom) {
        if print {
            say!("# {} (installed with Fouine)\n# then:\n#   systemctl --user enable --now {NAME}", unit.display());
            return Ok(());
        }
        socket_path(&paths::database())?;
        systemctl(&["daemon-reload"])?;
        systemctl(&["enable", NAME])?;
        systemctl(&["restart", NAME])?;
        say!("fouined starts with your session from now on\n  service  {}\n  log      {}\n  undo     fouine daemon uninstall", unit.display(), paths::log().display());
        return Ok(());
    }
    let text = unit(&program)?;
    let path = file().ok_or_else(|| FouineError::Usage("XDG_CONFIG_HOME is not an absolute path".into()))?;
    if print {
        say!("# {}\n{text}\n# then:\n#   systemctl --user daemon-reload\n#   systemctl --user enable --now {NAME}", path.display());
        return Ok(());
    }
    // Une prise sans dossier à elle ne marcherait pas mieux sous systemd.
    socket_path(&paths::database())?;
    let fail = |e: std::io::Error| FouineError::Usage(format!("cannot write {}: {e}", path.display()));
    std::fs::create_dir_all(path.parent().expect("un dossier")).map_err(fail)?;
    std::fs::write(&path, text).map_err(fail)?;
    systemctl(&["daemon-reload"])?;
    systemctl(&["enable", NAME])?;
    // `restart` : une mise à jour remplace aussi celui qui tourne.
    systemctl(&["restart", NAME])?;
    say!("fouined starts with your session from now on\n  service  {}\n  log      {}\n  undo     fouine daemon uninstall", path.display(), paths::log().display());
    Ok(())
}

pub fn uninstall() -> Result<()> {
    let path = file().filter(|p| p.is_file());
    if path.is_none() && packaged(None).is_none() { return usage("the fouined service is not installed") }
    systemctl(&["disable", "--now", NAME])?;
    // Celle du paquet reste, désactivée : elle appartient au paquet.
    if let Some(path) = path { std::fs::remove_file(&path).map_err(|e| FouineError::Usage(format!("cannot remove {}: {e}", path.display())))?; }
    systemctl(&["daemon-reload"])?;
    say!("fouined stopped and removed; the index stays at {}", paths::database().display());
    Ok(())
}

fn systemctl(args: &[&str]) -> Result<()> {
    let run = Command::new("systemctl").arg("--user").args(args).status();
    match run {
        Ok(s) if s.success() => Ok(()),
        Ok(s) => usage(format!("`systemctl --user {}` failed ({s})", args.join(" "))),
        Err(e) => usage(format!("cannot run systemctl: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn un_chemin_bizarre_reste_un_seul_mot() {
        let u = unit(Path::new("/a b/100%/$x/fouined")).unwrap();
        assert!(u.contains("ExecStart=\"/a b/100%%/$$x/fouined\"\n"), "{u}");
        assert!(!u.contains('@') && quoted(Path::new("/a\nExecStart=/bin/x")).is_err());
    }
}
