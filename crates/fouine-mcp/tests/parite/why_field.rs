//! WhyFieldTests.swift : `why` ne paraît que lorsque la page n'est pas une réponse exacte, et un
//! extrait ne prouve jamais l'absence d'un mot.
use crate::support::*;
use fouine_core::SearchResults;
use fouine_core::query::advice::{FUZZY_FALLBACK, QUORUM, VERY_COMMON_WORD, notes};
use fouine_core::query::explain::{Evidence, explain, words_of};
use serde_json::json;

#[test]
fn why_is_an_object_when_the_snippet_carries_the_words() {
    let w = explain(&words_of("electrolyse"), "«electrolyse» enthalpie page 1", 0, Evidence::Snippet).unwrap();
    assert_eq!(w.json(false), json!({"kind": "exact", "terms_found": ["electrolyse"]}));
}

#[test]
fn the_snippet_never_claims_a_word_is_missing() {
    let w = explain(&words_of("electrolyse enthalpie"), "…«electrolyse» du sel fondu…", 0, Evidence::Snippet).unwrap();
    assert_eq!(w.json(false), json!({"kind": "exact", "terms_found": ["electrolyse", "enthalpie"]}));
    assert!(w.json(false).get("terms_missing").is_none());
}

#[test]
fn why_is_absent_when_there_is_nothing_to_say() {
    assert_eq!(explain(&words_of("catalyseur"), "…suite du paragraphe…", 1, Evidence::Snippet), None);
}

#[test]
fn an_exact_hit_carries_no_why() {
    // Bout à bout : une page exacte n'a pas de `why`, une page du quorum dit « partial ».
    let b = Bench::new(Fixture { page_chars: 200, ..Default::default() });
    let r = call(&mut b.server(), "fouine_search", json!({"query": "electrolyse", "limit": 3}));
    assert!(structured(&r)["hits"].as_array().unwrap().iter().all(|h| h.get("why").is_none()));
    let q = call(&mut b.server(), "fouine_search", json!({"query": "electrolyse enthalpie chimique introuvable", "limit": 3}));
    assert_eq!(structured(&q)["hits"][0]["why"]["kind"], "partial");
    assert!(text(&q).contains("[partial]"), "{}", text(&q));
}

#[test]
fn notes_cumulate() {
    let all = notes(&SearchResults { totals_approximate: true, quorum: true, fuzzy_fallback: true, ..Default::default() });
    assert_eq!(all.len(), 3);
    for n in [VERY_COMMON_WORD, QUORUM, FUZZY_FALLBACK] { assert!(all.contains(&n), "{n}"); }
    assert_eq!(all.join(" · ").split(" · ").count(), 3);
}
