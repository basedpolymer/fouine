//! `OCRRequeueTests.swift` (11) et `MediaTranscriptionRequeueTests.swift` (2) : relire des pages
//! reconnues, une page à la demande, et rouvrir les enregistrements quand la transcription change.
//!
//! La transcription Rust passe par la file des pages et suit `transcribe_minutes`, pas une marque
//! de révision : les motifs macOS (autorisation, reconnaissance non installée, « returned
//! nothing ») sont sans objet, la marque aussi. Ce qui reste se prouve à l'identique : les
//! enregistrements lus sans transcription et « no metadata » exact repartent, casse de
//! l'extension comprise ; le reste ne bouge pas ; éteindre ne relit rien.
use super::*;
use std::time::Duration;

const PRIORITY: i64 = 3;
fn ocr_state(db: &Store, id: i64) -> OcrState { db.doc_row(id).unwrap().unwrap().record.ocr_state }
fn pending(db: &Store) -> Vec<crate::store::PendingOcr> { db.pending_ocr_pages(&OcrFilter::default(), 10).unwrap() }
fn blank() -> OcrPage { OcrPage { lines: vec![], ..ocr_page("", 0.0) } }
fn transcript(n: u32, t: &str) -> PageText { PageText { page: n, text: t.into(), source: PageSource::Transcript } }
fn slow_lock_db() -> TempDb {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open_with_timeout(&dir.path().join("fouine.db"), Duration::from_millis(300)).unwrap();
    TempDb { dir, store }
}
fn requeued(r: usize, a: usize, t: usize) -> OcrRequeue { OcrRequeue { requeued: r, already_queued: a, total_candidates: t } }

#[test]
fn requeue_doubtful_pages() {
    let db = db();
    let doc = add(&db, "scan.pdf");
    db.complete_ocr(doc, 1, &ocr_page("texte flou et douteux", 0.40)).unwrap();
    db.complete_ocr(doc, 2, &ocr_page("texte parfaitement net et lisible", 0.95)).unwrap();
    assert!(pending(&db).is_empty());
    assert_eq!(db.requeue_ocr(OcrPopulation::Doubtful, None, 1000).unwrap(), requeued(1, 0, 1));
    let after = pending(&db);
    assert_eq!(after.iter().map(|p| (p.doc_id, p.page, p.priority)).collect::<Vec<_>>(), [(doc, 1, PRIORITY)]);
    assert_eq!(strings(&db, &format!("SELECT body FROM page_fts WHERE doc_id = {doc} AND page = 1")), ["texte flou et douteux"]);
    assert_eq!(ocr_state(&db, doc), OcrState::Queued);
}

#[test]
fn requeue_pages_already_in_queue_are_ignored() {
    let db = db();
    let doc = add(&db, "already_queued.pdf");
    db.complete_ocr(doc, 1, &ocr_page("texte douteux", 0.35)).unwrap();
    db.write(|c| Ok(c.execute("INSERT INTO ocr_queue(doc_id, page, prio, attempts) VALUES (?, 1, 1, 2)", [doc])?)).unwrap();
    assert_eq!(db.requeue_ocr(OcrPopulation::Doubtful, None, 1000).unwrap(), requeued(0, 1, 1));
    assert_eq!(ints(&db, &format!("SELECT prio FROM ocr_queue WHERE doc_id = {doc}")), [1]);
    assert_eq!(ints(&db, &format!("SELECT attempts FROM ocr_queue WHERE doc_id = {doc}")), [2]);
}

#[test]
fn requeue_no_lines_population() {
    let db = db();
    let doc = add(&db, "no_lines.pdf");
    db.complete_ocr(doc, 1, &blank()).unwrap();
    db.complete_ocr(doc, 2, &ocr_page("du texte mais faible", 0.45)).unwrap();
    let r = db.requeue_ocr(OcrPopulation::NoLines, None, 1000).unwrap();
    assert_eq!((r.requeued, r.total_candidates), (1, 1));
    assert_eq!(pending(&db).iter().map(|p| p.page).collect::<Vec<_>>(), [1]);
}

#[test]
fn transcript_pages_are_neither_counted_nor_requeued() {
    let db = db();
    let video = add_doc(&db, "cours.mp4", "mp4", "Livres", 1_700_000_000.0, None);
    db.replace_pages(video, &[transcript(1, "[00:00] bonjour à tous"), transcript(2, "[10:00] reprenons")]).unwrap();
    let empty = add(&db, "page-blanche.pdf");
    db.complete_ocr(empty, 1, &blank()).unwrap();
    let s = db.stats().unwrap();
    assert_eq!((s.pages_ocr_no_lines, s.pages_ocr_low_conf), (1, 0));
    assert_eq!(db.requeue_ocr(OcrPopulation::NoLines, None, 1000).unwrap().total_candidates, 1);
    assert_eq!(pending(&db).iter().map(|p| p.doc_id).collect::<Vec<_>>(), [empty]);
    assert_ne!(ocr_state(&db, video), OcrState::Queued);
}

#[test]
fn per_document_counts_separate_scans_from_transcripts() {
    let db = db();
    let video = add_doc(&db, "amphi.mp4", "mp4", "Livres", 1_700_000_000.0, None);
    db.replace_pages(video, &[transcript(1, "[00:00] bonjour"), transcript(2, "[10:00] suite")]).unwrap();
    let scan = add(&db, "scan.pdf");
    db.complete_ocr(scan, 1, &ocr_page("texte reconnu", 0.9)).unwrap();
    let ocr = db.ocr_page_counts(&[video, scan]).unwrap();
    assert_eq!((ocr.get(&video).copied().unwrap_or(0), ocr.get(&scan).copied()), (0, Some(1)));
    let changes = db.documents_changed(0.0, 10).unwrap();
    let of = |id| changes.iter().find(|c| c.id == id).map(|c| (c.scanned_pages, c.transcribed_pages)).unwrap();
    assert_eq!((of(video), of(scan)), ((0, 2), (1, 0)));
}

#[test]
fn rereading_one_scanned_page_queues_it() {
    let db = db();
    let doc = add(&db, "scan-relu.pdf");
    db.complete_ocr(doc, 4, &ocr_page("texte net mais faux", 0.95)).unwrap();
    assert_eq!(db.requeue_ocr_page(doc, 4).unwrap(), requeued(1, 0, 1));
    assert_eq!(pending(&db).iter().map(|p| (p.page, p.priority)).collect::<Vec<_>>(), [(4, PRIORITY)]);
    assert_eq!(ocr_state(&db, doc), OcrState::Queued);
}

#[test]
fn rereading_a_native_page_is_refused() {
    let db = db();
    let doc = add(&db, "texte-natif.pdf");
    set_pages(&db, doc, &[(1, "du texte tapé")]);
    let e = db.requeue_ocr_page(doc, 1).unwrap_err();
    assert!(matches!(&e, FouineError::Ocr(m) if m.contains("does not come from OCR")), "{e:?}");
    assert!(pending(&db).is_empty());
    assert!(db.requeue_ocr_page(doc, 99).is_err());
}

#[test]
fn rereading_twice_reports_already_queued() {
    let db = db();
    let doc = add(&db, "deja-en-file.pdf");
    db.complete_ocr(doc, 2, &ocr_page("flou", 0.30)).unwrap();
    assert_eq!(db.requeue_ocr_page(doc, 2).unwrap().requeued, 1);
    assert_eq!(db.requeue_ocr_page(doc, 2).unwrap(), requeued(0, 1, 1));
    assert_eq!(pending(&db).len(), 1);
}

#[test]
fn rereading_one_page_fails_when_write_lock_held() {
    let db = slow_lock_db();
    let doc = add(&db, "verrou.pdf");
    db.complete_ocr(doc, 1, &ocr_page("flou", 0.40)).unwrap();
    let rival = Store::open_with_timeout(db.path(), Duration::from_millis(300)).unwrap();
    let _held = rival.write_lock(LockRole::Daemon).unwrap();
    let e = db.requeue_ocr_page(doc, 1).unwrap_err();
    assert!(crate::store::is_busy(&e), "{e}");
}

#[test]
fn requeue_honours_limit() {
    let db = db();
    let doc = add(&db, "multi_pages.pdf");
    for p in 1..=5 { db.complete_ocr(doc, p, &ocr_page(&format!("page douteuse {p}"), 0.30)).unwrap(); }
    let r = db.requeue_ocr(OcrPopulation::Doubtful, None, 2).unwrap();
    assert_eq!((r.requeued, r.total_candidates), (2, 2));
    assert_eq!(pending(&db).len(), 2);
}

#[test]
fn requeue_fails_when_write_lock_held() {
    let db = slow_lock_db();
    let doc = add(&db, "locked.pdf");
    db.complete_ocr(doc, 1, &ocr_page("page à requeue", 0.40)).unwrap();
    let rival = Store::open_with_timeout(db.path(), Duration::from_millis(300)).unwrap();
    let _held = rival.write_lock(LockRole::Daemon).unwrap();
    let e = db.requeue_ocr(OcrPopulation::Doubtful, None, 1000).unwrap_err();
    assert!(crate::store::is_busy(&e) && e.to_string().contains("the agent"), "{e}");
}

// MediaTranscriptionRequeueTests

const MEDIA: [&str; 5] = ["m4a", "mp3", "mp4", "wav", "opus"];

fn media_doc(db: &Store, rel: &str, ext: &str, state: DocState, err: Option<&str>) -> i64 {
    let id = add_doc(db, rel, ext, "Livres", 1_700_000_000.0, None);
    db.set_doc_state(id, state, err).unwrap();
    id
}
fn state_and_reason(db: &Store, id: i64) -> (DocState, Option<String>) {
    let r = db.doc_row(id).unwrap().unwrap().record;
    (r.state, r.err)
}

#[test]
fn requeue_takes_only_what_transcription_can_change() {
    let db = db();
    let extracted = media_doc(&db, "Cours/partie1.m4a", "m4a", DocState::Extracted, None);
    let upper = media_doc(&db, "Cours/PARTIE2.MP4", "MP4", DocState::Extracted, None);
    let untagged = media_doc(&db, "Cours/partie4.mp3", "mp3", DocState::Skipped, Some("no metadata"));
    let untouched = [
        (media_doc(&db, "Videos/muette.mp4", "mp4", DocState::Skipped, Some("no metadata (no audio track)")), DocState::Skipped,
         Some("no metadata (no audio track)")),
        (media_doc(&db, "Videos/film.mp4", "mp4", DocState::Skipped, Some("no metadata (longer than 120 min)")), DocState::Skipped,
         Some("no metadata (longer than 120 min)")),
        (media_doc(&db, "Cours/corrompu.wav", "wav", DocState::Failed, Some("extraction: corrupt audio stream")), DocState::Failed,
         Some("extraction: corrupt audio stream")),
        (media_doc(&db, "Livres/cours.pdf", "pdf", DocState::Extracted, None), DocState::Extracted, None),
        (media_doc(&db, "Notes/fiche.txt", "txt", DocState::Skipped, Some("no metadata")), DocState::Skipped, Some("no metadata")),
        (media_doc(&db, "Cours/c.opus", "opus", DocState::Skipped, Some("No Metadata")), DocState::Skipped, Some("No Metadata")),
    ];
    assert_eq!(db.refresh_transcription(&MEDIA, 120).unwrap(), 3);
    for id in [extracted, upper, untagged] { assert_eq!(state_and_reason(&db, id), (DocState::Discovered, None), "document {id}"); }
    for (id, state, reason) in untouched {
        assert_eq!(state_and_reason(&db, id), (state, reason.map(str::to_owned)), "document {id}");
    }
}

#[test]
fn turning_transcription_off_requeues_nothing() {
    let db = db();
    let id = media_doc(&db, "Cours/partie1.m4a", "m4a", DocState::Extracted, None);
    assert_eq!(db.refresh_transcription(&MEDIA, 0).unwrap(), 0);
    assert_eq!(state_and_reason(&db, id).0, DocState::Extracted);
}
