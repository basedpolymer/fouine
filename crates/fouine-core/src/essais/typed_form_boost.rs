//! `TypedFormBoostTests.swift` : la page qui porte le mot TAPÉ passe devant sa déclinaison, et
//! rien d'autre ne bouge.
use super::*;
use crate::query::{morphology, search::probes};

type Ranks = Vec<(i64, u32)>;

fn ranks(db: &Store, query: SearchQuery) -> (Ranks, Ranks) {
    let run = |typed| db.search(&SearchQuery { typed_form_boost: typed, ..query.clone() }).unwrap()
        .hits.iter().map(|h| (h.doc_id, h.page)).collect();
    (run(false), run(true))
}
fn pages(r: &Ranks) -> Vec<u32> { r.iter().map(|x| x.1).collect() }
/// Les sondes armées : `tf` est celle de la forme tapée.
fn armed(q: &SearchQuery) -> Vec<&'static str> { probes(q, 0).each().map(|p| p.0).collect() }

fn singular_and_plural(db: &Store) {
    let doc = add(db, "Users/alice/Cours/notes.pdf");
    let filler = repeat("remplissage", 30);
    set_pages(db, doc, &[(1, &format!("polymeres {filler}")), (2, &format!("polymere {filler}"))]);
}

#[test]
fn the_page_carrying_the_typed_word_comes_first() {
    let db = db();
    singular_and_plural(&db);
    let (without, with) = ranks(&db, q("polymere"));
    assert_eq!((pages(&without), pages(&with)), (vec![1, 2], vec![2, 1]));
    assert_eq!(sorted(&pages(&without)), sorted(&pages(&with)));
}

#[test]
fn the_probe_follows_what_was_typed_not_a_canonical_form() {
    let db = db();
    singular_and_plural(&db);
    assert_eq!(pages(&ranks(&db, q("polymeres")).1), [1, 2]);
}

#[test]
fn the_probe_carries_every_typed_word_even_when_only_one_inflects() {
    let db = db();
    let doc = add(&db, "Users/alice/Cours/notes.pdf");
    let filler = repeat("remplissage", 30);
    set_pages(&db, doc, &[(1, &format!("polymeres gaz {filler}")), (2, &format!("polymere gaz {filler}"))]);
    assert_eq!(probes(&q("polymere gaz"), 0).typed.as_deref(), Some("\"polymere\" AND \"gaz\""));
    let (without, with) = ranks(&db, SearchQuery { ranking_boosts: false, ..q("polymere gaz") });
    assert_eq!((pages(&without), pages(&with)), (vec![1, 2], vec![2, 1]));
}

#[test]
fn no_probe_when_morphology_added_nothing() {
    let db = db();
    let doc = add(&db, "Users/alice/Cours/notes.pdf");
    set_pages(&db, doc, &[(1, "le gaz est parfait")]);
    assert!(morphology::variants("gaz").is_empty());
    assert_eq!(probes(&q("gaz"), 0).typed, None);
    assert!(!armed(&q("gaz")).contains(&"tf"));
}

#[test]
fn both_switches_silence_the_probe() {
    let mut query = q("polymere");
    assert!(armed(&query).contains(&"tf"));
    query.typed_form_boost = false;
    assert!(!armed(&query).contains(&"tf"));
    query.typed_form_boost = true;
    query.morphology = false;
    assert!(!armed(&query).contains(&"tf"));
    let raw = SearchQuery { fts: "polymere".into(), fuzzy: FuzzyMode::Off, ..Default::default() };
    assert!(armed(&raw).is_empty());
}

#[test]
fn the_probe_is_disarmed_above_the_counting_threshold() {
    let db = db();
    singular_and_plural(&db);
    let query = SearchQuery { approximate_threshold: 1, ..q("polymere") };
    assert_eq!(probes(&query, 1).each().count(), 0);
    assert_eq!(pages_of(&db.search(&query).unwrap()), [1, 2]);
}

#[test]
fn a_page_found_through_a_fuzzy_variant_gets_no_boost() {
    let db = db();
    let doc = add(&db, "Users/alice/Scans/scan.pdf");
    for (n, t) in [(1, "les thermodynamiques sont ici"), (2, "la thermodynamlque est ici"), (3, "la thermodynamique est ici")] {
        db.complete_ocr(doc, n, &ocr_page(t, 0.9)).unwrap();
    }
    db.warm_vocabulary().unwrap();
    let query = SearchQuery { fuzzy: FuzzyMode::On, ..q("thermodynamique") };
    let with = db.search(&query).unwrap().hits;
    assert_eq!(with[0].page, 3);
    let without = db.search(&SearchQuery { typed_form_boost: false, ..query }).unwrap().hits;
    let set = |h: &[Hit]| sorted(&h.iter().map(|h| h.page).collect::<Vec<_>>());
    assert_eq!(set(&with), set(&without));
    let score = |hs: &[Hit]| hs.iter().find(|h| h.page == 2).unwrap().score;
    assert!((score(&with) - score(&without)).abs() < 1e-9);
}

#[test]
fn totals_facets_and_page_counts_are_untouched() {
    let db = db();
    let book = add_doc(&db, "Users/alice/Livres/traite.pdf", "pdf", "Livres", 1_700_000_000.0, None);
    let note = add_doc(&db, "Users/alice/Cours/note.pdf", "pdf", "Cours", 1_700_000_000.0, None);
    set_pages(&db, book, &[(1, "les polymeres"), (2, "le polymere"), (3, "des polymeres")]);
    set_pages(&db, note, &[(1, "un polymere")]);
    let on = q("polymere");
    let off = SearchQuery { typed_form_boost: false, ..on.clone() };
    let (with, without) = (db.search(&on).unwrap(), db.search(&off).unwrap());
    assert_eq!(with.total_pages, 4);
    assert_eq!((with.total_pages, with.total_docs), (without.total_pages, without.total_docs));
    assert_eq!(sorted(&db.facets(&on, FacetKey::Folder).unwrap()), sorted(&db.facets(&off, FacetKey::Folder).unwrap()));
    let counts = db.matched_page_counts(&on).unwrap();
    assert_eq!(counts, db.matched_page_counts(&off).unwrap());
    assert_eq!(counts[&book], 3);
    let keys = |r: &SearchResults| sorted(&r.hits.iter().map(|h| (h.doc_id, h.page)).collect::<Vec<_>>());
    assert_eq!(keys(&with), keys(&without));
}

#[test]
fn pagination_stays_disjoint_with_the_probe() {
    let db = db();
    let doc = add(&db, "Users/alice/Livres/traite.pdf");
    set_pages(&db, doc, &(1..=6).map(|n| (n, if n % 2 == 0 { "le polymere ici" } else { "les polymeres ici" })).collect::<Vec<_>>());
    let mut query = SearchQuery { limit: 3, ..q("polymere") };
    let first = pages_of(&db.search(&query).unwrap());
    query.offset = 3;
    let second = pages_of(&db.search(&query).unwrap());
    assert_eq!((first.len(), second.len()), (3, 3));
    assert!(first.iter().all(|p| !second.contains(p)));
    assert_eq!(sorted(&[first.clone(), second].concat()), [1, 2, 3, 4, 5, 6]);
    assert_eq!(sorted(&first), [2, 4, 6]);
}

#[test]
fn the_boost_is_the_documented_factor() {
    let db = db();
    let doc = add(&db, "Users/alice/Cours/notes.pdf");
    set_pages(&db, doc, &[(1, "le polymere ici")]);
    let with = db.search(&q("polymere")).unwrap().hits[0].score;
    let without = db.search(&SearchQuery { typed_form_boost: false, ..q("polymere") }).unwrap().hits[0].score;
    assert!((with - without * (1.0 + schema::TYPED_FORM_BOOST)).abs() < 1e-9);
}
