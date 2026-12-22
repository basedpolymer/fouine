//! Le serveur MCP de Fouine : l'index servi à un assistant (Claude Code, Cursor, Codex,
//! Antigravity…), en lecture seule, sur l'entrée et la sortie standard. Contrat : docs/mcp.md.
//!
//! `protocol` et `wire` ne savent rien de Fouine ; le reste branche l'index sur les outils.
//! `clients` écrit la configuration des clients (`fouine mcp install`).
pub mod budget;
mod chapters;
pub mod clients;
mod index;
mod pages;
mod picture;
pub mod protocol;
mod search;
mod server;
mod status;
pub mod tools;
pub mod wire;

pub use index::describe;
pub use server::{Options, Server, run};

use serde_json::{Map, Value};

/// Les arguments sont déjà validés et complétés par les défauts du schéma.
fn int(a: &Map<String, Value>, key: &str, fallback: i64) -> i64 { a.get(key).and_then(protocol::integer).unwrap_or(fallback) }

/// Une chaîne blanche vaut une absence.
fn string<'a>(a: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    a.get(key).and_then(Value::as_str).filter(|s| !s.trim().is_empty())
}

/// `--folders A,B --folders C` : virgules dépliées, blancs retirés. Les deux formes circulent
/// dans les configurations de clients.
pub fn folder_labels(raw: &[String]) -> Vec<String> {
    raw.iter().flat_map(|f| f.split(',')).map(str::trim).filter(|f| !f.is_empty()).map(str::to_owned).collect()
}

/// `None` si ces étiquettes nomment des racines, ou si l'index n'est pas lisible maintenant :
/// on ne refuse que ce qu'on peut contredire, et ce contrôle n'ouvre rien en écriture.
pub fn scope_refusal(database: &std::path::Path, folders: &[String]) -> Option<String> {
    if folders.is_empty() { return None }
    let index = index::Index::new(database.into(), std::time::Duration::ZERO, folders.to_vec());
    index.store().ok()?;
    index.scope_refusal()
}
