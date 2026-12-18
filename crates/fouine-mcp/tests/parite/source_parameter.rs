//! SourceParameterTests.swift : `source` filtre les pages par provenance.
use crate::support::*;
use serde_json::{Value, json};
use std::collections::HashSet;

fn mixed() -> Bench {
    let b = Bench::new(Fixture::default());
    rusqlite::Connection::open(b.db()).unwrap().execute("UPDATE page_src SET src = 2 WHERE doc_id = 1 AND page = 2", []).unwrap();
    b
}

fn keys(b: &Bench, source: Option<&str>) -> HashSet<String> {
    let mut args = json!({"query": "electrolyse", "limit": 20});
    if let Some(s) = source { args["source"] = s.into(); }
    structured(&call(&mut b.server(), "fouine_search", args))["hits"].as_array().unwrap().iter()
        .map(|h: &Value| format!("{}/{}", h["doc_id"], h["page"])).collect()
}

#[test]
fn ocr_ne_rend_que_la_page_scannee() { assert_eq!(keys(&mixed(), Some("ocr")), HashSet::from(["1/2".to_owned()])); }

#[test]
fn native_ecarte_la_page_scannee() {
    let b = mixed();
    let natives = keys(&b, Some("native"));
    assert!(!natives.contains("1/2"));
    assert_eq!(natives.len(), keys(&b, None).len() - 1, "les deux provenances partitionnent le jeu");
}

#[test]
fn une_valeur_hors_enumeration_est_refusee() {
    let r = raw_call(&mut mixed().server(), "fouine_search", json!({"query": "electrolyse", "source": "scanned"}));
    assert!(r.get("error").is_some(), "{r}");
}
