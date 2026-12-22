//! Lire une page de l'index : son texte, par morceaux s'il le faut, et les pages voisines.
use crate::cite::locator;
use crate::query::place::{Place, first_time, source_label};
use crate::{DeepLink, FouineError, OcrEngineId, PageSource, Result, Store, chapter_path, schema, volumes::Mounts};
use rusqlite::OptionalExtension;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq)]
pub struct Page {
    pub number: u32,
    pub text: String,
    /// En caractères Unicode, comme `total_chars`.
    pub offset: usize,
    pub total_chars: usize,
    pub source: PageSource,
    pub engine: OcrEngineId,
    pub ocr_confidence: Option<f64>,
    pub place: Place,
    /// Numéro imprimé, quand il diffère du rang.
    pub label: Option<String>,
    /// Du chapitre à la section.
    pub chapters: Vec<String>,
    /// Faux pour une image qui attend l'OCR, ou une page vide.
    pub has_text: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PageReading {
    pub doc_id: i64,
    pub rel_path: String,
    /// `None` quand le volume n'est pas monté.
    pub path: Option<PathBuf>,
    pub page_count: u32,
    pub page: Page,
    /// Les voisines, la plus proche d'abord.
    pub context: Vec<Page>,
}

const MISSING: &str = "this page carries no indexed text — it may be an image waiting for OCR (see `fouine status`)";
/// La même chose pour un assistant, qui a un outil à la place de la commande.
pub const ASSISTANT_MISSING: &str = "this page carries no indexed text — it may be an image waiting for OCR (see fouine_status.ocr_queue)";

impl Store {
    /// Le texte d'une page tel qu'il est en base.
    pub fn page_text(&self, doc_id: i64, page: u32) -> Result<Option<String>> {
        self.read(|c| Ok(c.prepare_cached("SELECT body FROM page_fts WHERE rowid = ?")?
            .query_row([schema::rowid(doc_id, page)], |r| r.get(0)).optional()?))
    }

    /// Ses premiers caractères seulement.
    pub fn page_start(&self, doc_id: i64, page: u32, chars: usize) -> Result<Option<String>> {
        Ok(self.page_slice(doc_id, page, 0, chars)?.map(|s| s.0))
    }

    fn page_slice(&self, doc_id: i64, page: u32, offset: usize, chars: usize) -> Result<Option<(String, usize)>> {
        self.read(|c| Ok(c.prepare_cached("SELECT substr(body, ?, ?), length(body) FROM page_fts WHERE rowid = ?")?
            .query_row((offset as i64 + 1, chars as i64, schema::rowid(doc_id, page)), |r| Ok((r.get(0)?, r.get::<_, i64>(1)? as usize))).optional()?))
    }

    /// Les pages qui portent du texte : naviguer sur `n_pages` mènerait à des pages vides.
    pub fn text_pages(&self, doc_id: i64) -> Result<Vec<u32>> {
        self.read(|c| {
            let mut st = c.prepare_cached("SELECT id % 100000 FROM page_fts_docsize WHERE id BETWEEN ? AND ? ORDER BY id")?;
            Ok(st.query_map(schema::rowid_range(doc_id), |r| r.get(0))?.collect::<Result<_, _>>()?)
        })
    }

    /// Le texte de plusieurs pages à la suite, à partir de `from`.
    pub fn page_texts(&self, doc_id: i64, from: u32, limit: usize) -> Result<Vec<(u32, String)>> {
        self.read(|c| {
            let mut st = c.prepare_cached("SELECT rowid % 100000, body FROM page_fts WHERE rowid BETWEEN ? AND ? ORDER BY rowid LIMIT ?")?;
            let rows = st.query_map((schema::rowid(doc_id, from), schema::rowid_range(doc_id).1, limit as i64), |r| Ok((r.get(0)?, r.get(1)?)))?;
            Ok(rows.collect::<Result<_, _>>()?)
        })
    }

    /// `max_chars` caractères de la page à partir de `offset`, et `context` pages de chaque côté.
    pub fn read_page(&self, doc_id: i64, page: u32, max_chars: usize, offset: usize, context: u32) -> Result<PageReading> {
        let d = self.doc_row(doc_id)?.ok_or_else(|| FouineError::Usage(format!("no document {doc_id} in this index")))?.record;
        let page_count = d.n_pages.max(0) as u32;
        if page_count > 0 && page > page_count {
            return Err(FouineError::Usage(format!("no page {page} in document {doc_id} (it has {page_count} pages)")));
        }
        if !(1..=schema::MAX_PAGE).contains(&page) {
            return Err(FouineError::Usage(format!("page {page} is outside the range this index can address (1…{})", schema::MAX_PAGE)));
        }
        let numbers: Vec<u32> = std::iter::once(page).chain(neighbours(page, context, page_count)).collect();
        let keys: Vec<_> = numbers.iter().map(|p| (doc_id, *p)).collect();
        let (meta, mut labels, plan) = (self.page_meta(&keys)?, self.page_labels(&keys)?, self.chapters(doc_id)?);
        let text_pages = self.text_page_counts(&[doc_id])?.get(&doc_id).map(|n| *n as u32);
        let mut pages = Vec::new();
        for n in numbers {
            let offset = if n == page { offset } else { 0 };
            let slice = self.page_slice(doc_id, n, offset, max_chars.max(1))?;
            let has_text = slice.is_some();
            let (text, total_chars) = slice.unwrap_or_default();
            let m = meta.get(&schema::rowid(doc_id, n));
            let mut place = Place::of(n, &d.ext, text_pages);
            let source = m.map_or(PageSource::Native, |m| m.source);
            if source == PageSource::Transcript { place.time_seconds = first_time(&text); }
            pages.push(Page {
                number: n, text, offset, total_chars, source, place, has_text,
                engine: m.map_or(OcrEngineId::None, |m| m.engine), ocr_confidence: m.and_then(|m| m.conf),
                label: labels.remove(&(doc_id, n)), chapters: chapter_path(&plan, n).iter().map(|c| c.title.clone()).collect(),
            });
        }
        let path = Mounts::now().absolute(&d.vol_uuid, &d.rel_path);
        let mut pages = pages.into_iter();
        Ok(PageReading { doc_id, rel_path: d.rel_path, path, page_count, page: pages.next().unwrap(), context: pages.collect() })
    }
}

/// 1 avant, 1 après, 2 avant…
fn neighbours(page: u32, count: u32, page_count: u32) -> Vec<u32> {
    (1..=count).flat_map(|d| [page.checked_sub(d).filter(|p| *p >= 1), Some(page + d).filter(|p| page_count == 0 || *p <= page_count)])
        .flatten().collect()
}

impl Page {
    /// Où reprendre quand la page n'a pas été rendue en entier.
    pub fn next_offset(&self) -> Option<usize> {
        let read = self.offset + self.text.chars().count();
        (read < self.total_chars).then_some(read)
    }

    /// « p. xii », « p. 12 », « 12:40 ».
    pub fn locator(&self) -> String { locator(self.number, self.label.as_deref(), self.place.time_seconds) }

    pub fn json(&self, missing: &str) -> Value {
        let mut out = json!({"page": self.number, "text": self.text});
        if let Some(l) = &self.label { out["page_label"] = l.as_str().into(); }
        if !self.chapters.is_empty() { out["chapters"] = json!(self.chapters); }
        self.place.add_to(&mut out);
        if self.source != PageSource::Native { out["source"] = source_label(self.source).into(); }
        if let Some(c) = self.ocr_confidence { out["ocr_confidence"] = crate::rounded(c, 2).into(); }
        if !self.has_text { out["note"] = missing.into(); }
        if let Some(n) = self.next_offset() { out["next_offset"] = n.into(); out["total_chars"] = self.total_chars.into(); }
        out
    }

    /// `page_count` à zéro : le nombre de pages est déjà dit.
    pub fn header(&self, page_count: u32) -> String {
        let mut parts = vec![if page_count > 0 { format!("p.{}/{page_count}", self.number) } else { format!("p.{}", self.number) }];
        parts.extend(self.label.as_ref().map(|l| format!("printed \"{l}\"")));
        parts.extend(self.place.phrase());
        if self.source == PageSource::Ocr {
            parts.push(self.ocr_confidence.map_or("ocr".into(), |c| format!("ocr {}%", (c * 100.0).round() as i64)));
        }
        if !self.chapters.is_empty() { parts.push(self.chapters.join(" › ")); }
        parts.join(" · ")
    }
}

impl PageReading {
    pub fn link(&self) -> String {
        match DeepLink::open(self.path.as_deref(), self.doc_id, Some(self.page.number)) {
            DeepLink::Open { target, page, query, .. } => DeepLink::Open { target, page, query, time: self.page.place.time_seconds },
            l => l,
        }.to_string()
    }

    pub fn json(&self) -> Value { self.json_with(MISSING) }

    pub fn text(&self) -> String { self.text_with(MISSING, |n| format!("--offset {n}")) }

    /// `missing` : la note d'une page sans texte, qui dit où regarder.
    pub fn json_with(&self, missing: &str) -> Value {
        let mut out = self.page.json(missing);
        out["doc_id"] = self.doc_id.into();
        out["page_count"] = self.page_count.into();
        if !self.context.is_empty() { out["context"] = self.context.iter().map(|p| p.json(missing)).collect(); }
        out
    }

    /// `more` : comment demander la suite d'une page longue, propre à chaque surface.
    pub fn text_with(&self, missing: &str, more: impl Fn(usize) -> String) -> String {
        let name = Path::new(&self.rel_path).file_name().unwrap_or_default().to_string_lossy();
        let mut lines = vec![format!("[{}] {name} · {}", self.doc_id, self.page.header(self.page_count)), self.page.text.clone()];
        if !self.page.has_text { lines.push(format!("({missing})")); }
        if let Some(n) = self.page.next_offset() {
            lines.push(format!("({} characters left: {})", self.page.total_chars - n, more(n)));
        }
        for p in &self.context {
            lines.push(format!("--- {}", p.header(0)));
            lines.push(p.text.clone());
            if !p.has_text { lines.push(format!("({missing})")); }
        }
        lines.join("\n")
    }
}
