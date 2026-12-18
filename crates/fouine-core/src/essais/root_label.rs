//! `RootLabelTests.swift` : étiquettes des racines, dédoublonnées et renommées.
use super::*;
use std::path::PathBuf;

fn folder(db: &TempDb, rel: &str) -> PathBuf {
    let dir = db.dir.path().join("scratch").join(rel);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.txt"), "contenu").unwrap();
    dir
}
fn label_of(db: &Store, id: i64) -> String { db.roots().unwrap().into_iter().find(|r| r.id == id).unwrap().label }

#[test]
fn homonymous_roots_get_distinct_labels() {
    let db = db();
    let a = db.add_root(&folder(&db, "Documents/Cours"), None).unwrap();
    let b = db.add_root(&folder(&db, "Archives/Cours"), None).unwrap();
    assert_eq!((label_of(&db, a), label_of(&db, b)), ("Cours".into(), "Cours 2".into()));
}

#[test]
fn re_adding_same_root_keeps_its_label() {
    let db = db();
    let dir = folder(&db, "Documents/Cours");
    let id = db.add_root(&dir, None).unwrap();
    assert_eq!(db.add_root(&dir, None).unwrap(), id);
    assert_eq!(db.roots().unwrap()[0].label, "Cours");
}

#[test]
fn rename_updates_facet_of_already_indexed_documents() {
    let db = db();
    let id = db.add_root(&folder(&db, "Documents/Cours"), None).unwrap();
    let root = db.roots().unwrap().remove(0);
    let doc = db.upsert_doc(&DocRecord { vol_uuid: root.vol_uuid.clone(), ext: "txt".into(), top_folder: root.label.clone(), size: 7,
        ..testing::record(&format!("{}/a.txt", root.rel_path)) }).unwrap();
    assert_eq!(db.set_root_label(id, "Chimie").unwrap(), "Chimie");
    assert_eq!(db.roots().unwrap()[0].label, "Chimie");
    assert_eq!(db.doc_row(doc).unwrap().unwrap().record.top_folder, "Chimie", "la facette répondrait encore à l'ancien nom");
}

#[test]
fn rename_to_a_taken_label_is_suffixed() {
    let db = db();
    let a = db.add_root(&folder(&db, "Documents/Cours"), None).unwrap();
    db.add_root(&folder(&db, "Archives/Notes"), None).unwrap();
    assert_eq!(db.set_root_label(a, "Notes").unwrap(), "Notes 2");
}

#[test]
fn rename_rejects_empty_label() {
    let db = db();
    let id = db.add_root(&folder(&db, "Documents/Cours"), None).unwrap();
    assert!(db.set_root_label(id, "   ").is_err());
    assert_eq!(db.roots().unwrap()[0].label, "Cours");
}
