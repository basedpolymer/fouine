//! PaginationTests.swift : parcourir par curseur sans perte ni doublon.
use crate::support::*;
use serde_json::{Value, json};
use std::collections::HashSet;

fn next(p: &Value) -> Option<String> { p["next_cursor"].as_str().map(str::to_owned) }

#[test]
fn walking_one_hundred_and_thirty_seven_hits_ten_by_ten() {
    let b = Bench::new(Fixture { documents: 137, pages: 1, ..Default::default() });
    let mut s = b.server();
    let (mut seen, mut cursor, mut rounds) = (vec![], None::<String>, 0);
    while rounds < 100 {
        rounds += 1;
        let mut args = json!({"query": "electrolyse", "limit": 10});
        if let Some(c) = &cursor { args["cursor"] = c.as_str().into(); }
        let r = call(&mut s, "fouine_search", args);
        let p = structured(&r);
        seen.extend(p["hits"].as_array().unwrap().iter().map(|h| format!("{}:{}", h["doc_id"], h["page"])));
        assert!(p.get("has_more").is_none());
        match next(p) { Some(c) => cursor = Some(c), None => break }
    }
    assert_eq!(seen.len(), 137, "137 pages portent le terme");
    assert_eq!(seen.iter().collect::<HashSet<_>>().len(), 137, "un doublon veut dire un décalage qui recule");
    assert_eq!(rounds, 14, "137 par pages de 10 = 14 appels, le dernier de 7");
}

#[test]
fn walking_the_document_list() {
    let b = Bench::new(Fixture { documents: 37, pages: 1, ..Default::default() });
    let mut s = b.server();
    let (mut seen, mut args) = (vec![], json!({"limit": 5}));
    for _ in 0..20 {
        let r = call(&mut s, "fouine_list_documents", args.clone());
        assert_eq!(structured(&r)["total"], 37, "le total ne dépend pas de la page");
        seen.extend(structured(&r)["documents"].as_array().unwrap().iter().map(|d| d["doc_id"].as_i64().unwrap()));
        let Some(c) = next(structured(&r)) else { break };
        args = json!({"limit": 5, "cursor": c});
    }
    assert_eq!((seen.len(), seen.iter().collect::<HashSet<_>>().len()), (37, 37), "aucun document rendu deux fois");
}

#[test]
fn a_cursor_does_not_cross_from_one_tool_to_another() {
    let b = Bench::new(Fixture { documents: 4, pages: 4, ..Default::default() });
    let mut s = b.server();
    let c = next(structured(&call(&mut s, "fouine_search", json!({"query": "electrolyse", "limit": 2})))).unwrap();
    let e = raw_call(&mut s, "fouine_list_documents", json!({"limit": 2, "cursor": c}));
    assert_eq!((e["error"]["code"].as_i64(), e["error"]["data"]["reason"].as_str()), (Some(-32602), Some("cursor does not match these arguments")));
}

#[test]
fn changing_a_filter_mid_walk_is_refused() {
    let b = Bench::new(Fixture { pages: 8, ..Default::default() });
    let mut s = b.server();
    let c = next(structured(&call(&mut s, "fouine_search", json!({"query": "electrolyse", "limit": 3})))).unwrap();
    let e = raw_call(&mut s, "fouine_search", json!({"query": "electrolyse", "limit": 3, "folder": "Livres", "cursor": c}));
    assert_eq!(e["error"]["code"], -32602);
}

#[test]
fn omitting_an_argument_with_a_default_still_paginates() {
    let b = Bench::new(Fixture { pages: 8, ..Default::default() });
    let mut s = b.server();
    let c = next(structured(&call(&mut s, "fouine_search", json!({"query": "electrolyse"})))).unwrap();
    let r = call(&mut s, "fouine_search", json!({"query": "electrolyse", "cursor": c}));
    assert_eq!(structured(&r)["hits"].as_array().unwrap().len(), 6, "16 pages, 10 rendues, 6 restantes");
    // Écrire un défaut tel quel ne change pas l'empreinte non plus.
    let same = call(&mut s, "fouine_search", json!({"query": "electrolyse", "fuzzy": "auto", "marks": "guillemets", "cursor": c}));
    assert_eq!(structured(&same)["hits"].as_array().unwrap().len(), 6);
}
