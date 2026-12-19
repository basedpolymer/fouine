//! Documents et pages natives.
use super::{Store, now};
use crate::{DocRecord, DocRelocation, DocRow, DocState, Extraction, FouineError, OcrState, PageSource, PageText, Result};
use crate::{relpath, schema, text};
use rusqlite::{Connection, OptionalExtension, Row, params};
use std::collections::{BTreeMap, HashSet};

impl Store {
    pub fn doc_row(&self, id: i64) -> Result<Option<DocRow>> {
        self.read(|c| Ok(c.prepare_cached(&format!("SELECT {DOC_COLUMNS} FROM docs WHERE id = ?"))?
            .query_row([id], doc_row).optional()?))
    }

    pub fn doc_id(&self, vol_uuid: &str, rel_path: &str) -> Result<Option<i64>> {
        self.read(|c| Ok(c.prepare_cached("SELECT id FROM docs WHERE vol_uuid = ? AND rel_path = ?")?
            .query_row((vol_uuid, relpath::normalized(rel_path)), |r| r.get(0)).optional()?))
    }

    /// Sans effet si (size, mtime) n'ont pas bougé.
    pub fn upsert_doc(&self, d: &DocRecord) -> Result<i64> { self.write(|c| upsert(c, d)) }

    /// Le même, pour un lot, en une transaction.
    pub fn upsert_docs(&self, d: &[DocRecord]) -> Result<Vec<i64>> {
        if d.is_empty() { return Ok(vec![]) }
        self.write(|c| d.iter().map(|d| upsert(c, d)).collect())
    }

    pub fn relocate_docs(&self, moves: &[DocRelocation]) -> Result<()> {
        if moves.is_empty() { return Ok(()) }
        let passages = self.write(|c| {
            let mut passages = vec![];
            // Deux fichiers échangés se heurteraient à l'unicité du chemin : tous passent
            // d'abord par un nom qu'aucun chemin ne peut porter.
            for m in moves {
                if let Some((vol, old)) = c.prepare_cached("SELECT vol_uuid, rel_path FROM docs WHERE id = ?")?
                    .query_row([m.id], |r| Ok((r.get(0)?, r.get(1)?))).optional()? { passages.push((vol, old, m.rel_path.clone())); }
                c.prepare_cached("UPDATE docs SET rel_path = ? WHERE id = ?")?
                    .execute((format!("//fouine-relocating/{}", m.id), m.id))?;
            }
            for m in moves {
                c.prepare_cached("UPDATE docs SET rel_path = ?, top_folder = ?, ext = ?, inode = ? WHERE id = ?")?
                    .execute((&m.rel_path, &m.top_folder, &m.ext, m.inode, m.id))?;
                index_name(c, m.id, &m.rel_path)?;
            }
            Ok(passages)
        })?;
        self.move_passages(&passages)
    }

    pub fn remove_docs(&self, ids: &[i64]) -> Result<()> {
        if ids.is_empty() { return Ok(()) }
        self.write(|c| ids.iter().try_for_each(|id| purge(c, *id)))
    }

    pub fn set_doc_state(&self, id: i64, state: DocState, err: Option<&str>) -> Result<()> {
        self.write(|c| set_state(c, id, state, err))
    }

    pub fn set_doc_language(&self, id: i64, lang: Option<&str>) -> Result<()> {
        self.write(|c| { c.execute("UPDATE docs SET lang = ? WHERE id = ?", (lang, id))?; Ok(()) })
    }

    /// Remet à lire les documents dont le lecteur a changé. `marks` donne, par extension, le numéro
    /// du lecteur d'aujourd'hui ; `meta` garde ceux qui ont lu l'index. Un index qui n'en garde pas
    /// encore les prend tels quels, sans rien relire. Rend le nombre de documents remis à lire : leur
    /// texte reste cherchable en attendant, et ce que la reconnaissance en a lu reste acquis
    /// (`write_extraction`).
    pub fn reread_for_readers(&self, marks: &[(&str, u32)]) -> Result<usize> {
        let now: BTreeMap<&str, u32> = marks.iter().copied().collect();
        self.write(|c| {
            let before: Option<String> = c.query_row("SELECT v FROM meta WHERE k = 'reader_marks'", [], |r| r.get(0)).optional()?;
            let mut n = 0;
            if let Some(before) = before {
                let before: BTreeMap<String, u32> = serde_json::from_str(&before).unwrap_or_default();
                let changed: Vec<&str> = now.iter().filter(|(ext, mark)| before.get(**ext).is_none_or(|b| b < *mark)).map(|(ext, _)| *ext).collect();
                if !changed.is_empty() {
                    n = c.execute("UPDATE docs SET state = 0 WHERE lower(ext) IN (SELECT value FROM json_each(?1)) AND state <> 0",
                                  [serde_json::to_string(&changed).expect("des mots")])?;
                }
            }
            c.execute("INSERT INTO meta(k, v) VALUES ('reader_marks', ?1) ON CONFLICT(k) DO UPDATE SET v = excluded.v",
                      [serde_json::to_string(&now).expect("des nombres")])?;
            Ok(n)
        })
    }

    /// Remplace tout le texte d'un document.
    pub fn replace_pages(&self, id: i64, pages: &[PageText]) -> Result<()> {
        check_pages(id, pages)?;
        self.write(|c| replace_pages(c, id, pages))
    }

    /// Range une lecture réussie EN UNE TRANSACTION : pages, nombre de pages, langue, date,
    /// file d'OCR, état `Extracted`. La remarque éventuelle va dans `docs.err`.
    pub fn store_extraction(&self, id: i64, e: &Extraction, ocr_priority: i64) -> Result<()> {
        check_extraction(id, e)?;
        self.write(|c| write_extraction(c, id, e, ocr_priority).map(drop))
    }

    /// Un lot de documents EN UNE TRANSACTION : FTS5 écrit un segment à chaque validation, et une
    /// passe de petits fichiers passait son temps à les fusionner. Une lecture hors bornes est
    /// rendue à sa place, sans rien écrire pour elle ; une erreur de la base annule tout le lot,
    /// dont les documents restent à lire. Rend, pour chaque document rangé, ses pages mises en file
    /// d'OCR (pas celles qu'une relecture garde reconnues).
    pub fn file_documents(&self, items: &[Filing]) -> Result<Vec<Result<usize>>> {
        let mut checked: Vec<Result<usize>> = items.iter().map(|i| match i {
            Filing::Extracted { id, extraction, .. } => check_extraction(*id, extraction).map(|()| 0),
            Filing::State { .. } => Ok(0),
        }).collect();
        if checked.iter().any(Result::is_ok) {
            self.write(|c| items.iter().zip(checked.iter_mut()).filter(|(_, ok)| ok.is_ok()).try_for_each(|(item, ok)| {
                if let Filing::Extracted { id, extraction, ocr_priority } = item { *ok = Ok(write_extraction(c, *id, extraction, *ocr_priority)?); }
                else if let Filing::State { id, state, note } = item { set_state(c, *id, *state, *note)?; }
                Ok(())
            }))?;
        }
        Ok(checked)
    }
}

/// Ce qu'une passe range pour un document.
#[derive(Debug)]
pub enum Filing<'a> {
    Extracted { id: i64, extraction: &'a Extraction, ocr_priority: i64 },
    /// Refusé ou en échec, avec son motif.
    State { id: i64, state: DocState, note: Option<&'a str> },
}

fn check_extraction(id: i64, e: &Extraction) -> Result<()> {
    check_pages(id, &e.pages)?;
    e.ocr_candidates.iter().try_for_each(|p| check_page(id, *p))
}

fn write_extraction(c: &Connection, id: i64, e: &Extraction, ocr_priority: i64) -> Result<usize> {
    let recognized = still_recognized(c, id, e)?;
    replace_pages_keeping(c, id, &e.pages, &recognized)?;
    c.prepare_cached("UPDATE docs SET n_pages = ?, lang = ?, doc_date = ? WHERE id = ?")?
        .execute((e.page_count, &e.meta.lang, e.meta.doc_date, id))?;
    super::extras::replace(c, id, &e.meta)?;
    set_state(c, id, DocState::Extracted, e.meta.note.as_deref())?;
    let todo: Vec<u32> = e.ocr_candidates.iter().copied().filter(|p| !recognized.contains(p)).collect();
    if todo.is_empty() && !recognized.is_empty() {
        c.prepare_cached("UPDATE docs SET ocr_state = ? WHERE id = ?")?.execute((OcrState::Done.code(), id))?;
    }
    super::ocr::enqueue(c, id, &todo, ocr_priority)?;
    Ok(todo.len())
}

/// Les pages qu'une relecture garde telles que la reconnaissance les a lues (des heures de carte
/// graphique sur un gros index) : seulement quand le fichier n'a pas changé (modifié, il a perdu son
/// état de reconnaissance au parcours, dans `upsert`) ni son nombre de pages (les images d'un docx
/// viennent après le texte : leur numéro suit), et seulement celles qui restent à reconnaître.
fn still_recognized(c: &Connection, id: i64, e: &Extraction) -> Result<Vec<u32>> {
    let before: Option<(i64, u32)> = c.prepare_cached("SELECT ocr_state, n_pages FROM docs WHERE id = ?")?
        .query_row([id], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
    if e.ocr_candidates.is_empty() || before.is_none_or(|(ocr, pages)| ocr == OcrState::NotNeeded.code() || pages != e.page_count) {
        return Ok(vec![])
    }
    let native: HashSet<u32> = e.pages.iter().map(|p| p.page).collect();
    let wanted: HashSet<u32> = e.ocr_candidates.iter().copied().collect();
    let pages = c.prepare_cached("SELECT page FROM page_src WHERE doc_id = ? AND src IN (?, ?) ORDER BY page")?
        .query_map((id, PageSource::Ocr.code(), PageSource::Transcript.code()), |r| r.get::<_, u32>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(pages.into_iter().filter(|p| wanted.contains(p) && !native.contains(p)).collect())
}

pub(super) const DOC_COLUMNS: &str = "id, vol_uuid, rel_path, ext, top_folder, size, mtime, n_pages, state, \
                                      ocr_state, lang, err, inode, doc_date";

pub(super) fn doc_row(r: &Row) -> rusqlite::Result<DocRow> {
    Ok(DocRow { id: r.get(0)?, record: DocRecord {
        vol_uuid: r.get(1)?, rel_path: r.get(2)?, ext: r.get(3)?, top_folder: r.get(4)?,
        size: r.get(5)?, mtime: r.get(6)?, n_pages: r.get(7)?,
        state: DocState::from_code(r.get(8)?).unwrap_or(DocState::Discovered),
        ocr_state: OcrState::from_code(r.get(9)?).unwrap_or(OcrState::NotNeeded),
        lang: r.get(10)?, err: r.get(11)?, inode: r.get(12)?, doc_date: r.get(13)?,
    } })
}

fn upsert(c: &Connection, d: &DocRecord) -> Result<i64> {
    let known: Option<(i64, i64, f64)> = c
        .prepare_cached("SELECT id, size, mtime FROM docs WHERE vol_uuid = ? AND rel_path = ?")?
        .query_row((&d.vol_uuid, &d.rel_path), |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional()?;
    let id = match known {
        Some((id, size, mtime)) if size == d.size && mtime == d.mtime => return Ok(id),
        Some((id, ..)) => {
            c.prepare_cached("UPDATE docs SET ext = ?, top_folder = ?, size = ?, mtime = ?, n_pages = ?, state = ?,
                              ocr_state = 0, lang = ?, err = ?, indexed_at = ?, inode = ?, doc_date = NULL WHERE id = ?")?
                .execute(params![d.ext, d.top_folder, d.size, d.mtime, d.n_pages, d.state.code(), d.lang, d.err,
                                 now(), d.inode, id])?;
            c.prepare_cached("DELETE FROM ocr_queue WHERE doc_id = ?")?.execute([id])?;
            id
        }
        None => {
            c.prepare_cached("INSERT INTO docs(vol_uuid, rel_path, ext, top_folder, size, mtime, n_pages, state,
                              ocr_state, lang, err, indexed_at, inode) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?)")?
                .execute(params![d.vol_uuid, d.rel_path, d.ext, d.top_folder, d.size, d.mtime, d.n_pages,
                                 d.state.code(), d.ocr_state.code(), d.lang, d.err, now(), d.inode])?;
            c.last_insert_rowid()
        }
    };
    index_name(c, id, &d.rel_path)?;
    Ok(id)
}

fn set_state(c: &Connection, id: i64, state: DocState, err: Option<&str>) -> Result<()> {
    c.prepare_cached("UPDATE docs SET state = ?, err = ?, indexed_at = ? WHERE id = ?")?
        .execute((state.code(), err, now(), id))?;
    Ok(())
}

pub(super) fn index_name(c: &Connection, id: i64, rel_path: &str) -> Result<()> {
    c.prepare_cached("DELETE FROM docs_fts WHERE rowid = ?")?.execute([id])?;
    c.prepare_cached("INSERT INTO docs_fts(rowid, name) VALUES (?, ?)")?
        .execute((id, schema::document_index_name(rel_path)))?;
    Ok(())
}

/// Les pages partent par plage de rowid : `WHERE doc_id = ?` balaierait tout l'index.
pub(super) fn purge(c: &Connection, id: i64) -> Result<()> {
    super::extras::forget(c, id)?;
    let range = schema::rowid_range(id);
    for sql in ["DELETE FROM page_fts WHERE rowid BETWEEN ? AND ?", "DELETE FROM ocr_layout WHERE rowid BETWEEN ? AND ?"] {
        c.prepare_cached(sql)?.execute(range)?;
    }
    for sql in ["DELETE FROM page_src WHERE doc_id = ?", "DELETE FROM ocr_queue WHERE doc_id = ?",
                "DELETE FROM docs_fts WHERE rowid = ?", "DELETE FROM docs WHERE id = ?"] {
        c.prepare_cached(sql)?.execute([id])?;
    }
    Ok(())
}

pub(super) fn check_page(id: i64, page: u32) -> Result<()> {
    if page <= schema::MAX_PAGE { return Ok(()) }
    Err(FouineError::Extraction(format!(
        "document too long: page {page} is past the limit of {} pages per document (doc {id})", schema::MAX_PAGE)))
}

fn check_pages(id: i64, pages: &[PageText]) -> Result<()> { pages.iter().try_for_each(|p| check_page(id, p.page)) }

fn replace_pages(c: &Connection, id: i64, pages: &[PageText]) -> Result<()> { replace_pages_keeping(c, id, pages, &[]) }

/// `recognized` : des pages reconnues à garder telles quelles, texte, provenance et boîtes.
fn replace_pages_keeping(c: &Connection, id: i64, pages: &[PageText], recognized: &[u32]) -> Result<()> {
    let (lo, hi) = schema::rowid_range(id);
    if recognized.is_empty() {
        c.prepare_cached("DELETE FROM page_fts WHERE rowid BETWEEN ? AND ?")?.execute((lo, hi))?;
    } else {
        let rowids = serde_json::to_string(&recognized.iter().map(|p| schema::rowid(id, *p)).collect::<Vec<_>>()).expect("des nombres");
        c.prepare_cached("DELETE FROM page_fts WHERE rowid BETWEEN ?1 AND ?2 AND rowid NOT IN (SELECT value FROM json_each(?3))")?.execute((lo, hi, &rowids))?;
    }
    for p in pages {
        c.prepare_cached("INSERT INTO page_fts(rowid, body, doc_id, page) VALUES (?,?,?,?)")?
            .execute((schema::rowid(id, p.page), &p.text, id, p.page))?;
        c.prepare_cached("INSERT INTO page_src(doc_id, page, src, nchars, engine, engine_rev, conf)
                          VALUES (?,?,?,?,0,NULL,NULL) ON CONFLICT(doc_id, page) DO UPDATE
                          SET src = excluded.src, nchars = excluded.nchars, engine = 0, engine_rev = NULL, conf = NULL")?
            .execute((id, p.page, p.source.code(), text::char_count(&p.text) as i64))?;
    }
    // Les pages disparues emportent leur provenance, leur attente d'OCR et leurs boîtes. Des
    // requêtes préparées une fois pour toute la passe, plutôt que compilées à chaque document.
    let kept = format!("[{}]", pages.iter().map(|p| p.page).chain(recognized.iter().copied()).map(|p| p.to_string()).collect::<Vec<_>>().join(","));
    c.prepare_cached("DELETE FROM page_src WHERE doc_id = ?1 AND page NOT IN (SELECT value FROM json_each(?2))")?.execute((id, &kept))?;
    c.prepare_cached("DELETE FROM ocr_queue WHERE doc_id = ?1 AND page NOT IN (SELECT value FROM json_each(?2))")?.execute((id, &kept))?;
    c.prepare_cached("DELETE FROM ocr_layout WHERE rowid BETWEEN ?1 AND ?2 AND rowid % ?3 NOT IN (SELECT value FROM json_each(?4))")?
        .execute((lo, hi, schema::PAGES_PER_DOC, &kept))?;
    Ok(())
}
