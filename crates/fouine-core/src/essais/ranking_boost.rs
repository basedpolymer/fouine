//! `RankingBoostTests.swift` : proximité à deux paliers et nom du document. Les bonus ne
//! changent QUE l'ordre ; chaque cas compare les rangs avec et sans eux.
use super::*;
use crate::query::search::probes;

type Ranks = Vec<(i64, u32)>;

fn ranks(db: &Store, query: SearchQuery) -> (Ranks, Ranks) {
    let run = |boosts| db.search(&SearchQuery { ranking_boosts: boosts, ..query.clone() }).unwrap()
        .hits.iter().map(|h| (h.doc_id, h.page)).collect();
    (run(false), run(true))
}
fn pages(r: &Ranks) -> Vec<u32> { r.iter().map(|x| x.1).collect() }

fn two_pages(db: &Store, rel: &str) -> i64 {
    let doc = add(db, rel);
    let filler = repeat("remplissage", 30);
    set_pages(db, doc, &[(1, &format!("energie {filler} libre")), (2, &format!("energie libre {filler}"))]);
    doc
}

#[test]
fn a_consecutive_phrase_beats_the_same_words_scattered_on_the_page() {
    let db = db();
    two_pages(&db, "Users/alice/Cours/notes.pdf");
    let (before, after) = ranks(&db, q("energie libre"));
    assert_eq!(pages(&before), [1, 2]);
    assert_eq!(pages(&after), [2, 1]);
}

#[test]
fn the_near_boost_sits_between_phrase_and_scattered() {
    let db = db();
    let doc = add(&db, "Users/alice/Cours/notes.pdf");
    let (far, close) = (repeat("remplissage", 50), repeat("remplissage", 4));
    set_pages(&db, doc, &[(1, &format!("energie {far} libre")), (2, &format!("energie {close} libre {far}")),
                          (3, &format!("energie libre {close} {far}"))]);
    let (before, after) = ranks(&db, q("energie libre"));
    assert_eq!(pages(&before), [1, 2, 3]);
    assert_eq!(pages(&after), [3, 2, 1]);
    assert_eq!(sorted(&pages(&before)), sorted(&pages(&after)));
}

#[test]
fn the_near_window_is_the_documented_one() {
    let db = db();
    let doc = add(&db, "Users/alice/Cours/notes.pdf");
    let w = schema::PROXIMITY_WINDOW as usize;
    let (inside, outside, tail) = (repeat("mot", w - 1), repeat("mot", w + 1), repeat("remplissage", 40));
    set_pages(&db, doc, &[(1, &format!("energie {outside} libre {tail}")), (2, &format!("energie {inside} libre {tail}"))]);
    assert_eq!(pages(&ranks(&db, q("energie libre")).1), [2, 1]);
}

#[test]
fn a_page_found_through_a_fuzzy_variant_gets_no_boost() {
    let db = db();
    let doc = add(&db, "Users/alice/Cours/notes.pdf");
    let ocr = |n, t: &str| PageText { page: n, text: t.into(), source: PageSource::Ocr };
    db.replace_pages(doc, &[ocr(1, "thermodynamlque chimique appliquee"), ocr(2, "thermodynamique chimique appliquee")]).unwrap();
    db.warm_vocabulary().unwrap();
    let query = SearchQuery { fuzzy: FuzzyMode::On, ..q("thermodynamique chimique") };
    let hits = db.search(&query).unwrap().hits;
    assert_eq!(sorted(&hits.iter().map(|h| h.page).collect::<Vec<_>>()), [1, 2]);
    assert_eq!(hits[0].page, 2);
    let plain = db.search(&SearchQuery { ranking_boosts: false, ..query }).unwrap().hits;
    let score = |hs: &[Hit]| hs.iter().find(|h| h.page == 1).unwrap().score;
    assert!((score(&plain) - score(&hits)).abs() < 1e-9, "la page trouvée par variante garde son score");
}

#[test]
fn quotes_near_prefix_and_or_disable_every_probe() {
    let db = db();
    two_pages(&db, "Users/alice/Cours/notes.pdf");
    for input in ["\"energie libre\"", "pres:5 energie libre", "energ* libre"] {
        let (before, after) = ranks(&db, q(input));
        assert_eq!(pages(&before), pages(&after), "{input}");
    }
    let raw = SearchQuery { terms: vec!["energie".into(), "libre".into()], fts: "energie OR libre".into(),
                            fuzzy: FuzzyMode::Off, ..Default::default() };
    let p = probes(&raw, 0);
    assert!(p.phrase.is_none() && p.near.is_none() && p.name.is_none() && p.typed.is_none());
}

#[test]
fn the_probes_are_disarmed_above_the_approximate_count_threshold() {
    let db = db();
    two_pages(&db, "Users/alice/Cours/notes.pdf");
    let mut query = q("energie libre");
    assert!(probes(&query, 1).phrase.is_some());
    assert_eq!(pages_of(&db.search(&query).unwrap()), [2, 1]);
    query.approximate_threshold = 2;
    let p = probes(&query, 2);
    assert!(p.phrase.is_none() && p.near.is_none() && p.name.is_none() && p.typed.is_none());
    assert_eq!(pages_of(&db.search(&query).unwrap()), [1, 2]);
}

#[test]
fn no_proximity_restores_the_former_order_and_scores() {
    let db = db();
    two_pages(&db, "Users/alice/Cours/notes.pdf");
    let hits = db.search(&SearchQuery { ranking_boosts: false, ..q("energie libre") }).unwrap().hits;
    assert_eq!(hits.iter().map(|h| h.page).collect::<Vec<_>>(), [1, 2]);
    assert!(hits.iter().all(|h| h.score < 0.0));
}

#[test]
fn counts_and_facets_are_untouched_by_the_boosts() {
    let db = db();
    two_pages(&db, "Users/alice/Cours/energie.pdf");
    let on = q("energie libre");
    let off = SearchQuery { ranking_boosts: false, ..on.clone() };
    let (a, b) = (db.search(&on).unwrap(), db.search(&off).unwrap());
    assert_eq!((a.total_pages, a.total_docs), (b.total_pages, b.total_docs));
    let counts = |q: &SearchQuery| db.facets(q, FacetKey::Folder).unwrap().into_iter().map(|f| f.1).collect::<Vec<_>>();
    assert_eq!(counts(&on), counts(&off));
    assert_eq!(db.matched_page_counts(&on).unwrap(), db.matched_page_counts(&off).unwrap());
    assert_eq!(db.search(&SearchQuery { limit: 1, ..on }).unwrap().total_pages, 2);
}

#[test]
fn a_document_named_after_the_query_comes_first() {
    let body = "la thermodynamique chimique y est citee une fois seulement";
    let db1 = db();
    let named = add(&db1, "Users/alice/Cours/Thermodynamique.pdf");
    let other = add(&db1, "Users/alice/Cours/divers.pdf");
    set_pages(&db1, named, &[(1, body)]);
    set_pages(&db1, other, &[(1, body)]);
    let (before, after) = ranks(&db1, q("thermodynamique chimique"));
    assert_eq!(before.iter().map(|r| r.0).collect::<Vec<_>>(), [named, other]);
    assert_eq!(after[0].0, named);

    let db2 = db();
    let plain = add(&db2, "Users/alice/Cours/divers.pdf");
    let titled = add(&db2, "Users/alice/Cours/Thermodynamique.pdf");
    set_pages(&db2, plain, &[(1, body)]);
    set_pages(&db2, titled, &[(1, body)]);
    assert_eq!(ranks(&db2, q("thermodynamique chimique")).1[0].0, titled);
}

#[test]
fn the_parent_folder_name_counts_too() {
    let body = "la thermodynamique chimique y est citee une fois seulement";
    let db = db();
    let in_folder = add(&db, "Users/alice/Cours/Thermodynamique/chap3.pdf");
    let elsewhere = add(&db, "Users/alice/Cours/divers/chap3.pdf");
    set_pages(&db, in_folder, &[(1, body)]);
    set_pages(&db, elsewhere, &[(1, body)]);
    assert_eq!(ranks(&db, q("thermodynamique chimique")).1[0].0, in_folder);
}

#[test]
fn a_single_word_query_gets_no_boost_at_all() {
    let db = db();
    let other = add(&db, "Users/alice/Cours/divers.pdf");
    let named = add(&db, "Users/alice/Cours/Polymere.pdf");
    let body = "le polymere y est cite une fois seulement dans la page";
    set_pages(&db, other, &[(1, body)]);
    set_pages(&db, named, &[(1, body)]);
    let p = probes(&q("polymere"), 0);
    assert!(p.phrase.is_none() && p.near.is_none() && p.name.is_none());
    assert_eq!(p.typed.as_deref(), Some("\"polymere\""));
    let (before, after) = ranks(&db, q("polymere"));
    assert_eq!(before.iter().map(|r| r.0).collect::<Vec<_>>(), after.iter().map(|r| r.0).collect::<Vec<_>>());
    assert_eq!(after[0].0, other);
}

#[test]
fn the_indexed_name_is_the_file_and_its_folder_without_the_extension() {
    assert_eq!(schema::document_index_name("Users/alice/Cours/M2SU/Thermodynamique.pdf"), "Thermodynamique M2SU");
    assert_eq!(schema::document_index_name("notes.txt"), "notes");
    assert_eq!(schema::document_index_name("Cours/notes.tar.gz"), "notes.tar Cours");
    assert_eq!(schema::document_index_name(""), "");
}

#[test]
fn docs_fts_follows_upsert_remove_and_relocate() {
    let db = db();
    let id = add(&db, "Users/alice/Cours/M2SU/chimie.pdf");
    assert_eq!(strings(&db, "SELECT name FROM docs_fts"), ["chimie M2SU"]);
    assert_eq!(ints(&db, "SELECT rowid FROM docs_fts"), [id]);
    db.relocate_docs(&[DocRelocation { id, rel_path: "Users/alice/Livres/Polymeres/chimie.pdf".into(),
                                       top_folder: "Livres".into(), ext: "pdf".into(), inode: 0 }]).unwrap();
    assert_eq!(strings(&db, "SELECT name FROM docs_fts"), ["chimie Polymeres"]);
    assert_eq!(ints(&db, "SELECT count(*) FROM docs_fts"), [1]);
    let other = add(&db, "Users/alice/Livres/atlas.pdf");
    assert_eq!(ints(&db, "SELECT count(*) FROM docs_fts"), [2]);
    db.remove_docs(&[id]).unwrap();
    assert_eq!(ints(&db, "SELECT rowid FROM docs_fts"), [other]);
}

#[test]
fn rewriting_a_document_keeps_exactly_one_name() {
    let db = db();
    let id = add(&db, "Users/alice/Cours/chimie.pdf");
    db.upsert_doc(&DocRecord { size: 2_000, mtime: 1_800_000_000.0, ..testing::record("Users/alice/Cours/chimie.pdf") }).unwrap();
    assert_eq!(ints(&db, "SELECT count(*) FROM docs_fts"), [1]);
    assert_eq!(ints(&db, "SELECT rowid FROM docs_fts"), [id]);
}

#[test]
fn repair_rebuilds_docs_fts_and_the_deep_check_sees_the_gap() {
    let db = db();
    add(&db, "Users/alice/Cours/chimie.pdf");
    add(&db, "Users/alice/Cours/physique.pdf");
    assert!(db.check_document_names().unwrap().consistent);
    db.write(|c| Ok(c.execute("DELETE FROM docs_fts", [])?)).unwrap();
    let broken = db.check_document_names().unwrap();
    assert_eq!((broken.docs, broken.names, broken.consistent), (2, 0, false));
    assert_eq!(db.rebuild_document_names().unwrap(), 2);
    assert!(db.check_document_names().unwrap().consistent);
    assert_eq!(strings(&db, "SELECT name FROM docs_fts ORDER BY name"), ["chimie Cours", "physique Cours"]);
}
