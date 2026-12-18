//! `NamePrefixSearchTests.swift` : `nom:` cherche dans les noms seulement, `texte:` dans les
//! pages sans que le nom compte.
use super::*;
use crate::query::search::{layers, probe_ctes, probes};
use std::collections::HashMap;

fn corpus() -> (TempDb, i64, i64, i64) {
    let db = db();
    let annuel = add_doc(&db, "Users/alice/Livres/rapport-annuel.pdf", "pdf", "Livres", 1_600_000_000.0, None);
    let cours = add_doc(&db, "Users/alice/Cours/Rapports.docx", "docx", "Cours", 1_700_000_000.0, None);
    let chimie = add(&db, "Users/alice/Livres/chimie.pdf");
    set_pages(&db, annuel, &[(3, "Le bilan de l'azote dans le sol."), (4, "Conclusion du rapport.")]);
    set_pages(&db, cours, &[(1, "Azote et reduction, rapport de travaux pratiques.")]);
    set_pages(&db, chimie, &[(1, "Le rapport stoechiometrique de l'azote.")]);
    (db, annuel, cours, chimie)
}

#[test]
fn name_alone_returns_one_row_per_document() {
    let (db, annuel, cours, _) = corpus();
    let r = find(&db, "nom:rapport");
    assert_eq!(sorted(&docs_of(&r)), sorted(&[annuel, cours]));
    assert_eq!((r.hits.len(), r.total_pages, r.total_docs), (2, 2, 2));
    assert!(r.name_matches.is_empty());
    let first = r.hits.iter().find(|h| h.doc_id == annuel).unwrap();
    assert_eq!((first.page, first.snippet.as_str()), (3, "rapport-annuel.pdf"));
    assert_eq!(docs_of(&find(&db, "nom:rapport ext:docx")), [cours]);
    let facets: HashMap<String, i64> = db.facets(&q("nom:rapport"), FacetKey::Folder).unwrap().into_iter().collect();
    assert_eq!(facets, HashMap::from([("Livres".into(), 1), ("Cours".into(), 1)]));
    let mut scanned = SearchQuery { sources: vec![PageSource::Ocr], ..q("nom:rapport") };
    assert_eq!(db.search(&scanned).unwrap().total_docs, 0);
    assert!(db.facets(&scanned, FacetKey::Folder).unwrap().is_empty());
    scanned.sources = vec![PageSource::Native];
    assert_eq!(db.search(&scanned).unwrap().hits.iter().find(|h| h.doc_id == annuel).unwrap().page, 3);
}

#[test]
fn name_with_a_page_term_intersects() {
    let (db, annuel, cours, chimie) = corpus();
    assert!(docs_of(&find(&db, "azote")).contains(&chimie));
    let r = find(&db, "nom:rapport azote");
    assert_eq!(sorted(&docs_of(&r)), sorted(&[annuel, cours]));
    assert_eq!(r.total_pages, 2);
}

#[test]
fn body_prefix_turns_the_name_boost_and_the_banner_off() {
    let (db, _, cours, _) = corpus();
    assert!(probe_ctes(&probes(&q("rapport azote"), 0)).contains("dn AS"));
    let body = probes(&q("texte:rapport azote"), 0);
    let sql = probe_ctes(&body);
    assert!(!sql.contains("dn"), "{sql}");
    let l = layers("m", &body, false);
    assert!(!l.ctes.contains("dn") && !l.score.contains("dn"));
    assert!(find(&db, "rapport").name_matches.iter().any(|d| d.id == cours));
    let r = find(&db, "texte:rapport");
    assert!(r.name_matches.is_empty());
    assert_eq!(r.total_pages, 3);
}
