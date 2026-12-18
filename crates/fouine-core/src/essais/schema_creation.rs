//! `SchemaCreationTests.swift` : une base neuve naît au schéma courant, une base d'une autre
//! version est refusée sans être touchée. Les essais de la migration v9 → v10 sont sans objet
//! (aucune migration en Rust) ; la phrase de refus d'une base ancienne est celle du Rust.
use super::*;
use rusqlite::Connection;
use std::path::{Path, PathBuf};
use std::time::Duration;

struct Scratch { dir: tempfile::TempDir }
impl Scratch {
    fn new() -> Self { Self { dir: tempfile::tempdir().unwrap() } }
    fn db(&self) -> PathBuf { self.dir.path().join("fouine.db") }
    fn sql(&self, q: &str) -> String { sql_on(&self.db(), q) }
    fn count(&self, table: &str) -> i64 { self.sql(&format!("SELECT count(*) FROM {table}")).parse().unwrap() }
    /// Une base qui ne porte que `meta`, à la version donnée.
    fn versioned(&self, path: &Path, v: i64) {
        Connection::open(path).unwrap().execute_batch(&format!(
            "CREATE TABLE meta(k TEXT PRIMARY KEY, v TEXT NOT NULL); INSERT INTO meta(k, v) VALUES ('schema_version', '{v}');")).unwrap();
    }
}

/// Lu par une connexion à part, en lecture seule : ce que verrait `sqlite3`.
fn sql_on(path: &Path, q: &str) -> String {
    let c = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let mut st = c.prepare(q).unwrap();
    let rows: Vec<String> = st.query_map([], |r| Ok(match r.get_ref(0)? {
        rusqlite::types::ValueRef::Integer(i) => i.to_string(),
        rusqlite::types::ValueRef::Real(f) => f.to_string(),
        rusqlite::types::ValueRef::Text(t) => String::from_utf8_lossy(t).into_owned(),
        _ => String::new(),
    })).unwrap().collect::<Result<_, _>>().unwrap();
    rows.join("\n")
}

fn add(store: &Store, rel: &str) -> i64 {
    store.upsert_doc(&DocRecord { vol_uuid: "VOL-J1".into(), ..testing::record(rel) }).unwrap()
}

#[test]
fn a_fresh_database_is_created_at_the_current_schema() {
    let s = Scratch::new();
    Store::open(&s.db()).unwrap();
    assert_eq!(s.sql("SELECT v FROM meta WHERE k='schema_version'"), schema::VERSION.to_string());
    assert_eq!(s.sql("SELECT v FROM meta WHERE k='fouine_version'"), env!("CARGO_PKG_VERSION"));
    assert!(!s.sql("SELECT v FROM meta WHERE k='created_at'").is_empty());
    assert_eq!(s.sql("PRAGMA integrity_check"), "ok");
    for table in ["agent_status", "docs", "docs_fts", "meta", "ocr_layout", "ocr_queue", "page_fts", "page_src", "roots",
                  "settings", "vocab", "vocab_seen", "vocab_tri", "volumes"] {
        assert_eq!(s.sql(&format!("SELECT count(*) FROM sqlite_master WHERE name='{table}'")), "1", "« {table} » manque");
    }
    assert_eq!(s.sql("SELECT name FROM pragma_table_info('ocr_layout')"), "rowid\nblob");
    assert_eq!(s.sql("SELECT count(*) FROM pragma_table_info('docs') WHERE name='inode'"), "1");
    assert_eq!(s.sql("SELECT count(*) FROM sqlite_master WHERE type='index' AND name='idx_docs_inode'"), "1");
    for table in ["docs", "docs_fts", "settings", "agent_status"] { assert_eq!(s.count(table), 0, "« {table} » doit naître vide"); }
}

#[test]
fn a_fresh_database_is_immediately_usable() {
    let s = Scratch::new();
    let store = Store::open(&s.db()).unwrap();
    store.write_setting("ocr.jobs", "2").unwrap();
    assert_eq!(store.settings_rows().unwrap()["ocr.jobs"], "2");
    let status = AgentStatus { phase: AgentPhase::Ocr, detail: "scan.pdf".into(), done: 1, total: 2, started_at: None, updated_at: None, pid: 0 };
    store.write_agent_status(&status).unwrap();
    let read = store.agent_status().unwrap().unwrap();
    assert_eq!((read.phase, read.done, read.total), (AgentPhase::Ocr, 1, 2));
}

#[test]
fn a_database_from_an_older_schema_is_refused_and_left_untouched() {
    let s = Scratch::new();
    s.versioned(&s.db(), 4);
    let e = Store::open(&s.db()).err().unwrap().to_string();
    assert!(e.contains("schema v4") && e.contains("delete it and index again") && !e.to_lowercase().contains("migrate"), "{e}");
    assert_eq!(s.sql("SELECT v FROM meta WHERE k='schema_version'"), "4");
    assert_eq!(s.sql("SELECT count(*) FROM sqlite_master WHERE name='docs'"), "0", "aucune table du schéma courant");
}

#[test]
fn every_older_schema_is_refused() {
    let s = Scratch::new();
    for v in 1..schema::VERSION {
        let path = s.dir.path().join(format!("v{v}.db"));
        s.versioned(&path, v);
        assert!(Store::open(&path).is_err() && Store::open_read_only(&path).is_err(), "le schéma v{v} devrait être refusé");
    }
}

#[test]
fn a_database_from_a_newer_schema_is_refused_with_the_update_gesture() {
    let s = Scratch::new();
    s.versioned(&s.db(), schema::VERSION + 1);
    let e = Store::open(&s.db()).err().unwrap().to_string();
    assert!(e.contains("newer version") && e.contains("update the fouine binary"), "{e}");
    assert!(!e.contains("delete it"), "on ne fait pas détruire un index qu'une mise à jour suffit à ouvrir : {e}");
}

#[test]
fn read_only_open_refuses_an_older_schema_with_the_same_sentence() {
    let s = Scratch::new();
    s.versioned(&s.db(), 4);
    assert_eq!(Store::open_read_only(&s.db()).err().unwrap().to_string(), Store::open(&s.db()).err().unwrap().to_string());
}

#[test]
fn a_version_five_database_is_asked_to_be_indexed_again() {
    let s = Scratch::new();
    s.versioned(&s.db(), 5);
    for e in [Store::open(&s.db()).err().unwrap(), Store::open_read_only(&s.db()).err().unwrap()] {
        assert!(e.to_string().contains("delete it and index again"), "{e}");
    }
    assert_eq!(s.sql("SELECT v FROM meta WHERE k='schema_version'"), "5", "une base refusée n'est pas touchée");
}

#[test]
fn relocating_a_document_keeps_pages_ocr_queue_and_layout() {
    let s = Scratch::new();
    let store = Store::open(&s.db()).unwrap();
    let id = add(&store, "Users/fixture/Livres/M2SU/cours.pdf");
    store.complete_ocr(id, 1, &ocr_page("tellurium et mesure du rendement", 0.9)).unwrap();
    store.enqueue_ocr(id, &[2], 1).unwrap();
    let before = (s.count("page_src"), s.count("ocr_layout"), s.count("ocr_queue"));
    assert_eq!(before.1, 1);
    store.relocate_docs(&[DocRelocation { id, rel_path: "Users/fixture/Livres/M2 Sorbonne/cours.pdf".into(),
                                          top_folder: "Livres".into(), ext: "pdf".into(), inode: 424_242 }]).unwrap();
    assert_eq!(store.doc_row(id).unwrap().unwrap().record.rel_path, "Users/fixture/Livres/M2 Sorbonne/cours.pdf");
    assert_eq!(s.sql(&format!("SELECT inode FROM docs WHERE id = {id}")), "424242");
    assert_eq!((s.count("page_src"), s.count("ocr_layout"), s.count("ocr_queue")), before);
    assert_eq!(s.count("docs"), 1, "aucun document neuf");
    let q = SearchQuery { fuzzy: FuzzyMode::Off, limit: 20, ..query("tellurium").unwrap() };
    assert_eq!(store.search(&q).unwrap().hits.first().map(|h| h.doc_id), Some(id));
}

#[test]
fn a_swap_of_two_paths_is_one_transaction_without_unique_violation() {
    let s = Scratch::new();
    let store = Store::open(&s.db()).unwrap();
    let (a, b) = (add(&store, "Livres/a.pdf"), add(&store, "Livres/b.pdf"));
    let mv = |id, rel: &str, inode| DocRelocation { id, rel_path: rel.into(), top_folder: "Livres".into(), ext: "pdf".into(), inode };
    store.relocate_docs(&[mv(a, "Livres/b.pdf", 1), mv(b, "Livres/a.pdf", 2)]).unwrap();
    assert_eq!(store.doc_row(a).unwrap().unwrap().record.rel_path, "Livres/b.pdf");
    assert_eq!(store.doc_row(b).unwrap().unwrap().record.rel_path, "Livres/a.pdf");
}

#[test]
fn creating_waits_for_the_named_lock() {
    let s = Scratch::new();
    // Le verrou tenu par un autre index au même nom : on le prend par une base voisine qui le partage.
    let lock = paths::lock(&s.db());
    let f = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(&lock).unwrap();
    rustix::fs::flock(&f, rustix::fs::FlockOperation::NonBlockingLockExclusive).unwrap();
    let e = Store::open_with_timeout(&s.db(), Duration::from_millis(300)).err().unwrap();
    assert!(is_busy(&e), "la création doit échouer sur le verrou NOMMÉ : {e}");
    assert_eq!(s.sql("SELECT count(*) FROM sqlite_master WHERE name='docs'"), "0", "rien n'a été créé");
    drop(f);
    Store::open(&s.db()).unwrap();
    assert_eq!(s.sql("SELECT v FROM meta WHERE k='schema_version'"), schema::VERSION.to_string());
}

#[test]
fn opening_an_up_to_date_database_takes_no_lock() {
    let s = Scratch::new();
    let first = Store::open(&s.db()).unwrap();
    let _held = first.write_lock(LockRole::Daemon).unwrap();
    Store::open_with_timeout(&s.db(), Duration::from_millis(100)).unwrap();
}

#[test]
fn reopening_is_idempotent() {
    let s = Scratch::new();
    let id = {
        let first = Store::open(&s.db()).unwrap();
        let id = add(&first, "Users/fixture/Livres/traite.pdf");
        first.replace_pages(id, &[page(1, "addition électrophile de Markovnikov")]).unwrap();
        id
    };
    let created = s.sql("SELECT v FROM meta WHERE k='created_at'");
    let second = Store::open(&s.db()).unwrap();
    assert_eq!(s.sql("SELECT v FROM meta WHERE k='created_at'"), created, "une réouverture ne réécrit pas la date");
    assert_eq!(s.sql("SELECT v FROM meta WHERE k='schema_version'"), schema::VERSION.to_string());
    assert_eq!(s.count("docs"), 1);
    assert_eq!(second.doc_row(id).unwrap().unwrap().record.rel_path, "Users/fixture/Livres/traite.pdf");
    assert_eq!(s.sql("PRAGMA integrity_check"), "ok");
}
