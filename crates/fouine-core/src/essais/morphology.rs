//! `MorphologyTests.swift` : singulier et pluriel à la requête, et ce que la réécriture ne
//! touche pas.
use crate::query::explain::{self, Evidence, Explanation, QueryWord, WordKind};
use crate::query::morphology::*;

fn set(v: Vec<String>) -> Vec<String> { let mut v = v; v.sort(); v }
fn among(word: &str, words: &[&str]) -> Vec<String> { variants_among(word, words) }

#[test]
fn singular_gets_its_plural() {
    assert_eq!(variants("polymere"), ["polymeres"]);
    assert_eq!(variants("acide"), ["acides"]);
    assert_eq!(variants("liaison"), ["liaisons"]);
    assert_eq!(set(variants("metal")), ["metals", "metaux"]);
    assert_eq!(set(variants("reseau")), ["reseaus", "reseaux"]);
    assert_eq!(set(variants("energy")), ["energies", "energys"]);
    assert_eq!(variants("process"), ["processes"]);
}

#[test]
fn plural_gets_its_singular() {
    assert_eq!(variants("polymeres"), ["polymere"]);
    assert_eq!(variants("liaisons"), ["liaison"]);
    assert_eq!(variants("phases"), ["phase"]);
    assert_eq!(variants("acides"), ["acide"]);
    assert!(variants("metaux").contains(&"metal".into()));
    assert!(variants("energies").contains(&"energy".into()));
    assert!(variants("energies").contains(&"energie".into()));
    assert!(variants("processes").contains(&"process".into()));
}

#[test]
fn short_french_words_ending_in_s_are_left_alone() {
    for w in ["temps", "corps", "cours", "fonds", "mois", "fois", "pays", "sens", "bras"] {
        assert!(variants(w).is_empty(), "{w}");
    }
}

#[test]
fn five_letter_plurals_find_their_singular() {
    for (plural, singular) in [("bases", "base"), ("ondes", "onde"), ("types", "type"), ("zones", "zone"),
                               ("pages", "page"), ("atoms", "atom")] {
        assert_eq!(variants(plural), [singular]);
    }
    assert!(variants("lois").is_empty());
    assert!(variants("ions").is_empty());
}

#[test]
fn french_plurals_in_x_get_no_phantom_es() {
    assert_eq!(variants("metaux"), ["metal", "metau"]);
    for w in ["deux", "prix", "taux"] { assert!(variants(w).is_empty(), "{w}"); }
    assert_eq!(variants("flux"), ["fluxes"]);
    assert_eq!(variants("complex"), ["complexes"]);
    assert_eq!(variants("cheveux"), ["cheveu"]);
    assert_eq!(variants("milieux"), ["milieu"]);
    assert_eq!(variants("index"), ["indexes"]);
}

#[test]
fn a_form_shared_by_two_typed_words_goes_to_neither() {
    assert_eq!(among("entropy", &["entropy", "entropie"]), ["entropys"]);
    assert!(among("entropie", &["entropy", "entropie"]).is_empty());
    assert!(among("energie", &["energy", "energie"]).is_empty());
    assert_eq!(among("theory", &["theory", "theorie"]), ["theorys"]);
}

#[test]
fn a_typed_word_is_never_a_variant_of_another_typed_word() {
    assert!(among("polymere", &["polymere", "polymeres"]).is_empty());
    assert!(among("polymeres", &["polymere", "polymeres"]).is_empty());
    assert_eq!(forms_among("polymere", &["polymere", "polymeres"]), ["polymere"]);
}

#[test]
fn unrelated_words_keep_all_their_forms() {
    assert_eq!(set(among("metal", &["metal", "reseau"])), ["metals", "metaux"]);
    assert_eq!(among("acide", &["acide", "Acide"]), ["acides"]);
    assert_eq!(among("acide", &[]), ["acides"]);
}

#[test]
fn expansions_drop_shared_forms_and_the_store_rewrites_accordingly() {
    assert_eq!(expansions("entropy AND entropie"), Expansions::from([("entropy".into(), vec!["entropys".into()])]));
    assert!(expansions("polymere AND polymeres").is_empty());
    assert_eq!(effective("polymere AND polymeres", true), "polymere AND polymeres");
    assert_eq!(effective("energie AND energy", true), "energie AND (\"energy\" OR \"energys\")");
}

#[test]
fn too_short_or_non_alphabetic_words_have_no_form() {
    for w in ["gaz", "ion", "h2o", "", "   "] { assert!(variants(w).is_empty(), "{w:?}"); }
}

#[test]
fn forms_are_folded_and_start_with_the_typed_word() {
    let none: &[&str] = &[];
    assert_eq!(forms_among("Polymères", none), ["polymeres", "polymere"]);
    assert_eq!(forms_among("Énergie", none), ["energie", "energies"]);
    assert_eq!(forms_among("gaz", none), ["gaz"]);
}

#[test]
fn bare_words_skip_phrases_prefixes_near_and_operators() {
    let fts = "polymere AND \"gaz parfait\" AND spectro* AND NEAR(azote reduction, 5) AND Acide";
    assert_eq!(bare_words(fts), ["polymere", "Acide"]);
}

#[test]
fn expansions_are_keyed_in_lowercase_and_only_for_words_with_forms() {
    let table = expansions("Polymere AND gaz AND acide");
    assert_eq!(table["polymere"], ["polymeres"]);
    assert_eq!(table["acide"], ["acides"]);
    assert!(!table.contains_key("gaz"));
    assert!(!table.contains_key("Polymere"));
}

#[test]
fn effective_fts_rewrites_bare_words_only() {
    let fts = "polymere AND \"gaz parfait\" AND spectro* AND NEAR(azote reduction, 5)";
    assert_eq!(effective(fts, true),
               "(\"polymere\" OR \"polymeres\") AND \"gaz parfait\" AND spectro* AND NEAR(azote reduction, 5)");
    assert_eq!(effective(fts, false), fts);
}

#[test]
fn a_word_used_both_bare_and_as_prefix_keeps_the_prefix_intact() {
    assert_eq!(effective("spectro AND spectro*", true), "(\"spectro\" OR \"spectros\") AND spectro*");
}

#[test]
fn query_word_carries_its_variants_and_the_explanation_accepts_them() {
    let word = explain::words_of("polymere");
    assert_eq!(word, [QueryWord { text: "polymere".into(), kind: WordKind::Word, variants: vec!["polymeres".into()] }]);
    assert!(explain::words_of("\"gaz parfait\"")[0].variants.is_empty());
    assert!(explain::words_of("spectro*")[0].variants.is_empty());
    assert_eq!(explain::explain(&word, "Les polymères sont de longues chaînes.", 0, Evidence::WholePage),
               Some(Explanation::Exact { terms: vec!["polymere".into()] }));
    assert_eq!(explain::explain(&word, "Rien à voir ici.", 0, Evidence::WholePage), None);
}

#[test]
fn words_of_a_query_follow_the_engine() {
    let shared = explain::words_of("entropy entropie");
    assert_eq!(shared.iter().map(|w| w.text.as_str()).collect::<Vec<_>>(), ["entropy", "entropie"]);
    assert_eq!(shared.iter().map(|w| w.variants.clone()).collect::<Vec<_>>(), [vec!["entropys".to_string()], vec![]]);
    let near = explain::words_of("pres:3 azote reduction");
    assert_eq!(near.iter().map(|w| w.text.as_str()).collect::<Vec<_>>(), ["azote", "reduction"]);
    assert!(near.iter().all(|w| w.variants.is_empty()));
    assert_eq!(explain::words_of("polymere")[0].variants, ["polymeres"]);
}
