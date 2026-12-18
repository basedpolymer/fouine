//! `IgnoreRulesStoreTests.swift` : les règles d'exclusion gardées par racine, en JSON brut. Les
//! deux essais d'une base faite avant la colonne (index du Mac) sont sans objet : une base
//! neuve la porte toujours, et la compatibilité n'est plus due.
use super::*;
use std::time::Duration;

fn folder(db: &TempDb, name: &str) -> std::path::PathBuf {
    let dir = db.dir.path().join(name);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.txt"), "contenu").unwrap();
    dir
}

#[test]
fn a_fresh_database_carries_the_column_and_no_rule() {
    let db = db();
    let id = db.add_root(&folder(&db, "Perso"), None).unwrap();
    assert_eq!(ints(&db, "SELECT count(*) FROM pragma_table_info('roots') WHERE name = 'ignore_rules'"), [1]);
    assert_eq!(db.ignore_rules_json(id).unwrap(), None);
    assert!(db.ignore_rules_by_root().unwrap().is_empty());
}

#[test]
fn rules_are_kept_per_root_and_read_back() {
    let db = db();
    let perso = db.add_root(&folder(&db, "Perso"), None).unwrap();
    let livres = db.add_root(&folder(&db, "Livres"), None).unwrap();
    db.set_ignore_rules_json(perso, Some(r#"["Santé/","*.md"]"#)).unwrap();
    assert_eq!(db.ignore_rules_json(perso).unwrap().as_deref(), Some(r#"["Santé/","*.md"]"#));
    assert_eq!(db.ignore_rules_json(livres).unwrap(), None);
    assert_eq!(db.ignore_rules_by_root().unwrap(), [(perso, r#"["Santé/","*.md"]"#.to_owned())].into());
    db.set_ignore_rules_json(perso, None).unwrap();
    assert_eq!(ints(&db, &format!("SELECT ignore_rules IS NULL FROM roots WHERE id = {perso}")), [1], "aucune règle : NULL, une seule forme");
    assert!(db.ignore_rules_by_root().unwrap().is_empty());
}

#[test]
fn an_unknown_root_is_refused() {
    let e = db().set_ignore_rules_json(999, Some(r#"["x/"]"#)).unwrap_err();
    assert!(e.to_string().contains("unknown root 999"), "{e}");
}

#[test]
fn removing_a_root_takes_its_rules_with_it() {
    let db = db();
    let dir = folder(&db, "Perso");
    let id = db.add_root(&dir, None).unwrap();
    db.set_ignore_rules_json(id, Some(r#"["Santé/"]"#)).unwrap();
    // Désactiver puis réactiver garde les règles.
    db.set_root_enabled(id, false).unwrap();
    assert_eq!(db.ignore_rules_json(id).unwrap().as_deref(), Some(r#"["Santé/"]"#));
    assert_eq!(db.add_root(&dir, None).unwrap(), id);
    assert_eq!(db.ignore_rules_json(id).unwrap().as_deref(), Some(r#"["Santé/"]"#));
    db.remove_root(id).unwrap();
    assert!(db.ignore_rules_by_root().unwrap().is_empty());
    let again = db.add_root(&dir, None).unwrap();
    assert_eq!(db.ignore_rules_json(again).unwrap(), None, "aucune règle fantôme après un retrait");
}

/// Une ouverture en lecture seule ne peut rien écrire, et voit ce qu'un écrivain écrit ensuite.
#[test]
fn read_only_openings_never_write() {
    let db = db();
    let id = db.add_root(&folder(&db, "Perso"), None).unwrap();
    let reader = Store::open_read_only(&db.dir.path().join("fouine.db")).unwrap();
    assert_eq!(reader.ignore_rules_json(id).unwrap(), None);
    assert!(reader.set_ignore_rules_json(id, Some(r#"["x/"]"#)).is_err());
    db.set_ignore_rules_json(id, Some(r#"["Santé/"]"#)).unwrap();
    assert_eq!(reader.ignore_rules_json(id).unwrap().as_deref(), Some(r#"["Santé/"]"#));
    assert_eq!(Store::open_read_only(&db.dir.path().join("fouine.db")).unwrap().ignore_rules_by_root().unwrap(),
               [(id, r#"["Santé/"]"#.to_owned())].into());
}

/// Garder une règle ne prend pas le verrou d'indexation : la passe en cours n'est pas attendue.
#[test]
fn keeping_a_rule_takes_no_indexing_lock() {
    let db = db();
    let id = db.add_root(&folder(&db, "Perso"), None).unwrap();
    let _pass = db.write_lock(LockRole::Daemon).unwrap();
    let other = Store::open_with_timeout(&db.dir.path().join("fouine.db"), Duration::from_millis(300)).unwrap();
    other.set_ignore_rules_json(id, Some(r#"["Santé/"]"#)).unwrap();
    assert_eq!(other.ignore_rules_json(id).unwrap().as_deref(), Some(r#"["Santé/"]"#));
}
