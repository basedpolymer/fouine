//! Les phrases qui accompagnent un résultat élargi ou borné.
pub const VERY_COMMON_WORD: &str = "very common word — add a second word to narrow the search";
pub const FUZZY_FALLBACK: &str = "No exact match — showing close spellings from every document.";
pub const FUZZY_EXPANDED: &str =
    "some results carry a close spelling of your word, not the word itself — see why.found";
pub const QUORUM: &str = "Few pages carry every word — also showing pages that carry most of them.";

/// Celles qui valent pour ces résultats, dans l'ordre d'affichage.
pub fn notes(r: &super::SearchResults) -> Vec<&'static str> {
    [(r.totals_approximate, VERY_COMMON_WORD), (r.fuzzy_fallback, FUZZY_FALLBACK),
     (r.fuzzy_expanded() && !r.fuzzy_fallback, FUZZY_EXPANDED), (r.quorum, QUORUM)]
        .into_iter().filter(|n| n.0).map(|n| n.1).collect()
}
