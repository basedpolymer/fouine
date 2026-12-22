//! `HitExplanationTests.swift` : « pourquoi ce résultat », fonction pure. Quels mots sont cités,
//! lesquels ne le sont jamais, et quand se taire.
use crate::query::{advice, explain::*};
use serde_json::json;

fn explain_text(query: &str, text: &str, fuzzy_distance: u32) -> Option<Explanation> {
    explain(&words_of(query), text, fuzzy_distance, Evidence::WholePage)
}
fn say(query: &str, text: &str) -> Option<Explanation> { explain_text(query, text, 0) }
fn exact(t: &[&str]) -> Option<Explanation> { Some(Explanation::Exact { terms: t.iter().map(|s| s.to_string()).collect() }) }

#[test]
fn all_words_present() {
    assert_eq!(say("cinetique chimie", "La cinetique de la chimie des surfaces."), exact(&["cinetique", "chimie"]));
}

#[test]
fn some_words_missing() {
    assert_eq!(say("energie libre", "L'energie d'activation de la reaction."),
               Some(Explanation::Partial { found: vec!["energie".into()], missing: vec!["libre".into()] }));
}

#[test]
fn a_linking_word_is_never_missing() {
    assert_eq!(say("la viscosite d'un polymere", "Viscosite, polymere : 12 Pa.s"), exact(&["viscosite", "polymere"]));
    assert_eq!(say("vitamine D", "La vitamine C."), Some(Explanation::Partial { found: vec!["vitamine".into()], missing: vec!["D".into()] }));
}

#[test]
fn a_word_carried_by_the_file_name_is_not_missing() {
    let say = |q: &str, name: &str| say(q, "L'enthalpie d'une reaction.").unwrap().with_name(name);
    assert_eq!(Some(say("atkins enthalpie", "Livres/Atkins - Chimie physique.pdf")), exact(&["enthalpie"]));
    assert_eq!(Some(say("polymere enthalpie", "Livres/Polymeres/chap3.pdf")), exact(&["enthalpie"]));
    assert_eq!(say("atkins enthalpie libre", "Livres/Atkins.pdf"), Explanation::Partial { found: vec!["enthalpie".into()], missing: vec!["libre".into()] });
}

#[test]
fn close_spelling() {
    assert_eq!(explain_text("converslon", "Taux de conversion mesure.", 1),
               Some(Explanation::Fuzzy { typed: "converslon".into(), found: "conversion".into(), distance: 1 }));
}

#[test]
fn accents_and_case_are_folded_like_the_tokenizer() {
    assert_eq!(say("énergie", "Bilan d'energie du systeme."), exact(&["énergie"]));
    assert_eq!(say("energie", "Bilan d'Énergie du systeme."), exact(&["energie"]));
}

#[test]
fn the_word_is_cited_as_typed() { assert_eq!(say("Énergie", "energie totale"), exact(&["Énergie"])); }

#[test]
fn word_boundaries() {
    assert_eq!(say("or", "Il sort du corps, d'abord."), None);
    assert_eq!(say("or", "L'or et le platine."), exact(&["or"]));
}

#[test]
fn apostrophe_splits_tokens_like_fts5() { assert_eq!(say("enthalpie", "L'enthalpie libre."), exact(&["enthalpie"])); }

#[test]
fn phrase_needs_contiguous_tokens() {
    assert_eq!(say("\"gaz parfait\"", "Le gaz parfait monoatomique."), exact(&["gaz parfait"]));
    assert_eq!(say("\"gaz parfait\"", "Ce gaz est un fluide parfait."), None);
}

#[test]
fn prefix_matches_the_start_of_a_token() {
    assert_eq!(say("spectro*", "La spectroscopie infrarouge."), exact(&["spectro"]));
    assert_eq!(say("spectro*", "Analyse par diffraction."), None);
}

#[test]
fn excluded_term_is_never_listed() {
    assert_eq!(say("azote -biologie", "L'azote et la biologie des sols."), exact(&["azote"]));
    assert!(!words_of("azote -biologie").iter().any(|w| w.text == "biologie"));
}

#[test]
fn near_members_are_listed() {
    assert_eq!(say("pres:5 azote reduction", "La reduction de l'azote atmospherique."), exact(&["azote", "reduction"]));
}

#[test]
fn empty_query_says_nothing() {
    assert!(words_of("").is_empty());
    assert_eq!(say("", "Un texte quelconque."), None);
    assert_eq!(explain(&[], "Un texte quelconque.", 0, Evidence::WholePage), None);
}

#[test]
fn no_word_found_and_no_semantic_channel_says_nothing() { assert_eq!(say("polymere", "…suite du paragraphe…"), None); }

#[test]
fn repeated_word_is_cited_once() { assert_eq!(say("azote azote", "L'azote liquide."), exact(&["azote"])); }

#[test]
fn short_words_never_get_a_close_spelling() { assert_eq!(explain_text("sord", "Il sort de la piece.", 1), None); }

#[test]
fn close_spelling_keeps_the_nearest_word_of_the_page() {
    match explain_text("catalyseur", "Le calalyseur et le cotolyseur du reacteur.", 2) {
        Some(Explanation::Fuzzy { found, distance, .. }) => assert_eq!((found.as_str(), distance), ("calalyseur", 1)),
        other => panic!("cas attendu : fuzzy, reçu {other:?}"),
    }
}

#[test]
fn exact_word_wins_over_a_fuzzy_variant_on_the_same_page() {
    assert_eq!(explain_text("catalyseur", "Le catalyseur et le calalyseur.", 1), exact(&["catalyseur"]));
}

#[test]
fn an_excerpt_never_claims_a_word_is_missing() {
    assert_eq!(explain(&words_of("cinetique reticulation"), "…taux de «reticulation» du reseau…", 0, Evidence::Snippet),
               exact(&["cinetique", "reticulation"]));
}

#[test]
fn the_whole_page_can_still_say_a_word_is_missing() {
    assert_eq!(explain(&words_of("cinetique reticulation"), "Taux de reticulation du reseau.", 0, Evidence::WholePage),
               Some(Explanation::Partial { found: vec!["reticulation".into()], missing: vec!["cinetique".into()] }));
}

#[test]
fn an_excerpt_says_nothing_when_the_match_was_approximate_and_unnamable() {
    assert_eq!(explain(&words_of("catalyseur"), "…suite du paragraphe…", 1, Evidence::Snippet), None);
}

#[test]
fn json_shape() {
    let e = Explanation::Exact { terms: vec!["azote".into()] }.json(false);
    assert_eq!(e, json!({"kind": "exact", "terms_found": ["azote"]}));
    let p = Explanation::Partial { found: vec!["a".into()], missing: vec!["b".into()] }.json(false);
    assert_eq!((&p["kind"], &p["terms_missing"]), (&json!("partial"), &json!(["b"])));
    let f = Explanation::Fuzzy { typed: "converslon".into(), found: "conversion".into(), distance: 1 }.json(false);
    assert_eq!(f, json!({"kind": "fuzzy", "typed": "converslon", "found": "conversion", "distance": 1}));
}

#[test]
fn the_advice_has_no_jargon_and_no_number() {
    for a in [advice::QUORUM, advice::FUZZY_FALLBACK, advice::FUZZY_EXPANDED] {
        assert!(!a.is_empty() && !a.chars().any(|c| c.is_numeric()), "{a}");
        for jargon in ["bm25", "fts5", "index", "rowid", "quorum"] { assert!(!a.to_lowercase().contains(jargon), "{a} : {jargon}"); }
    }
}
