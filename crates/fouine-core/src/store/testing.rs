//! Petit index jetable pour les tests.
use crate::*;

pub struct TempDb { pub dir: tempfile::TempDir, pub store: Store }

pub fn db() -> TempDb {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("fouine.db")).unwrap();
    TempDb { dir, store }
}

impl std::ops::Deref for TempDb { type Target = Store; fn deref(&self) -> &Store { &self.store } }

pub fn record(rel_path: &str) -> DocRecord {
    DocRecord {
        vol_uuid: "TEST-VOL".into(), rel_path: rel_path.into(),
        ext: rel_path.rsplit_once('.').map_or("", |x| x.1).into(), top_folder: "Livres".into(),
        size: 1_000, mtime: 1_700_000_000.0, n_pages: 0, state: DocState::Discovered,
        ocr_state: OcrState::NotNeeded, lang: None, err: None, inode: 0, doc_date: None,
    }
}

pub fn page(page: u32, text: &str) -> PageText { PageText { page, text: text.into(), source: PageSource::Native } }

pub fn ocr_page(text: &str, conf: f64) -> OcrPage {
    let line = OcrLine { text: text.into(), x: 0.1, y: 0.8, w: 0.6, h: 0.02, confidence: conf, words: vec![] };
    OcrPage { text: text.into(), lines: vec![line], engine: OcrEngineId::PaddleOcr, engine_rev: "ppocr-v6".into(),
              mean_confidence: conf }
}

impl TempDb {
    pub fn doc(&self, rel_path: &str, pages: &[&str]) -> i64 {
        let id = self.upsert_doc(&record(rel_path)).unwrap();
        let pages: Vec<_> = pages.iter().zip(1..).map(|(t, n)| page(n, t)).collect();
        self.replace_pages(id, &pages).unwrap();
        id
    }
    pub fn put_chapters(&self, id: i64, chapters: &[Chapter]) {
        self.write(|c| {
            for (seq, ch) in chapters.iter().enumerate() {
                c.execute("INSERT INTO chapters (doc_id, seq, page, level, title) VALUES (?, ?, ?, ?, ?)", (id, seq as i64, ch.page, ch.level, &ch.title))?;
            }
            Ok(())
        }).unwrap();
    }
    pub fn ints(&self, sql: &str) -> Vec<i64> {
        self.read(|c| Ok(c.prepare(sql)?.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?)).unwrap()
    }
}
