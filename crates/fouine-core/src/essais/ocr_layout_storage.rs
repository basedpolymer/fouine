//! `OCRLayoutStorageTests.swift` : forme d'`ocr_layout`, arrondi à l'écriture, vocabulaire nourri
//! par le texte fraîchement reconnu, deux populations de pages à revoir.
use super::*;
use crate::store::{decode_layout, encode_layout};
use std::io::Write;

fn deflate(json: &serde_json::Value) -> Vec<u8> {
    let mut z = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
    z.write_all(&serde_json::to_vec(json).unwrap()).unwrap();
    z.finish().unwrap()
}
/// Le blob tel qu'il s'écrivait avant l'arrondi : les nombres bruts.
fn unrounded(lines: &[OcrLine]) -> Vec<u8> {
    deflate(&lines.iter().map(|l| serde_json::json!({"t": l.text, "x": l.x, "y": l.y, "w": l.w, "h": l.h, "c": l.confidence}))
        .collect::<serde_json::Value>())
}
fn line(text: &str, x: f64, y: f64, w: f64, h: f64, confidence: f64) -> OcrLine { OcrLine { text: text.into(), x, y, w, h, confidence, words: vec![] } }

#[test]
fn a_fresh_database_is_born_with_the_row_id_form() {
    let db = db();
    assert_eq!(strings(&db, "SELECT name FROM pragma_table_info('ocr_layout')"), ["rowid", "blob"]);
    assert_eq!(strings(&db, "SELECT v FROM meta WHERE k = 'schema_version'"), [schema::VERSION.to_string()]);
    let doc = db.upsert_doc(&DocRecord { size: 10, mtime: 1.0, ..testing::record("Users/alice/Livres/a.pdf") }).unwrap();
    db.enqueue_ocr(doc, &[3], 0).unwrap();
    let text = "une ligne de contrôle bien assez longue";
    db.complete_ocr(doc, 3, &OcrPage { lines: vec![line(text, 0.1, 0.7, 0.6, 0.02, 0.9)], ..ocr_page(text, 0.9) }).unwrap();
    assert_eq!(ints(&db, "SELECT rowid FROM ocr_layout"), [schema::rowid(doc, 3)]);
    assert_eq!(db.ocr_layout(doc, 3).unwrap().map(|l| l.len()), Some(1));
    db.remove_docs(&[doc]).unwrap();
    assert_eq!(ints(&db, "SELECT count(*) FROM ocr_layout"), [0]);
}

#[test]
fn encoding_rounds_coordinates_to_four_decimals() {
    let lines = [
        line("Élément de chimie physique", 0.10416666666666667, 0.8235294117647058, 0.6234567901234568, 0.021333333333333333, 0.30000001192092896),
        line("ΔG < 0 à 298,15 K", 0.19999999999999998, 0.049999999999999996, 0.333_333_333_333_333_3, 0.0166666666666666, 1.0),
    ];
    let blob = encode_layout(&lines).unwrap();
    let back = decode_layout(&blob).unwrap();
    assert_eq!(back.iter().map(|l| &l.text).collect::<Vec<_>>(), lines.iter().map(|l| &l.text).collect::<Vec<_>>());
    for (read, written) in back.iter().zip(&lines) {
        for (got, want) in [(read.x, written.x), (read.y, written.y), (read.w, written.w), (read.h, written.h), (read.confidence, written.confidence)] {
            assert!((got - (want * 10_000.0).round() / 10_000.0).abs() < 1e-12, "{got} contre {want}");
            assert!((got - want).abs() <= 5e-5);
        }
    }
    assert!(blob.len() < unrounded(&lines).len(), "l'arrondi doit réduire le blob");
}

#[test]
fn decoder_still_reads_unrounded_blobs() {
    let legacy = unrounded(&[line("ligne héritée", 0.10416666666666667, 0.8235294117647058, 0.6234567901234568, 0.021333333333333333, 0.5)]);
    let back = decode_layout(&legacy).unwrap();
    assert_eq!(back.len(), 1);
    assert!((back[0].x - 0.10416666666666667).abs() < 1e-15);
}

#[test]
fn targeted_warm_feeds_the_same_terms_as_the_global_scan() {
    let db = db();
    let doc = db.upsert_doc(&DocRecord { size: 10, mtime: 1.0, ..testing::record("Users/alice/Livres/b.pdf") }).unwrap();
    let scanned = |n, t: &str| PageText { page: n, text: t.into(), source: PageSource::Ocr };
    let text = "Élément de Chimie Physique — l'énergie d'activation";
    db.replace_pages(doc, &[scanned(1, text)]).unwrap();
    assert!(db.warm_vocabulary_with(&[text.into()]).unwrap() > 0);
    // Écart voulu : ni les mots de moins de quatre lettres ni ceux qui portent un chiffre.
    let words = format!("SELECT term FROM vocab WHERE {} ORDER BY term", crate::schema::VOCAB_WORD);
    let global = strings(&db, &words);
    assert_eq!(strings(&db, "SELECT term FROM vocab_seen ORDER BY term"), global, "même normalisation que page_fts");
    assert_eq!(strings(&db, "SELECT term FROM vocab_tri ORDER BY term"), global);
    assert!(global.contains(&"energie".to_string()), "{global:?}");
    assert_eq!(db.warm_vocabulary_with(&[text.into()]).unwrap(), 0);
    db.warm_vocabulary().unwrap();
    assert_eq!(strings(&db, "SELECT term FROM vocab_seen ORDER BY term"), global, "le balayage global n'a rien à rattraper");
    let more = "spectroscopie infrarouge";
    db.replace_pages(doc, &[scanned(1, text), scanned(2, more)]).unwrap();
    assert_eq!(db.warm_vocabulary_with(&[more.into()]).unwrap(), 2);
    assert_eq!(strings(&db, "SELECT term FROM vocab_seen ORDER BY term"), strings(&db, &words));
}

#[test]
fn targeted_warm_ignores_empty_text() {
    let db = db();
    assert_eq!(db.warm_vocabulary_with(&[]).unwrap(), 0);
    assert_eq!(db.warm_vocabulary_with(&[String::new(), String::new()]).unwrap(), 0);
}

#[test]
fn doubtful_and_blank_pages_are_two_populations() {
    let db = db();
    let doc = add_doc(&db, "Users/alice/Cours/scan.pdf", "pdf", "Cours", 1.0, None);
    db.register_volume("TEST-VOL", "Test").unwrap();
    db.enqueue_ocr(doc, &[1, 2, 3], 0).unwrap();
    let complete = |page, text: &str, conf| {
        let lines = if text.is_empty() { vec![] } else { vec![line(text, 0.0, 0.0, 1.0, 0.02, conf)] };
        db.complete_ocr(doc, page, &OcrPage { lines, ..ocr_page(text, conf) }).unwrap();
    };
    complete(1, "", 0.0);
    complete(2, "texte a peu pres lisible mais douteux", 0.42);
    complete(3, "texte parfaitement lisible et bien reconnu", 0.93);
    let s = db.stats().unwrap();
    assert_eq!((s.pages_ocr_no_lines, s.pages_ocr_low_conf), (1, 1));
    let pages = |which, below| db.ocr_pages_to_revisit(which, below, 10).unwrap().iter().map(|p| p.page).collect::<Vec<_>>();
    assert_eq!(pages(OcrPopulation::NoLines, None), [1]);
    assert_eq!(pages(OcrPopulation::Doubtful, None), [2]);
    assert!(pages(OcrPopulation::Doubtful, Some(0.30)).is_empty(), "l'ancien seuil de 0,30 ne remonte plus rien");
}
