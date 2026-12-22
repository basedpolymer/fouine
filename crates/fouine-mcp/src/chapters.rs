//! `fouine_table_of_contents` et `fouine_read_pages` : le plan d'un livre, puis un chapitre entier.
//!
//! Un chapitre se désigne par son rang dans le plan : un titre se répète (« Introduction »), et ses
//! pages seules ne disent pas où il finit. Ce qui dépasse le plafond se reprend par un curseur.
use crate::budget::{self, RESPONSE_CHARACTERS, cursor};
use crate::index::describe;
use crate::int;
use crate::protocol::{RpcError, ToolResult, encode};
use crate::server::Server;
use crate::tools::READ_MAX_CHARS;
use fouine_core::reading::ASSISTANT_MISSING;
use fouine_core::{Chapter, DocRow, FouineError, OcrState, Result, schema, text};
use serde_json::{Map, Value, json};
use std::path::Path;

/// Un curseur porte la page et le caractère où reprendre ; aucune page n'est si longue.
const PAGE: usize = 1_000_000_000;

fn name(d: &DocRow) -> String { Path::new(&d.record.rel_path).file_name().unwrap_or_default().to_string_lossy().into_owned() }

pub(crate) fn unknown(id: i64) -> ToolResult {
    ToolResult::failure(format!("no document {id} in this index — use fouine_list_documents to see what is indexed"))
}

fn letters(s: &str) -> String { text::fold(s).chars().filter(|c| c.is_alphanumeric()).collect() }

impl Server {
    pub(crate) fn table_of_contents(&self, a: &Map<String, Value>) -> Result<ToolResult, RpcError> {
        let from = cursor::offset(a)?;
        Ok(self.contents(a, from).unwrap_or_else(|e| ToolResult::failure(format!("cannot read this table of contents: {}", describe(&e)))))
    }

    fn contents(&self, a: &Map<String, Value>, from: usize) -> Result<ToolResult> {
        let (id, levels) = (int(a, "doc_id", 0), int(a, "levels", i64::from(u8::MAX)));
        let Some(doc) = self.index.doc_row(id)? else { return Ok(unknown(id)) };
        let store = self.index.store()?;
        let (plan, rebuilt) = (store.chapters(id)?, store.contents_rebuilt(id)?);
        let labels: std::collections::HashMap<u32, String> = store.all_page_labels(id)?.into_iter().collect();
        let mut out = json!({"doc_id": id, "page_count": doc.record.n_pages, "chapters": []});
        let head = format!("[{id}] {} · {} pages", name(&doc), doc.record.n_pages);
        if plan.is_empty() {
            let waiting = matches!(doc.record.ocr_state, OcrState::Queued | OcrState::Partial);
            let note = if waiting { "no table of contents yet: pages of this scan are still waiting for OCR" }
                else { "this file has no table of contents, and none was found in its text; search inside it with fouine_search and doc_ids" };
            out["note"] = note.into();
            return Ok(ToolResult::ok(out, format!("{head}\n({note})")));
        }
        let rows: Vec<(usize, &Chapter)> = plan.iter().enumerate().filter(|(_, c)| i64::from(c.level) <= levels).skip(from).collect();
        let json = |(n, c): &(usize, &Chapter)| {
            let mut v = json!({"chapter": n + 1, "level": c.level, "title": c.title, "page": c.page});
            if let Some(l) = labels.get(&c.page) { v["page_label"] = l.as_str().into(); }
            v
        };
        // Un plan se coupe entre deux lignes, et le curseur rend la suite.
        let mut room = RESPONSE_CHARACTERS / 2 - 600;
        let mut kept: Vec<Value> = vec![];
        for r in &rows {
            let v = json(r);
            let size = encode(&v).chars().count() + 1;
            if size > room && !kept.is_empty() { break }
            room = room.saturating_sub(size);
            kept.push(v);
        }
        let mut lines = vec![head];
        if rebuilt { lines.push("(rebuilt by Fouine from the contents page printed in the book: a title or a page may be off)".into()); }
        for (n, c) in &rows[..kept.len()] {
            let printed = labels.get(&c.page).map_or(String::new(), |l| format!(" (printed \"{l}\")"));
            // « #2 » : « 2. 1 Introduction » mêlerait le rang au numéro du livre.
            lines.push(format!("{}#{} {} · p.{}{printed}", "  ".repeat(usize::from(c.level.clamp(1, 9)) - 1), n + 1, c.title, c.page));
        }
        if kept.len() < rows.len() {
            let next = cursor::encode_offset(from + kept.len(), a);
            lines.push(format!("({} more: cursor=\"{next}\")", rows.len() - kept.len()));
            out["next_cursor"] = next.into();
        }
        out["chapters"] = kept.into();
        if rebuilt { out["rebuilt"] = true.into(); }
        Ok(ToolResult::ok(out, lines.join("\n")))
    }

    pub(crate) fn read_pages(&self, a: &Map<String, Value>) -> Result<ToolResult, RpcError> {
        let from = cursor::offset(a)?;
        Ok(self.run_of_pages(a, from).unwrap_or_else(|e| match e {
            FouineError::Usage(m) => ToolResult::failure(m),
            e => ToolResult::failure(format!("cannot read these pages: {}", describe(&e))),
        }))
    }

    /// La dernière page d'un chapitre : celle où commence le suivant de même rang ou au-dessus, sauf
    /// s'il commence en haut de sa page.
    fn last_page(&self, id: i64, plan: &[Chapter], n: usize, page_count: u32) -> Result<u32> {
        let this = &plan[n];
        let Some(next) = plan[n + 1..].iter().find(|c| c.level <= this.level && c.page >= this.page) else { return Ok(page_count.max(this.page)) };
        if next.page == this.page { return Ok(this.page) }
        let title: String = letters(&next.title).chars().take(24).collect();
        let top = letters(&self.index.store()?.page_start(id, next.page, 200)?.unwrap_or_default());
        Ok(if top.contains(&title) { next.page - 1 } else { next.page })
    }

    fn run_of_pages(&self, a: &Map<String, Value>, from: usize) -> Result<ToolResult> {
        let id = int(a, "doc_id", 0);
        let Some(doc) = self.index.doc_row(id)? else { return Ok(unknown(id)) };
        let page_count = doc.record.n_pages.max(0) as u32;
        let asked = |key: &str| a.get(key).map(|_| int(a, key, 1).clamp(1, i64::from(schema::MAX_PAGE)) as u32);
        let mut out = json!({"doc_id": id, "page_count": page_count});
        let mut title = String::new();
        let (first, last) = match (a.get("chapter").map(|_| int(a, "chapter", 0)), asked("first_page")) {
            (Some(n), None) if !a.contains_key("last_page") => {
                let plan = self.index.store()?.chapters(id)?;
                let Some(c) = usize::try_from(n - 1).ok().and_then(|n| plan.get(n)) else {
                    return Ok(ToolResult::failure(if plan.is_empty() { format!("document {id} has no table of contents — give first_page and last_page instead") }
                        else { format!("no chapter #{n} in document {id} (its table of contents has {} lines, see fouine_table_of_contents)", plan.len()) }));
                };
                out["title"] = c.title.as_str().into();
                title = format!(" · {}", c.title);
                (c.page, self.last_page(id, &plan, n as usize - 1, page_count)?)
            }
            (None, Some(first)) => (first, asked("last_page").unwrap_or(page_count).min(page_count.max(1))),
            _ => return Ok(ToolResult::failure("give either chapter (a number of fouine_table_of_contents) or first_page, with last_page to stop before the end")),
        };
        if first > page_count { return Ok(ToolResult::failure(format!("no page {first} in document {id} (it has {page_count} pages)"))) }
        if last < first { return Ok(ToolResult::failure(format!("last_page {last} comes before first_page {first}"))) }
        (out["first_page"], out["last_page"]) = (first.into(), last.into());

        let (mut page, mut offset) = if from == 0 { (first, 0) } else { ((from / PAGE) as u32, from % PAGE) };
        // La place du reste : en-tête, curseur, clés.
        let mut room = RESPONSE_CHARACTERS / 2 - 1_000 - title.chars().count();
        let (mut pages, mut lines, mut empty) = (vec![], vec![], vec![]);
        let mut before: Vec<String> = vec![];
        let mut next = None;
        while page <= last {
            let mut p = self.index.store()?.read_page(id, page, READ_MAX_CHARS as usize, offset, 0)?.page;
            if !p.has_text {
                empty.push(page);
                room = room.saturating_sub(12);
            } else {
                // Le chapitre ne se redit pas d'une page à l'autre.
                let same = p.chapters == before;
                before.clone_from(&p.chapters);
                if same { p.chapters.clear(); }
                let mut v = p.json(ASSISTANT_MISSING);
                let size = |v: &Value| encode(v).chars().count().max(v["text"].as_str().map_or(0, |t| t.chars().count()) + 200);
                if size(&v) > room {
                    if !pages.is_empty() || !empty.is_empty() { next = Some((page, offset)); break }
                    // Des titres plus longs que la réponse laissent la place au texte.
                    if encode(&json!(p.chapters)).chars().count() > room / 2 { p.chapters.clear(); v = p.json(ASSISTANT_MISSING); }
                    // Une page plus longue que la réponse entière se rend par morceaux.
                    while size(&v) > room && !p.text.is_empty() {
                        let keep = p.text.chars().count() * 3 / 4;
                        p.text = p.text.chars().take(keep).collect();
                        v = p.json(ASSISTANT_MISSING);
                    }
                }
                room = room.saturating_sub(size(&v));
                lines.push(format!("--- {}", p.header(0)));
                lines.push(p.text.clone());
                let rest = p.next_offset();
                if let Some(o) = v.as_object_mut() { o.remove("next_offset"); o.remove("total_chars"); }
                pages.push(v);
                if let Some(o) = rest { next = Some((page, o)); break }
            }
            (page, offset) = (page + 1, 0);
            if room < 200 && page <= last { next = Some((page, 0)); break }
        }
        lines.insert(0, format!("[{id}] {} · p.{first}–{last}/{page_count}{title}", name(&doc)));
        if !empty.is_empty() {
            lines.push(format!("(no indexed text on p. {}: blank, or an image waiting for OCR)", spans(&empty)));
            out["without_text"] = json!(empty);
        }
        if let Some((page, offset)) = next {
            let c = cursor::encode_offset(page as usize * PAGE + offset, a);
            lines.push(format!("(not the end: pages {page}–{last} left, cursor=\"{c}\")"));
            (out["next_page"], out["next_cursor"]) = (page.into(), c.into());
        }
        out["pages"] = pages.into();
        debug_assert!(budget::fits(&out));
        Ok(ToolResult::ok(out, lines.join("\n")))
    }
}

/// « 3–7, 9 ».
fn spans(pages: &[u32]) -> String {
    let mut out: Vec<(u32, u32)> = vec![];
    for p in pages { match out.last_mut() { Some(l) if l.1 + 1 == *p => l.1 = *p, _ => out.push((*p, *p)) } }
    out.iter().map(|(a, b)| if a == b { a.to_string() } else { format!("{a}–{b}") }).collect::<Vec<_>>().join(", ")
}
