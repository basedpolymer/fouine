//! Ce que Fouine sait de plus d'un document : titre, auteur, DOI, ISBN, empreinte du texte,
//! chapitres, numéros imprimés. Des tables AJOUTÉES : un index venu du Mac ne les a pas et se
//! lit quand même, comme un index où elles seraient vides.
use super::Store;
use super::listing::ints;
use crate::{Chapter, DocMeta, Result};
use rusqlite::{Connection, OptionalExtension};
use std::collections::HashMap;

pub(super) const DDL: &str = "
CREATE TABLE IF NOT EXISTS doc_info(
  doc_id INTEGER PRIMARY KEY, title TEXT, author TEXT, doi TEXT, isbn TEXT, fingerprint TEXT
);
CREATE INDEX IF NOT EXISTS idx_doc_info_fingerprint ON doc_info(fingerprint) WHERE fingerprint IS NOT NULL;
CREATE TABLE IF NOT EXISTS chapters(
  doc_id INTEGER NOT NULL, seq INTEGER NOT NULL, page INTEGER NOT NULL, level INTEGER NOT NULL, title TEXT NOT NULL,
  PRIMARY KEY(doc_id, seq)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS page_labels(
  doc_id INTEGER NOT NULL, page INTEGER NOT NULL, label TEXT NOT NULL,
  PRIMARY KEY(doc_id, page)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS passages(
  id INTEGER PRIMARY KEY, doc_id INTEGER, vol_uuid TEXT NOT NULL, rel_path TEXT NOT NULL,
  page INTEGER NOT NULL, page_label TEXT, chapter TEXT, text TEXT NOT NULL, note TEXT,
  title TEXT, author TEXT, doi TEXT, isbn TEXT, doc_date REAL, created_at REAL NOT NULL
);";

/// Créées ensemble, la dernière suffit à savoir.
pub(super) fn present(c: &Connection) -> Result<bool> {
    Ok(c.query_row("SELECT count(*) > 0 FROM sqlite_master WHERE type = 'table' AND name = 'passages'", [], |r| r.get(0))?)
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct DocInfo {
    pub title: Option<String>,
    pub author: Option<String>,
    pub doi: Option<String>,
    pub isbn: Option<String>,
    pub fingerprint: Option<String>,
}

pub(super) fn replace(c: &Connection, id: i64, m: &DocMeta) -> Result<()> {
    forget(c, id)?;
    let i = [&m.title, &m.author, &m.doi, &m.isbn, &m.fingerprint];
    if i.iter().any(|v| v.is_some()) {
        c.prepare_cached("INSERT INTO doc_info(doc_id, title, author, doi, isbn, fingerprint) VALUES (?,?,?,?,?,?)")?
            .execute((id, i[0], i[1], i[2], i[3], i[4]))?;
    }
    for (seq, ch) in m.chapters.iter().enumerate() {
        c.prepare_cached("INSERT INTO chapters(doc_id, seq, page, level, title) VALUES (?,?,?,?,?)")?
            .execute((id, seq as i64, ch.page, ch.level, &ch.title))?;
    }
    for (page, label) in &m.page_labels {
        c.prepare_cached("INSERT OR REPLACE INTO page_labels(doc_id, page, label) VALUES (?,?,?)")?.execute((id, page, label))?;
    }
    Ok(())
}

/// Les passages gardés, eux, restent : ils sont à l'utilisateur.
pub(super) fn forget(c: &Connection, id: i64) -> Result<()> {
    for sql in ["DELETE FROM doc_info WHERE doc_id = ?", "DELETE FROM chapters WHERE doc_id = ?", "DELETE FROM page_labels WHERE doc_id = ?"] {
        c.prepare_cached(sql)?.execute([id])?;
    }
    Ok(())
}

impl Store {
    pub fn doc_info(&self, id: i64) -> Result<DocInfo> {
        self.read(|c| {
            if !present(c)? { return Ok(DocInfo::default()) }
            Ok(c.prepare_cached("SELECT title, author, doi, isbn, fingerprint FROM doc_info WHERE doc_id = ?")?.query_row([id], |r| {
                Ok(DocInfo { title: r.get(0)?, author: r.get(1)?, doi: r.get(2)?, isbn: r.get(3)?, fingerprint: r.get(4)? })
            }).optional()?.unwrap_or_default())
        })
    }

    /// Dans l'ordre du document.
    pub fn chapters(&self, id: i64) -> Result<Vec<Chapter>> {
        self.read(|c| {
            if !present(c)? { return Ok(vec![]) }
            let mut st = c.prepare_cached("SELECT page, level, title FROM chapters WHERE doc_id = ? ORDER BY seq")?;
            Ok(st.query_map([id], |r| Ok(Chapter { page: r.get(0)?, level: r.get(1)?, title: r.get(2)? }))?.collect::<Result<_, _>>()?)
        })
    }

    /// Titre du chapitre de chaque page, quand le document a un plan. Clé : (document, page).
    pub fn chapter_titles(&self, keys: &[(i64, u32)]) -> Result<HashMap<(i64, u32), String>> {
        self.per_page(keys, "SELECT title FROM chapters WHERE doc_id = ? AND page <= ? ORDER BY page DESC, seq DESC LIMIT 1")
    }

    /// Numéro imprimé de chaque page, quand il diffère de son rang.
    pub fn page_labels(&self, keys: &[(i64, u32)]) -> Result<HashMap<(i64, u32), String>> {
        self.per_page(keys, "SELECT label FROM page_labels WHERE doc_id = ? AND page = ?")
    }

    fn per_page(&self, keys: &[(i64, u32)], sql: &str) -> Result<HashMap<(i64, u32), String>> {
        self.read(|c| {
            let mut out = HashMap::new();
            if !present(c)? { return Ok(out) }
            let mut st = c.prepare_cached(sql)?;
            for k in keys { if let Some(v) = st.query_row(*k, |r| r.get(0)).optional()? { out.insert(*k, v); } }
            Ok(out)
        })
    }

    /// Empreinte du texte de chaque document qui en a une : deux copies ont la même.
    pub fn fingerprints(&self, ids: &[i64]) -> Result<HashMap<i64, String>> {
        self.read(|c| {
            if !present(c)? { return Ok(HashMap::new()) }
            let mut st = c.prepare(&format!("SELECT doc_id, fingerprint FROM doc_info WHERE fingerprint IS NOT NULL AND doc_id IN ({})",
                                            ints(ids.iter().copied())))?;
            Ok(st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?)
        })
    }

    /// Les autres documents de même texte, dans l'ordre des chemins.
    pub fn copies_of(&self, id: i64) -> Result<Vec<i64>> {
        self.read(|c| {
            if !present(c)? { return Ok(vec![]) }
            let mut st = c.prepare_cached("SELECT d.id FROM doc_info a JOIN doc_info b ON b.fingerprint = a.fingerprint
                JOIN docs d ON d.id = b.doc_id WHERE a.doc_id = ?1 AND d.id != ?1 ORDER BY d.rel_path, d.id")?;
            Ok(st.query_map([id], |r| r.get(0))?.collect::<Result<_, _>>()?)
        })
    }

    /// Tous les groupes de copies, le plus gros livre d'abord.
    pub fn duplicate_groups(&self) -> Result<Vec<Vec<i64>>> {
        self.read(|c| {
            if !present(c)? { return Ok(vec![]) }
            let mut st = c.prepare("SELECT i.fingerprint, d.id, max(d.size) OVER (PARTITION BY i.fingerprint) AS s,
                    count(*) OVER (PARTITION BY i.fingerprint) AS n
                FROM doc_info i JOIN docs d ON d.id = i.doc_id WHERE i.fingerprint IS NOT NULL
                ORDER BY s DESC, i.fingerprint, d.rel_path, d.id")?;
            let mut rows = st.query([])?;
            let (mut out, mut last): (Vec<Vec<i64>>, Option<String>) = (Vec::new(), None);
            while let Some(r) = rows.next()? {
                if r.get::<_, i64>(3)? < 2 { continue }
                let f: String = r.get(0)?;
                if last.as_ref() != Some(&f) { out.push(vec![]); last = Some(f); }
                out.last_mut().unwrap().push(r.get(1)?);
            }
            Ok(out)
        })
    }
}

/// Le fil des chapitres qui mènent à cette page, du plus haut niveau au plus fin.
pub fn chapter_path(chapters: &[Chapter], page: u32) -> Vec<&Chapter> {
    let mut path: Vec<&Chapter> = Vec::new();
    for c in chapters.iter().filter(|c| c.page <= page) {
        path.retain(|p| p.level < c.level);
        path.push(c);
    }
    path
}
