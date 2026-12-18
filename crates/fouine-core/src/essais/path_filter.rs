//! `PathFilterTests.swift` : `chemin:` et les quatre exclusions de filtres, la forme Unicode de
//! la saisie, et le SQL qui ne bouge pas quand on ne demande rien.
use super::*;
use crate::query::{folders, search::{doc_clauses, name_exclude, page_filter}};
use std::collections::{BTreeSet, HashMap};

struct Corpus { db: TempDb, pourvue: i64, notes: i64, reacteur: i64, brouillon: i64 }

fn fixture() -> Corpus {
    let db = db();
    let pourvue = add_doc(&db, "Users/a/Stage/Offres/pourvue.md", "md", "Stage", 1_700_000_000.0, None);
    let notes = add_doc(&db, "Users/a/Stage/Offres/2026/notes.pdf", "pdf", "Stage", 1_700_000_000.0, None);
    let reacteur = add_doc(&db, "Users/a/Livres/Polymères/reacteur.pdf", "pdf", "Livres", 1_700_000_000.0, None);
    let brouillon = add_doc(&db, "Users/a/Cours/brouillon.pdf", "pdf", "Cours", 1_700_000_000.0, None);
    set_pages(&db, pourvue, &[(1, "azote, offre pourvue")]);
    set_pages(&db, notes, &[(1, "azote et notes de stage")]);
    set_pages(&db, reacteur, &[(1, "azote dans le reacteur"), (2, "le sejour dans un reacteur reel")]);
    set_pages(&db, brouillon, &[(1, "azote en vrac")]);
    Corpus { db, pourvue, notes, reacteur, brouillon }
}

fn docs(c: &Corpus, input: &str) -> BTreeSet<i64> { docs_of(&find(&c.db, input)).into_iter().collect() }
fn set(ids: &[i64]) -> BTreeSet<i64> { ids.iter().copied().collect() }

#[test]
fn folder_exclusion() {
    let c = fixture();
    assert_eq!(docs(&c, "azote"), set(&[c.pourvue, c.notes, c.reacteur, c.brouillon]));
    assert_eq!(docs(&c, "azote -dossier:Cours"), set(&[c.pourvue, c.notes, c.reacteur]));
    assert_eq!(docs(&c, "azote -folder:Cours"), set(&[c.pourvue, c.notes, c.reacteur]));
}

#[test]
fn extension_exclusion() {
    let c = fixture();
    assert_eq!(docs(&c, "azote -ext:md"), set(&[c.notes, c.reacteur, c.brouillon]));
}

#[test]
fn name_exclusion() {
    let c = fixture();
    assert_eq!(docs(&c, "azote -nom:brouillon"), set(&[c.pourvue, c.notes, c.reacteur]));
    assert_eq!(docs(&c, "azote -name:pourvue"), set(&[c.notes, c.reacteur, c.brouillon]));
}

#[test]
fn path_exclusion() {
    let c = fixture();
    assert_eq!(docs(&c, "azote -chemin:Offres"), set(&[c.reacteur, c.brouillon]));
    assert_eq!(docs(&c, "azote -path:offres"), set(&[c.reacteur, c.brouillon]));
}

#[test]
fn path_filter_ignores_case_and_accents() {
    let c = fixture();
    for input in ["azote chemin:Polymères", "azote chemin:polymeres", "azote chemin:POLYMÈRES"] {
        assert_eq!(docs(&c, input), set(&[c.reacteur]), "{input}");
    }
    assert_eq!(docs(&c, "azote chemin:Offres"), set(&[c.pourvue, c.notes]));
    assert_eq!(docs(&c, "azote nom:Offres"), set(&[c.pourvue]));
}

#[test]
fn several_path_filters_are_anded() {
    let c = fixture();
    assert_eq!(docs(&c, "azote chemin:Stage chemin:notes"), set(&[c.notes]));
    assert!(docs(&c, "azote chemin:Stage chemin:Polymeres").is_empty());
}

#[test]
fn path_alone_returns_documents() {
    let c = fixture();
    let r = find(&c.db, "chemin:Offres");
    assert_eq!(docs_of(&r).into_iter().collect::<BTreeSet<_>>(), set(&[c.pourvue, c.notes]));
    assert_eq!((r.total_pages, r.total_docs), (2, 2));
    assert_eq!(sorted(&r.hits.iter().map(|h| h.snippet.clone()).collect::<Vec<_>>()), ["notes.pdf", "pourvue.md"]);
    assert_eq!(pages_of(&r), [1, 1]);
    let facets: HashMap<String, i64> = c.db.facets(&q("chemin:Offres"), FacetKey::Ext).unwrap().into_iter().collect();
    assert_eq!(facets, HashMap::from([("md".into(), 1), ("pdf".into(), 1)]));
    assert_eq!(docs_of(&find(&c.db, "chemin:Offres nom:notes")), [c.notes]);
}

#[test]
fn decomposed_input_is_recomposed() {
    let c = fixture();
    let nfd = "chemin:Polyme\u{0300}res";
    assert_ne!(crate::relpath::normalized(nfd), nfd, "la donnée doit être en NFD");
    let parsed = parse(&format!("azote {nfd}")).unwrap();
    assert_eq!(parsed.paths.len(), 1);
    assert_eq!(parsed.paths[0].as_bytes(), "Polymères".as_bytes());
    assert_eq!(docs(&c, &format!("azote {nfd}")), set(&[c.reacteur]));
}

#[test]
fn document_filter_path_is_normalised() {
    let c = fixture();
    let nfc = DocumentFilter { path_contains: Some("Polymères".into()), ..Default::default() };
    let nfd = DocumentFilter { path_contains: Some("Polyme\u{0300}res".into()), ..Default::default() };
    assert_eq!(c.db.count_documents(&nfc).unwrap(), 1);
    assert_eq!(c.db.count_documents(&nfd).unwrap(), 1);
    assert_eq!(c.db.list_documents(&nfd, DocumentOrder::Path, 10, 0).unwrap().iter().map(|d| d.id).collect::<Vec<_>>(),
               [c.reacteur]);
}

#[test]
fn unknown_excluded_folder_is_refused() {
    let parsed = parse("azote -dossier:Cour").unwrap();
    assert_eq!(parsed.folder_excludes, ["Cour"]);
    let known = ["Cours".to_string(), "Livres".to_string()];
    match folders::resolve(&parsed.folder_excludes, &known) {
        Err(QueryError::UnknownFolder { asked, .. }) => assert_eq!(asked, "Cour"),
        other => panic!("attendu UnknownFolder, reçu {other:?}"),
    }
    assert_eq!(folders::resolve(&["cours".into()], &["Cours".into()]).unwrap(), ["Cours"]);
}

#[test]
fn exclusions_alone_are_refused() {
    for input in ["-ext:md", "-dossier:Cours", "-nom:brouillon", "-chemin:Offres", "-biologie", "-ext:md -dossier:Cours"] {
        assert_eq!(parse(input).unwrap_err(), QueryError::ExclusionOnly, "{input}");
    }
    assert!(parse("chemin:Offres").is_ok());
    assert!(parse("chemin:Offres -ext:md").is_ok());
}

#[test]
fn sql_is_unchanged_without_the_new_fields() {
    let plain = q("azote");
    let filter = page_filter(&plain, "p.rowid");
    assert_eq!((filter.join.as_str(), filter.sql.as_str()), ("", ""));
    assert!(filter.args.is_empty());
    assert!(doc_clauses(&plain, "d.").0.is_empty());
    assert_eq!(name_exclude(&plain), None);
    let full = page_filter(&q("azote chemin:Offres -ext:md"), "p.rowid");
    // Le Rust replie l'aiguille avant de la passer : `fold(?)` du Swift devient `?`.
    assert!(full.sql.contains("instr(fold(rel_path), ?) > 0"), "{}", full.sql);
    assert!(full.sql.contains("ext NOT IN (?)"), "{}", full.sql);
    assert!(full.sql.contains("SELECT id FROM docs WHERE"), "{}", full.sql);
    assert_eq!(full.join, "");
}

#[test]
fn filters_documents_sees_every_document_filter() {
    assert!(!q("azote").filters_documents());
    for input in ["azote dossier:Livres", "azote ext:pdf", "azote nom:rapport", "azote chemin:Offres", "azote -dossier:Cours",
                  "azote -ext:md", "azote -nom:brouillon", "azote -chemin:Archive"] {
        assert!(q(input).filters_documents(), "{input}");
    }
    assert!(SearchQuery { langs: vec!["fr".into()], ..q("azote") }.filters_documents());
    assert!(SearchQuery { modified_after: Some(1_700_000_000.0), ..q("azote") }.filters_documents());
    assert!(SearchQuery { in_doc_ids: vec![12], ..q("azote") }.filters_documents());
    assert!(!SearchQuery { sources: vec![PageSource::Ocr], ..q("azote") }.filters_documents());
}

#[test]
fn filters_translate_into_a_set_of_documents() {
    let c = fixture();
    let filters = |f: SearchQuery| c.db.doc_ids_matching_filters(&f).unwrap();
    assert_eq!(filters(SearchQuery::default()), None);
    assert_eq!(filters(SearchQuery { path_contains: vec!["polymeres".into()], ..Default::default() }), Some(vec![c.reacteur]));
    assert_eq!(filters(SearchQuery { ext_excludes: vec!["md".into()], ..Default::default() }),
               Some(vec![c.notes, c.reacteur, c.brouillon]));
}

#[test]
fn word_exclusion_and_name_filter_are_unchanged() {
    let c = fixture();
    let query = q("azote -reacteur");
    assert_eq!(query.negative.as_deref(), Some("reacteur"));
    assert!(query.folder_excludes.is_empty() && query.name_excludes.is_empty());
    assert_eq!(docs(&c, "azote -reacteur"), set(&[c.pourvue, c.notes, c.brouillon]));
    assert_eq!(docs(&c, "azote nom:brouillon"), set(&[c.brouillon]));
    // Une heure et un mot exclus restent des mots ; `-ext:MD` est le filtre.
    assert_eq!(parse("azote -10:30").unwrap().negative().as_deref(), Some("\"10:30\""));
    assert_eq!(parse("azote -biologie").unwrap().negative().as_deref(), Some("biologie"));
    assert_eq!(parse("azote -ext:MD").unwrap().ext_excludes, ["md"]);
}
