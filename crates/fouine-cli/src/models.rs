//! `fouine models` : la seule commande qui va sur le réseau, et seulement quand on l'écrit.
use crate::{expand, out, say};
use clap::{Args, Subcommand};
use fouine_core::{FouineError, Result, disk};
use fouine_engine::models::{self, ALL, Model};
use serde_json::json;

#[derive(Args)]
pub struct ModelsArgs { #[command(subcommand)] command: Option<ModelsCommand>, /// JSON output
    #[arg(long)] json: bool }

#[derive(Subcommand)]
enum ModelsCommand {
    /// The models Fouine can use, and which ones are there
    List { /// JSON output
           #[arg(long)] json: bool, /// Read the files again and compare their fingerprints
           #[arg(long)] verify: bool },
    /// Download a model (the only command that uses the network), or copy it from a folder
    Install { /// `ocr`, `speech` or `speech-small`
              name: String, /// Take the files in this folder, without any network access
              #[arg(long)] from: Option<String> },
    /// Delete the files of a model
    Remove { name: String },
}

pub fn models(a: ModelsArgs) -> Result<()> {
    match a.command.unwrap_or(ModelsCommand::List { json: false, verify: false }) {
        ModelsCommand::List { json, verify } => list(json || a.json, verify),
        ModelsCommand::Install { name, from } => install(models::find(&name)?, from.as_deref()),
        ModelsCommand::Remove { name } => {
            let freed = models::find(&name)?.remove(&models::dir())?;
            say!("{name} removed: {} MB freed", freed / 1_000_000);
            Ok(())
        }
    }
}

fn list(as_json: bool, verify: bool) -> Result<()> {
    let dir = models::dir();
    let state = |m: &Model| match (m.installed(&dir), verify) {
        (false, _) => "not installed",
        (true, true) if m.verify(&dir).is_err() => "damaged",
        _ => "installed",
    };
    if as_json {
        out::json(&json!({"folder": dir.to_string_lossy(), "models": ALL.iter().map(|m| json!({"name": m.name, "about": m.about, "state": state(m),
            "bytes": m.bytes(), "licence": m.licence, "source": m.source, "files": m.pieces.iter().map(|p| p.name).collect::<Vec<_>>()})).collect::<Vec<_>>()}));
        return Ok(())
    }
    say!("folder: {}", dir.display());
    for m in ALL { say!("  {:13} {:13} {:>5} MB  {}", m.name, state(m), m.bytes().div_ceil(1_000_000), m.about); }
    say!("(`fouine models install <name>` downloads one)");
    Ok(())
}

fn install(m: &Model, from: Option<&str>) -> Result<()> {
    let dir = models::dir();
    let near = dir.ancestors().find(|d| d.is_dir());
    if !m.installed(&dir) && let Some(free) = near.and_then(disk::free_bytes).filter(|f| *f < m.bytes() + (100 << 20)) {
        return Err(FouineError::Ocr(format!("not enough room in {}: {} free, {} needed", dir.display(), disk::human(free), disk::human(m.bytes()))));
    }
    say!("{} — licence {}, {}", m.about, m.licence, m.source);
    m.install(&dir, from.map(expand).as_deref(), &mut |line| say!("{line}"))?;
    say!("{} is ready in {}", m.name, dir.display());
    Ok(())
}
