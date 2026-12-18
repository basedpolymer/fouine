//! `FilterValuesTests.swift` : les valeurs qu'un filtre peut prendre, pour un refus qui nomme.
use super::*;
use crate::query::UNDETERMINED_LANGUAGE;

fn folders(v: &[&str]) -> Vec<String> { v.iter().map(|s| s.to_string()).collect() }

#[test]
fn known_languages_are_sorted_and_unique() {
    let db = db();
    for (rel, lang) in [("un", "fr"), ("deux", "en"), ("trois", "fr"), ("quatre", UNDETERMINED_LANGUAGE)] {
        add_doc(&db, &format!("Users/a/Livres/{rel}.pdf"), "pdf", "Livres", 1_700_000_000.0, Some(lang));
    }
    assert_eq!(db.known_languages(&[]).unwrap(), ["en", "fr", "und"]);
}

#[test]
fn known_languages_can_be_restricted_to_folders() {
    let db = db();
    add_doc(&db, "Users/a/Livres/un.pdf", "pdf", "Livres", 1_700_000_000.0, Some("fr"));
    add_doc(&db, "Users/a/Cours/deux.pdf", "pdf", "Cours", 1_700_000_000.0, Some("en"));
    add_doc(&db, "Users/a/Cours/trois.pdf", "pdf", "Cours", 1_700_000_000.0, Some("de"));
    assert_eq!(db.known_languages(&folders(&["Livres"])).unwrap(), ["fr"]);
    assert_eq!(db.known_languages(&folders(&["Cours"])).unwrap(), ["de", "en"]);
    assert_eq!(db.known_languages(&folders(&["Livres", "Cours"])).unwrap(), ["de", "en", "fr"]);
    assert!(db.known_languages(&folders(&["Inconnu"])).unwrap().is_empty());
}

#[test]
fn null_and_empty_languages_are_not_values() {
    let db = db();
    add(&db, "Users/a/Livres/sans.pdf");
    let vide = add(&db, "Users/a/Livres/vide.pdf");
    db.set_doc_language(vide, Some("")).unwrap();
    assert!(db.known_languages(&[]).unwrap().is_empty());
}

#[test]
fn unknown_doc_ids_keeps_only_what_is_missing_in_the_order_asked() {
    let db = db();
    let un = add(&db, "Users/a/Livres/un.pdf");
    let deux = add(&db, "Users/a/Livres/deux.pdf");
    assert_eq!(db.unknown_doc_ids(&[un, 999_999, deux, 4_242]).unwrap(), [999_999, 4_242]);
    assert!(db.unknown_doc_ids(&[un, deux]).unwrap().is_empty());
    assert!(db.unknown_doc_ids(&[]).unwrap().is_empty());
}

#[test]
fn a_repeated_unknown_id_is_named_once() {
    let db = db();
    add(&db, "Users/a/Livres/un.pdf");
    assert_eq!(db.unknown_doc_ids(&[999_999, 999_999]).unwrap(), [999_999]);
}
