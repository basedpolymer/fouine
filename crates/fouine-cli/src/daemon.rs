//! `fouine daemon`, et ce que les autres commandes confient au démon quand il tourne.
use crate::{out, say, usage};
use clap::{Args, Subcommand};
use fouine_core::{FouineError, Result, paths};
use fouine_daemon::protocol::{Failure, Phase, Queued, Report, Request};
use fouine_daemon::{Client, Status, socket_path};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Command;

const UNIT: &str = include_str!("../../../Packaging/linux/fouined.service");
const NAME: &str = "fouined.service";

#[derive(Args)]
pub struct DaemonArgs { #[command(subcommand)] command: Option<DaemonCommand> }

#[derive(Subcommand)]
enum DaemonCommand {
    /// What fouined is doing
    Status { /// JSON output
             #[arg(long)] json: bool },
    /// Start fouined with your session (a systemd user service)
    Install { /// Show the service file and what would be run; change nothing
              #[arg(long)] print: bool },
    /// Stop fouined and remove the service; the index stays
    Uninstall,
    /// Stop the pass under way; what is left waits for the next one
    Stop,
    /// Read the scans and recordings that are waiting now, without waiting for the computer to be idle
    ReadScans { /// Go back to reading them when the computer is idle
                #[arg(long)] when_idle: bool },
}

pub fn client() -> Option<Client> { Client::connect(&paths::database()) }

/// Le message du démon tel quel, avec le code qu'il a choisi.
pub fn refused(f: Failure) -> ! {
    eprintln!("fouine: {}", f.message);
    std::process::exit(f.code)
}

pub fn daemon(a: DaemonArgs) -> Result<()> {
    match a.command.unwrap_or(DaemonCommand::Status { json: false }) {
        DaemonCommand::Status { json } => status(json),
        DaemonCommand::Install { print } => install(print),
        DaemonCommand::Uninstall => uninstall(),
        DaemonCommand::Stop => {
            let Some(mut c) = client() else { return usage("fouined is not running") };
            c.ask::<Value>(&Request::Stop).unwrap_or_else(|f| refused(f));
            say!("pass stopped");
            Ok(())
        }
        DaemonCommand::ReadScans { when_idle } => {
            let Some(mut c) = client() else { return usage("fouined is not running: `fouine ocr` reads them from this terminal") };
            c.ask::<Value>(&Request::ReadScans { now: !when_idle }).unwrap_or_else(|f| refused(f));
            say!("{}", if when_idle { "the scans wait for the computer to be idle again" } else { "the scans are being read now; `fouine daemon stop` stops" });
            Ok(())
        }
    }
}

fn phase(p: Phase) -> &'static str {
    match p {
        Phase::Starting => "starting up", Phase::Idle => "idle", Phase::Crawl => "walking the folders", Phase::Extract => "extracting text",
        Phase::Optimize => "optimizing the index", Phase::Ocr => "text recognition (OCR)", Phase::Waiting => "waiting", Phase::Stopped => "stopped",
    }
}

/// L'état du démon, s'il tourne et répond dans la demi-seconde.
pub fn state() -> Option<Status> { Client::probe(&paths::database())?.ask(&Request::Status).ok() }

pub fn line(s: &Status) -> String {
    let mut parts = vec![phase(s.phase).to_owned()];
    if !s.detail.is_empty() { parts.push(out::plain(&s.detail)); }
    if s.total > 0 { parts.push(format!("{}/{}{}", s.done, s.total, if s.phase == Phase::Ocr { " page(s)" } else { "" })); }
    parts.push(format!("pid {}", s.pid));
    parts.join(" · ")
}

fn status(as_json: bool) -> Result<()> {
    let state = state();
    let unit = unit_path().is_some_and(|p| p.is_file()) || packaged(None).is_some();
    if as_json {
        let running = state.is_some() || fouine_daemon::is_running(&paths::database());
        let mut v = json!({"running": running, "installed": unit});
        if running && state.is_none() { v["answering"] = false.into(); }
        if let Some(s) = &state { v["state"] = serde_json::to_value(s).expect("un état"); }
        out::json(&v);
        return Ok(());
    }
    let Some(s) = state else {
        if fouine_daemon::is_running(&paths::database()) { say!("fouined is running but does not answer (busy or stuck) — `systemctl --user restart fouined`"); }
        else { say!("fouined is not running{}", if unit { " (installed: `systemctl --user start fouined`)" } else { " — `fouine daemon install` starts it with your session" }); }
        return Ok(());
    };
    say!("fouined     {}", line(&s));
    say!("database    {}", s.database.display());
    if s.ocr_queue > 0 { say!("OCR queue   {} page(s)", s.ocr_queue); }
    say!("watching    {} folder(s){}", s.watch.folders, if s.watch.complete { "" } else { " — the system refuses more (fs.inotify.max_user_watches): regular passes make up for it" });
    match &s.names {
        Some(n) if n.entries > 0 => say!("names       {} · {} new since the last walk{}", n.entries, n.recent, if n.walking { " · walking again" } else { "" }),
        _ => say!("names       being listed"),
    }
    if let Some(r) = s.reports.last() {
        let d = r.documents;
        say!("last pass   extracted {} · pages {} · skipped {} · failed {}{}", d.extracted, d.pages, d.skipped, d.failed,
             r.error.as_ref().map(|e| format!(" — {}", e.message)).unwrap_or_default());
    }
    Ok(())
}

/// Confie une passe au démon et la raconte. `None` : il ne tourne pas, la commande s'en charge.
pub fn pass(request: &Request, mut show: impl FnMut(&Status)) -> Option<Report> {
    let mut c = client()?;
    let Queued { pass } = c.ask(request).unwrap_or_else(|f| refused(f));
    Some(c.follow(|s| {
        if s.pass == Some(pass) { show(&s); }
        s.reports.into_iter().find(|r| r.pass == pass)
    }).unwrap_or_else(|f| refused(f)))
}

/// Les réglages ont changé. Sans démon, rien à prévenir.
pub fn reload() { if let Some(mut c) = client() { let _ = c.ask::<Value>(&Request::Reload); } }

pub fn unit_path() -> Option<PathBuf> {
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

fn install(print: bool) -> Result<()> {
    let here = std::env::current_exe().and_then(|p| p.canonicalize()).map_err(|e| FouineError::Usage(format!("cannot find the fouine program: {e}")))?;
    let program = here.with_file_name("fouined");
    if !program.is_file() { return usage(format!("fouined is not next to fouine: {} is missing", program.display())) }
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
    let path = unit_path().ok_or_else(|| FouineError::Usage("XDG_CONFIG_HOME is not an absolute path".into()))?;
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

fn uninstall() -> Result<()> {
    let path = unit_path().filter(|p| p.is_file());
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
