//! `QuorumTests.swift` : l'expression relâchée, les requêtes qui restent strictes, et le quorum
//! qui ne s'allume que sous le seuil.
use super::*;
use crate::query::{explain::{self, Evidence, Explanation}, parser::quorum_fts, search::quorum_expression};

fn quorum(terms: &[&str]) -> Option<String> { quorum_fts(&terms.iter().map(|t| t.to_string()).collect::<Vec<_>>()) }
fn groups(e: &str) -> Vec<&str> { e.split(" OR ").collect() }

#[test]
fn three_words_ask_for_two_of_them() {
    assert_eq!(quorum(&["chaleur", "degagee", "reaction"]).unwrap(),
               "(chaleur AND degagee) OR (chaleur AND reaction) OR (degagee AND reaction)");
}

#[test]
fn four_words_ask_for_three_of_them() {
    let e = quorum(&["mesurer", "chaleur", "degagee", "reaction"]).unwrap();
    assert_eq!(groups(&e).len(), 4);
    assert_eq!(e, "(mesurer AND chaleur AND degagee) OR (mesurer AND chaleur AND reaction) OR \
                   (mesurer AND degagee AND reaction) OR (chaleur AND degagee AND reaction)");
}

#[test]
fn five_words_give_ten_groups() {
    let words = ["mesurer", "chaleur", "degagee", "reaction", "enthalpie"];
    let e = quorum(&[&["comment"][..], &words].concat()).unwrap();
    assert_eq!(groups(&e).len(), 10);
    assert!(!e.contains("comment"));
    for w in words { assert_eq!(groups(&e).iter().filter(|g| g.contains(w)).count(), 6, "{w}"); }
}

#[test]
fn short_words_are_never_required() {
    let e = quorum(&["comment", "mesurer", "la", "chaleur", "degagee", "par", "une", "reaction", "enthalpie"]).unwrap();
    for filler in [" la ", " par ", " une "] { assert!(!e.contains(filler), "{filler}"); }
    assert_eq!(groups(&e).len(), 10);
}

#[test]
fn fewer_than_three_long_words_have_no_quorum() {
    assert_eq!(quorum(&["energie", "libre"]), None);
    assert_eq!(quorum(&["le", "gaz", "parfait"]), None);
}

#[test]
fn more_than_six_long_words_keep_the_longest_six() {
    let six = ["alpha", "beta", "gamma", "delta", "epsilon", "zeta"];
    assert_eq!(groups(&quorum(&six).unwrap()).len(), 15);
    let e = quorum(&[&six[..], &["theta"]].concat()).unwrap();
    assert_eq!(groups(&e).len(), 15);
    assert!(!e.contains("zeta"));
    for w in ["alpha", "beta", "gamma", "delta", "epsilon", "theta"] { assert!(e.contains(w), "{w}"); }
}

#[test]
fn stopwords_are_never_required() {
    let e = quorum(&["distribution", "des", "temps", "sejour", "dans", "reacteur", "reel"]).unwrap();
    assert!(!e.contains("dans"));
    for w in ["distribution", "temps", "sejour", "reacteur"] { assert!(e.contains(w), "{w}"); }
    assert!(!quorum(&["réacteur", "être", "distribution", "séjour"]).unwrap().contains("être"));
    assert_eq!(quorum(&["cette", "avec", "pour", "sans"]), None);
}

#[test]
fn special_characters_are_escaped() {
    assert!(quorum(&["alpha-beta", "gamma", "delta"]).unwrap().contains("\"alpha-beta\""));
}

fn eligible(input: &str, strict_pages: i64, arm: bool) -> Option<String> {
    quorum_expression(&SearchQuery { quorum: arm, ..q(input) }, strict_pages)
}

#[test]
fn disarmed_by_default() {
    assert_eq!(eligible("chaleur degagee reaction", 0, false), None);
    assert!(eligible("chaleur degagee reaction", 0, true).is_some());
}

#[test]
fn enough_strict_pages_means_no_quorum() {
    assert_eq!(eligible("chaleur degagee reaction", schema::QUORUM_TRIGGER, true), None);
    assert!(eligible("chaleur degagee reaction", schema::QUORUM_TRIGGER - 1, true).is_some());
}

#[test]
fn explicit_queries_stay_strict() {
    for input in ["\"chaleur degagee\" reaction mesurer", "chaleur degagee spectro*", "pres:5 chaleur degagee reaction",
                  "chaleur degagee"] {
        assert_eq!(eligible(input, 0, true), None, "{input}");
    }
}

#[test]
fn exclusion_stays_strict() { assert_eq!(eligible("chaleur degagee reaction -biologie", 0, true), None); }

#[test]
fn filtered_queries_get_the_quorum_too() {
    for input in ["ext:pdf chaleur degagee reaction", "dossier:Livres chaleur degagee reaction",
                  "chaleur degagee reaction -ext:md"] {
        assert!(eligible(input, 0, true).is_some(), "{input}");
    }
    assert!(quorum_expression(&SearchQuery { in_doc_ids: vec![1], ..q("chaleur degagee reaction") }, 0).is_some());
    let dated = SearchQuery { modified_after: Some(1_600_000_000.0), langs: vec!["fr".into()], ..q("chaleur degagee reaction") };
    assert!(quorum_expression(&dated, 0).is_some());
}

#[test]
fn name_filter_and_source_filter_stay_strict() {
    assert_eq!(eligible("nom:rapport chaleur degagee reaction", 0, true), None);
    let scanned = SearchQuery { sources: vec![PageSource::Ocr], ..q("chaleur degagee reaction") };
    assert_eq!(quorum_expression(&scanned, 0), None);
}

#[test]
fn the_filtered_natural_question_returns_pages() {
    let db = db();
    let livre = add(&db, "Users/a/Livres/genie.pdf");
    let ailleurs = add_doc(&db, "Users/a/Cours/notes.pdf", "pdf", "Cours", 1_700_000_000.0, None);
    set_pages(&db, livre, &[(1, "le temps de sejour dans un reacteur parfaitement agite")]);
    set_pages(&db, ailleurs, &[(1, "le temps de sejour dans un reacteur piston")]);
    let question = "distribution des temps de sejour dans un reacteur reel";
    assert_eq!(db.search(&SearchQuery { quorum: false, ..q(question) }).unwrap().total_pages, 0);
    let filtered = find(&db, &format!("dossier:Livres {question}"));
    assert_eq!(docs_of(&filtered), [livre]);
    assert!(filtered.quorum);
    assert_eq!(find(&db, question).total_docs, 2);
}

#[test]
fn why_never_claims_exact_on_a_quorum_hit() {
    let words = explain::words_of("distribution temps sejour reacteur");
    let extract = "le temps de sejour dans un reacteur agite";
    let quorum = explain::explain(&words, extract, 0, Evidence::QuorumSnippet).unwrap();
    let Explanation::Partial { found, missing } = &quorum else { panic!("attendu partial, reçu {quorum:?}") };
    assert_eq!(found, &["temps", "sejour", "reacteur"]);
    assert!(missing.is_empty());
    assert_eq!(quorum.json(false).get("terms_missing"), None);
    assert_eq!(quorum.json(false)["kind"], "partial");
    let exact = explain::explain(&words, extract, 0, Evidence::Snippet).unwrap();
    assert_eq!(exact.json(false)["kind"], "exact");
}

/// Un sommaire descend à la fin de la première tranche et y reste : la fenêtre du quorum grandit
/// d'une tranche à l'autre, il ne doit ni revenir dans la suivante ni en chasser une page.
#[test]
fn les_tranches_du_quorum_ne_repetent_ni_ne_perdent_de_page() {
    let db = testing::db();
    let toc = (1..=20).map(|i| format!("chaleur degagee chapitre {i} ............ {}", i * 7)).collect::<Vec<_>>().join("\n");
    assert!(crate::query::toc::is_table_of_contents(&toc));
    let mut pages = vec![toc.clone(), toc];
    pages.extend((0..30).map(|i| format!("chaleur degagee {}", "essai mesure ".repeat(i + 3))));
    db.doc("cours.pdf", &pages.iter().map(String::as_str).collect::<Vec<_>>());
    let at = |offset, limit| db.search(&SearchQuery { offset, limit, ..q("chaleur degagee reaction") }).unwrap();
    let first = at(0, 10);
    assert!(first.quorum && first.total_pages == 32, "{} {}", first.quorum, first.total_pages);
    let mut seen: Vec<u32> = (0..4).flat_map(|n| at(n * 10, 10).hits).map(|h| h.page).collect();
    assert_eq!(seen.len(), 32);
    seen.sort_unstable();
    seen.dedup();
    assert_eq!(seen.len(), 32);
}
