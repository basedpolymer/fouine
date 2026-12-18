//! Un document tel que `fouine list` et l'outil `fouine_list_documents` le décrivent : mêmes clés,
//! même ligne `[id] chemin · N p. · modified AAAA-MM-JJ`, puis ce qui sort de l'ordinaire.
use super::dates::day;
use crate::{DeepLink, DocState, DocumentListing};
use serde_json::{Value, json};
use std::path::PathBuf;

pub fn state_word(s: DocState) -> &'static str {
    match s { DocState::Discovered => "pending", DocState::Extracted => "indexed", DocState::Failed => "failed", DocState::Skipped => "skipped" }
}

pub struct DocumentEntry {
    pub id: i64,
    pub json: Value,
    /// Absolu si le volume est monté, sinon le chemin dans le volume.
    pub path: String,
    pub absolute: Option<PathBuf>,
    /// Ce qui suit `[id] chemin` sur la ligne.
    pub details: Vec<String>,
}

impl DocumentEntry {
    /// `links` : un lien qui désigne le document, jamais une page.
    pub fn new(r: &DocumentListing, absolute: Option<PathBuf>, ocr_pages: i64, links: bool) -> Self {
        let path = absolute.as_ref().map_or_else(|| r.rel_path.clone(), |p| p.to_string_lossy().into_owned());
        let modified = day(r.mtime);
        let mut json = json!({"doc_id": r.id, "path": path, "pages": r.n_pages, "modified": modified});
        let mut details = vec![format!("{} p.", r.n_pages), format!("modified {modified}")];
        if absolute.is_none() { json["unmounted"] = true.into(); details.push("volume not mounted".into()); }
        if let Some(d) = r.doc_date.map(day) { details.push(format!("dated {d}")); json["doc_date"] = d.into(); }
        if ocr_pages > 0 {
            json["ocr_pages"] = ocr_pages.into();
            details.push(format!("{ocr_pages} OCR page{}", if ocr_pages == 1 { "" } else { "s" }));
        }
        if r.state != DocState::Extracted {
            json["state"] = state_word(r.state).into();
            details.push(format!("{}{}", state_word(r.state), r.err.as_ref().map(|e| format!(": {e}")).unwrap_or_default()));
        }
        if let Some(e) = &r.err { json["error"] = e.as_str().into(); }
        if links { json["link"] = DeepLink::open(absolute.as_deref(), r.id, None).to_string().into(); }
        Self { id: r.id, json, path, absolute, details }
    }

    pub fn line(&self) -> String {
        std::iter::once(format!("[{}] {}", self.id, self.path)).chain(self.details.iter().cloned()).collect::<Vec<_>>().join(" · ")
    }
}
