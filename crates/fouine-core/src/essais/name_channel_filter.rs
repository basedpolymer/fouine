//! `NameChannelFilterTests.swift` : le canal des NOMS obéit aux filtres de la requête.
use super::*;
use crate::query::search::documents_matching_name;
use std::collections::BTreeSet;

struct Corpus { db: TempDb, pdf: i64, video: i64, vieux: i64 }

fn corpus() -> Corpus {
    let db = db();
    let pdf = add_doc(&db, "Users/a/Livres/examen-2025.pdf", "pdf", "Livres", 1_700_000_000.0, Some("fr"));
    let video = add_doc(&db, "Users/a/M2SU/examen filme.mp4", "mp4", "M2SU", 1_700_000_000.0, Some("en"));
    let vieux = add_doc(&db, "Users/a/Livres/examen ancien.pdf", "pdf", "Livres", 1_500_000_000.0, Some("fr"));
    for doc in [pdf, vieux] { set_pages(&db, doc, &[(1, "enonce de l examen de chimie")]); }
    db.replace_pages(video, &[PageText { page: 1, text: "[00:01] consignes de l examen filme".into(),
                                          source: PageSource::Transcript }]).unwrap();
    Corpus { db, pdf, video, vieux }
}

fn named(c: &Corpus, build: impl FnOnce(&mut SearchQuery)) -> BTreeSet<i64> {
    let mut query = q("examen");
    build(&mut query);
    c.db.read(|conn| documents_matching_name(conn, &query, 5)).unwrap().iter().map(|d| d.id).collect()
}
fn set(ids: &[i64]) -> BTreeSet<i64> { ids.iter().copied().collect() }

#[test]
fn sans_filtre_les_trois_repondent() {
    let c = corpus();
    assert_eq!(named(&c, |_| {}), set(&[c.pdf, c.video, c.vieux]));
}

#[test]
fn la_provenance_ecarte_les_documents_sans_une_seule_page_de_cette_origine() {
    let c = corpus();
    assert_eq!(named(&c, |q| q.sources = vec![PageSource::Transcript]), set(&[c.video]));
    assert_eq!(named(&c, |q| q.sources = vec![PageSource::Native]), set(&[c.pdf, c.vieux]));
}

#[test]
fn la_langue_et_la_date_aussi() {
    let c = corpus();
    assert_eq!(named(&c, |q| q.langs = vec!["en".into()]), set(&[c.video]));
    assert_eq!(named(&c, |q| q.modified_after = Some(1_600_000_000.0)), set(&[c.pdf, c.video]));
}

#[test]
fn et_les_documents_designes() {
    let c = corpus();
    assert_eq!(named(&c, |q| q.in_doc_ids = vec![c.vieux]), set(&[c.vieux]));
    assert_eq!(named(&c, |q| q.folders = vec!["M2SU".into()]), set(&[c.video]));
}

#[test]
fn a_filtre_absent_aucune_clause_ne_s_ajoute() {
    let c = corpus();
    let query = q("examen");
    assert!(query.keeps_all_sources() && query.modified_after.is_none() && query.langs.is_empty());
    assert_eq!(named(&c, |_| {}).len(), 3);
    assert_eq!(named(&c, |q| q.sources = PageSource::ALL.to_vec()).len(), 3);
}
