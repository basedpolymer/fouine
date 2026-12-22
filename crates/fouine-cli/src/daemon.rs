//! `fouine daemon`, et ce que les autres commandes confient au démon quand il tourne.
use crate::{out, say, service, usage};
use clap::{Args, Subcommand};
use fouine_core::{Result, paths};
use fouine_daemon::protocol::{Failure, Phase, Queued, Report, Request};
use fouine_daemon::{Client, Status};
use serde_json::{Value, json};

#[derive(Args)]
pub struct DaemonArgs { #[command(subcommand)] command: Option<DaemonCommand> }

#[derive(Subcommand)]
enum DaemonCommand {
    /// What fouined is doing
    Status { /// JSON output
             #[arg(long)] json: bool },
    /// Start fouined with your session (a systemd user service, or a launchd agent on a Mac)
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
        DaemonCommand::Install { print } => service::install(print),
        DaemonCommand::Uninstall => service::uninstall(),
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
    let unit = service::installed();
    if as_json {
        let running = state.is_some() || fouine_daemon::is_running(&paths::database());
        let mut v = json!({"running": running, "installed": unit});
        if running && state.is_none() { v["answering"] = false.into(); }
        if let Some(s) = &state { v["state"] = serde_json::to_value(s).expect("un état"); }
        out::json(&v);
        return Ok(());
    }
    let Some(s) = state else {
        if fouine_daemon::is_running(&paths::database()) { say!("fouined is running but does not answer (busy or stuck) — `{}`", service::RESTART); }
        else { say!("fouined is not running{}", if unit { format!(" (installed: `{}`)", service::START) } else { " — `fouine daemon install` starts it with your session".into() }); }
        return Ok(());
    };
    say!("fouined     {}", line(&s));
    say!("database    {}", s.database.display());
    if s.ocr_queue > 0 { say!("OCR queue   {} page(s)", s.ocr_queue); }
    say!("watching    {} folder(s){}", s.watch.folders,
         if s.watch.complete { String::new() } else { format!(" — {}: regular passes make up for it", fouine_daemon::PARTLY_WATCHED) });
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
