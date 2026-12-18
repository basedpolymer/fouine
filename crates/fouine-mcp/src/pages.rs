//! `fouine_read_page` et `fouine_list_documents`.
//!
//! La lecture rend le TEXTE indexé, jamais le fichier : un serveur de recherche qui déverserait
//! des documents entiers fuirait du contexte et poserait des questions de droit d'auteur. Elle
//! partage tout avec `fouine read` (`Store::read_page`) ; elle n'ajoute que le plafond de
//! réponse et les gestes d'un assistant. Une page qui existe sans texte (une image qui attend
//! l'OCR) est un succès avec une note : un `isError` ferait abandonner le document.
use crate::budget::{self, cursor};
use crate::index::describe;
use crate::protocol::{RpcError, ToolResult};
use crate::server::Server;
use crate::tools::{LIST_LIMIT, LIST_MAX_LIMIT, READ_CHARS, READ_MAX_CHARS, READ_MIN_CHARS};
use crate::{int, string};
use fouine_core::query::{dates, folders};
use fouine_core::reading::ASSISTANT_MISSING;
use fouine_core::volumes::Mounts;
use fouine_core::{DeepLink, DocState, DocumentFilter, DocumentListing, DocumentOrder, FouineError, PageReading, Result, schema};
use serde_json::{Map, Value, json};

fn shorten(text: &mut String, chars: usize) {
    if let Some((i, _)) = text.char_indices().nth(chars) { text.truncate(i); }
}

impl Server {
    pub(crate) fn read_page(&self, a: &Map<String, Value>) -> ToolResult {
        let id = int(a, "doc_id", 0);
        let page = int(a, "page", 1).clamp(1, schema::MAX_PAGE as i64) as u32;
        let chars = int(a, "max_chars", READ_CHARS).clamp(READ_MIN_CHARS, READ_MAX_CHARS) as usize;
        let offset = int(a, "offset", 0).max(0) as usize;
        let context = int(a, "context_pages", 0).clamp(0, 2) as u32;
        let reading = match self.index.read_page(id, page, chars, offset, context) {
            Ok(Some(r)) => r,
            // Hors périmètre, mot pour mot le refus d'un identifiant inconnu.
            Ok(None) => return ToolResult::failure(format!("no document {id} in this index — use fouine_list_documents to see what is indexed")),
            Err(FouineError::Usage(m)) => return ToolResult::failure(m),
            Err(e) => return ToolResult::failure(format!("cannot read this page: {}", describe(&e))),
        };
        let links = self.opts.links;
        // Les tranches raccourcissent avant que des pages voisines tombent, les plus lointaines
        // d'abord ; `next_offset` suit la tranche vraiment rendue.
        let render = |chars: Option<usize>, count: usize| {
            let mut r = reading.clone();
            r.context.truncate(count.saturating_sub(1));
            if let Some(c) = chars { for p in std::iter::once(&mut r.page).chain(&mut r.context) { shorten(&mut p.text, c); } }
            r
        };
        let json = |r: &PageReading| {
            let mut v = r.json_with(ASSISTANT_MISSING);
            if links { v["link"] = r.link().into(); }
            v
        };
        let ((c, k), cut) = budget::fit(chars, reading.context.len() + 1, |c, k| (json(&render(c, k)), (c, k)));
        let r = render(c, k);
        let mut out = json(&r);
        let mut text = r.text_with(ASSISTANT_MISSING, |n| format!("offset={n}"));
        if links {
            let (head, rest) = text.split_once('\n').unwrap_or((&text, ""));
            text = format!("{head}\nlink: {}\n{rest}", r.link());
        }
        if cut {
            out["truncated"] = true.into();
            text += "\n(shortened to fit the size limit)";
        }
        ToolResult::ok(out, text)
    }

    /// Avec `state: "failed"`, la réponse à « pourquoi ce document n'apparaît pas ? » en un appel.
    pub(crate) fn list_documents(&self, a: &Map<String, Value>) -> Result<ToolResult, RpcError> {
        let limit = int(a, "limit", LIST_LIMIT).clamp(1, LIST_MAX_LIMIT) as usize;
        let offset = cursor::offset(a)?;
        let order = match string(a, "order") { Some("pages") => DocumentOrder::Pages, Some("recent") => DocumentOrder::Recent, _ => DocumentOrder::Path };
        let states = match string(a, "state") {
            Some("failed") => Some(vec![DocState::Failed]),
            Some("skipped") => Some(vec![DocState::Skipped]),
            Some("pending") => Some(vec![DocState::Discovered]),
            Some("any") => None,
            _ => Some(vec![DocState::Extracted]),
        };
        let filter = DocumentFilter { folder: string(a, "folder").map(str::to_owned), ext: string(a, "ext").map(str::to_owned),
                                      path_contains: string(a, "path_contains").map(str::to_owned), states };
        Ok(self.listing(filter, order, limit, offset, a)
            .unwrap_or_else(|e| ToolResult::failure(format!("cannot list documents: {}", describe(&e)))))
    }

    fn listing(&self, mut filter: DocumentFilter, order: DocumentOrder, limit: usize, offset: usize, a: &Map<String, Value>) -> Result<ToolResult> {
        // Un dossier qui n'existe pas rendrait une liste vide, qu'on lirait « rien là-dedans ».
        if let Some(f) = filter.folder.take() {
            let known: Vec<String> = self.index.roots()?.into_iter().map(|r| r.label).collect();
            match folders::resolve(&[f], &known) {
                Ok(mut f) => filter.folder = f.pop(),
                Err(e) => return Ok(ToolResult::failure(format!("fouine_list_documents: {e}"))),
            }
        }
        let total = self.index.count_documents(&filter)?;
        // Une ligne de plus que demandé : la suite s'observe, le total a pu bouger entre-temps.
        let mut rows = self.index.list_documents(&filter, order, limit + 1, offset)?;
        let more = rows.len() > limit;
        rows.truncate(limit);
        let ocr = self.index.ocr_page_counts(&rows.iter().map(|r| r.id).collect::<Vec<_>>())?;
        let mounts = Mounts::now();
        let entries: Vec<_> = rows.iter().map(|r| entry(r, &mounts, ocr.get(&r.id).copied().unwrap_or(0), self.opts.links)).collect();
        // Pas d'extrait ici : un listage trop gros perd des LIGNES, et le curseur les rend.
        let render = |count: usize| {
            let mut out = json!({"documents": entries[..count].iter().map(|e| e.0.clone()).collect::<Vec<_>>(), "total": total});
            if more || count < entries.len() { out["next_cursor"] = cursor::encode_offset(offset + count, a).into(); }
            out
        };
        let (count, cut) = budget::fit(80, entries.len(), |_, k| (render(k), k));
        let mut out = render(count);
        let mut lines = vec![format!("{total} document{}", if total == 1 { "" } else { "s" })];
        for e in &entries[..count] {
            lines.push(e.1.clone());
            if let Some(l) = e.0["link"].as_str() { lines.push(format!("  link: {l}")); }
        }
        if cut {
            out["truncated"] = true.into();
            lines.push("(shortened to fit the size limit)".into());
        }
        if let Some(c) = out["next_cursor"].as_str() { lines.push(format!("more: cursor=\"{c}\"")); }
        Ok(ToolResult::ok(out, lines.join("\n")))
    }
}

/// Les mêmes clés et la même ligne que `fouine list` : `[id] chemin · N p. · modified AAAA-MM-JJ`,
/// puis ce qui sort de l'ordinaire. Un lien désigne le document, jamais une page.
fn entry(r: &DocumentListing, mounts: &Mounts, ocr_pages: i64, links: bool) -> (Value, String) {
    let absolute = mounts.absolute(&r.vol_uuid, &r.rel_path);
    let path = absolute.as_ref().map_or_else(|| r.rel_path.clone(), |p| p.to_string_lossy().into_owned());
    let modified = dates::day(r.mtime);
    let mut out = json!({"doc_id": r.id, "path": path, "pages": r.n_pages, "modified": modified});
    let mut parts = vec![format!("[{}] {path}", r.id), format!("{} p.", r.n_pages), format!("modified {modified}")];
    if absolute.is_none() { out["unmounted"] = true.into(); parts.push("volume not mounted".into()); }
    if let Some(d) = r.doc_date.map(dates::day) { parts.push(format!("dated {d}")); out["doc_date"] = d.into(); }
    if ocr_pages > 0 {
        out["ocr_pages"] = ocr_pages.into();
        parts.push(format!("{ocr_pages} OCR page{}", if ocr_pages == 1 { "" } else { "s" }));
    }
    if r.state != DocState::Extracted {
        let word = match r.state { DocState::Discovered => "pending", DocState::Failed => "failed", DocState::Skipped => "skipped", DocState::Extracted => "indexed" };
        out["state"] = word.into();
        parts.push(format!("{word}{}", r.err.as_ref().map(|e| format!(": {e}")).unwrap_or_default()));
    }
    if let Some(e) = &r.err { out["error"] = e.as_str().into(); }
    if links { out["link"] = DeepLink::open(absolute.as_deref(), r.id, None).to_string().into(); }
    (out, parts.join(" · "))
}
