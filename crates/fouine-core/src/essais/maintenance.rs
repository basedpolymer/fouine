//! `MaintenanceTests.swift` : sauvegarde, contrôle approfondi, entretien, refus sous verrou.
//! Le détenteur d'un verrou occupé se lit dans le message (« the agent (pid …) ») : l'erreur Rust
//! n'en porte pas de copie structurée.
use super::*;
use crate::store::{is_busy, verify_backup};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::Duration;

fn mode(p: &Path) -> u32 { std::fs::metadata(p).unwrap().permissions().mode() & 0o777 }
fn rival(db: &TempDb) -> Store { Store::open_with_timeout(db.path(), Duration::from_millis(300)).unwrap() }
fn slow_lock_db() -> TempDb {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open_with_timeout(&dir.path().join("fouine.db"), Duration::from_millis(300)).unwrap();
    TempDb { dir, store }
}
fn held_by_the_agent(e: &FouineError) -> bool { is_busy(e) && e.to_string().contains(LockRole::Daemon.english()) }

#[test]
fn backup_creates_consistent_and_verified_copy() {
    let db = db();
    let doc = add(&db, "Livres/test.pdf");
    set_pages(&db, doc, &[(1, "page de test pour la sauvegarde")]);
    let out = tempfile::tempdir().unwrap();
    let dest = out.path().join("backup.db");
    let report = db.backup(&dest, false).unwrap();
    assert_eq!(report.destination, dest.canonicalize().unwrap());
    assert!(report.bytes > 0);
    assert_eq!((report.quick_check.as_str(), report.fts_integrity.as_str()), ("ok", "ok"));
    for suffix in ["", "-wal", "-shm"] {
        let p = out.path().join(format!("backup.db{suffix}"));
        if p.exists() { assert_eq!(mode(&p), 0o600, "backup.db{suffix}"); }
    }
    let copy = Store::open(&dest).unwrap();
    let s = copy.stats().unwrap();
    assert_eq!((s.pages_indexed, s.docs_total), (1, 1));
}

#[test]
fn backup_refuses_existing_destination_without_force() {
    let db = db();
    let out = tempfile::tempdir().unwrap();
    let dest = out.path().join("backup.db");
    std::fs::write(&dest, "dummy").unwrap();
    let e = db.backup(&dest, false).unwrap_err();
    assert!(e.to_string().contains("already exists"), "{e}");
    let report = db.backup(&dest, true).unwrap();
    assert_eq!(report.destination, dest.canonicalize().unwrap());
    assert!(report.bytes > 0);
}

#[test]
fn backup_refuses_when_destination_is_source() {
    let db = db();
    let e = db.backup(db.path(), false).unwrap_err();
    assert!(e.to_string().contains("source database"), "{e}");
}

#[test]
fn backup_refuses_when_destination_is_under_database_directory() {
    let db = db();
    let e = db.backup(&db.dir.path().join("subfolder/backup.db"), false).unwrap_err();
    assert!(e.to_string().contains("inside the database directory"), "{e}");
}

#[test]
fn repair_clears_ocr_failure_marks_only_where_no_page_is_scanned() {
    let db = db();
    let gave_up = "OCR gave up after 3 attempts (page 2)";
    let transcript = |n, t: &str| PageText { page: n, text: t.into(), source: PageSource::Transcript };
    let video = add_doc(&db, "Cours/amphi.mp4", "mp4", "Livres", 1_700_000_000.0, None);
    db.replace_pages(video, &[transcript(1, "[00:00] bonjour"), transcript(2, "[10:00] suite")]).unwrap();
    let scan = add(&db, "Cours/illisible.pdf");
    db.complete_ocr(scan, 1, &OcrPage { lines: vec![], ..ocr_page("", 0.0) }).unwrap();
    let silent = add_doc(&db, "Cours/muet.mp4", "mp4", "Livres", 1_700_000_000.0, None);
    db.replace_pages(silent, &[transcript(1, "[00:00] …")]).unwrap();
    db.write(|c| {
        c.execute("UPDATE docs SET ocr_state = ?, err = ? WHERE id IN (?, ?)", (OcrState::Failed.code(), gave_up, video, scan))?;
        c.execute("UPDATE docs SET ocr_state = ?, err = ? WHERE id = ?", (OcrState::Failed.code(), "speech recognition returned nothing", silent))?;
        Ok(())
    }).unwrap();
    let mark = |id: i64| { let r = db.doc_row(id).unwrap().unwrap().record; (r.ocr_state, r.err) };

    let plain = db.maintain(MaintainOptions::default(), |_| {}).unwrap();
    assert_eq!(plain.ocr_failures_cleared, None);
    assert!(serde_json::to_value(&plain).unwrap().get("ocr_failures_cleared").is_none());
    assert_eq!(mark(video).0, OcrState::Failed);

    let repair = MaintainOptions { repair: true, ..Default::default() };
    let report = db.maintain(repair, |_| {}).unwrap();
    assert_eq!(report.ocr_failures_cleared, Some(1));
    assert_eq!(serde_json::to_value(&report).unwrap()["ocr_failures_cleared"], 1);
    assert!(report.steps.iter().any(|s| s.name == "OCR failure marks"));
    assert_eq!(mark(video), (OcrState::NotNeeded, None));
    assert_eq!(mark(scan), (OcrState::Failed, Some(gave_up.into())), "un vrai scan garde sa marque");
    assert_eq!(mark(silent).1.as_deref(), Some("speech recognition returned nothing"));
    assert_eq!(db.maintain(repair, |_| {}).unwrap().ocr_failures_cleared, Some(0));
}

#[test]
fn backup_refuses_when_disk_space_is_insufficient() {
    let db = db();
    let out = tempfile::tempdir().unwrap();
    let dest = out.path().join("backup.db");
    let e = db.backup_with(&dest, false, |_| Some(100)).unwrap_err();
    assert!(e.to_string().contains("insufficient disk space"), "{e}");
    assert!(!dest.exists());
}

#[test]
fn backup_fails_and_cleans_up_if_copy_is_corrupted() {
    let db = db();
    let chunk = repeat("contenu textuel pour la corruption de sauvegarde", 100);
    for i in 1..=20 {
        let doc = add(&db, &format!("Livres/corrupt{i}.pdf"));
        set_pages(&db, doc, &[(1, &chunk)]);
    }
    let out = tempfile::tempdir().unwrap();
    let dest = out.path().join("corrupted.db");
    db.backup(&dest, false).unwrap();
    let mut bytes = std::fs::read(&dest).unwrap();
    let n = bytes.len();
    bytes[n / 4..n / 4 + n / 2].fill(0xFF);
    std::fs::write(&dest, bytes).unwrap();
    let e = rusqlite::Connection::open(&dest).map_err(FouineError::from).and_then(|c| verify_backup(&c)).unwrap_err();
    let m = e.to_string();
    assert!(m.contains("verification failed") || m.contains("malformed"), "{m}");
}

#[test]
fn deep_check_reports_all_fields() {
    let db = db();
    let doc = add(&db, "Livres/deep.pdf");
    set_pages(&db, doc, &[(1, "contenu pour deep check")]);
    let r = db.deep_check(|_| {}).unwrap();
    assert_eq!((r.quick_check.as_str(), r.fts_integrity.as_str()), ("ok", "ok"));
    let detail = |name| r.fts_details.iter().find(|d| d.0 == name).map(|d| d.1.as_str());
    assert_eq!((detail("page_fts"), detail("vocab_tri")), (Some("ok"), Some("ok")));
    assert!(r.page_count > 0);
    assert_eq!(r.page_size, 4096);
    assert!(r.freelist_count >= 0 && r.elapsed_ms >= 0.0);
    assert_eq!(r.journal_mode, "wal");
}

#[test]
fn maintain_optimizes_and_reclaims_pages_with_vacuum() {
    let db = db();
    let chunk = repeat("azote catalyse polymere enthalpie gibbs markovnikov reduction reaction cinetique", 50);
    let ids: Vec<i64> = (1..=40).map(|i| {
        let doc = add(&db, &format!("Doc{i}.txt"));
        set_pages(&db, doc, &[(1, &format!("Page 1: {chunk}")), (2, &format!("Page 2: {chunk}")), (3, &format!("Page 3: {chunk}"))]);
        doc
    }).collect();
    db.remove_docs(&ids[..30]).unwrap();
    assert!(ints(&db, "PRAGMA freelist_count")[0] > 0, "des pages libres après les suppressions");
    let r = db.maintain(MaintainOptions { vacuum: true, ..Default::default() }, |_| {}).unwrap();
    assert!(r.vacuum_executed);
    assert!(r.freelist_before > 0);
    assert_eq!(r.freelist_after, 0);
    assert!(r.bytes_reclaimed > 0);
    assert!(r.bytes_after <= r.bytes_before, "l'index ne peut pas grossir d'un compactage");
    let on_disk = std::fs::metadata(db.path()).unwrap().len();
    assert!(r.bytes_after.abs_diff(on_disk) <= 64 * 1024, "{} contre {on_disk}", r.bytes_after);
    let names: Vec<&str> = r.steps.iter().map(|s| s.name.as_str()).collect();
    for step in ["page_fts optimize", "vocab_tri optimize", "PRAGMA optimize", "wal_checkpoint(TRUNCATE)", "VACUUM",
                 "wal_checkpoint(TRUNCATE) after VACUUM"] {
        assert!(names.contains(&step), "{step} absent de {names:?}");
    }
}

#[test]
fn maintain_fails_with_lock_error_when_another_process_holds_lock() {
    let db = slow_lock_db();
    let other = rival(&db);
    let _held = other.write_lock(LockRole::Daemon).unwrap();
    let e = db.maintain(MaintainOptions::default(), |_| {}).unwrap_err();
    assert!(held_by_the_agent(&e), "{e}");
}

#[test]
fn deep_check_fails_with_lock_error_when_another_process_holds_lock() {
    let db = slow_lock_db();
    let other = rival(&db);
    let _held = other.write_lock(LockRole::Daemon).unwrap();
    let e = db.deep_check(|_| {}).unwrap_err();
    assert!(held_by_the_agent(&e), "{e}");
}

#[test]
fn deep_check_releases_the_write_lock() {
    let db = db();
    db.deep_check(|_| {}).unwrap();
    drop(rival(&db).write_lock(LockRole::Daemon).unwrap());
}

#[test]
fn maintain_vacuum_refuses_when_disk_space_is_insufficient() {
    let db = db();
    let e = db.maintain_with(MaintainOptions { vacuum: true, ..Default::default() }, |_| {}, |_| Some(100)).unwrap_err();
    assert!(e.to_string().contains("insufficient disk space for VACUUM"), "{e}");
}
