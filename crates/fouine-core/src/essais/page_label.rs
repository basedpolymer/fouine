//! `PageLabelTests.swift`, part du cœur : sans numéro imprimé, pas de clé. Les trois essais sur le
//! PDF lui-même sont dans `fouine-extract/tests/corpus.rs` (la lecture des numéros vit là), et la
//! relecture pour un index venu du Mac dans `fouine-cli/tests/coeur.rs`.
use super::*;

#[test]
fn the_key_is_absent_when_there_is_no_label() {
    let db = db();
    let id = add(&db, "Users/essai/Livres/livre.pdf");
    db.write(|c| Ok(c.execute("UPDATE docs SET n_pages = 2 WHERE id = ?", [id])?)).unwrap();
    set_pages(&db, id, &[(1, "premiere page du livre"), (2, "seconde page du livre")]);
    let reading = db.read_page(id, 1, 500, 0, 1).unwrap();
    let json = reading.json();
    assert!(json.get("page_label").is_none());
    assert!(json["context"][0].get("page_label").is_none());
    let text = reading.text();
    assert!(text.starts_with(&format!("[{id}] livre.pdf · p.1/2\n")), "{text}");
}
