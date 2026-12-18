//! QueryRefusalTests.swift : une requête refusée est une erreur d'OUTIL (la séance continue), et
//! un filtre inconnu nomme ce qui existe.
use crate::support::*;
use serde_json::{Value, json};

fn search(s: &mut fouine_mcp::Server, args: Value) -> Value {
    let r = raw_call(s, "fouine_search", args);
    assert!(r.get("error").is_none(), "un refus ne casse pas la séance JSON-RPC : {r}");
    r["result"].clone()
}
fn refused(r: &Value) -> bool { r["isError"] == true }

#[test]
fn uppercase_operator_is_a_tool_error_with_the_rule() {
    let b = Bench::new(Fixture::default());
    let mut s = b.server();
    for word in ["AND", "OR", "NOT"] {
        let r = search(&mut s, json!({"query": format!("azote {word} carbone")}));
        let m = refusal(&r);
        assert!(m.contains(&format!("“{word}” is a search operator")) && m.contains("-word") && !m.contains("SQLite"), "{m}");
    }
}

#[test]
fn other_query_refusals_are_tool_errors_too() {
    let b = Bench::new(Fixture::default());
    let mut s = b.server();
    for (q, expected) in [("spe*", "prefix too short"), ("-azote", "exclusion alone")] {
        let r = search(&mut s, json!({"query": q}));
        assert!(refusal(&r).contains(expected), "{q}: {}", refusal(&r));
    }
}

#[test]
fn unknown_folder_is_a_tool_error_naming_the_real_ones() {
    let b = Bench::new(Fixture { roots: vec!["Livres", "M2SU"], ..Default::default() });
    let mut s = b.server();
    let by_syntax = search(&mut s, json!({"query": "dossier:Cour electrolyse"}));
    assert!(refusal(&by_syntax).contains("unknown folder “Cour” — yours are: Livres, M2SU"), "{}", refusal(&by_syntax));
    assert!(refused(&search(&mut s, json!({"query": "electrolyse", "folder": "Cour"}))));
}

#[test]
fn folder_label_is_canonicalised_by_case() {
    let b = Bench::new(Fixture { roots: vec!["Livres"], ..Default::default() });
    let r = search(&mut b.server(), json!({"query": "dossier:livres electrolyse"}));
    assert!(!structured(&r)["hits"].as_array().unwrap().is_empty(), "le filtre doit porter sur « Livres »");
}

#[test]
fn without_roots_no_folder_is_refused() {
    let b = Bench::new(Fixture::default());
    assert!(!refused(&search(&mut b.server(), json!({"query": "dossier:Cour electrolyse"}))));
}

#[test]
fn lowercase_operators_search_normally() {
    let b = Bench::new(Fixture::default());
    assert!(!refused(&search(&mut b.server(), json!({"query": "or"}))));
}

#[test]
fn unknown_language_is_a_tool_error_naming_the_real_ones() {
    let b = Bench::new(Fixture { documents: 3, languages: vec!["fr", "en", "und"], ..Default::default() });
    let r = search(&mut b.server(), json!({"query": "electrolyse", "lang": "xx"}));
    assert!(refusal(&r).contains("unknown language “xx” — languages in this index: en, fr, und"), "{}", refusal(&r));
}

#[test]
fn a_known_language_passes_through() {
    let b = Bench::new(Fixture { documents: 3, languages: vec!["fr", "en", "und"], ..Default::default() });
    assert_eq!(structured(&search(&mut b.server(), json!({"query": "electrolyse", "lang": "en"})))["total_docs"], 1);
}

#[test]
fn without_any_language_no_filter_is_refused() {
    let b = Bench::new(Fixture::default());
    assert!(!refused(&search(&mut b.server(), json!({"query": "electrolyse", "lang": "xx"}))));
}

#[test]
fn unknown_document_ids_are_a_tool_error_pointing_at_the_right_tool() {
    let b = Bench::new(Fixture::default());
    let r = search(&mut b.server(), json!({"query": "electrolyse", "doc_ids": [1, 999_999]}));
    assert!(refusal(&r).contains("unknown document id(s): 999999") && refusal(&r).contains("fouine_list_documents"), "{}", refusal(&r));
}

#[test]
fn known_document_ids_pass_through() {
    let b = Bench::new(Fixture::default());
    assert!(!refused(&search(&mut b.server(), json!({"query": "electrolyse", "doc_ids": [1]}))));
}
