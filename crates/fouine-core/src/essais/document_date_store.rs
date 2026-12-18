//! `DocumentDateStoreTests.swift` : la facette « Daté de » range un document sous l'année qu'il
//! porte, et un fichier réécrit perd sa date. L'analyse des dates vit dans `fouine-extract`
//! (`date.rs`, où `DocumentDateTests` est porté) : ici, la date s'écrit à midi UTC, comme elle.
use super::*;
use std::collections::HashMap;

fn noon(y: i16, m: i8, d: i8) -> f64 {
    jiff::civil::date(y, m, d).at(12, 0, 0, 0).to_zoned(jiff::tz::TimeZone::UTC).unwrap().timestamp().as_second() as f64
}
fn indexed(db: &Store, rel: &str, text: &str, mtime: f64) -> i64 {
    let id = add_doc(db, rel, "pdf", "Livres", mtime, None);
    set_pages(db, id, &[(1, text)]);
    db.write(|c| Ok(c.execute("UPDATE docs SET n_pages = 1 WHERE id = ?", [id])?)).unwrap();
    db.set_doc_state(id, DocState::Extracted, None).unwrap();
    id
}
fn set_date(db: &Store, id: i64, date: f64) { db.write(|c| Ok(c.execute("UPDATE docs SET doc_date = ? WHERE id = ?", (date, id))?)).unwrap(); }

#[test]
fn the_document_year_facet_says_when_the_document_is_from_not_the_file() {
    let db = db();
    let copied = 1_700_000_000.0;
    let a = indexed(&db, "Livres/cristallographie.pdf", "cristallographie", copied);
    let b = indexed(&db, "Livres/thermodynamique.pdf", "cristallographie", copied);
    indexed(&db, "Livres/recent.pdf", "cristallographie", copied);
    set_date(&db, a, noon(2003, 4, 12));
    set_date(&db, b, noon(1978, 1, 1));
    let q = q("cristallographie");
    assert_eq!(db.facets(&q, FacetKey::ModifiedYear).unwrap().into_iter().map(|f| f.0).collect::<Vec<_>>(), ["2023"]);
    let by_document: HashMap<String, i64> = db.facets(&q, FacetKey::DocYear).unwrap().into_iter().collect();
    assert_eq!(by_document, HashMap::from([("2003".into(), 1), ("1978".into(), 1), (String::new(), 1)]));
}

#[test]
fn documents_without_a_date_fall_under_the_empty_key() {
    let db = db();
    indexed(&db, "Livres/sans-date.txt", "entropie", 1_700_000_000.0);
    assert_eq!(db.facets(&q("entropie"), FacetKey::DocYear).unwrap().into_iter().map(|f| f.0).collect::<Vec<_>>(), [""]);
}

#[test]
fn changing_the_file_clears_the_date() {
    let db = db();
    let id = indexed(&db, "Livres/traite.pdf", "entropie", 1_700_000_000.0);
    set_date(&db, id, noon(2003, 4, 12));
    db.upsert_doc(&DocRecord { size: 2_000, mtime: 1_800_000_000.0, ..testing::record("Livres/traite.pdf") }).unwrap();
    assert_eq!(db.doc_row(id).unwrap().unwrap().record.doc_date, None);
}
