//! `SnippetMarkerTests.swift` : les marqueurs d'extrait. Le Rust les passe en paramètres liés
//! (`snippet(page_fts, 0, ?, ?, '…', n)`) au lieu de les écrire dans le SQL : les essais
//! d'expression du Swift deviennent des essais sur l'extrait rendu, apostrophe comprise.
use super::*;

fn snippet(markers: (&str, &str)) -> String {
    let db = db();
    let doc = add(&db, "Users/a/Livres/cours.pdf");
    set_pages(&db, doc, &[(1, "l enthalpie libre du systeme")]);
    let query = SearchQuery { snippet_markers: (markers.0.into(), markers.1.into()), ..q("enthalpie") };
    db.search(&query).unwrap().hits.remove(0).snippet
}

#[test]
fn par_defaut_le_sql_est_celui_d_avant() {
    let query = q("enthalpie");
    assert_eq!((query.snippet_markers.0.as_str(), query.snippet_markers.1.as_str(), query.snippet_words), ("«", "»", 12));
}

#[test]
fn les_marqueurs_demandes_entrent_dans_l_expression() {
    assert!(snippet(("[", "]")).contains("[enthalpie]"));
    let bare = snippet(("", ""));
    assert!(bare.contains("l enthalpie libre"), "{bare}");
}

#[test]
fn l_apostrophe_est_doublee() {
    let s = snippet(("l'", "'"));
    assert!(s.contains("l'enthalpie'"), "{s}");
}

#[test]
fn l_extrait_rendu_porte_les_marqueurs_demandes() {
    assert!(snippet(("«", "»")).contains("«enthalpie»"));
    assert!(snippet(("**", "**")).contains("**enthalpie**"));
    let nu = snippet(("", ""));
    assert!(!nu.contains('«') && nu.contains("enthalpie"), "{nu}");
}
