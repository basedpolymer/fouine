//! ScopeTests.swift : `--folders` borne ce que le serveur sert, et ne trahit rien d'autre.
use crate::support::*;
use fouine_core::{DocState, PageSource, PageText};
use serde_json::{Value, json};

/// `per_folder` documents de deux pages dans chacune de trois racines réelles ; rend l'identifiant
/// du premier document de chaque dossier.
fn scoped(per_folder: usize) -> (Bench, Vec<(&'static str, i64)>) {
    let b = Bench::empty();
    let mut first = vec![];
    for label in ["Livres", "M2SU", "Personnel"] {
        b.root(label);
        let w = b.writer();
        for n in 1..=per_folder {
            let id = w.upsert_doc(&record(&format!("Users/essai/{label}/document-{n}.pdf"), label, 1_000 * n as i64, 2, DocState::Extracted, None)).unwrap();
            w.replace_pages(id, &[1, 2].map(|p| PageText { page: p, text: format!("electrolyse enthalpie page {p} de {label}"), source: PageSource::Native })).unwrap();
            if n == 1 { first.push((label, id)); }
        }
    }
    (b, first)
}

fn serve(b: &Bench, folders: &[&str]) -> fouine_mcp::Server { b.server_with(|o| o.folders = folders.iter().map(|f| f.to_string()).collect()) }
fn id_of(first: &[(&str, i64)], label: &str) -> i64 { first.iter().find(|f| f.0 == label).unwrap().1 }
fn labels(p: &Value) -> Vec<String> {
    let mut v: Vec<String> = p["roots"].as_array().unwrap().iter().map(|r| r["label"].as_str().unwrap().to_owned()).collect();
    v.sort();
    v
}

#[test]
fn status_only_lists_the_served_roots() {
    let (b, _) = scoped(2);
    assert_eq!(labels(structured(&call(&mut serve(&b, &["Livres", "M2SU"]), "fouine_status", json!({})))), ["Livres", "M2SU"]);
}

#[test]
fn status_publishes_the_scope() {
    let (b, _) = scoped(2);
    let whole = call(&mut serve(&b, &[]), "fouine_status", json!({}));
    assert!(structured(&whole).get("scope").is_none());
    assert_eq!(structured(&whole)["documents"], 6);
    let r = call(&mut serve(&b, &["Livres"]), "fouine_status", json!({}));
    let p = structured(&r);
    assert_eq!((&p["scope"], &p["documents"], &p["pages_indexed"]), (&json!({"folders": ["Livres"]}), &json!(2), &json!(12)));
    assert!(text(&r).contains("scope: only Livres"), "{}", text(&r));
}

#[test]
fn scope_labels_are_case_insensitive() {
    let (b, _) = scoped(1);
    assert_eq!(structured(&call(&mut serve(&b, &["livres"]), "fouine_status", json!({})))["scope"]["folders"], json!(["Livres"]));
}

#[test]
fn search_never_returns_a_page_from_outside_the_scope() {
    let (b, _) = scoped(2);
    let r = call(&mut serve(&b, &["Livres"]), "fouine_search", json!({"query": "electrolyse", "limit": 50}));
    assert!(!structured(&r)["hits"].as_array().unwrap().is_empty());
    let paths: Vec<_> = structured(&r)["documents"].as_object().unwrap().values().map(|d| d["path"].as_str().unwrap().to_owned()).collect();
    assert!(!paths.is_empty() && paths.iter().all(|p| p.contains("/Livres/")), "{paths:?}");
}

#[test]
fn an_out_of_scope_folder_is_refused_naming_only_the_served_roots() {
    let (b, _) = scoped(1);
    let m = refusal(&call(&mut serve(&b, &["Livres"]), "fouine_search", json!({"query": "electrolyse", "folder": "Personnel"}))).to_owned();
    assert!(m.contains("Personnel") && m.contains("Livres") && !m.contains("M2SU"), "{m}");
}

#[test]
fn an_out_of_scope_language_is_refused_naming_only_the_served_ones() {
    let (b, first) = scoped(1);
    let w = b.writer();
    w.set_doc_language(id_of(&first, "Livres"), Some("fr")).unwrap();
    w.set_doc_language(id_of(&first, "Personnel"), Some("de")).unwrap();
    let mut s = serve(&b, &["Livres"]);
    let m = refusal(&call(&mut s, "fouine_search", json!({"query": "electrolyse", "lang": "de"}))).to_owned();
    assert_eq!(m.split("languages in this index: ").nth(1), Some("fr"), "seules les langues du périmètre se nomment : {m}");
    assert!(!structured(&call(&mut s, "fouine_search", json!({"query": "electrolyse", "lang": "fr"})))["hits"].as_array().unwrap().is_empty());
}

#[test]
fn reading_an_out_of_scope_document_is_the_same_refusal_as_an_unknown_one() {
    let (b, first) = scoped(1);
    let mut s = serve(&b, &["Livres"]);
    let hidden = id_of(&first, "Personnel");
    let out = call(&mut s, "fouine_read_page", json!({"doc_id": hidden, "page": 1}));
    let missing = call(&mut s, "fouine_read_page", json!({"doc_id": 9_999, "page": 1}));
    assert_eq!(refusal(&out).replace(&hidden.to_string(), "N"), refusal(&missing).replace("9999", "N"));
}

#[test]
fn list_documents_only_shows_the_scope_and_counts_it() {
    let (b, _) = scoped(2);
    let r = call(&mut serve(&b, &["Livres", "M2SU"]), "fouine_list_documents", json!({"limit": 50}));
    let paths: Vec<_> = structured(&r)["documents"].as_array().unwrap().iter().map(|d| d["path"].as_str().unwrap().to_owned()).collect();
    assert_eq!(paths.len(), 4);
    assert!(paths.iter().all(|p| p.contains("/Livres/") || p.contains("/M2SU/")), "{paths:?}");
    assert_eq!(structured(&r)["total"], 4);
}

#[test]
fn pagination_across_several_served_roots_loses_no_line() {
    let (b, _) = scoped(3);
    let mut s = serve(&b, &["Livres", "M2SU"]);
    let (mut seen, mut args) = (vec![], json!({"limit": 2}));
    for _ in 0..3 {
        let r = call(&mut s, "fouine_list_documents", args.clone());
        seen.extend(structured(&r)["documents"].as_array().unwrap().iter().map(|d| d["path"].as_str().unwrap().to_owned()));
        let Some(next) = structured(&r)["next_cursor"].as_str() else { break };
        args = json!({"limit": 2, "cursor": next});
    }
    let mut sorted = seen.clone();
    sorted.sort();
    sorted.dedup();
    assert_eq!((seen.len(), &sorted), (6, &seen), "l'ordre `path` est total, aucune ligne doublée");
    assert!(!seen.iter().any(|p| p.contains("/Personnel/")));
}

#[test]
fn an_unknown_scope_refuses_every_tool_without_killing_the_server() {
    let (b, _) = scoped(1);
    let mut s = serve(&b, &["Livre"]);
    for tool in ["fouine_status", "fouine_list_documents"] {
        let m = refusal(&call(&mut s, tool, json!({}))).to_owned();
        assert!(m.contains("Livre") && m.contains("Livres"), "{tool}: {m}");
    }
    assert!(ask(&mut s, r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#).get("error").is_none());
    assert_eq!(fouine_mcp::scope_refusal(&b.db(), &["Livre".into()]).unwrap(), "unknown folder “Livre” — yours are: Livres, M2SU, Personnel");
    assert_eq!(fouine_mcp::scope_refusal(&b.db(), &["m2su".into()]), None);
    assert_eq!(fouine_mcp::scope_refusal(&b.dir.path().join("absente.db"), &["X".into()]), None, "rien à contredire");
}

#[test]
fn the_scope_is_written_into_the_client_arguments() {
    use fouine_mcp::clients::server_args;
    assert_eq!(server_args(&[], false, false), ["mcp", "--stdio"]);
    assert_eq!(server_args(&["Livres".into(), "M2SU".into()], false, false), ["mcp", "--stdio", "--folders", "Livres,M2SU"]);
}

#[test]
fn an_existing_scope_is_read_back_and_kept() {
    use fouine_mcp::clients::folders_in_args;
    let args = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert_eq!(folders_in_args(&args(&["mcp", "--stdio", "--folders", "Livres, M2SU"])), Some(vec!["Livres".into(), "M2SU".into()]));
    assert_eq!(folders_in_args(&args(&["mcp", "--stdio"])), None);
    assert_eq!(folders_in_args(&args(&["mcp", "--folders"])), None);
}
