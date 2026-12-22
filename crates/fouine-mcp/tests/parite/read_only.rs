//! ReadOnlyTests.swift : le serveur ne change rien sur le disque, ne prend jamais le verrou
//! d'écriture, et refuse un index d'un autre schéma sans couper la poignée de main.
use crate::support::*;
use fouine_core::{LockRole, Store};
use serde_json::{Value, json};
use std::path::Path;
use std::time::Duration;

fn stamp(p: &Path) -> Option<(Vec<u8>, std::time::SystemTime)> { Some((std::fs::read(p).ok()?, std::fs::metadata(p).ok()?.modified().ok()?)) }

/// Deux cents appels après une première série : ni le .db ni le -wal ne bougent.
fn unchanged_after(b: &Bench, calls: &[(&str, Value)]) {
    let mut s = b.server_with(|o| o.ttl = quick());
    for (tool, args) in calls { raw_call(&mut s, tool, args.clone()); }
    let wal = b.dir.path().join("fouine.db-wal");
    let (db, w) = (std::fs::read(b.db()).unwrap(), stamp(&wal));
    for i in 0..200 {
        let (tool, args) = &calls[i % calls.len()];
        let r = raw_call(&mut s, tool, args.clone());
        assert!(r.get("error").is_none(), "appel {i} en erreur : {r}");
    }
    assert!(std::fs::read(b.db()).unwrap() == db, "le .db a changé");
    assert_eq!(stamp(&wal), w, "le -wal a changé");
}

#[test]
fn two_hundred_calls_change_nothing_on_disk() {
    unchanged_after(&Bench::new(Fixture::default()), &[("fouine_status", json!({"include_agent": false}))]);
}

#[test]
fn two_hundred_calls_across_all_tools_change_nothing_on_disk() {
    let b = Bench::new(Fixture { documents: 5, pages: 8, page_chars: 900, failed: 2, skipped: 1, ..Default::default() });
    unchanged_after(&b, &[
        ("fouine_status", json!({"include_agent": false})),
        ("fouine_search", json!({"query": "electrolyse", "limit": 5})),
        ("fouine_search", json!({"query": "chimique", "folder": "Livres", "snippet_words": 48})),
        ("fouine_read_page", json!({"doc_id": 1, "page": 3, "context_pages": 2})),
        ("fouine_read_page", json!({"doc_id": 2, "page": 1, "max_chars": 400, "offset": 200})),
        ("fouine_table_of_contents", json!({"doc_id": 1})),
        ("fouine_read_pages", json!({"doc_id": 1, "first_page": 2})),
        ("fouine_list_documents", json!({"state": "any", "limit": 100})),
        ("fouine_list_documents", json!({"state": "failed"})),
    ]);
}

#[test]
fn every_write_fails_on_a_read_only_store() {
    let b = Bench::new(Fixture::default());
    let store = Store::open_read_only(&b.db()).unwrap();
    assert!(store.write_setting("mcp.test", "1").is_err());
    assert!(store.set_root_enabled(1, false).is_err());
    assert!(!store.settings_rows().unwrap().contains_key("mcp.test"));
}

#[test]
fn opening_a_missing_database_creates_nothing() {
    let b = Bench::empty();
    let r = call(&mut b.server(), "fouine_status", json!({}));
    assert!(refusal(&r).contains("no Fouine index"), "{r}");
    assert!(!b.db().exists(), "aucun fichier ne doit être créé");
}

#[test]
fn a_different_schema_is_refused_at_open() {
    let b = Bench::new(Fixture::default());
    b.bump_schema(fouine_core::schema::VERSION + 1);
    assert!(refusal(&call(&mut b.server(), "fouine_status", json!({}))).contains("written by a newer version — update the fouine binary"));
}

#[test]
fn a_schema_change_under_the_running_server_fails_tools_but_not_handshake() {
    let b = Bench::new(Fixture::default());
    let mut s = b.server_with(|o| o.ttl = quick());
    assert!(raw_call(&mut s, "fouine_status", json!({"include_agent": false})).get("error").is_none());
    b.bump_schema(fouine_core::schema::VERSION + 3);
    let r = raw_call(&mut s, "fouine_status", json!({"include_agent": false}));
    assert!(r.get("error").is_none(), "un désaccord de schéma est une erreur d'OUTIL");
    assert!(r["result"].get("structuredContent").is_none(), "une erreur n'a pas de structuredContent");
    assert_eq!(refusal(&r["result"]), "this Fouine index was written by a newer version — update the fouine binary");
    assert!(ask(&mut s, r#"{"jsonrpc":"2.0","id":3,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{}}}"#).get("result").is_some());
    assert!(ask(&mut s, r#"{"jsonrpc":"2.0","id":4,"method":"tools/list"}"#)["result"]["tools"].is_array());
}

#[test]
fn the_catalogue_exposes_no_writing_tool() {
    let b = Bench::new(Fixture::default());
    let tools = ask(&mut b.server(), r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#)["result"]["tools"].clone();
    let names: Vec<_> = tools.as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap().to_owned()).collect();
    assert_eq!(names, ["fouine_search", "fouine_read_page", "fouine_table_of_contents", "fouine_read_pages", "fouine_list_documents", "fouine_status"]);
}

#[test]
fn the_server_never_takes_the_write_lock() {
    let b = Bench::new(Fixture::default());
    let mut s = b.server();
    for _ in 0..5 { call(&mut s, "fouine_status", json!({"include_agent": false})); }
    b.writer().write_lock_timeout(LockRole::Cli, Duration::ZERO).unwrap();
}

#[test]
fn status_reads_and_names_the_holder_while_another_process_writes() {
    let b = Bench::new(Fixture::default());
    let mut s = b.server();
    let w = b.writer();
    let guard = w.write_lock(LockRole::Daemon).unwrap();
    let r = call(&mut s, "fouine_status", json!({"include_agent": false}));
    let p = structured(&r);
    assert_eq!(p["pages_indexed"], 6, "une lecture ne bute jamais sur le verrou");
    assert_eq!((p["write_lock"]["role"].as_str(), p["write_lock"]["pid"].as_i64()), (Some("agent"), Some(std::process::id() as i64)));
    assert!(p["write_lock"]["since"].is_string() && text(&r).contains("being written by agent"));
    drop(guard);
    assert!(structured(&call(&mut s, "fouine_status", json!({"include_agent": false}))).get("write_lock").is_none(), "libre : la clé disparaît");
}
