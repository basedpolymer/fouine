//! `DiversityMorphologyTests.swift` : un document ne prend pas tout l'écran, et un mot vaut
//! pour son pluriel.
use super::*;

fn ranked(db: &Store, input: &str, diversity: bool, morphology: bool, in_doc_ids: &[i64]) -> Vec<(i64, u32)> {
    let query = SearchQuery { diversify_documents: diversity, morphology, in_doc_ids: in_doc_ids.to_vec(), ..q(input) };
    db.search(&query).unwrap().hits.iter().map(|h| (h.doc_id, h.page)).collect()
}
fn plain(db: &Store, input: &str) -> Vec<(i64, u32)> { ranked(db, input, true, true, &[]) }
fn ids(v: &[(i64, u32)]) -> Vec<i64> { v.iter().map(|x| x.0).collect() }
fn pages(v: &[(i64, u32)]) -> Vec<u32> { v.iter().map(|x| x.1).collect() }

fn book_and_note(db: &Store) -> (i64, i64) {
    let book = add(db, "Users/alice/Livres/traite.pdf");
    let note = add(db, "Users/alice/Cours/note.pdf");
    let filler = repeat("remplissage", 12);
    let strong = format!("cinetique cinetique cinetique {filler}");
    set_pages(db, book, &(1..=6).map(|n| (n, strong.as_str())).collect::<Vec<_>>());
    set_pages(db, note, &[(1, &format!("cinetique cinetique {filler} {filler}"))]);
    (book, note)
}

#[test]
fn the_fourth_page_of_a_document_lets_another_document_in() {
    let db = db();
    let (book, note) = book_and_note(&db);
    let before = ranked(&db, "cinetique", false, true, &[]);
    assert_eq!(before.last().unwrap().0, note);
    assert_eq!(ids(&before[..6]), [book; 6]);
    let after = plain(&db, "cinetique");
    assert_eq!(ids(&after[..3]), [book; 3]);
    assert_eq!(after[3].0, note);
    assert_eq!(ids(&after[after.len() - 3..]), [book; 3]);
    assert_eq!(sorted(&before), sorted(&after));
}

#[test]
fn a_strong_fourth_page_still_beats_a_marginal_document() {
    let db = db();
    let book = add(&db, "Users/alice/Livres/traite.pdf");
    let marginal = add(&db, "Users/alice/Divers/marginal.pdf");
    let strong = repeat("cinetique", 8);
    set_pages(&db, book, &(1..=4).map(|n| (n, strong.as_str())).collect::<Vec<_>>());
    set_pages(&db, marginal, &[(1, &format!("cinetique {}", repeat("remplissage", 120)))]);
    assert_eq!(ids(&plain(&db, "cinetique")), [book, book, book, book, marginal]);
}

#[test]
fn diversity_is_disarmed_when_searching_inside_one_document() {
    let db = db();
    let book = add(&db, "Users/alice/Livres/traite.pdf");
    let texts: Vec<String> = (1..=5).map(|n| format!("cinetique {}", repeat("mot", n))).collect();
    set_pages(&db, book, &texts.iter().zip(1..).map(|(t, n)| (n, t.as_str())).collect::<Vec<_>>());
    let query = SearchQuery { in_doc_ids: vec![book], ..q("cinetique") };
    let scores = |d| db.search(&SearchQuery { diversify_documents: d, ..query.clone() }).unwrap()
        .hits.iter().map(|h| h.score).collect::<Vec<_>>();
    assert_eq!(scores(true), scores(false));
}

#[test]
fn diversity_does_not_touch_totals_nor_facets() {
    let db = db();
    let book = add_doc(&db, "Users/alice/Livres/traite.pdf", "pdf", "Livres", 1_700_000_000.0, None);
    let note = add_doc(&db, "Users/alice/Cours/note.pdf", "pdf", "Cours", 1_700_000_000.0, None);
    set_pages(&db, book, &(1..=5).map(|n| (n, "cinetique chimique")).collect::<Vec<_>>());
    set_pages(&db, note, &[(1, "cinetique")]);
    let with = db.search(&q("cinetique")).unwrap();
    let off = SearchQuery { diversify_documents: false, ..q("cinetique") };
    let without = db.search(&off).unwrap();
    assert_eq!((with.total_pages, with.total_docs), (without.total_pages, without.total_docs));
    assert_eq!(sorted(&db.facets(&off, FacetKey::Folder).unwrap().iter().map(|f| f.1).collect::<Vec<_>>()), [1, 5]);
}

fn disjoint(first: &[String], second: &[String], total: usize) {
    assert!(first.iter().all(|k| !second.contains(k)), "aucune page en double");
    let mut all = [first, second].concat();
    all.sort();
    all.dedup();
    assert_eq!(all.len(), total, "aucune page perdue");
}
fn keys(r: &SearchResults) -> Vec<String> { r.hits.iter().map(|h| format!("{}/{}", h.doc_id, h.page)).collect() }

#[test]
fn pagination_stays_disjoint_with_diversity() {
    let db = db();
    let book = add(&db, "Users/alice/Livres/traite.pdf");
    let note = add(&db, "Users/alice/Cours/note.pdf");
    set_pages(&db, book, &(1..=5).map(|n| (n, "cinetique cinetique")).collect::<Vec<_>>());
    set_pages(&db, note, &[(1, "cinetique")]);
    let mut query = SearchQuery { limit: 3, ..q("cinetique") };
    let first = keys(&db.search(&query).unwrap());
    query.offset = 3;
    let second = keys(&db.search(&query).unwrap());
    assert_eq!((first.len(), second.len()), (3, 3));
    disjoint(&first, &second, 6);
}

#[test]
fn pagination_stays_disjoint_with_diversity_on_the_fuzzy_path() {
    let db = db();
    let book = add(&db, "Users/alice/Scans/traite.pdf");
    let note = add(&db, "Users/alice/Scans/note.pdf");
    for n in 1..=4 { db.complete_ocr(book, n, &ocr_page("la cinetique des reactions, cinetique encore", 0.9)).unwrap(); }
    db.complete_ocr(book, 5, &ocr_page("la cinetlque des gaz rares", 0.9)).unwrap();
    db.complete_ocr(book, 6, &ocr_page("la cinetlque encore une fois", 0.9)).unwrap();
    db.complete_ocr(note, 1, &ocr_page("une note sur la cinetique", 0.9)).unwrap();
    db.warm_vocabulary().unwrap();
    let mut query = SearchQuery { limit: 4, fuzzy: FuzzyMode::On, ..q("cinetique") };
    let all = db.search(&query).unwrap();
    assert_eq!(all.total_pages, 7);
    assert!(all.hits.iter().any(|h| h.fuzzy_distance == 1));
    let first = keys(&all);
    query.offset = 4;
    let second = keys(&db.search(&query).unwrap());
    assert_eq!((first.len(), second.len()), (4, 3));
    disjoint(&first, &second, 7);
}

#[test]
fn diversity_applies_when_searching_inside_two_documents() {
    let db = db();
    let (book, note) = book_and_note(&db);
    let other = add(&db, "Users/alice/Cours/autre.pdf");
    let filler = repeat("remplissage", 12);
    set_pages(&db, other, &[(1, &format!("cinetique cinetique {filler} {filler}"))]);
    let two = ranked(&db, "cinetique", true, true, &[book, note]);
    let mut seen = ids(&two);
    seen.sort();
    seen.dedup();
    assert_eq!(seen, sorted(&[book, note]));
    assert_eq!(two[3].0, note);
    assert_eq!(pages(&ranked(&db, "cinetique", true, true, &[book])), [1, 2, 3, 4, 5, 6]);
}

#[test]
fn two_words_sharing_a_form_keep_their_and() {
    let db = db();
    let only_shared = add(&db, "Users/alice/Livres/atkins.pdf");
    let both = add(&db, "Users/alice/Cours/cours.pdf");
    set_pages(&db, only_shared, &[(1, "the entropies of mixing are tabulated here")]);
    set_pages(&db, both, &[(1, "entropy, en francais entropie")]);
    assert_eq!(plain(&db, "entropy entropie"), [(both, 1)]);
    assert_eq!(find(&db, "entropy entropie").total_pages, 1);
    assert_eq!(sorted(&ids(&plain(&db, "entropy"))), sorted(&[only_shared, both]));
    assert_eq!(sorted(&ids(&plain(&db, "entropie"))), sorted(&[only_shared, both]));
}

#[test]
fn a_typed_plural_is_not_absorbed_by_its_singular() {
    let db = db();
    let singular = add(&db, "Users/alice/Cours/un.pdf");
    let both_forms = add(&db, "Users/alice/Cours/deux.pdf");
    set_pages(&db, singular, &[(1, "le polymere seul")]);
    set_pages(&db, both_forms, &[(1, "un polymere, des polymeres")]);
    assert_eq!(ids(&plain(&db, "polymere polymeres")), [both_forms]);
    assert_eq!(sorted(&ids(&plain(&db, "polymere"))), sorted(&[singular, both_forms]));
}

#[test]
fn a_raw_fts_string_is_never_rewritten() {
    let db = db();
    let doc = add(&db, "Users/alice/Cours/un.pdf");
    set_pages(&db, doc, &[(1, "le polymere"), (2, "les polymeres")]);
    let raw = |fts: &str| SearchQuery { fts: fts.into(), fuzzy: FuzzyMode::Off, ..Default::default() };
    assert!(raw("polymere").morphology);
    assert_eq!(pages_of(&db.search(&raw("polymere")).unwrap()), [1]);
    assert_eq!(pages_of(&db.search(&raw("body:polymere")).unwrap()), [1]);
    assert_eq!(pages_of(&db.search(&raw("^les")).unwrap()), [2]);
    assert_eq!(sorted(&pages_of(&find(&db, "polymere"))), [1, 2]);
}

#[test]
fn a_singular_finds_the_plural_and_counts_it() {
    let db = db();
    let doc = add(&db, "Users/alice/Livres/polymeres.pdf");
    set_pages(&db, doc, &[(1, "les polymères sont de longues chaînes"), (2, "le polymere est une macromolécule"),
                          (3, "rien de tout cela")]);
    let with = find(&db, "polymere");
    assert_eq!((sorted(&pages_of(&with)), with.total_pages), (vec![1, 2], 2));
    assert_eq!(db.matched_page_counts(&q("polymere")).unwrap()[&doc], 2);
    let without = db.search(&SearchQuery { morphology: false, ..q("polymere") }).unwrap();
    assert_eq!((pages_of(&without), without.total_pages), (vec![2], 1));
}

#[test]
fn the_plural_finds_the_singular_too() {
    let db = db();
    let doc = add(&db, "Users/alice/Livres/notes.pdf");
    set_pages(&db, doc, &[(1, "une liaison hydrogene"), (2, "des liaisons covalentes")]);
    assert_eq!(sorted(&pages(&plain(&db, "liaisons"))), [1, 2]);
}

#[test]
fn the_exclusion_applies_to_the_plural_as_well() {
    let db = db();
    let bio = add(&db, "Users/alice/Livres/bio.pdf");
    let chem = add(&db, "Users/alice/Livres/chem.pdf");
    set_pages(&db, bio, &[(1, "chimie des biologies")]);
    set_pages(&db, chem, &[(1, "chimie pure")]);
    assert_eq!(docs_of(&find(&db, "chimie -biologie")), [chem]);
}

#[test]
fn the_phrase_bonus_recognises_inflected_forms() {
    let db = db();
    let doc = add(&db, "Users/alice/Cours/notes.pdf");
    let filler = repeat("remplissage", 30);
    set_pages(&db, doc, &[(1, &format!("polymere {filler} reticule")), (2, &format!("polymeres reticules {filler}"))]);
    assert_eq!(pages_of(&find(&db, "polymere reticule")), [2, 1]);
    assert_eq!(pages_of(&db.search(&SearchQuery { ranking_boosts: false, ..q("polymere reticule") }).unwrap()), [1, 2]);
}

#[test]
fn the_name_bonus_recognises_inflected_forms() {
    let db = db();
    let named = add(&db, "Users/alice/Livres/Polymères réticulés.pdf");
    let other = add(&db, "Users/alice/Livres/divers.pdf");
    set_pages(&db, named, &[(1, "remplissage polymere ici reticule")]);
    set_pages(&db, other, &[(1, "remplissage polymere ici reticule")]);
    assert_eq!(docs_of(&find(&db, "polymere reticule")), [named, other]);
    assert_eq!(docs_of(&db.search(&SearchQuery { ranking_boosts: false, ..q("polymere reticule") }).unwrap()),
               sorted(&[named, other]));
}

#[test]
fn fuzzy_and_morphology_combine_on_the_same_word() {
    let db = db();
    let doc = add(&db, "Users/alice/Scans/scan.pdf");
    db.complete_ocr(doc, 1, &ocr_page("les thermodynamiques sont", 0.9)).unwrap();
    db.complete_ocr(doc, 2, &ocr_page("la thermodynamlque est", 0.9)).unwrap();
    db.warm_vocabulary().unwrap();
    let query = SearchQuery { fuzzy: FuzzyMode::On, ..q("thermodynamique") };
    let hits = db.search(&query).unwrap().hits;
    assert_eq!(sorted(&hits.iter().map(|h| h.page).collect::<Vec<_>>()), [1, 2]);
    let d = |p| hits.iter().find(|h| h.page == p).unwrap().fuzzy_distance;
    assert_eq!((d(1), d(2)), (0, 1));
    assert_eq!(pages_of(&db.search(&SearchQuery { fuzzy: FuzzyMode::Off, ..query }).unwrap()), [1]);
}
