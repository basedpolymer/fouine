//! Les noms de document dans `docs_fts` : suivis à chaque écriture, refaits par la réparation.
use super::*;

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
