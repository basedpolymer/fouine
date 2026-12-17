use super::testing::*;
use super::*;
use crate::*;

#[test]
fn sqlite_sans_le_bogue_wal() { assert!(rusqlite::version_number() >= 3_051_003, "{}", rusqlite::version()); }

#[test]
fn index_neuf_ferme_et_complet() {
    let db = db();
    db.doc("a.pdf", &["azote"]);
    let _g = db.write_lock(LockRole::Cli).unwrap();
    for name in ["fouine.db", "fouine.db-wal", "fouine.db-shm", "fouine.lock"] {
        let m = std::fs::metadata(db.dir.path().join(name)).unwrap();
        assert_eq!(m.permissions().mode() & 0o777, 0o600, "{name}");
    }
    let pragma = |p: &str| db.with_writer(|c| Ok(c.pragma_query_value(None, p, |r| r.get::<_, rusqlite::types::Value>(0))?));
    assert_eq!(pragma("journal_mode").unwrap(), "wal".to_string().into());
    for (p, v) in [("synchronous", 1), ("foreign_keys", 1), ("busy_timeout", 5000)] {
        assert_eq!(pragma(p).unwrap(), v.into(), "{p}");
    }
}

#[test]
fn lecture_seule_ne_cree_rien_et_n_ecrit_rien() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("x/fouine.db");
    assert!(Store::open_read_only(&p).err().unwrap().to_string().contains("no Fouine index"));
    assert!(!p.parent().unwrap().exists());
    assert!(Store::open_read_only(dir.path()).err().unwrap().to_string().contains("is a folder"));
    drop(Store::open(&p).unwrap());
    let ro = Store::open_read_only(&p).unwrap();
    assert_eq!(ro.roots().unwrap(), []);
    assert!(ro.write_setting("a", "b").is_err());
    assert!(ro.upsert_doc(&record("a.pdf")).is_err());
}

#[test]
fn autre_version_refusee_et_intacte() {
    let dir = tempfile::tempdir().unwrap();
    for (v, word) in [(9, "too old"), (11, "newer version")] {
        let p = dir.path().join(format!("v{v}.db"));
        Connection::open(&p).unwrap().execute_batch(&format!(
            "CREATE TABLE meta(k TEXT PRIMARY KEY, v TEXT); INSERT INTO meta VALUES ('schema_version', '{v}')")).unwrap();
        assert!(Store::open(&p).err().unwrap().to_string().contains(word));
        assert!(Store::open_read_only(&p).err().unwrap().to_string().contains(word));
        let n: i64 = Connection::open(&p).unwrap()
            .query_row("SELECT count(*) FROM sqlite_master WHERE name = 'docs'", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 0);
    }
}

#[test]
fn verrou_nomme() {
    let db = db();
    let other = Store::open_with_timeout(db.path(), Duration::from_millis(80)).unwrap();
    let guard = db.write_lock(LockRole::Daemon).unwrap();
    db.upsert_doc(&record("a.pdf")).unwrap();
    assert!(matches!(db.lock_status(), LockStatus::Held(h) if h.role == LockRole::Daemon), "l'écriture couverte ne rend pas le verrou");
    let e = other.upsert_doc(&record("b.pdf")).unwrap_err();
    assert!(is_busy(&e) && e.to_string().contains("the agent (pid "), "{e}");
    assert_eq!(e.exit_code(), 3);
    other.write_setting("ocr.jobs", "2").unwrap();
    assert_eq!(other.docs_count(), 1, "une lecture passe toujours");
    drop(guard);
    assert_eq!(db.lock_status(), LockStatus::Free);
    other.upsert_doc(&record("b.pdf")).unwrap();
}
impl Store { fn docs_count(&self) -> i64 { self.read(|c| Ok(c.query_row("SELECT count(*) FROM docs", [], |r| r.get(0))?)).unwrap() } }

#[test]
fn nom_laisse_par_un_mort() {
    let db = db();
    let lock = db.dir.path().join("fouine.lock");
    std::fs::write(&lock, "fouine-lock 1 pid=1 role=app since=2026-01-01T00:00:00Z\n").unwrap();
    assert_eq!(db.lock_status(), LockStatus::Free);
    assert_eq!(std::fs::read(&lock).unwrap(), b"");
}

#[test]
fn rowid_structure_et_suppression_par_plage() {
    let db = db();
    let a = db.doc("a.pdf", &["azote", "reduction"]);
    let b = db.doc("b.pdf", &["autre"]);
    db.remove_docs(&[a]).unwrap();
    assert_eq!(db.ints("SELECT rowid FROM page_fts"), [schema::rowid(b, 1)]);
    for t in ["page_src", "docs", "docs_fts"] { assert_eq!(db.ints(&format!("SELECT count(*) FROM {t}")), [1], "{t}"); }
}

#[test]
fn repaginer_purge_file_et_boites_sans_toucher_le_voisin() {
    let db = db();
    let (a, b) = (db.doc("a.pdf", &["x"; 5]), db.doc("b.pdf", &["x"; 3]));
    for id in [a, b] {
        db.complete_ocr(id, 3, &ocr_page("une page bien reconnue ici", 0.9)).unwrap();
        db.enqueue_ocr(id, &[1, 2, 3], 2).unwrap();
    }
    db.replace_pages(a, &[page(1, "un"), page(2, "deux")]).unwrap();
    assert_eq!(db.ints(&format!("SELECT page FROM ocr_queue WHERE doc_id = {a}")), [1, 2]);
    assert_eq!(db.ocr_layout(a, 3).unwrap(), None);
    assert!(db.ocr_layout(b, 3).unwrap().is_some());
    db.replace_pages(a, &[]).unwrap();
    assert_eq!(db.ints(&format!("SELECT count(*) FROM ocr_queue WHERE doc_id = {a}")), [0]);
    assert_eq!(db.ints(&format!("SELECT count(*) FROM ocr_queue WHERE doc_id = {b}")), [3]);
}

#[test]
fn document_trop_long_refuse_sans_rien_ecrire() {
    let db = db();
    let id = db.doc("a.pdf", &[]);
    let e = db.replace_pages(id, &[page(1, "a"), page(100_000, "b")]).unwrap_err();
    assert!(e.to_string().contains("document too long"));
    assert_eq!(db.ints("SELECT count(*) FROM page_fts"), [0]);
    db.replace_pages(id, &[page(schema::MAX_PAGE, "a")]).unwrap();
}

#[test]
fn upsert_sans_effet_si_rien_n_a_bouge() {
    let db = db();
    let mut r = record("d.pdf");
    let id = db.upsert_doc(&r).unwrap();
    db.store_extraction(id, &Extraction { page_count: 320, ocr_candidates: vec![3], ..Default::default() }, 2).unwrap();
    assert_eq!(db.upsert_docs(&[r.clone()]).unwrap(), [id]);
    let d = db.doc_row(id).unwrap().unwrap().record;
    assert_eq!((d.state, d.ocr_state, d.n_pages), (DocState::Extracted, OcrState::Queued, 320));
    r.mtime += 1.0;
    assert_eq!(db.upsert_doc(&r).unwrap(), id);
    let d = db.doc_row(id).unwrap().unwrap().record;
    assert_eq!((d.state, d.ocr_state), (DocState::Discovered, OcrState::NotNeeded));
    assert_eq!(db.ints("SELECT count(*) FROM ocr_queue"), [0]);
}

#[test]
fn lecture_rangee_en_une_fois() {
    let db = db();
    let id = db.upsert_doc(&record("d.pdf")).unwrap();
    let e = Extraction { pages: vec![page(1, "e\u{301}te\u{301}")], page_count: 2, ocr_candidates: vec![2],
        meta: DocMeta { lang: Some("fr".into()), doc_date: Some(43_200.0), note: Some("2 attachments skipped".into()), ..Default::default() } };
    db.store_extraction(id, &e, 1).unwrap();
    let d = db.doc_row(id).unwrap().unwrap().record;
    assert_eq!((d.n_pages, d.lang.as_deref(), d.doc_date, d.err.as_deref()), (2, Some("fr"), Some(43_200.0), Some("2 attachments skipped")));
    assert_eq!(db.ints("SELECT nchars FROM page_src"), [3], "compté en graphèmes");
    db.complete_ocr(id, 2, &ocr_page("une page bien reconnue ici", 0.9)).unwrap();
    assert_eq!(db.doc_row(id).unwrap().unwrap().record.ocr_state, OcrState::Done);
}

#[test]
fn page_reconnue_trop_courte() {
    let db = db();
    let id = db.upsert_doc(&record("s.pdf")).unwrap();
    db.enqueue_ocr(id, &[1, 2], 0).unwrap();
    db.complete_ocr(id, 1, &ocr_page("court", 0.9)).unwrap();
    assert_eq!(db.ints("SELECT count(*) FROM page_fts"), [0]);
    assert_eq!(db.ints("SELECT nchars FROM page_src"), [0]);
    assert_eq!(db.doc_row(id).unwrap().unwrap().record.ocr_state, OcrState::Partial);
    assert_eq!(db.ocr_layout(id, 1).unwrap().unwrap()[0].text, "court");
}

#[test]
fn trois_echecs_et_abandon() {
    let db = db();
    let id = db.upsert_doc(&record("e.pdf")).unwrap();
    db.enqueue_ocr(id, &[5], 1).unwrap();
    for _ in 0..2 { db.fail_ocr(id, 5).unwrap(); }
    assert_eq!(db.ints("SELECT attempts FROM ocr_queue"), [2]);
    db.fail_ocr(id, 5).unwrap();
    assert_eq!(db.ints("SELECT count(*) FROM ocr_queue"), [0]);
    assert_eq!(db.doc_row(id).unwrap().unwrap().record.ocr_state, OcrState::Failed);
}

#[test]
fn file_ocr_priorite_puis_document_le_plus_court() {
    let db = db();
    let ids: Vec<_> = ["long.pdf", "court.pdf", "urgent.pdf"].iter().map(|n| db.upsert_doc(&record(n)).unwrap()).collect();
    db.enqueue_ocr(ids[0], &[1, 2, 3], 2).unwrap();
    db.enqueue_ocr(ids[1], &[1, 2], 2).unwrap();
    db.enqueue_ocr(ids[2], &[1, 2, 3, 4], 0).unwrap();
    db.fail_ocr(ids[1], 1).unwrap();
    let order: Vec<_> = db.pending_ocr_pages(100).unwrap().iter().map(|p| (p.doc_id, p.page)).collect();
    let (l, c, u) = (ids[0], ids[1], ids[2]);
    assert_eq!(order, [(u, 1), (u, 2), (u, 3), (u, 4), (c, 2), (l, 1), (l, 2), (l, 3), (c, 1)]);
}

#[test]
fn deplacements_croises() {
    let db = db();
    let (a, b) = (db.doc("a.pdf", &["un"]), db.doc("b.pdf", &["deux"]));
    let to = |id, p: &str| DocRelocation { id, rel_path: p.into(), top_folder: "Cours".into(), ext: "pdf".into(), inode: 7 };
    db.relocate_docs(&[to(a, "b.pdf"), to(b, "a.pdf")]).unwrap();
    assert_eq!(db.doc_id("TEST-VOL", "b.pdf").unwrap(), Some(a));
    assert_eq!(db.ints("SELECT rowid FROM docs_fts WHERE docs_fts MATCH 'a'"), [b]);
    assert_eq!(db.ints("SELECT count(*) FROM page_fts"), [2]);
}

#[test]
fn racines() {
    let db = db();
    let dir = db.dir.path().join("racine");
    assert!(matches!(db.add_root(&dir, None), Err(FouineError::RootUnreadable { .. })));
    std::fs::create_dir(&dir).unwrap();
    let id = db.add_root(&dir, None).unwrap();
    std::fs::create_dir(db.dir.path().join("racine2")).unwrap();
    db.add_root(&db.dir.path().join("racine2"), Some("racine")).unwrap();
    let roots = db.roots().unwrap();
    assert_eq!((roots[0].label.as_str(), roots[1].label.as_str()), ("racine", "racine 2"));
    let mk = |rel: String| DocRecord { vol_uuid: roots[0].vol_uuid.clone(), ..record(&rel) };
    let inside = db.upsert_doc(&mk(format!("{}/f.txt", roots[0].rel_path))).unwrap();
    db.upsert_doc(&mk(format!("{}/g.txt", roots[1].rel_path))).unwrap();
    assert_eq!(db.docs_under_root(id).unwrap().iter().map(|d| d.id).collect::<Vec<_>>(), [inside]);
    db.set_ignore_rules_json(id, Some("[\"*.md\"]")).unwrap();
    assert_eq!(db.ignore_rules_json(id).unwrap().as_deref(), Some("[\"*.md\"]"));
    assert!(db.set_ignore_rules_json(99, None).is_err());
    assert_eq!(db.set_root_label(id, "Cours").unwrap(), "Cours");
    assert_eq!(db.doc_row(inside).unwrap().unwrap().record.top_folder, "Cours");
    db.set_root_enabled(id, false).unwrap();
    assert!(!db.roots().unwrap()[0].enabled);
    db.remove_root(id).unwrap();
    assert_eq!((db.roots().unwrap().len(), db.docs_count()), (1, 1));
}

#[test]
fn reglages_bruts() {
    let db = db();
    db.write_setting("ocr.jobs", "2").unwrap();
    db.write_setting("ocr.jobs", "3").unwrap();
    assert_eq!(db.settings_rows().unwrap()["ocr.jobs"], "3");
    db.remove_setting("ocr.jobs").unwrap();
    assert!(db.settings_rows().unwrap().is_empty());
}
