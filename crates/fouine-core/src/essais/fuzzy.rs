//! `FuzzyTests.swift` : distance bornée, sondes du vocabulaire, pages reconnues bruitées,
//! pénalité des variantes, mode `auto`, budget de l'expansion.
use super::*;
use crate::query::{fuzzy, relevance_percentages};
use std::time::Instant;

fn d(a: &str, b: &str) -> Option<usize> {
    fuzzy::distance(&a.chars().collect::<Vec<_>>(), &b.chars().collect::<Vec<_>>(), 2)
}
fn expand(db: &Store, term: &str, cap: usize) -> Vec<(usize, String)> {
    db.read(|c| fuzzy::expand(c, term, cap, 2)).unwrap()
}
fn distance_of(found: &[(usize, String)], term: &str) -> Option<usize> { found.iter().find(|f| f.1 == term).map(|f| f.0) }
fn fz(input: &str, mode: FuzzyMode, scope: FuzzyScope) -> SearchQuery { SearchQuery { fuzzy: mode, fuzzy_scope: scope, ..q(input) } }
fn on(input: &str) -> SearchQuery { fz(input, FuzzyMode::On, FuzzyScope::OcrOnly) }

/// Une page native et une page reconnue qui portent toutes deux « conversion ».
fn mixed_corpus(db: &Store) -> (i64, i64) {
    let native = add(db, "Users/alice/Livres/natif.pdf");
    set_pages(db, native, &[(1, "le taux de conversion est defini par le rapport des debits")]);
    let ocr = add_doc(db, "Users/alice/Cours/scan.pdf", "pdf", "Cours", 1_700_000_000.0, None);
    db.complete_ocr(ocr, 1, &ocr_page("Connaissant le taux de conversion et le temps de passage du reacteur", 0.9)).unwrap();
    db.warm_vocabulary().unwrap();
    (native, ocr)
}

fn seeded_vocabulary(db: &Store) {
    let doc = add(db, "Users/alice/Livres/vocabulaire.pdf");
    set_pages(db, doc, &[(1, "enthalpie enthalpies enthalpique enthalpy conversion conversions\n\
        application applications volume volumes equilibre equilibres\n\
        mayer bayer layer gibbs azote polymere polymeres polymer")]);
    db.warm_vocabulary().unwrap();
}

#[test]
fn distance_ceiling_depends_on_scope() {
    assert_eq!(fuzzy::max_distance("Kenvue", FuzzyScope::OcrOnly), 2);
    assert_eq!(fuzzy::max_distance("Kenvue", FuzzyScope::All), 1);
    assert_eq!(fuzzy::max_distance("polymere", FuzzyScope::All), 1);
    assert_eq!(fuzzy::max_distance("enthalpie", FuzzyScope::All), 2);
    assert_eq!(fuzzy::max_distance("Villeurbane", FuzzyScope::All), 2);
}

#[test]
fn fuzzy_expanded_is_true_outside_any_fallback() {
    let db = db();
    mixed_corpus(&db);
    let widened = db.search(&on("converslon")).unwrap();
    assert!(widened.total_pages > 0 && widened.fuzzy_expanded() && !widened.fuzzy_fallback);
    let exact = find(&db, "conversion");
    assert!(exact.total_pages > 0 && !exact.fuzzy_expanded());
}

#[test]
fn levenshtein_with_early_abandon() {
    assert_eq!(d("conversion", "conversion"), Some(0));
    assert_eq!(d("conversion", "converslon"), Some(1));
    assert_eq!(d("equilibre", "lequilibre"), Some(1));
    assert_eq!(d("volume", "volue"), Some(1));
    assert_eq!(d("enthalpie", "estholpie"), Some(2));
    assert_eq!(d("application", "applicabian"), Some(2));
    assert_eq!(d("relation", "retorion"), None);
    assert_eq!(d("joule", "jarla"), None);
    assert_eq!(d("mayer", "bayer"), Some(1));
}

#[test]
fn probes_are_two_disjoint_covering_halves() {
    for term in ["volume", "polymer", "polymere", "conversion", "applicabian", "lequilibre", "estholpie", "chromatographie"] {
        let (prefix, suffix) = fuzzy::halves(term);
        assert_eq!(format!("{prefix}{suffix}"), term);
        assert!(suffix.chars().count() >= 3, "{term}");
        assert!(prefix.chars().count() >= suffix.chars().count(), "{term}");
    }
    assert_eq!(fuzzy::halves("enthalpie").1, "lpie");
    assert_eq!(fuzzy::halves("estholpie").0, "estho");
}

#[test]
fn range_upper_bound_bumps_the_last_scalar() {
    assert_eq!(fuzzy::after("poly").as_deref(), Some("polz"));
    assert_eq!(fuzzy::after("entha").as_deref(), Some("enthb"));
    assert_eq!(fuzzy::after("a").as_deref(), Some("b"));
}

#[test]
fn spec_recall_cases_survive_the_new_probes() {
    let db = db();
    seeded_vocabulary(&db);
    assert_eq!(distance_of(&expand(&db, "estholpie", 20), "enthalpie"), Some(2));
    assert_eq!(distance_of(&expand(&db, "volute", 20), "volume"), Some(1));
    assert_eq!(distance_of(&expand(&db, "lequilibre", 20), "equilibre"), Some(1));
}

#[test]
fn short_terms_are_never_expanded() {
    let db = db();
    seeded_vocabulary(&db);
    for short in ["mayer", "gibbs", "azote"] { assert_eq!(expand(&db, short, 20), [(0, short.to_string())]); }
}

#[test]
fn six_letter_terms_are_expanded() {
    let db = db();
    seeded_vocabulary(&db);
    let found = expand(&db, "enthalpie", 20);
    assert_eq!(found[0], (0, "enthalpie".to_string()));
    assert!(found.iter().any(|f| f.1 == "enthalpies"));
    assert!(found.iter().all(|f| f.0 <= 2));
    let distances: Vec<usize> = found.iter().map(|f| f.0).collect();
    assert_eq!(distances, sorted(&distances));
}

#[test]
fn substitution_in_the_middle_is_found() {
    let db = db();
    seeded_vocabulary(&db);
    assert_eq!(distance_of(&expand(&db, "converslon", 20), "conversion"), Some(1));
}

#[test]
fn warm_is_idempotent() {
    let db = db();
    seeded_vocabulary(&db);
    let first = ints(&db, "SELECT count(*) FROM vocab_tri")[0];
    db.warm_vocabulary().unwrap();
    assert_eq!(ints(&db, "SELECT count(*) FROM vocab_tri")[0], first);
    assert!(first > 0);
}

#[test]
fn fuzzy_on_finds_the_noisy_ocr_page_with_distance_one() {
    let db = db();
    let (_, ocr) = mixed_corpus(&db);
    assert_eq!(find(&db, "converslon").total_pages, 0);
    let r = db.search(&on("converslon")).unwrap();
    assert_eq!(r.total_pages, 1);
    let h = &r.hits[0];
    assert_eq!((h.doc_id, h.fuzzy_distance, h.source), (ocr, 1, PageSource::Ocr));
    assert!(!h.snippet.is_empty());
}

#[test]
fn fuzzy_scope_ocr_only_leaves_native_pages_alone() {
    let db = db();
    let (native, ocr) = mixed_corpus(&db);
    assert_eq!(docs_of(&db.search(&on("converslon")).unwrap()), [ocr]);
    let everywhere = db.search(&fz("converslon", FuzzyMode::On, FuzzyScope::All)).unwrap();
    assert_eq!(sorted(&docs_of(&everywhere)), sorted(&[native, ocr]));
}

#[test]
fn exact_matches_come_first_and_pages_are_never_duplicated() {
    let db = db();
    let doc = add_doc(&db, "Users/alice/Cours/ocr.pdf", "pdf", "Cours", 1_700_000_000.0, None);
    db.complete_ocr(doc, 1, &ocr_page("le polymere et les polymrre forment une chaine macromoleculaire", 0.9)).unwrap();
    db.complete_ocr(doc, 2, &ocr_page("les polymrre thermodurcissables et leur reticulation chimique", 0.9)).unwrap();
    db.warm_vocabulary().unwrap();
    let r = db.search(&on("polymere")).unwrap();
    assert_eq!((r.hits.len(), r.total_pages, pages_of(&r)), (2, 2, vec![1, 2]));
    assert_eq!((r.hits[0].fuzzy_distance, r.hits[1].fuzzy_distance), (0, 1));
    let control = db.search(&SearchQuery { typed_form_boost: false, ..q("polymrre") }).unwrap();
    let raw = control.hits.iter().find(|h| h.page == 2).unwrap().score;
    assert!((r.hits[1].score - raw / 2.0).abs() < 1e-9);
}

/// Les comptes (facettes, pages par document, carte du livre) voient les pages élargies.
#[test]
fn counts_follow_the_widened_pages() {
    let db = db();
    let doc = add_doc(&db, "Users/alice/Cours/ocr.pdf", "pdf", "Cours", 1_700_000_000.0, None);
    db.complete_ocr(doc, 1, &ocr_page("le polymere et les polymrre forment une chaine macromoleculaire", 0.9)).unwrap();
    db.complete_ocr(doc, 2, &ocr_page("les polymrre thermodurcissables et leur reticulation chimique", 0.9)).unwrap();
    db.warm_vocabulary().unwrap();
    assert_eq!(db.facets(&on("polymere"), FacetKey::Source).unwrap(), [("ocr".to_owned(), 2)]);
    assert_eq!(db.matched_page_counts(&on("polymere")).unwrap(), std::collections::HashMap::from([(doc, 2)]));
    assert_eq!(db.matched_pages(&on("polymere"), doc).unwrap(), [1, 2]);
    assert_eq!(db.matched_pages(&SearchQuery { fuzzy: FuzzyMode::Off, ..q("polymere") }, doc).unwrap(), [1]);
}

#[test]
fn fuzzy_hit_with_better_score_beats_weaker_exact_hit() {
    let db = db();
    let doc = add_doc(&db, "Users/alice/Cours/scores.pdf", "pdf", "Cours", 1_700_000_000.0, None);
    let filler = (1..=60).map(|n| format!("mot{n}")).collect::<Vec<_>>().join(" ");
    db.complete_ocr(doc, 1, &ocr_page(&format!("{filler} polymere {filler}"), 0.9)).unwrap();
    db.complete_ocr(doc, 2, &ocr_page(&repeat("polymrre", 6), 0.9)).unwrap();
    db.warm_vocabulary().unwrap();
    let r = db.search(&SearchQuery { typed_form_boost: false, ..on("polymere") }).unwrap();
    assert_eq!(r.hits.len(), 2);
    assert_eq!((r.hits[0].page, r.hits[0].fuzzy_distance, r.hits[1].page, r.hits[1].fuzzy_distance), (2, 1, 1, 0));
    assert!(r.hits[0].score < r.hits[1].score);
    assert_eq!(pages_of(&db.search(&on("polymere")).unwrap()), [1, 2]);
}

#[test]
fn relevance_percentage_calculation() {
    let scores = [-8.0, -7.0, -5.5, -4.0, -2.0, -1.0, 0.0];
    let pcts = relevance_percentages(&scores);
    assert_eq!((pcts[0], pcts[3], pcts[4], pcts[6]), (100, 50, 25, 0));
    let mut descending = pcts.clone();
    descending.sort_by(|a, b| b.cmp(a));
    assert_eq!(pcts, descending);
    assert!(pcts.iter().all(|p| *p <= 100));
}

#[test]
fn auto_mode_only_expands_when_the_exact_query_is_thin() {
    let db = db();
    let doc = add_doc(&db, "Users/alice/Cours/auto.pdf", "pdf", "Cours", 1_700_000_000.0, None);
    for p in 1..=25 {
        db.complete_ocr(doc, p, &ocr_page(&format!("page {p} : le polymere etudie ici est un polyester courant"), 0.9)).unwrap();
    }
    db.complete_ocr(doc, 26, &ocr_page("la polymrre seule, sans le terme exact, sur cette page-ci", 0.9)).unwrap();
    db.warm_vocabulary().unwrap();
    let auto = db.search(&SearchQuery { limit: 100, ..fz("polymere", FuzzyMode::Auto, FuzzyScope::OcrOnly) }).unwrap();
    assert_eq!(auto.total_pages, 25);
    let forced = db.search(&SearchQuery { limit: 100, ..on("polymere") }).unwrap();
    assert_eq!(forced.total_pages, 26);
    assert_eq!(forced.hits.iter().filter(|h| h.fuzzy_distance == 0).count(), 25);
    assert_eq!(forced.hits.iter().filter(|h| h.fuzzy_distance == 1).count(), 1);
    let scores: Vec<f64> = forced.hits.iter().map(|h| h.score).collect();
    assert!(scores.windows(2).all(|w| w[0] <= w[1]));
}

#[test]
fn auto_mode_expands_below_the_threshold() {
    let db = db();
    mixed_corpus(&db);
    let r = db.search(&fz("converslon", FuzzyMode::Auto, FuzzyScope::OcrOnly)).unwrap();
    assert_eq!((r.total_pages, r.hits[0].fuzzy_distance), (1, 1));
}

#[test]
fn totals_survive_an_offset_past_the_last_fuzzy_hit() {
    let db = db();
    mixed_corpus(&db);
    let past = db.search(&SearchQuery { offset: 1, ..on("converslon") }).unwrap();
    assert!(past.hits.is_empty());
    assert_eq!((past.total_pages, past.total_docs), (1, 1));
}

#[test]
fn fuzzy_off_never_expands() {
    let db = db();
    mixed_corpus(&db);
    assert_eq!(find(&db, "converslon").total_pages, 0);
}

/// Le coût ne suit pas la taille du vocabulaire : la même expansion sur 20 mots puis 20 020.
#[test]
fn expansion_does_not_follow_the_vocabulary_size() {
    let db = db();
    seeded_vocabulary(&db);
    let median = |db: &Store| {
        let mut ms: Vec<f64> = (0..3).map(|_| {
            let t = Instant::now();
            expand(db, "enthalpie", 12);
            t.elapsed().as_secs_f64() * 1000.0
        }).collect();
        ms.sort_by(f64::total_cmp);
        ms[1]
    };
    let small = median(&db);
    let noise = add(&db, "Users/alice/Livres/bruit.pdf");
    let words: Vec<String> = (0..20_000).map(|i| format!("terme{i}synthetique")).collect();
    let mut pages = vec![page(1, "bruit synthetique du budget P8")];
    for chunk in words.chunks(1_000) { pages.push(page(pages.len() as u32 + 1, &chunk.join(" "))); }
    db.replace_pages(noise, &pages).unwrap();
    db.warm_vocabulary().unwrap();
    let big = median(&db);
    assert!(big < small * 10.0 + 3.0, "expansion : {small} ms sur 20 termes, {big} ms sur 20 020");
    assert!(big < 500.0, "{big} ms pour une expansion");
}
