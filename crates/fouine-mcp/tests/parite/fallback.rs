//! FallbackTests.swift : une recherche élargie ou bornée le dit dans `note`, une recherche ordinaire
//! n'en porte aucune.
use crate::support::*;
use fouine_core::SearchResults;
use fouine_core::query::advice::{QUORUM, VERY_COMMON_WORD, notes};
use serde_json::json;

#[test]
fn very_common_word_note_is_added_and_never_replaces_another() {
    let with = |totals_approximate, quorum| notes(&SearchResults { totals_approximate, quorum, ..Default::default() }).join(" · ");
    assert_eq!(with(false, false), "");
    assert_eq!(VERY_COMMON_WORD, "very common word — add a second word to narrow the search");
    assert_eq!(with(true, false), VERY_COMMON_WORD);
    // Deux limites du même résultat : les deux se disent, dans l'ordre du cœur (la commande dit le même).
    assert_eq!(with(true, true), "very common word — add a second word to narrow the search · \
                                  Few pages carry every word — also showing pages that carry most of them.");
    assert_eq!(with(false, true), QUORUM);
}

#[test]
fn an_ordinary_search_carries_no_note() {
    let b = Bench::new(Fixture::default());
    let r = call(&mut b.server(), "fouine_search", json!({"query": "electrolyse"}));
    let p = structured(&r);
    assert!(p.get("totals_approximate").is_none() && p.get("note").is_none(), "{p}");
}
