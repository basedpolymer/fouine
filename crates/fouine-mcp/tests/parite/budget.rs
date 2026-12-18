//! BudgetTests.swift : aucune réponse ne dépasse le plafond, mesuré sur la ligne JSON-RPC entière.
use crate::support::*;
use fouine_mcp::budget::RESPONSE_CHARACTERS;
use serde_json::{Value, json};

/// La charge utile structurée et la taille de la ligne : ce qui entre dans la fenêtre du modèle.
fn payload(s: &mut fouine_mcp::Server, tool: &str, args: Value) -> (Value, usize) {
    let (r, size) = on_the_wire(s, tool, args);
    assert!(r.get("error").is_none(), "{r}");
    (r["result"]["structuredContent"].clone(), size)
}

#[test]
fn the_largest_legitimate_search_fits_on_the_wire() {
    let b = Bench::new(Fixture { documents: 10, pages: 10, page_chars: 3_000, ..Default::default() });
    let (json, size) = payload(&mut b.server(), "fouine_search", json!({"query": "electrolyse", "limit": 50, "snippet_words": 64}));
    assert!(size <= RESPONSE_CHARACTERS, "réponse de {size} caractères");
    assert_eq!(json["hits"].as_array().unwrap().len(), 50);
}

#[test]
fn the_largest_document_listing_fits_on_the_wire_and_says_if_it_was_shortened() {
    let b = Bench::new(Fixture { documents: 200, pages: 1, ..Default::default() });
    // Les liens en plus : ils allongent chaque entrée.
    for links in [false, true] {
        let (json, size) = payload(&mut b.server_with(|o| o.links = links), "fouine_list_documents", json!({"state": "any", "limit": 200}));
        assert!(size <= RESPONSE_CHARACTERS, "réponse de {size} caractères");
        if json["documents"].as_array().unwrap().len() < 200 {
            assert_eq!(json["truncated"], true, "raccourcie sans le dire");
            assert!(json["next_cursor"].is_string(), "raccourcie sans curseur");
        }
    }
}

#[test]
fn a_huge_page_with_context_is_shortened_and_says_so() {
    let b = Bench::new(Fixture { documents: 1, pages: 5, page_chars: 45_000, ..Default::default() });
    let mut s = b.server();
    let (json, size) = payload(&mut s, "fouine_read_page", json!({"doc_id": 1, "page": 3, "max_chars": 40_000, "context_pages": 2}));
    assert!(size <= RESPONSE_CHARACTERS, "réponse de {size} caractères");
    assert_eq!(json["truncated"], true, "raccourcie sans le dire");
    assert!(json["text"].as_str().unwrap().chars().count() > 1_000);
    assert!(!json["context"].as_array().unwrap().is_empty(), "les extraits se raccourcissent avant que des pages tombent");
    // Et le texte le dit aussi.
    let r = call(&mut s, "fouine_read_page", json!({"doc_id": 1, "page": 3, "max_chars": 40_000, "context_pages": 2}));
    assert!(text(&r).ends_with("(shortened to fit the size limit)"));
}

#[test]
fn excerpts_are_sacrificed_before_hits() {
    let b = Bench::new(Fixture { documents: 5, pages: 10, page_chars: 5_000, ..Default::default() });
    let (json, _) = payload(&mut b.server(), "fouine_read_page", json!({"doc_id": 1, "page": 5, "max_chars": 40_000, "context_pages": 2}));
    assert_eq!(json["context"].as_array().unwrap().len(), 4, "les quatre pages de contexte survivent, raccourcies");
}

#[test]
fn no_tool_ever_exceeds_the_ceiling() {
    let b = Bench::new(Fixture { documents: 20, pages: 20, page_chars: 6_000, failed: 5, skipped: 5, ..Default::default() });
    let mut s = b.server();
    for (tool, args) in [("fouine_status", json!({"include_agent": false})),
                         ("fouine_search", json!({"query": "electrolyse", "limit": 50, "snippet_words": 64})),
                         ("fouine_read_page", json!({"doc_id": 1, "page": 10, "max_chars": 40_000, "context_pages": 2})),
                         ("fouine_list_documents", json!({"state": "any", "limit": 200}))] {
        // `on_the_wire` relit la ligne : elle reste du JSON complet.
        let (_, size) = payload(&mut s, tool, args);
        assert!(size <= RESPONSE_CHARACTERS, "{tool} rend {size} caractères");
    }
}

#[test]
fn truncated_is_absent_when_nothing_was_cut() {
    let b = Bench::new(Fixture::default());
    let (json, _) = payload(&mut b.server(), "fouine_search", json!({"query": "electrolyse"}));
    assert!(json.get("truncated").is_none());
}
