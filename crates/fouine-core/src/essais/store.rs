//! `StoreTests.swift` : droits des fichiers, rowid structuré, `replace_pages`, delta sans effet,
//! file d'OCR, racines, statistiques, documents illisibles, verrou d'écriture.
//!
//! Écarts dits ici : le curseur FSEvents n'a pas d'équivalent sous Linux (inotify ne reprend
//! pas là où il s'était arrêté) ; la colonne reste pour les index venus du Mac. Le verrou se
//! tient par une garde (`write_lock`) et chaque écriture isolée le rend aussitôt : le Swift le
//! gardait depuis la première écriture jusqu'à `releaseWriteLock`. Une page −1 et une limite −1
//! ne s'écrivent pas en Rust (entiers non signés). Le refus d'un volume absent à l'OCR vit dans
//! `fouine ocr`, pas dans la file.
use super::*;
use crate::store::{decode_layout, encode_layout};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::Duration;

fn mode(p: &Path) -> u32 { std::fs::metadata(p).unwrap().permissions().mode() & 0o777 }
fn one(db: &Store, sql: &str) -> i64 { ints(db, sql)[0] }
fn layout_rows(db: &Store, doc: i64) -> Vec<i64> {
    let (lo, hi) = schema::rowid_range(doc);
    ints(db, &format!("SELECT rowid % 100000 FROM ocr_layout WHERE rowid BETWEEN {lo} AND {hi} ORDER BY rowid"))
}
fn texts(range: std::ops::RangeInclusive<u32>, f: impl Fn(u32) -> String) -> Vec<PageText> { range.map(|n| page(n, &f(n))).collect() }

#[test]
fn fresh_database_files_are_owner_only() {
    let db = db();
    let doc = add(&db, "Users/essai/Livres/droits.pdf");
    set_pages(&db, doc, &[(1, "azote enthalpie")]);
    let _guard = db.write_lock(LockRole::Cli).unwrap();
    for name in ["fouine.db", "fouine.db-wal", "fouine.db-shm", "fouine.lock"] {
        let p = db.dir.path().join(name);
        assert!(p.exists(), "{name} devrait exister");
        assert_eq!(mode(&p), 0o600, "{name}");
    }
}

#[test]
fn a_non_default_directory_is_left_alone() {
    let parent = tempfile::tempdir().unwrap();
    let dir = parent.path().join("partage");
    std::fs::create_dir(&dir).unwrap();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    let store = Store::open(&dir.join("fouine.db")).unwrap();
    store.upsert_doc(&testing::record("a.pdf")).unwrap();
    assert_eq!(mode(&dir), 0o755, "un dossier choisi par FOUINE_DB garde ses droits");
}

#[test]
fn structured_row_ids() {
    let db = db();
    let doc = add(&db, "Users/alice/Livres/a.pdf");
    set_pages(&db, doc, &[(1, "première page azote"), (2, "deuxième page reduction"), (7, "septième page enthalpie")]);
    assert_eq!(ints(&db, "SELECT rowid FROM page_fts ORDER BY rowid"), [1, 2, 7].map(|p| schema::rowid(doc, p)));
    assert_eq!(schema::rowid(doc, 7), doc * 100_000 + 7);
    let other = add(&db, "Users/alice/Livres/b.pdf");
    set_pages(&db, other, &[(1, "autre document")]);
    db.remove_docs(&[doc]).unwrap();
    assert_eq!(ints(&db, "SELECT rowid FROM page_fts ORDER BY rowid"), [schema::rowid(other, 1)]);
    assert_eq!(one(&db, &format!("SELECT count(*) FROM page_src WHERE doc_id = {doc}")), 0);
    assert_eq!(one(&db, &format!("SELECT count(*) FROM docs WHERE id = {doc}")), 0);
}

#[test]
fn replace_pages_purges_the_ocr_queue_and_layout_of_vanished_pages() {
    let db = db();
    let doc = add(&db, "Users/alice/Livres/repagine.pdf");
    db.replace_pages(doc, &texts(1..=5, |n| format!("page {n} azote"))).unwrap();
    db.enqueue_ocr(doc, &[1, 2, 3, 4, 5], 2).unwrap();
    for p in 1..=5 { db.complete_ocr(doc, p, &ocr_page(&format!("page {p} reconnue de bout en bout"), 0.9)).unwrap(); }
    db.enqueue_ocr(doc, &[1, 2, 3, 4, 5], 2).unwrap();
    assert_eq!(one(&db, &format!("SELECT count(*) FROM ocr_queue WHERE doc_id = {doc}")), 5);
    assert_eq!(layout_rows(&db, doc).len(), 5);
    db.replace_pages(doc, &texts(1..=2, |n| format!("page {n} réécrite"))).unwrap();
    assert_eq!(ints(&db, &format!("SELECT page FROM ocr_queue WHERE doc_id = {doc} ORDER BY page")), [1, 2]);
    assert_eq!(layout_rows(&db, doc), [1, 2]);
    assert_eq!(db.ocr_layout(doc, 4).unwrap(), None);
    db.replace_pages(doc, &[]).unwrap();
    assert_eq!(one(&db, &format!("SELECT count(*) FROM ocr_queue WHERE doc_id = {doc}")), 0);
    assert!(layout_rows(&db, doc).is_empty());
}

#[test]
fn replace_pages_leaves_the_neighbour_document_alone() {
    let db = db();
    let first = add(&db, "Users/alice/Livres/un.pdf");
    let second = add(&db, "Users/alice/Livres/deux.pdf");
    for doc in [first, second] {
        db.replace_pages(doc, &texts(1..=3, |n| format!("page {n}"))).unwrap();
        db.enqueue_ocr(doc, &[1, 2, 3], 2).unwrap();
        db.complete_ocr(doc, 3, &ocr_page("page 3 reconnue de bout en bout", 0.9)).unwrap();
        db.enqueue_ocr(doc, &[3], 2).unwrap();
    }
    set_pages(&db, first, &[(1, "réécrite")]);
    assert_eq!(one(&db, &format!("SELECT count(*) FROM ocr_queue WHERE doc_id = {second}")), 3);
    assert!(db.ocr_layout(second, 3).unwrap().is_some());
}

#[test]
fn fts_row_id_range_covers_all_pages() {
    let (lo, hi) = schema::rowid_range(42);
    assert_eq!((lo, hi), (4_200_000, 4_299_999));
    assert!((lo..=hi).contains(&schema::rowid(42, 1_570)));
    assert!(!(lo..=hi).contains(&schema::rowid(43, 1)));
}

#[test]
fn last_representable_page_stays_inside_its_own_document() {
    assert_eq!(schema::MAX_PAGE, 99_999);
    let last = schema::rowid(42, schema::MAX_PAGE);
    assert_eq!(last, 4_299_999);
    assert!(last <= schema::rowid_range(42).1 && last < schema::rowid_range(43).0);
}

#[test]
fn replace_pages_refuses_a_document_beyond_the_structured_row_id_limit() {
    let db = db();
    let doc = add(&db, "Users/alice/Livres/interminable.pdf");
    let next = add(&db, "Users/alice/Livres/suivant.pdf");
    assert_eq!(next, doc + 1);
    set_pages(&db, next, &[(1, "document suivant")]);
    let e = db.replace_pages(doc, &[page(1, "première page"), page(schema::PAGES_PER_DOC as u32, "la page de trop")]).unwrap_err();
    let FouineError::Extraction(message) = e else { panic!("attendu Extraction, reçu {e:?}") };
    assert!(message.contains("document too long") && message.contains("100000"), "{message}");
    assert_eq!(one(&db, &format!("SELECT count(*) FROM page_fts WHERE doc_id = {doc}")), 0);
    let voisin = ints(&db, &format!("SELECT rowid FROM page_fts WHERE doc_id = {next}"));
    assert_eq!(voisin, [schema::rowid(next, 1)]);
    db.replace_pages(doc, &[page(schema::MAX_PAGE, "dernière page représentable")]).unwrap();
    assert_eq!(ints(&db, &format!("SELECT rowid FROM page_fts WHERE doc_id = {next}")), voisin);
}

#[test]
fn complete_ocr_refuses_a_page_beyond_the_limit() {
    let db = db();
    let doc = add(&db, "Users/alice/Livres/ocr.pdf");
    let e = db.complete_ocr(doc, schema::PAGES_PER_DOC as u32, &ocr_page("texte importé", 0.9)).unwrap_err();
    assert!(matches!(&e, FouineError::Extraction(m) if m.contains("document too long")), "{e:?}");
}

#[test]
fn replace_pages_is_idempotent() {
    let db = db();
    let doc = add(&db, "Users/alice/Livres/c.pdf");
    let pages = [(1, "alpha beta"), (2, "gamma delta")];
    set_pages(&db, doc, &pages);
    assert_eq!(one(&db, "SELECT count(*) FROM page_fts"), 2);
    set_pages(&db, doc, &pages);
    assert_eq!(one(&db, "SELECT count(*) FROM page_fts"), 2);
    set_pages(&db, doc, &[(1, "alpha beta")]);
    assert_eq!(one(&db, "SELECT count(*) FROM page_fts"), 1);
    assert_eq!(ints(&db, &format!("SELECT page FROM page_src WHERE doc_id = {doc} ORDER BY page")), [1]);
    assert_eq!(ints(&db, &format!("SELECT src FROM page_src WHERE doc_id = {doc}")), [0]);
    assert_eq!(ints(&db, &format!("SELECT nchars FROM page_src WHERE doc_id = {doc}")), ["alpha beta".chars().count() as i64]);
}

#[test]
fn upsert_doc_delta_no_op_keeps_state() {
    let db = db();
    let record = DocRecord { size: 4_096, ..testing::record("Users/alice/Livres/d.pdf") };
    let id = db.upsert_doc(&record).unwrap();
    db.set_doc_state(id, DocState::Extracted, None).unwrap();
    db.write(|c| Ok(c.execute("UPDATE docs SET n_pages = 320 WHERE id = ?", [id])?)).unwrap();
    db.enqueue_ocr(id, &[3], 2).unwrap();
    assert_eq!(db.upsert_doc(&record).unwrap(), id);
    let row = db.doc_row(id).unwrap().unwrap().record;
    assert_eq!((row.state, row.ocr_state, row.n_pages), (DocState::Extracted, OcrState::Queued, 320));
    assert_eq!(one(&db, "SELECT count(*) FROM ocr_queue"), 1);
    assert_eq!(db.upsert_doc(&DocRecord { mtime: record.mtime + 1.0, ..record }).unwrap(), id);
    let after = db.doc_row(id).unwrap().unwrap().record;
    assert_eq!((after.state, after.ocr_state), (DocState::Discovered, OcrState::NotNeeded));
    assert_eq!(one(&db, "SELECT count(*) FROM ocr_queue"), 0);
}

#[test]
fn complete_ocr_short_text_is_marked_processed_but_not_indexed() {
    let db = db();
    let doc = add_doc(&db, "Users/alice/Cours/scan.pdf", "pdf", "Cours", 1_700_000_000.0, None);
    db.enqueue_ocr(doc, &[1, 2], 0).unwrap();
    db.complete_ocr(doc, 1, &ocr_page("court", 0.9)).unwrap();
    assert_eq!(one(&db, &format!("SELECT count(*) FROM page_fts WHERE rowid = {}", schema::rowid(doc, 1))), 0);
    assert_eq!(one(&db, &format!("SELECT nchars FROM page_src WHERE doc_id = {doc} AND page = 1")), 0);
    assert_eq!(one(&db, &format!("SELECT src FROM page_src WHERE doc_id = {doc} AND page = 1")), PageSource::Ocr.code());
    assert_eq!(db.doc_row(doc).unwrap().unwrap().record.ocr_state, OcrState::Partial);
    let text = "Connaissant le taux de conversion et le temps de passage";
    db.complete_ocr(doc, 2, &ocr_page(text, 0.9)).unwrap();
    assert_eq!(one(&db, &format!("SELECT count(*) FROM page_fts WHERE rowid = {}", schema::rowid(doc, 2))), 1);
    assert_eq!(db.doc_row(doc).unwrap().unwrap().record.ocr_state, OcrState::Done);
    assert_eq!(one(&db, "SELECT count(*) FROM ocr_queue"), 0);
    let layout = db.ocr_layout(doc, 2).unwrap().unwrap();
    assert_eq!((layout.len(), layout[0].text.as_str()), (1, text));
    assert!((layout[0].y - 0.8).abs() < 1e-9);
}

fn line(text: &str, y: f64, confidence: f64) -> OcrLine {
    OcrLine { text: text.into(), x: 0.0, y, w: 1.0, h: 0.03, confidence, words: vec![] }
}

#[test]
fn ocr_layout_keeps_every_line_including_rejected() {
    let db = db();
    let doc = add_doc(&db, "Users/alice/Cours/manuscrit.pdf", "pdf", "Cours", 1_700_000_000.0, None);
    let lines = vec![line("ligne sûre et parfaitement lisible", 0.9, 0.95), line("brouillard", 0.5, 0.11)];
    let result = OcrPage { text: lines[0].text.clone(), lines, engine: OcrEngineId::PaddleOcr, engine_rev: "ppocr-v6".into(),
                           mean_confidence: 0.95 };
    db.complete_ocr(doc, 1, &result).unwrap();
    let layout = db.ocr_layout(doc, 1).unwrap().unwrap();
    assert_eq!(layout.len(), 2);
    assert!((layout[1].confidence - 0.11).abs() < 1e-9);
}

#[test]
fn zlib_round_trip_on_large_layout() {
    let lines: Vec<OcrLine> = (0..500).map(|n| OcrLine { text: format!("ligne {n} — texte accentué éèàç"), x: 0.1,
        y: n as f64 / 500.0, w: 0.8, h: 0.01, confidence: 0.8, words: vec![] }).collect();
    let blob = encode_layout(&lines).unwrap();
    assert!(blob.len() < 500 * 40, "{}", blob.len());
    let back = decode_layout(&blob).unwrap();
    assert_eq!((back.len(), &back[499].text), (500, &lines[499].text));
}

#[test]
fn fail_ocr_abandons_after_three_attempts() {
    let db = db();
    let doc = add(&db, "Users/alice/Livres/e.pdf");
    db.enqueue_ocr(doc, &[5], 1).unwrap();
    db.fail_ocr(doc, 5, "boom").unwrap();
    assert_eq!(ints(&db, &format!("SELECT attempts FROM ocr_queue WHERE doc_id = {doc}")), [1]);
    db.fail_ocr(doc, 5, "boom").unwrap();
    db.fail_ocr(doc, 5, "boom").unwrap();
    assert_eq!(one(&db, "SELECT count(*) FROM ocr_queue"), 0);
    let row = db.doc_row(doc).unwrap().unwrap().record;
    assert_eq!(row.ocr_state, OcrState::Failed);
    assert!(row.err.is_some());
}

#[test]
fn next_ocr_batch_orders_by_priority_and_fails_on_unmounted_volume() {
    let db = db();
    let a = add_doc(&db, "Users/alice/Cours/a.pdf", "pdf", "Cours", 1_700_000_000.0, None);
    let b = add(&db, "Users/alice/Livres/b.pdf");
    db.enqueue_ocr(b, &[1], 2).unwrap();
    db.enqueue_ocr(a, &[1], 0).unwrap();
    assert_eq!(ints(&db, "SELECT doc_id FROM ocr_queue ORDER BY prio, attempts, doc_id, page"), [a, b]);
    let pending = db.pending_ocr_pages(&OcrFilter::default(), 10).unwrap();
    assert_eq!(pending.iter().map(|p| p.doc_id).collect::<Vec<_>>(), [a, b]);
    assert_eq!(FouineError::VolumeNotMounted { uuid: "TEST-VOL".into() }.exit_code(), 2);
}

#[test]
fn ocr_queue_orders_by_shortest_remaining_job_first() {
    let db = db();
    let short = add(&db, "short.pdf");
    let med = add(&db, "med.pdf");
    let big = add(&db, "big.pdf");
    db.enqueue_ocr(big, &(1..=1500).collect::<Vec<_>>(), 2).unwrap();
    db.enqueue_ocr(med, &(1..=50).collect::<Vec<_>>(), 2).unwrap();
    db.enqueue_ocr(short, &(1..=5).collect::<Vec<_>>(), 2).unwrap();
    let batch = db.pending_ocr_pages(&OcrFilter::default(), 2000).unwrap();
    assert_eq!(batch.len(), 1555);
    assert!(batch[..5].iter().all(|p| p.doc_id == short));
    assert_eq!(batch[..5].iter().map(|p| p.page).collect::<Vec<_>>(), [1, 2, 3, 4, 5]);
    assert!(batch[5..55].iter().all(|p| p.doc_id == med));
    assert_eq!(batch[5..55].iter().map(|p| p.page).collect::<Vec<_>>(), (1..=50).collect::<Vec<_>>());
    assert!(batch[55..].iter().all(|p| p.doc_id == big));

    let prio = db_with(|db| {
        let big = add(db, "bigPrio.pdf");
        let short = add(db, "shortPrio.pdf");
        db.enqueue_ocr(big, &(1..=1500).collect::<Vec<_>>(), 1).unwrap();
        db.enqueue_ocr(short, &(1..=5).collect::<Vec<_>>(), 2).unwrap();
        (big, db.pending_ocr_pages(&OcrFilter::default(), 10).unwrap())
    });
    assert!(prio.1.iter().all(|p| p.doc_id == prio.0));

    db_with(|db| {
        let short = add(db, "shortAtt.pdf");
        let med = add(db, "medAtt.pdf");
        db.enqueue_ocr(short, &[1, 2], 2).unwrap();
        db.fail_ocr(short, 1, "boom").unwrap();
        db.enqueue_ocr(med, &(1..=50).collect::<Vec<_>>(), 2).unwrap();
        let batch = db.pending_ocr_pages(&OcrFilter::default(), 100).unwrap();
        assert_eq!((batch[0].doc_id, batch[0].page), (short, 2));
        assert!(batch[1..=50].iter().all(|p| p.doc_id == med));
        assert_eq!((batch.last().unwrap().doc_id, batch.last().unwrap().page), (short, 1));
    });
}

fn db_with<T>(f: impl FnOnce(&Store) -> T) -> T { let db = db(); f(&db) }

#[test]
fn docs_under_root_and_remove_root() {
    let db = db();
    let dir = db.dir.path().join("racine");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("f.txt"), "contenu").unwrap();
    let root_id = db.add_root(&dir, None).unwrap();
    let root = db.roots().unwrap().remove(0);
    assert_eq!(root.label, "racine");
    let inside = db.upsert_doc(&DocRecord { vol_uuid: root.vol_uuid.clone(), ext: "txt".into(), top_folder: root.label.clone(),
        size: 7, mtime: 1.0, ..testing::record(&format!("{}/f.txt", root.rel_path)) }).unwrap();
    db.upsert_doc(&DocRecord { vol_uuid: root.vol_uuid.clone(), ext: "txt".into(), top_folder: "Autre".into(), size: 7, mtime: 1.0,
        ..testing::record("ailleurs/g.txt") }).unwrap();
    set_pages(&db, inside, &[(1, "contenu")]);
    assert_eq!(db.docs_under_root(root_id).unwrap().iter().map(|d| d.id).collect::<Vec<_>>(), [inside]);
    db.remove_root(root_id).unwrap();
    assert!(db.roots().unwrap().is_empty());
    assert_eq!(one(&db, "SELECT count(*) FROM page_fts"), 0);
    assert_eq!(one(&db, "SELECT count(*) FROM docs"), 1);
}

#[test]
fn add_root_refuses_unreadable_root() {
    let db = db();
    let e = db.add_root(&db.dir.path().join("absent"), None).unwrap_err();
    assert!(matches!(e, FouineError::RootUnreadable { .. }), "{e:?}");
    assert!(db.roots().unwrap().is_empty());
}

#[test]
fn add_root_accepts_empty_directory() {
    let db = db();
    let empty = db.dir.path().join("vide");
    std::fs::create_dir(&empty).unwrap();
    db.add_root(&empty, Some("Vide")).unwrap();
}

#[test]
fn fs_event_cursor_round_trip() {
    // Sans objet sous Linux : la v11 n'a plus la colonne du curseur FSEvents.
    let db = db();
    assert_eq!(ints(&db, "SELECT count(*) FROM pragma_table_info('volumes') WHERE name = 'fsevent_id'"), [0]);
}

#[test]
fn pages_indexed_matches_the_fts_table_through_deletions_and_rewrites() {
    let db = db();
    let both = |db: &Store| (db.stats().unwrap().pages_indexed, one(db, "SELECT count(*) FROM page_fts"));
    let a = add(&db, "Users/essai/Livres/a.pdf");
    let b = add(&db, "Users/essai/Livres/b.pdf");
    db.replace_pages(a, &texts(1..=5, |n| format!("page {n} azote"))).unwrap();
    db.replace_pages(b, &texts(1..=3, |n| format!("page {n} enthalpie"))).unwrap();
    assert_eq!(both(&db), (8, 8));
    db.replace_pages(a, &texts(1..=2, |_| "azote reecrit".into())).unwrap();
    assert_eq!(both(&db), (5, 5));
    db.enqueue_ocr(b, &[3], 0).unwrap();
    db.complete_ocr(b, 3, &ocr_page("page reconnue par Vision", 0.9)).unwrap();
    let (x, y) = both(&db);
    assert_eq!(x, y);
    db.remove_docs(&[a]).unwrap();
    assert_eq!(both(&db), (3, 3));
    db.optimize().unwrap();
    assert_eq!(both(&db), (3, 3));
}

#[test]
fn document_extensions_come_by_frequency() {
    let db = db();
    for name in ["a.pdf", "b.pdf", "c.pdf"] { add(&db, &format!("Users/alice/Livres/{name}")); }
    add_doc(&db, "Users/alice/Livres/notes.txt", "txt", "Livres", 1_700_000_000.0, None);
    add_doc(&db, "Users/alice/Livres/roman.epub", "epub", "Livres", 1_700_000_000.0, None);
    add_doc(&db, "Users/alice/Livres/LISEZMOI", "", "Livres", 1_700_000_000.0, None);
    assert_eq!(db.document_extensions(&[], 50).unwrap(), ["pdf", "epub", "txt"]);
    assert_eq!(db.document_extensions(&[], 1).unwrap(), ["pdf"]);
    assert_eq!(db.document_extensions(&["Livres".into()], 50).unwrap(), ["pdf", "epub", "txt"]);
    assert!(db.document_extensions(&["Cours".into()], 50).unwrap().is_empty());
}

#[test]
fn unreadable_documents_lists_failed_and_skipped_by_folder() {
    let db = db();
    let ok = add(&db, "Users/alice/Livres/bon.pdf");
    db.set_doc_state(ok, DocState::Extracted, None).unwrap();
    add(&db, "Users/alice/Livres/attente.pdf");
    let failed = add(&db, "Users/alice/Livres/casse.pdf");
    db.set_doc_state(failed, DocState::Failed, Some("extraction: boom")).unwrap();
    let skipped = add_doc(&db, "Users/alice/Cours/vieux.ppt", "ppt", "Cours", 1_700_000_000.0, None);
    db.set_doc_state(skipped, DocState::Skipped, Some("unsupported binary OLE format")).unwrap();
    let rows = db.unreadable_documents(100).unwrap();
    assert_eq!(rows.iter().map(|r| r.id).collect::<Vec<_>>(), [skipped, failed]);
    let r = &rows[0];
    assert_eq!((r.top_folder.as_str(), r.ext.as_str(), r.state, r.err.as_deref(), r.vol_uuid.as_str(), r.mtime),
               ("Cours", "ppt", DocState::Skipped, Some("unsupported binary OLE format"), "TEST-VOL", 1_700_000_000.0));
    assert_eq!((rows[1].state, rows[1].rel_path.as_str()), (DocState::Failed, "Users/alice/Livres/casse.pdf"));
}

#[test]
fn unreadable_documents_orders_by_path_and_honours_limit() {
    let db = db();
    for name in ["c.pdf", "a.pdf", "b.pdf"] {
        let id = add(&db, &format!("Users/alice/Livres/{name}"));
        db.set_doc_state(id, DocState::Failed, Some(&format!("extraction: {name}"))).unwrap();
    }
    let paths = |n| db.unreadable_documents(n).unwrap().into_iter().map(|d| d.rel_path).collect::<Vec<_>>();
    assert_eq!(paths(100), ["Users/alice/Livres/a.pdf", "Users/alice/Livres/b.pdf", "Users/alice/Livres/c.pdf"]);
    assert_eq!(paths(2), ["Users/alice/Livres/a.pdf", "Users/alice/Livres/b.pdf"]);
    assert!(paths(0).is_empty());
}

#[test]
fn unreadable_documents_empty_when_everything_was_read() {
    let db = db();
    let id = add(&db, "Users/alice/Livres/bon.pdf");
    db.set_doc_state(id, DocState::Extracted, None).unwrap();
    assert!(db.unreadable_documents(100).unwrap().is_empty());
}

#[test]
fn stats_exposes_every_section_43_key() {
    let db = db();
    let native = add(&db, "Users/alice/Livres/n.pdf");
    let scanned = add_doc(&db, "Users/alice/Cours/s.pdf", "pdf", "Cours", 1_700_000_000.0, None);
    set_pages(&db, native, &[(1, "texte natif propre"), (2, "seconde page native")]);
    db.set_doc_state(native, DocState::Extracted, None).unwrap();
    db.enqueue_ocr(scanned, &[1, 2], 0).unwrap();
    db.complete_ocr(scanned, 1, &ocr_page("une page reconnue par Vision", 0.12)).unwrap();
    let failing = add(&db, "Users/alice/Livres/f.pdf");
    db.set_doc_state(failing, DocState::Failed, Some("PDFDocument nil")).unwrap();
    let skipped = add_doc(&db, "Users/alice/Livres/g.ppt", "ppt", "Livres", 1_700_000_000.0, None);
    db.set_doc_state(skipped, DocState::Skipped, Some("format binaire OLE")).unwrap();
    let s = db.stats().unwrap();
    let json = serde_json::to_value(s).unwrap();
    for key in ["docs_total", "docs_extracted", "docs_failed", "docs_skipped", "pages_indexed", "pages_native",
                "pages_ocr", "pages_ocr_low_conf", "pages_ocr_no_lines", "ocr_queue_len", "db_bytes"] {
        assert!(json.get(key).is_some(), "clé {key} absente");
    }
    assert!(json.get("pages_ocr_fast").is_none() && json.get("pages_ocr_accurate").is_none());
    assert_eq!((s.docs_total, s.docs_extracted, s.docs_failed, s.docs_skipped), (4, 1, 1, 1));
    assert_eq!((s.pages_indexed, s.pages_native, s.pages_ocr), (3, 2, 1));
    assert_eq!((s.pages_ocr_low_conf, s.pages_ocr_no_lines, s.ocr_queue_len), (1, 0, 1));
    assert!(s.db_bytes > 0);
}

#[test]
fn index_freshness_follows_the_last_indexed_document() {
    let db = db();
    assert_eq!(db.index_freshness().unwrap(), (None, 0));
    let native = add(&db, "Users/alice/Livres/n.pdf");
    set_pages(&db, native, &[(1, "texte natif")]);
    db.set_doc_state(native, DocState::Extracted, None).unwrap();
    let first = db.index_freshness().unwrap().0.unwrap();
    std::thread::sleep(Duration::from_millis(50));
    let second = add(&db, "Users/alice/Livres/deux.pdf");
    db.set_doc_state(second, DocState::Extracted, None).unwrap();
    let after = db.index_freshness().unwrap().0.unwrap();
    assert!(after > first);
    assert_eq!(db.index_freshness().unwrap().1, 0);
    db.enqueue_ocr(second, &[1, 2], 0).unwrap();
    assert_eq!(db.index_freshness().unwrap().1, 2);
    std::thread::sleep(Duration::from_millis(50));
    db.complete_ocr(second, 1, &ocr_page("une page reconnue", 0.9)).unwrap();
    let (last, waiting) = db.index_freshness().unwrap();
    assert_eq!(waiting, 1);
    assert!(last.unwrap() > after, "lire une page scannée est une mise à jour de l'index");
}

#[test]
fn top_vocabulary_respects_min_length_and_frequency() {
    let db = db();
    let doc = add(&db, "Users/alice/Livres/v.pdf");
    set_pages(&db, doc, &[(1, "enthalpie enthalpie enthalpie gaz gaz polymere"), (2, "enthalpie polymere gaz")]);
    let top = db.top_vocabulary(5, 6).unwrap();
    assert_eq!(top[0], "enthalpie");
    assert!(!top.contains(&"gaz".to_string()));
}

#[test]
fn optimize_is_safe_on_empty_index() { db().optimize().unwrap(); }

#[test]
fn exclusive_lock_is_releasable_and_idempotent() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("fouine.db");
    let mine = Store::open_with_timeout(&path, Duration::from_millis(200)).unwrap();
    let rival = Store::open_with_timeout(&path, Duration::from_millis(200)).unwrap();
    let held = mine.write_lock(LockRole::Cli).unwrap();
    assert!(rival.write_lock(LockRole::Cli).is_err(), "le verrou est tenu : le concurrent doit échouer");
    drop(held);
    let theirs = rival.write_lock(LockRole::Cli).unwrap();
    drop(theirs);
    drop(mine.write_lock(LockRole::Cli).unwrap());
}

#[test]
fn store_releases_the_write_lock_and_takes_it_back_lazily() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("fouine.db");
    let store = Store::open_with_timeout(&path, Duration::from_millis(200)).unwrap();
    let rival = Store::open_with_timeout(&path, Duration::from_millis(200)).unwrap();
    store.upsert_doc(&testing::record("Users/alice/Livres/verrou.pdf")).unwrap();
    // Une écriture isolée rend le verrou aussitôt : personne n'est confisqué.
    drop(rival.write_lock(LockRole::Cli).unwrap());
    let pass = store.write_lock(LockRole::Daemon).unwrap();
    assert!(rival.write_lock(LockRole::Cli).is_err(), "une passe tient le verrou");
    store.upsert_doc(&testing::record("Users/alice/Livres/verrou2.pdf")).unwrap();
    drop(pass);
    drop(rival.write_lock(LockRole::Cli).unwrap());
    assert_eq!(one(&store, "SELECT count(*) FROM docs"), 2);
}

/// SQLite redonne l'identifiant libéré : le dossier suivant héritait de « lu en premier ».
#[test]
fn a_removed_root_leaves_no_priority_behind() {
    let (db, d) = (db(), tempfile::tempdir().unwrap());
    let add = |n: &str| { let p = d.path().join(n); std::fs::create_dir_all(&p).unwrap(); db.add_root(&p, None).unwrap() };
    let (a, b) = (add("a"), add("b"));
    let pinned = || db.settings_rows().unwrap().get("roots.pinned").cloned();
    db.write_setting("roots.pinned", &format!("{a},{b}")).unwrap();
    db.remove_root(b).unwrap();
    assert_eq!(pinned(), Some(a.to_string()));
    assert_eq!(add("c"), b, "l'identifiant est bien redonné");
    db.remove_root(a).unwrap();
    assert_eq!(pinned(), None);
}

/// Une icône n'est pas un document illisible : les vrais échecs se perdaient parmi elles.
#[test]
fn unreadable_leaves_out_what_holds_no_text() {
    let db = db();
    let put = |name: &str, state: DocState, err: &str| {
        let id = add(&db, &format!("Users/alice/Livres/{name}"));
        db.set_doc_state(id, state, Some(err)).unwrap();
    };
    for (i, e) in ["no text", "minified source", "empty subtitle file", "image below the OCR size floor: 199x118 px", "image file below the OCR weight floor: 6335 bytes",
                   "no readable text in this Outlook message", "no readable text: 48213-character run without a space — data dump?", "no metadata (silence)"].iter().enumerate() {
        put(&format!("rien{i}.png"), DocState::Skipped, e);
    }
    for (i, e) in ["password-protected PDF", "file too large (9 B)", "no metadata", "no metadata (longer than 120 min)"].iter().enumerate() { put(&format!("dit{i}.pdf"), DocState::Skipped, e); }
    put("abime.pdf", DocState::Failed, "no text");
    let muet = add(&db, "Users/alice/Livres/sans-motif.pdf");
    db.set_doc_state(muet, DocState::Skipped, None).unwrap();
    let s = db.stats().unwrap();
    assert_eq!((s.docs_skipped, s.docs_nothing_to_read, s.docs_unreadable()), (13, 8, 6));
    let f = DocumentFilter { unreadable: true, ..Default::default() };
    assert_eq!(db.count_documents(&f).unwrap(), 6, "le compte et la liste disent la même chose");
    assert!(db.list_documents(&f, DocumentOrder::Path, 50, 0).unwrap().iter().all(|d| !d.rel_path.contains("rien")));
}
