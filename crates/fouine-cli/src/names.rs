//! `fouine names` : trouver un fichier de la machine par son nom.
use crate::{daemon, out, say, usage};
use clap::Args;
use fouine_core::{FouineError, Result, Store, paths, query::dates};
use fouine_daemon::Request;
use fouine_names::{Names, answer, path_for};
use serde_json::Value;
use std::path::Path;
use std::time::Instant;

#[derive(Args)]
pub struct NamesArgs {
    /// Words of the name, in any order; a word may also come from a parent folder
    query: Option<String>,
    /// Files returned
    #[arg(long, default_value_t = 20, value_parser = clap::value_parser!(u64).range(1..=1000))] limit: u64,
    /// List the names of this computer again (done on its own while fouined runs)
    #[arg(long)] update: bool,
    /// JSON output, for programs
    #[arg(long)] json: bool,
}

/// Reparcourt la machine ; rend le nombre de noms. `stop` l'interrompt.
pub fn update(stop: &(dyn Fn() -> bool + Sync)) -> Result<usize> {
    let file = path_for(&paths::database());
    let (names, report) = Names::walk(usize::MAX, stop)?;
    names.save(&file)?;
    Ok(report.entries)
}

pub fn names(a: NamesArgs) -> Result<()> {
    if a.update {
        if daemon::state().is_some() { return usage("fouined is running: it keeps the names up to date on its own") }
        // Le fichier vit à côté de l'index : sans index, il n'a pas de place.
        Store::open_read_only(&paths::database())?;
        let start = Instant::now();
        let n = update(&|| false)?;
        if !a.json { say!("{n} names listed in {:.1} s", start.elapsed().as_secs_f64()); }
        if a.query.is_none() { return Ok(()) }
    }
    let Some(query) = a.query else { return usage("which name? `fouine names facture 2025`, or `fouine names --update`") };
    let found = find(&query, a.limit as usize)?;
    if a.json { out::json(&found); return Ok(()) }
    for f in found["files"].as_array().into_iter().flatten() { say!("{}", line(f)); }
    let n = found["files"].as_array().map_or(0, Vec::len);
    let sign = if n == 0 { crate::signe::Signe::Rien } else { crate::signe::Signe::Trouve };
    say!("{}", sign.line(out::ink(), &format!("{n} of {} names ({:.0} ms)", found["entries"], found["elapsed_ms"].as_f64().unwrap_or(0.0))));
    Ok(())
}

pub fn line(f: &Value) -> String {
    let path = f["path"].as_str().unwrap_or_default();
    let close = if f["approximate"] == true { " [close spelling]" } else { "" };
    format!("{}{}  {}{close}", out::link(Path::new(path), &out::plain(path)), if f["is_dir"] == true { "/" } else { "" }, f["modified"].as_str().unwrap_or_default())
}

/// Le démon d'abord : il connaît les fichiers apparus depuis le parcours.
fn find(query: &str, limit: usize) -> Result<Value> {
    if let Some(mut c) = daemon::client() && let Ok(v) = c.ask(&Request::Names { query: query.into(), limit }) { return Ok(v) }
    let names = open()?;
    let start = Instant::now();
    let found = names.search(query, limit);
    Ok(answer(&names, &found, start.elapsed()))
}

fn open() -> Result<Names> {
    Names::open(&path_for(&paths::database())).ok_or_else(|| FouineError::Database(
        "the names of this computer are not listed yet — run `fouine names --update`, or let fouined do it (`fouine daemon install`)".into()))
}

/// Les fichiers qu'une recherche dans les pages ne rend pas. Aucun index des noms : aucun.
pub fn elsewhere(store: &Store, query: &str, limit: usize) -> Value {
    let from_daemon = daemon::client().and_then(|mut c| c.ask::<Value>(&Request::Search { query: query.into(), limit: 1, offset: 0, names: limit }).ok());
    if let Some(mut v) = from_daemon { return v["files"].take() }
    open().map_or_else(|_| Value::Array(vec![]), |n| answer(&n, &n.elsewhere(store, query, limit), Default::default())["files"].take())
}

/// Le jour d'aujourd'hui moins celui du parcours, pour `fouine status`.
pub fn state() -> Option<(usize, String)> {
    let n = Names::open(&path_for(&paths::database()))?;
    Some((n.len(), dates::day(n.built_at() as f64)))
}
