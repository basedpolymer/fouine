//! NameChannelTests.swift : les noms de fichiers répondent à côté des pages.
use crate::support::*;
use fouine_core::query::advice::FUZZY_FALLBACK;
use serde_json::json;

#[test]
fn the_name_channel_answers_beside_the_pages() {
    let b = Bench::new(Fixture { pages: 1, ..Default::default() });
    let r = call(&mut b.server(), "fouine_search", json!({"query": "document-1"}));
    let p = structured(&r);
    assert_eq!(p["name_matches"], json!([1]));
    assert_eq!(p["documents"]["1"]["path"], "Users/essai/Livres/document-1.pdf");
    assert!(p.get("fuzzy_fallback").is_none());
    assert!(text(&r).contains("file names that match:"), "{}", text(&r));
}

#[test]
fn the_key_is_absent_when_no_name_answers() {
    let b = Bench::new(Fixture::default());
    assert!(structured(&call(&mut b.server(), "fouine_search", json!({"query": "electrolyse"}))).get("name_matches").is_none());
}

#[test]
fn the_fuzzy_fallback_is_announced_in_the_note() {
    let b = Bench::new(Fixture { documents: 1, pages: 1, ..Default::default() });
    b.writer().warm_vocabulary().unwrap();
    let r = call(&mut b.server(), "fouine_search", json!({"query": "electrolyze"}));
    let p = structured(&r);
    assert_eq!(p["fuzzy_fallback"], true, "{p}");
    assert_eq!(p["hits"].as_array().unwrap().len(), 1);
    assert_eq!(p["hits"][0]["fuzzy_distance"], 1);
    assert!(p["note"].as_str().unwrap().contains(FUZZY_FALLBACK), "{p}");
}

#[test]
fn the_other_language_is_searched_and_said() {
    let b = Bench::new(Fixture { documents: 1, pages: 1, ..Default::default() });
    let mut s = b.server();
    let r = call(&mut s, "fouine_search", json!({"query": "electrolysis"}));
    let p = structured(&r);
    assert_eq!(p["also_searched"], json!([{"typed": "electrolysis", "also": ["électrolyse"]}]), "{p}");
    assert_eq!(p["hits"][0]["why"], json!({"kind": "translated", "typed": "electrolysis", "found": "électrolyse"}));
    assert!(text(&r).contains("also searched: électrolyse") && text(&r).contains("[translated: électrolyse]"), "{}", text(&r));
    for args in [json!({"query": "electrolysis", "bilingual": false, "fuzzy": "off"}), json!({"query": "\"electrolysis\""})] {
        assert!(structured(&call(&mut s, "fouine_search", args)).get("also_searched").is_none());
    }
}
