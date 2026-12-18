//! `SourceFilterTests.swift` : le filtre de PROVENANCE porte sur les deux chemins, déplace
//! totaux et facettes, et ne coûte rien quand on ne le demande pas.
use super::*;
use crate::query::{place, search::source_filter};
use std::collections::{BTreeSet, HashMap};

struct Corpus { db: TempDb, natif: i64, scanne: i64, mixte: i64 }

fn src(n: u32, t: &str, source: PageSource) -> PageText { PageText { page: n, text: t.into(), source } }

fn fixture() -> Corpus {
    let db = db();
    let natif = add(&db, "Users/a/Livres/cours.pdf");
    let scanne = add(&db, "Users/a/Livres/photocopie.pdf");
    let mixte = add_doc(&db, "Users/a/Cours/melange.pdf", "pdf", "Cours", 1_700_000_000.0, None);
    set_pages(&db, natif, &[(1, "enthalpie libre du systeme"), (2, "enthalpie de reaction")]);
    db.replace_pages(scanne, &[src(1, "enthalpie recopiee", PageSource::Ocr), src(2, "enthalpie ancienne", PageSource::Ocr)]).unwrap();
    db.replace_pages(mixte, &[src(1, "enthalpie tapee", PageSource::Native), src(2, "enthalpie scannee", PageSource::Ocr)]).unwrap();
    Corpus { db, natif, scanne, mixte }
}

fn with(input: &str, sources: &[PageSource]) -> SearchQuery { SearchQuery { sources: sources.to_vec(), ..q(input) } }
fn rows(r: &SearchResults) -> BTreeSet<i64> { r.hits.iter().map(|h| schema::rowid(h.doc_id, h.page)).collect() }
fn set(keys: &[(i64, u32)]) -> BTreeSet<i64> { keys.iter().map(|(d, p)| schema::rowid(*d, *p)).collect() }
const SCANNED: &[PageSource] = &[PageSource::Ocr];
const TYPED: &[PageSource] = &[PageSource::Native];
const TRANSCRIBED: &[PageSource] = &[PageSource::Transcript];

#[test]
fn sans_filtre_le_sql_est_identique() {
    let mut query = q("enthalpie");
    assert!(query.keeps_all_sources());
    assert_eq!(source_filter(&query, "p.rowid"), (String::new(), String::new()));
    query.sources = vec![];
    assert_eq!(source_filter(&query, "p.rowid").0, "");
    query.sources = PageSource::ALL.to_vec();
    assert!(query.keeps_all_sources());
    assert_eq!(source_filter(&query, "p.rowid"), (String::new(), String::new()));
}

#[test]
fn la_jointure_du_natif_est_externe() {
    let (join, sql) = source_filter(&with("enthalpie", TYPED), "p.rowid");
    assert!(join.starts_with(" LEFT JOIN page_src pf ON "), "{join}");
    assert_eq!(sql, " AND coalesce(pf.src, 0) IN (0)");
    let (join, sql) = source_filter(&with("enthalpie", SCANNED), "p.rowid");
    assert!(join.starts_with(" JOIN page_src pf ON "), "{join}");
    assert_eq!(sql, " AND pf.src IN (2)");
}

#[test]
fn l_alias_ne_heurte_pas_celui_de_la_branche_floue() {
    assert!(!source_filter(&with("enthalpie", SCANNED), "p.rowid").0.contains(" page_src s "));
}

#[test]
fn scanne_ne_rend_que_les_pages_scannees() {
    let c = fixture();
    let r = c.db.search(&with("enthalpie", SCANNED)).unwrap();
    assert_eq!(rows(&r), set(&[(c.scanne, 1), (c.scanne, 2), (c.mixte, 2)]));
    assert!(r.hits.iter().all(|h| h.source != PageSource::Native));
}

#[test]
fn natif_ne_rend_que_les_pages_natives() {
    let c = fixture();
    let r = c.db.search(&with("enthalpie", TYPED)).unwrap();
    assert_eq!(rows(&r), set(&[(c.natif, 1), (c.natif, 2), (c.mixte, 1)]));
    assert!(r.hits.iter().all(|h| h.source == PageSource::Native));
}

#[test]
fn les_totaux_suivent_le_filtre() {
    let c = fixture();
    let tout = c.db.search(&q("enthalpie")).unwrap();
    assert_eq!((tout.total_pages, tout.total_docs), (6, 3));
    let scan = c.db.search(&with("enthalpie", SCANNED)).unwrap();
    assert_eq!((scan.total_pages, scan.total_docs), (3, 2));
    let natif = c.db.search(&with("enthalpie", TYPED)).unwrap();
    assert_eq!((natif.total_pages, natif.total_docs), (3, 2));
    assert_eq!(scan.total_pages + natif.total_pages, tout.total_pages);
}

#[test]
fn une_page_sans_ligne_de_provenance_est_native() {
    let c = fixture();
    c.db.write(|w| Ok(w.execute("DELETE FROM page_src WHERE doc_id = ? AND page = 1", [c.natif])?)).unwrap();
    assert!(rows(&c.db.search(&with("enthalpie", TYPED)).unwrap()).contains(&schema::rowid(c.natif, 1)));
    assert!(!rows(&c.db.search(&with("enthalpie", SCANNED)).unwrap()).contains(&schema::rowid(c.natif, 1)));
}

#[test]
fn le_chemin_flou_porte_aussi_le_filtre() {
    let db = db();
    let doc = add(&db, "Users/a/Livres/flou.pdf");
    db.replace_pages(doc, &[src(1, "thermodynamique appliquee", PageSource::Native),
                            src(2, "thermodynamlque scannee", PageSource::Ocr)]).unwrap();
    db.warm_vocabulary().unwrap();
    let mut query = SearchQuery { fuzzy: FuzzyMode::On, fuzzy_scope: FuzzyScope::All, ..q("thermodynamique") };
    assert_eq!(db.search(&query).unwrap().total_pages, 2);
    query.sources = TYPED.to_vec();
    let natif = db.search(&query).unwrap();
    assert_eq!((natif.total_pages, pages_of(&natif)), (1, vec![1]));
    query.sources = SCANNED.to_vec();
    let scanne = db.search(&query).unwrap();
    assert_eq!((scanne.total_pages, pages_of(&scanne)), (1, vec![2]));
}

#[test]
fn les_facettes_suivent_le_filtre() {
    let c = fixture();
    let query = with("enthalpie", SCANNED);
    let facet = |k| c.db.facets(&query, k).unwrap().into_iter().collect::<HashMap<String, i64>>();
    assert_eq!(facet(FacetKey::Source), HashMap::from([("ocr_accurate".into(), 3)]));
    assert_eq!(facet(FacetKey::Folder), HashMap::from([("Livres".into(), 2), ("Cours".into(), 1)]));
}

#[test]
fn le_comptage_par_document_suit_le_filtre() {
    let c = fixture();
    assert_eq!(c.db.matched_page_counts(&with("enthalpie", SCANNED)).unwrap(), HashMap::from([(c.scanne, 2), (c.mixte, 1)]));
}

#[test]
fn l_exclusion_par_document_reste_respectee() {
    let c = fixture();
    let r = c.db.search(&with("enthalpie -recopiee", SCANNED)).unwrap();
    assert_eq!(rows(&r), set(&[(c.mixte, 2)]));
}

#[test]
fn se_combine_avec_le_filtre_de_dossier() {
    let c = fixture();
    let r = c.db.search(&SearchQuery { folders: vec!["Cours".into()], ..with("enthalpie", SCANNED) }).unwrap();
    assert_eq!((rows(&r), r.total_pages), (set(&[(c.mixte, 2)]), 1));
}

#[test]
fn transcription_est_une_troisieme_provenance() {
    let db = db();
    let media = add(&db, "Users/a/Cours/conference.m4a");
    db.replace_pages(media, &[src(1, "enthalpie de la conference", PageSource::Native),
                              src(2, "enthalpie prononcee a voix haute", PageSource::Transcript)]).unwrap();
    let query = with("enthalpie", TRANSCRIBED);
    let (join, sql) = source_filter(&query, "p.rowid");
    assert!(join.starts_with(" JOIN page_src pf ON "), "{join}");
    assert_eq!(sql, " AND pf.src IN (3)");
    let transcrit = db.search(&query).unwrap();
    assert_eq!(rows(&transcrit), set(&[(media, 2)]));
    assert!(transcrit.hits.iter().all(|h| h.source == PageSource::Transcript));
    assert!(db.search(&with("enthalpie", SCANNED)).unwrap().hits.is_empty());
    assert_eq!(rows(&db.search(&with("enthalpie", TYPED)).unwrap()), set(&[(media, 1)]));
    assert_eq!(place::source_label(PageSource::Transcript), "transcript");
}
