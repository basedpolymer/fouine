use super::testing::*;
use super::roots::probe_root;
use super::*;
use crate::*;

#[test]
fn une_lecture_interrompue_rend_la_main_et_la_suivante_passe() {
    let db = db();
    let arret = db.read_interrupt();
    let t = std::thread::spawn(move || { std::thread::sleep(std::time::Duration::from_millis(50)); arret.interrupt(); });
    let debut = std::time::Instant::now();
    // Des secondes de calcul sans interruption.
    let longue = db.read(|c| Ok(c.query_row("WITH RECURSIVE r(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM r LIMIT 200000000) SELECT count(*) FROM r", [], |r| r.get::<_, i64>(0))?));
    t.join().unwrap();
    assert!(longue.is_err(), "{longue:?}");
    assert!(debut.elapsed() < std::time::Duration::from_secs(2), "{:?}", debut.elapsed());
    assert_eq!(db.read(|c| Ok(c.query_row("SELECT 1", [], |r| r.get::<_, i64>(0))?)).unwrap(), 1);
}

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

/// Aucune migration. Un index plus récent est refusé et intact ; un plus ancien est refusé par un
/// lecteur, puis vidé par le premier programme qui écrit : restent les dossiers, les volumes et
/// les réglages, la passe relit le reste.
#[test]
fn un_autre_schema_est_refuse_puis_refait() {
    let dir = tempfile::tempdir().unwrap();
    let newer = dir.path().join("v12.db");
    Connection::open(&newer).unwrap().execute_batch(
        "CREATE TABLE meta(k TEXT PRIMARY KEY, v TEXT); INSERT INTO meta VALUES ('schema_version', '12')").unwrap();
    assert!(Store::open(&newer).err().unwrap().to_string().contains("newer version"));
    assert!(Store::open_read_only(&newer).err().unwrap().to_string().contains("newer version"));
    assert_eq!(Connection::open(&newer).unwrap().query_row("SELECT count(*) FROM sqlite_master WHERE name = 'docs'", [], |r| r.get::<_, i64>(0)).unwrap(), 0);

    // Un index d'avant : d'autres colonnes, une table que plus personne ne connaît, des pages.
    let old = dir.path().join("v10.db");
    Connection::open(&old).unwrap().execute_batch("
        CREATE TABLE meta(k TEXT PRIMARY KEY, v TEXT NOT NULL); INSERT INTO meta VALUES ('schema_version', '10');
        CREATE TABLE volumes(uuid TEXT PRIMARY KEY, label TEXT NOT NULL, last_seen REAL, fsevent_id INTEGER NOT NULL DEFAULT 0);
        CREATE TABLE roots(id INTEGER PRIMARY KEY, vol_uuid TEXT NOT NULL, rel_path TEXT NOT NULL, label TEXT NOT NULL, enabled INTEGER NOT NULL DEFAULT 1);
        CREATE TABLE settings(key TEXT PRIMARY KEY, value TEXT NOT NULL, updated_at TEXT NOT NULL);
        CREATE TABLE docs(id INTEGER PRIMARY KEY, autrefois TEXT);
        CREATE TABLE oubliee(x);
        CREATE VIRTUAL TABLE page_fts USING fts5(body);
        INSERT INTO volumes VALUES ('vol-1', 'Disque', 12.0, 99);
        INSERT INTO roots VALUES (7, 'vol-1', 'home/basedpolymer/Cours', 'Cours', 0);
        INSERT INTO settings VALUES ('ocr.jobs', '2', '2026-01-01');
        INSERT INTO docs VALUES (1, 'a.pdf'); INSERT INTO page_fts(rowid, body) VALUES (100001, 'azote');").unwrap();
    let refused = Store::open_read_only(&old).err().unwrap().to_string();
    assert!(refused.contains("too old (schema v10") && refused.contains("fouine index"), "{refused}");
    let db = Store::open(&old).unwrap();
    assert_eq!((db.rebuilt_from(), db.schema_version().unwrap()), (Some(10), Some(schema::VERSION)));
    let roots = db.roots().unwrap();
    assert_eq!((roots.len(), roots[0].id, roots[0].label.as_str(), roots[0].enabled), (1, 7, "Cours", false));
    assert_eq!(db.volumes().unwrap()[0].label, "Disque");
    assert_eq!(db.settings_rows().unwrap()["ocr.jobs"], "2");
    let count = |sql: &str| db.read(|c| Ok(c.query_row(sql, [], |r| r.get::<_, i64>(0))?)).unwrap();
    assert_eq!((count("SELECT count(*) FROM docs"), count("SELECT count(*) FROM page_fts"), count("SELECT count(*) FROM sqlite_master WHERE name = 'oubliee'")), (0, 0, 0));
    // L'index refait sert comme un neuf, et ne se refait pas deux fois.
    let id = db.upsert_doc(&record("a.pdf")).unwrap();
    db.store_extraction(id, &Extraction { pages: vec![page(1, "azote carbonate")], page_count: 1, ..Default::default() }, 1).unwrap();
    drop(db);
    let again = Store::open(&old).unwrap();
    assert_eq!((again.rebuilt_from(), count_docs(&again)), (None, 1));
    assert!(Store::open_read_only(&old).is_ok());
}
fn count_docs(s: &Store) -> i64 { s.read(|c| Ok(c.query_row("SELECT count(*) FROM docs", [], |r| r.get(0))?)).unwrap() }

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

/// Un scan qui porte son titre courant en vrai texte : le titre se cherche en attendant, la lecture le
/// remplace si elle rend davantage, et une relecture du fichier ne la perd pas.
#[test]
fn le_peu_de_texte_ecrit_sert_en_attendant_la_reconnaissance() {
    let db = db();
    let id = db.upsert_doc(&record("scan.pdf")).unwrap();
    let read = Extraction { pages: vec![page(1, "Titre courant 285"), page(2, "Titre courant 286")], page_count: 2, ocr_candidates: vec![1, 2], meta: DocMeta::default() };
    db.store_extraction(id, &read, 2).unwrap();
    assert_eq!((db.ints("SELECT rowid % 10 FROM page_fts WHERE page_fts MATCH 'courant' ORDER BY rowid"), db.ints("SELECT page FROM ocr_queue ORDER BY page")), (vec![1, 2], vec![1, 2]));
    db.complete_ocr(id, 1, &ocr_page("Titre courant 285 et tout le corps de la page", 0.9)).unwrap();
    db.complete_ocr(id, 2, &ocr_page("Titre", 0.4)).unwrap();
    let after = || (db.ints("SELECT src FROM page_src ORDER BY page"), db.ints("SELECT count(*) FROM page_fts WHERE page_fts MATCH 'corps'"), db.ints("SELECT count(*) FROM page_fts WHERE page_fts MATCH '286'"));
    assert_eq!(after(), (vec![2, 0], vec![1], vec![1]), "la page 2 garde ce qui est écrit");
    assert_eq!(db.doc_row(id).unwrap().unwrap().record.ocr_state, OcrState::Done);
    db.store_extraction(id, &read, 2).unwrap();
    assert_eq!(after(), (vec![2, 0], vec![1], vec![1]));
    assert_eq!((db.ints("SELECT page FROM ocr_queue"), db.ocr_layout(id, 1).unwrap().is_some()), (vec![2], true));
}

#[test]
fn trois_echecs_et_abandon() {
    let db = db();
    let id = db.upsert_doc(&record("e.pdf")).unwrap();
    db.enqueue_ocr(id, &[5], 1).unwrap();
    for _ in 0..2 { db.fail_ocr(id, 5, "why").unwrap(); }
    assert_eq!(db.ints("SELECT attempts FROM ocr_queue"), [2]);
    db.fail_ocr(id, 5, "why").unwrap();
    assert_eq!(db.ints("SELECT count(*) FROM ocr_queue"), [0]);
    assert_eq!(db.doc_row(id).unwrap().unwrap().record.ocr_state, OcrState::Failed);
}

/// Une page abandonnée se retente à la demande ; celles qui ont été lues ne se relisent pas.
#[test]
fn une_page_abandonnee_se_retente() {
    let db = db();
    let id = db.upsert_doc(&record("e.mp4")).unwrap();
    db.store_extraction(id, &Extraction { pages: vec![], page_count: 3, ocr_candidates: vec![1, 2, 3], meta: DocMeta::default() }, 4).unwrap();
    for p in [1, 3] { db.complete_transcript(id, p, "[00:01] Bonjour", &[1.0], "m").unwrap(); }
    assert_eq!(db.retry_given_up(id).unwrap(), 0, "elle attend encore son tour");
    for _ in 0..3 { db.fail_ocr(id, 2, "why").unwrap(); }
    assert_eq!(db.retry_given_up(id).unwrap(), 1);
    assert_eq!(db.ints("SELECT page FROM ocr_queue"), [2]);
    let d = db.doc_row(id).unwrap().unwrap().record;
    assert_eq!((d.ocr_state, d.err), (OcrState::Queued, None));
    db.complete_transcript(id, 2, "[10:00] Suite", &[600.0], "m").unwrap();
    assert_eq!((db.doc_row(id).unwrap().unwrap().record.ocr_state, db.retry_given_up(id).unwrap()), (OcrState::Done, 0));
}

#[test]
fn un_enregistrement_se_range_par_morceaux() {
    let db = db();
    let queue = |name: &str, pages: Vec<PageText>, waiting: &[u32]| {
        let id = db.upsert_doc(&record(name)).unwrap();
        let meta = DocMeta { lang: Some("en".into()), ..Default::default() };
        db.store_extraction(id, &Extraction { pages, page_count: 3, ocr_candidates: waiting.to_vec(), meta }, 4).unwrap();
        id
    };
    let state = |id| { let d = db.doc_row(id).unwrap().unwrap().record; (d.state, d.ocr_state, d.lang) };
    let a = queue("a.mp3", vec![page(1, "Title: x")], &[2, 3]);
    db.complete_transcript(a, 2, "[00:01] Bon jour", &[1.234, 600.5], "m").unwrap();
    assert_eq!(state(a), (DocState::Extracted, OcrState::Partial, Some("en".into())));
    db.complete_transcript(a, 3, "", &[], "m").unwrap();
    assert_eq!(state(a), (DocState::Extracted, OcrState::Done, None));
    assert_eq!((db.word_times(a, 2).unwrap(), db.word_times(a, 1).unwrap(), db.ocr_layout(a, 2).unwrap()), (Some(vec![1.23, 600.5]), None, None));
    let silent = queue("b.mp3", vec![], &[1]);
    db.complete_transcript(silent, 1, "", &[], "m").unwrap();
    assert_eq!(state(silent).0, DocState::Skipped);

    // Le réglage change : seuls bougent ceux qu'on n'a jamais écoutés.
    let (waiting, unheard) = (queue("c.mp3", vec![], &[1]), queue("d.mp3", vec![page(1, "Title: y")], &[]));
    let scan = queue("e.pdf", vec![], &[1]);
    let long = db.upsert_doc(&record("f.mp3")).unwrap();
    let too_long = || db.set_doc_state(long, DocState::Skipped, Some("no metadata (longer than 60 min)")).unwrap();
    too_long();
    assert_eq!((db.refresh_transcription(&["mp3"], 60).unwrap(), state(long).0), (1, DocState::Skipped));
    db.set_doc_state(unheard, DocState::Extracted, None).unwrap();
    // Un relevé XML nommé « .mp3 », lu comme du XML : jamais remis à lire.
    let data = queue("g.mp3", vec![page(1, "Flexion")], &[]);
    db.set_doc_state(data, DocState::Extracted, Some("read as xml: the content does not match the extension")).unwrap();
    assert_eq!(db.refresh_transcription(&["mp3"], 120).unwrap(), 2);
    assert_eq!(state(data).0, DocState::Extracted);
    assert_eq!((state(unheard).0, state(waiting).0, state(silent).0), (DocState::Discovered, DocState::Extracted, DocState::Skipped));
    assert_eq!(db.refresh_transcription(&["mp3"], 0).unwrap(), 1);
    assert_eq!((state(waiting).1, state(scan).1), (OcrState::NotNeeded, OcrState::Queued));
}

#[test]
fn filtrer_la_file() {
    let db = db();
    let ids: Vec<_> = ["a.pdf", "b.mp3", "c.png"].iter().map(|n| db.upsert_doc(&record(n)).unwrap()).collect();
    for id in &ids { db.enqueue_ocr(*id, &[1], 1).unwrap(); }
    let found = |f: OcrFilter| { let mut v: Vec<_> = db.pending_ocr_pages(&f, 9).unwrap().into_iter().map(|p| p.ext).collect(); v.sort(); v.join(" ") };
    let mp3 = || vec!["mp3".to_owned()];
    assert_eq!(found(OcrFilter::default()), "mp3 pdf png");
    assert_eq!(found(OcrFilter { only_ext: mp3(), ..Default::default() }), "mp3");
    assert_eq!(found(OcrFilter { not_ext: mp3(), folder: Some("Livres".into()), ..Default::default() }), "pdf png");
    assert_eq!(found(OcrFilter { document: Some(ids[0]), ..Default::default() }), "pdf");
    assert_eq!(found(OcrFilter { not_volumes: vec!["TEST-VOL".into()], ..Default::default() }), "");
    assert_eq!(found(OcrFilter { folder: Some("Autre".into()), ..Default::default() }), "");
}

#[test]
fn file_ocr_priorite_puis_document_le_plus_court() {
    let db = db();
    let ids: Vec<_> = ["long.pdf", "court.pdf", "urgent.pdf"].iter().map(|n| db.upsert_doc(&record(n)).unwrap()).collect();
    db.enqueue_ocr(ids[0], &[1, 2, 3], 2).unwrap();
    db.enqueue_ocr(ids[1], &[1, 2], 2).unwrap();
    db.enqueue_ocr(ids[2], &[1, 2, 3, 4], 0).unwrap();
    db.fail_ocr(ids[1], 1, "why").unwrap();
    let order: Vec<_> = db.pending_ocr_pages(&Default::default(), 100).unwrap().iter().map(|p| (p.doc_id, p.page)).collect();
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

#[test]
fn sauvegarde() {
    let db = db();
    db.doc("a.pdf", &["azote"]);
    let out = tempfile::tempdir().unwrap();
    let to = out.path().join("sous/copie.db");
    let r = db.backup(&to, false).unwrap();
    assert_eq!((r.quick_check.as_str(), std::fs::metadata(&to).unwrap().permissions().mode() & 0o777), ("ok", 0o600));
    assert_eq!(Store::open_read_only(&to).unwrap().stats().unwrap().pages_indexed, 1);
    let say = |r: Result<BackupReport>| r.unwrap_err().to_string();
    assert!(say(db.backup(&to, false)).contains("already exists"));
    assert!(say(db.backup(db.path(), true)).contains("source database"));
    assert!(say(db.backup(&db.dir.path().join("x.db"), true)).contains("inside the database directory"));
    db.doc("b.pdf", &["carbone"]);
    db.backup(&to, true).unwrap();
    assert_eq!(Store::open_immutable(&to).unwrap().stats().unwrap().docs_total, 2);
    let left: Vec<_> = std::fs::read_dir(to.parent().unwrap()).unwrap().flatten().map(|e| e.file_name()).collect();
    assert_eq!(left, ["copie.db"]);
}

#[test]
fn entretien_et_controle() {
    let db = db();
    let a = db.doc("a.pdf", &["azote"; 400]);
    db.write(|c| Ok(c.execute_batch("DELETE FROM docs_fts; UPDATE docs SET ocr_state = 4, err = 'OCR gave up after 3 attempts (page 1)'")?)).unwrap();
    assert!(!db.deep_check(|_| {}).unwrap().doc_names.consistent);
    let r = db.maintain(MaintainOptions { repair: true, ..Default::default() }, |_| {}).unwrap();
    assert_eq!((r.ocr_failures_cleared, r.vacuum_executed), (Some(1), false));
    let d = db.doc_row(a).unwrap().unwrap().record;
    assert_eq!((d.ocr_state, d.err), (OcrState::NotNeeded, None));
    db.remove_docs(&[a]).unwrap();
    let r = db.maintain(MaintainOptions { vacuum: true, ..Default::default() }, |_| {}).unwrap();
    assert!(r.vacuum_executed && r.freelist_before > 0 && r.freelist_after == 0 && r.bytes_reclaimed > 0, "{r:?}");
    let c = db.deep_check(|_| {}).unwrap();
    assert_eq!((c.quick_check.as_str(), c.fts_integrity.as_str(), c.doc_names.consistent), ("ok", "ok", true));
    assert_eq!(db.lock_status(), LockStatus::Free);
}

#[test]
fn remettre_en_file() {
    let db = db();
    let id = db.upsert_doc(&record("s.pdf")).unwrap();
    for (p, conf) in [(1, 0.9), (2, 0.4), (3, 0.0)] { db.complete_ocr(id, p, &ocr_page("une page bien reconnue ici", conf)).unwrap(); }
    let s = db.stats().unwrap();
    assert_eq!((s.pages_ocr, s.pages_ocr_low_conf, s.pages_ocr_no_lines), (3, 1, 1));
    assert_eq!(db.requeue_ocr(OcrPopulation::Doubtful, None, 10).unwrap().requeued, 1);
    let r = db.requeue_ocr_page(id, 2).unwrap();
    assert_eq!((r.requeued, r.already_queued), (0, 1));
    assert!(db.requeue_ocr_page(id, 9).is_err());
    assert_eq!(db.set_ocr_priorities(&[(id, 0)]).unwrap(), 1);
    assert_eq!((db.pending_ocr_pages(&Default::default(), 9).unwrap()[0].priority, db.ocr_queue_length().unwrap()), (0, 1));
}

#[test]
fn listes() {
    let db = db();
    let (a, b) = (db.doc("x/100%_a.pdf", &["un", "deux"]), db.doc("x/b.md", &["trois"]));
    db.set_doc_state(b, DocState::Failed, Some("cassé")).unwrap();
    db.set_doc_language(a, Some("fr")).unwrap();
    let ids = |f: DocumentFilter| db.list_documents(&f, DocumentOrder::Path, 10, 0).unwrap().iter().map(|d| d.id).collect::<Vec<_>>();
    assert_eq!(ids(DocumentFilter { path_contains: Some("0%_".into()), ..Default::default() }), [a]);
    assert_eq!(ids(DocumentFilter { ext: Some(".MD".into()), ..Default::default() }), [b]);
    assert_eq!(ids(DocumentFilter { states: Some(vec![]), ..Default::default() }), [0i64; 0]);
    assert_eq!(db.count_documents(&Default::default()).unwrap(), 2);
    assert_eq!(db.unreadable_documents(9).unwrap()[0].id, b);
    assert_eq!(db.known_languages(&["Livres".into()]).unwrap(), ["fr"]);
    assert_eq!(db.unknown_doc_ids(&[a, 77, 77]).unwrap(), [77]);
    assert_eq!(db.indexed_page_counts(&[a, b, 77]).unwrap(), [(a, 2), (b, 1)].into());
    assert_eq!((db.text_pages(a).unwrap(), db.page_texts(a, 2, 9).unwrap()), (vec![1, 2], vec![(2, "deux".to_owned())]));
    assert_eq!(db.documents_changed(0.0, 9).unwrap().len(), 2);
    // Ni les mots de moins de quatre lettres ni ceux qui portent un chiffre.
    assert_eq!(db.warm_vocabulary_with(&["mot neuf tout nouveau, 123456 et h2so4".into()]).unwrap(), 3);
    assert_eq!(db.warm_vocabulary_with(&["mot neuf tout nouveau".into()]).unwrap(), 0);
}

#[test]
fn racines_emboitees() {
    let db = db();
    let home = db.dir.path().join("maison");
    std::fs::create_dir_all(home.join("Cours/TD")).unwrap();
    let add = |p: &str| db.add_root(&home.join(p), None).unwrap();
    let (all, cours, td) = (add(""), add("Cours"), add("Cours/TD"));
    let roots = db.roots().unwrap();
    let doc = |rel: &str, label: &str| db.upsert_doc(&DocRecord { vol_uuid: roots[0].vol_uuid.clone(), top_folder: label.into(),
        ..record(&format!("{}/{rel}", roots[0].rel_path)) }).unwrap();
    let (a, b, c) = (doc("a.pdf", "maison"), doc("Cours/b.pdf", "Cours"), doc("Cours/TD/c.pdf", "TD"));
    db.complete_ocr(b, 1, &ocr_page("une page bien reconnue ici", 0.9)).unwrap();
    let label = |id| db.doc_row(id).unwrap().map(|d| d.record.top_folder);
    db.set_root_label(all, "Tout").unwrap();
    assert_eq!([a, b, c].map(label), [Some("Tout".into()), Some("Cours".into()), Some("TD".into())]);
    db.remove_root(cours).unwrap();
    assert_eq!([a, b, c].map(label), [Some("Tout".into()), Some("Tout".into()), Some("TD".into())]);
    assert!(db.page_text(b, 1).unwrap().is_some(), "l'OCR reste");
    db.remove_root(all).unwrap();
    assert_eq!([a, b, c].map(label), [None, None, Some("TD".into())]);
    db.remove_root(td).unwrap();
    assert_eq!(db.docs_count(), 0);
}

#[test]
fn la_sonde_n_ouvre_aucun_fichier() {
    let dir = tempfile::tempdir().unwrap();
    let secret = dir.path().join("cle.txt");
    std::fs::write(&secret, "x").unwrap();
    // Illisible : l'ouvrir échouerait, et la racine serait refusée.
    std::fs::set_permissions(&secret, Permissions::from_mode(0o000)).unwrap();
    probe_root(dir.path()).unwrap();
    std::fs::set_permissions(dir.path(), Permissions::from_mode(0o000)).unwrap();
    assert!(probe_root(dir.path()).unwrap_err().to_string().contains("read denied"));
    std::fs::set_permissions(dir.path(), Permissions::from_mode(0o700)).unwrap();
    assert!(probe_root(&dir.path().join("absent")).unwrap_err().to_string().contains("not found"));
}

#[test]
fn vocabulaire_au_fil_des_passes() {
    let db = db();
    let pass = |name: &str, text: &str| {
        let id = db.upsert_doc(&record(name)).unwrap();
        db.store_extraction(id, &Extraction { pages: vec![page(1, text)], page_count: 1, ..Default::default() }, 1).unwrap();
        db.warm_vocabulary().unwrap();
        db.ints("SELECT count(*) FROM vocab_seen UNION ALL SELECT count(*) FROM vocab_tri")
    };
    assert_eq!(pass("a.pdf", "azote carbone"), [2, 2]);
    assert_eq!(pass("b.pdf", "azote oxygene"), [3, 3]);
    db.warm_vocabulary().unwrap();
    assert_eq!(db.ints("SELECT count(*) FROM vocab_tri"), [3]);
}

#[test]
fn un_lecteur_change_fait_relire_ses_extensions_seulement() {
    let db = db();
    let a = db.doc("a.pptx", &["diapositive"]);
    let b = db.doc("b.PPTX", &["diapositive"]);
    let c = db.doc("c.pdf", &["page"]);
    for id in [a, b, c] { db.set_doc_state(id, DocState::Extracted, None).unwrap(); }
    let states = || db.ints("SELECT state FROM docs ORDER BY id");
    // Un index qui ne garde pas encore de numéros les prend sans rien relire.
    assert_eq!(db.reread_for_readers(&[("pptx", 1)]).unwrap(), 0);
    assert_eq!(db.reread_for_readers(&[("pptx", 1)]).unwrap(), 0);
    assert_eq!(states(), [1, 1, 1]);
    assert_eq!(db.reread_for_readers(&[("pptx", 2)]).unwrap(), 2, "l'extension se compare sans la casse");
    assert_eq!(states(), [0, 0, 1]);
    // Une extension qui entre dans la table est relue, pas celle dont le numéro n'a pas bougé ; le
    // texte reste cherchable en attendant.
    db.set_doc_state(a, DocState::Extracted, None).unwrap();
    assert_eq!(db.reread_for_readers(&[("pptx", 2), ("pdf", 1)]).unwrap(), 1);
    assert_eq!(states(), [1, 0, 0]);
    assert_eq!(db.ints("SELECT count(*) FROM page_fts"), [3]);
}

#[test]
fn une_relecture_garde_les_scans_d_un_fichier_inchange() {
    let db = db();
    let id = db.upsert_doc(&record("s.pdf")).unwrap();
    let lecture = |count: u32| Extraction { pages: vec![page(1, "texte natif")], page_count: count, ocr_candidates: vec![2, 3], ..Default::default() };
    db.store_extraction(id, &lecture(3), 1).unwrap();
    db.complete_ocr(id, 2, &ocr_page("une page bien reconnue ici", 0.9)).unwrap();
    let queue = || db.ints("SELECT page FROM ocr_queue ORDER BY page");
    let recognized = || db.ints("SELECT page FROM page_src WHERE src = 2 ORDER BY page");
    let words = |w: &str| db.ints(&format!("SELECT count(*) FROM page_fts WHERE page_fts MATCH '{w}'"))[0];
    // Relu pour un lecteur nouveau : la page 2 reste, seule la 3 attend.
    db.set_doc_state(id, DocState::Discovered, None).unwrap();
    let e = lecture(3);
    let filed = db.file_documents(&[Filing::Extracted { id, extraction: &e, ocr_priority: 1 }]).unwrap();
    assert_eq!(filed.into_iter().map(Result::unwrap).collect::<Vec<_>>(), [1], "une page mise en file, pas deux");
    assert_eq!((queue(), recognized(), words("reconnue"), words("natif")), (vec![3], vec![2], 1, 1));
    assert_eq!(db.ints("SELECT count(*) FROM ocr_layout"), [1]);
    // Tout reconnu, puis relu : rien n'attend, le document reste fini.
    db.complete_ocr(id, 3, &ocr_page("une autre page reconnue", 0.9)).unwrap();
    db.store_extraction(id, &lecture(3), 1).unwrap();
    assert_eq!((queue(), recognized()), (vec![], vec![2, 3]));
    assert_eq!(db.doc_row(id).unwrap().unwrap().record.ocr_state, OcrState::Done);
    // Un autre nombre de pages : les numéros ne désignent peut-être plus les mêmes images.
    db.store_extraction(id, &lecture(4), 1).unwrap();
    assert_eq!((queue(), recognized(), words("reconnue")), (vec![2, 3], vec![], 0));
    // Un fichier modifié perd ce qui en avait été reconnu.
    db.complete_ocr(id, 2, &ocr_page("une page bien reconnue ici", 0.9)).unwrap();
    db.upsert_doc(&DocRecord { size: 2_000, ..record("s.pdf") }).unwrap();
    db.store_extraction(id, &lecture(4), 1).unwrap();
    assert_eq!((queue(), recognized(), words("reconnue")), (vec![2, 3], vec![], 0));
}
