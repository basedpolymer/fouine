//! `fouine sources` : les notes d'autres applications, recopiées dans un dossier de Fouine.
use crate::{daemon, open_reader, open_writer, out, say, usage};
use clap::{Args, Subcommand};
use fouine_core::{Result, Settings, Store};
use fouine_index::sources::{self, Presence, Source};
use serde_json::json;
use std::process::exit;

#[derive(Args)]
#[command(args_conflicts_with_subcommands = true)]
pub struct SourcesArgs {
    #[command(subcommand)] command: Option<SourcesCommand>,
    /// JSON output (same as `fouine sources list --json`)
    #[arg(long)] json: bool,
}

#[derive(Subcommand)]
enum SourcesCommand {
    /// Every application source, whether it is installed and whether Fouine reads it
    List { /// JSON output
        #[arg(long)] json: bool },
    /// Read the notes of an application and index them (copies them into Fouine's folder)
    Enable { /// Source name: notes, bear or anki
        name: String },
    /// Stop indexing the notes of an application and delete the copies Fouine had made
    Disable { /// Source name: notes, bear or anki
        name: String },
    /// Copy the notes of the enabled applications again (the indexing pass does it too)
    Sync,
}

pub fn sources(a: SourcesArgs) -> Result<()> {
    match a.command {
        None => list(a.json),
        Some(SourcesCommand::List { json }) => list(json),
        Some(SourcesCommand::Enable { name }) => enable(&name),
        Some(SourcesCommand::Disable { name }) => disable(&name),
        Some(SourcesCommand::Sync) => sync(),
    }
}

fn named(name: &str) -> Result<Source> {
    Source::from_id(&name.to_lowercase()).map_or_else(|| usage(format!("unknown source: “{name}”. Valid names: {}",
        Source::ALL.map(Source::id).join(", "))), Ok)
}

fn fail(message: &str) -> ! {
    eprintln!("fouine: {message}");
    exit(1)
}

fn list(json: bool) -> Result<()> {
    let store = open_reader()?;
    let settings = Settings::load(Some(&store));
    let directory = sources::directory();
    let mut rows = vec![];
    for source in Source::ALL {
        let enabled = settings.bool(source.setting());
        let place = source.place();
        let presence = place.as_ref().map(|p| p.presence());
        let count = place.as_ref().map_or(0, |p| p.copied(&directory.join(source.label())));
        rows.push(json!({"id": source.id(), "name": source.name(), "enabled": enabled, "available": source.available(),
            "present": presence.is_some_and(|p| p != Presence::Absent), "access_denied": presence == Some(Presence::Denied),
            "notes": count, "store": place.as_ref().map(|p| p.store.display().to_string())}));
        if json { continue }
        let state = match presence {
            None => "not available on this system (a macOS application)",
            Some(Presence::Absent) => "not installed",
            Some(Presence::Ready) => "installed",
            Some(Presence::Denied) if cfg!(target_os = "macos") => "installed, access denied (Full Disk Access)",
            Some(Presence::Denied) => "installed, access denied",
        };
        say!("{}  {}", source.id(), source.name());
        say!("      enabled={}  {state}  {count} note(s) copied", if enabled { "yes" } else { "no" });
    }
    if json { out::json(&json!({"sources": rows})); }
    Ok(())
}

fn enable(name: &str) -> Result<()> {
    let source = named(name)?;
    let Some(place) = source.place() else { fail(&format!("{} Setting left unchanged.", sources::SourceError::Unavailable(source))) };
    match place.presence() {
        Presence::Absent => fail(&format!("{} Setting left unchanged.", sources::SourceError::Missing(source))),
        Presence::Denied => fail(&format!("{} Setting left unchanged.", sources::SourceError::Denied(source))),
        Presence::Ready => {}
    }
    let store = open_writer()?;
    store.set_setting(source.setting().key, "true")?;
    daemon::reload();
    say!("{}: enabled", source.name());
    perform(&store, &[place])
}

fn disable(name: &str) -> Result<()> {
    let source = named(name)?;
    let store = open_writer()?;
    store.set_setting(source.setting().key, "false")?;
    daemon::reload();
    let place = source.place().unwrap_or(sources::Place { source, store: Default::default(), scratch: std::env::temp_dir() });
    let entry = sources::disable(&store, &place, &sources::directory(), &mut |_| {});
    say!("{}: disabled, {} copied note(s) deleted", source.name(), entry.removed);
    if let Some(e) = entry.error { out::warn(&e); }
    Ok(())
}

fn sync() -> Result<()> {
    let store = open_writer()?;
    let places = sources::enabled(&Settings::load(Some(&store)));
    if places.is_empty() {
        say!("no application source enabled (see `fouine sources enable anki`)");
        return Ok(())
    }
    perform(&store, &places)
}

fn perform(store: &Store, places: &[sources::Place]) -> Result<()> {
    let report = sources::sync(store, places, &sources::directory(), &mut |_| {});
    for entry in &report { say!("{}", entry.summary()); }
    let errors: Vec<String> = report.into_iter().filter_map(|e| e.error).collect();
    if !errors.is_empty() { fail(&errors.join(" · ")) }
    say!("run `fouine index` to search them (fouined does it by itself when it runs).");
    Ok(())
}
