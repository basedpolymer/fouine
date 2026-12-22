//! Ce que Fouine sait de plus d'un document : titre, auteur, DOI, ISBN, empreinte du texte,
//! chapitres, numéros imprimés.
use super::Store;
use super::listing::ints;
use crate::{Chapter, DocMeta, DocState, OcrState, Result};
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
) WITHOUT ROWID;";

#[derive(Debug, Clone, Default, PartialEq)]
pub struct DocInfo {
    pub title: Option<String>,
    pub author: Option<String>,
    pub doi: Option<String>,
    pub isbn: Option<String>,
    pub fingerprint: Option<String>,
}

/// Ce que la recherche d'un sommaire a donné, par document, dans `meta` : la version de la méthode,
/// l'état de la reconnaissance ce jour-là, le nombre de chapitres. Présente et non nulle, la table des
/// matières est reconstituée ; celle du fichier n'a pas de marque.
const CONTENTS: &str = "contents.";

/// Un livre dont la table des matières est à chercher dans son texte.
#[derive(Debug, Clone, PartialEq)]
pub struct Untitled { pub id: i64, pub pages: u32, /// À rendre avec le résultat.
    pub mark: String,
    /// Quand son texte a été rangé : relu depuis, ce qu'on y a trouvé ne vaut plus.
    pub indexed_at: f64 }

fn drop_mark(c: &Connection, id: i64) -> Result<()> {
    c.prepare_cached("DELETE FROM meta WHERE k = ?")?.execute([format!("{CONTENTS}{id}")])?;
    Ok(())
}

pub(super) fn replace(c: &Connection, id: i64, m: &DocMeta) -> Result<()> {
    forget(c, id)?;
    let i = [&m.title, &m.author, &m.doi, &m.isbn, &m.fingerprint];
    if i.iter().any(|v| v.is_some()) {
        c.prepare_cached("INSERT INTO doc_info(doc_id, title, author, doi, isbn, fingerprint) VALUES (?,?,?,?,?,?)")?
            .execute((id, i[0], i[1], i[2], i[3], i[4]))?;
    }
    insert_chapters(c, id, &m.chapters)?;
    for (page, label) in &m.page_labels {
        c.prepare_cached("INSERT OR REPLACE INTO page_labels(doc_id, page, label) VALUES (?,?,?)")?.execute((id, page, label))?;
    }
    Ok(())
}

fn insert_chapters(c: &Connection, id: i64, chapters: &[Chapter]) -> Result<()> {
    for (seq, ch) in chapters.iter().enumerate() {
        c.prepare_cached("INSERT INTO chapters(doc_id, seq, page, level, title) VALUES (?,?,?,?,?)")?
            .execute((id, seq as i64, ch.page, ch.level, &ch.title))?;
    }
    Ok(())
}

pub(super) fn forget(c: &Connection, id: i64) -> Result<()> {
    for sql in ["DELETE FROM doc_info WHERE doc_id = ?", "DELETE FROM chapters WHERE doc_id = ?", "DELETE FROM page_labels WHERE doc_id = ?"] {
        c.prepare_cached(sql)?.execute([id])?;
    }
    drop_mark(c, id)
}

impl Store {
    /// Les documents paginés d'au moins `least` pages, sans table des matières à eux, que la version
    /// `version` de la recherche n'a pas encore vus. Un scan est revu quand sa reconnaissance finit.
    pub fn without_contents(&self, version: u32, least: u32) -> Result<Vec<Untitled>> {
        self.read(|c| {
            let mut st = c.prepare("SELECT d.id, d.n_pages, d.ocr_state, m.v, coalesce(d.indexed_at, 0) FROM docs d LEFT JOIN meta m ON m.k = ?1 || d.id
                WHERE d.state = ?2 AND d.n_pages >= ?3 AND d.ext IN ('pdf', 'djvu', 'djv')
                  AND (m.v NOT LIKE '%:0' OR NOT EXISTS (SELECT 1 FROM chapters WHERE doc_id = d.id))
                ORDER BY d.id")?;
            let rows = st.query_map((CONTENTS, DocState::Extracted.code(), least), |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get::<_, Option<String>>(3)?, r.get(4)?)))?;
            let mut out = vec![];
            for r in rows {
                let (id, pages, ocr, before, indexed_at): (i64, u32, i64, Option<String>, f64) = r?;
                let waiting = ocr == OcrState::Queued.code() || ocr == OcrState::Partial.code();
                let mark = format!("{version}:{}", if waiting { "waiting" } else { "read" });
                if before.is_none_or(|b| b.rsplit_once(':').is_none_or(|(m, _)| m != mark)) { out.push(Untitled { id, pages, mark, indexed_at }); }
            }
            Ok(out)
        })
    }

    /// Range un lot de tables reconstituées (vides : cherchées pour rien) en une transaction. Un
    /// document relu entre-temps est passé : la prochaine recherche le reverra.
    pub fn file_contents(&self, found: &[(Untitled, Vec<Chapter>)]) -> Result<()> {
        if found.is_empty() { return Ok(()) }
        self.write(|c| {
            for (doc, chapters) in found {
                let own: bool = c.prepare_cached("SELECT EXISTS (SELECT 1 FROM chapters WHERE doc_id = ?1)
                        AND NOT EXISTS (SELECT 1 FROM meta WHERE k = ?2 AND v NOT LIKE '%:0') OR NOT EXISTS (SELECT 1 FROM docs WHERE id = ?1 AND coalesce(indexed_at, 0) = ?3)")?
                    .query_row((doc.id, format!("{CONTENTS}{}", doc.id), doc.indexed_at), |r| r.get(0))?;
                if own { continue }
                c.prepare_cached("DELETE FROM chapters WHERE doc_id = ?")?.execute([doc.id])?;
                insert_chapters(c, doc.id, chapters)?;
                c.prepare_cached("INSERT OR REPLACE INTO meta(k, v) VALUES (?, ?)")?
                    .execute((format!("{CONTENTS}{}", doc.id), format!("{}:{}", doc.mark, chapters.len())))?;
            }
            Ok(())
        })
    }

    /// La table des matières de ce document vient-elle de son texte, et non du fichier ?
    pub fn contents_rebuilt(&self, id: i64) -> Result<bool> {
        self.read(|c| Ok(c.prepare_cached("SELECT EXISTS (SELECT 1 FROM meta WHERE k = ? AND v NOT LIKE '%:0')")?
            .query_row([format!("{CONTENTS}{id}")], |r| r.get(0))?))
    }

    /// Tous les numéros imprimés d'un document : page, numéro.
    pub fn all_page_labels(&self, id: i64) -> Result<Vec<(u32, String)>> {
        self.read(|c| {
            let mut st = c.prepare_cached("SELECT page, label FROM page_labels WHERE doc_id = ? ORDER BY page")?;
            Ok(st.query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?)
        })
    }

    pub fn doc_info(&self, id: i64) -> Result<DocInfo> {
        self.read(|c| {
            Ok(c.prepare_cached("SELECT title, author, doi, isbn, fingerprint FROM doc_info WHERE doc_id = ?")?.query_row([id], |r| {
                Ok(DocInfo { title: r.get(0)?, author: r.get(1)?, doi: r.get(2)?, isbn: r.get(3)?, fingerprint: r.get(4)? })
            }).optional()?.unwrap_or_default())
        })
    }

    /// Dans l'ordre du document.
    pub fn chapters(&self, id: i64) -> Result<Vec<Chapter>> {
        self.read(|c| {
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
            let mut st = c.prepare_cached(sql)?;
            for k in keys { if let Some(v) = st.query_row(*k, |r| r.get(0)).optional()? { out.insert(*k, v); } }
            Ok(out)
        })
    }

    /// Empreinte du texte de chaque document qui en a une : deux copies ont la même.
    pub fn fingerprints(&self, ids: &[i64]) -> Result<HashMap<i64, String>> {
        self.read(|c| {
            let mut st = c.prepare(&format!("SELECT doc_id, fingerprint FROM doc_info WHERE fingerprint IS NOT NULL AND doc_id IN ({})",
                                            ints(ids.iter().copied())))?;
            Ok(st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?)
        })
    }

    /// Les autres documents de même texte, dans l'ordre des chemins.
    pub fn copies_of(&self, id: i64) -> Result<Vec<i64>> {
        self.read(|c| {
            let mut st = c.prepare_cached("SELECT d.id FROM doc_info a JOIN doc_info b ON b.fingerprint = a.fingerprint
                JOIN docs d ON d.id = b.doc_id WHERE a.doc_id = ?1 AND d.id != ?1 ORDER BY d.rel_path, d.id")?;
            Ok(st.query_map([id], |r| r.get(0))?.collect::<Result<_, _>>()?)
        })
    }

    /// Tous les groupes de copies, le plus gros livre d'abord.
    pub fn duplicate_groups(&self) -> Result<Vec<Vec<i64>>> {
        self.read(|c| {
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

#[cfg(test)]
mod essais_sommaires {
    use super::*;
    use crate::store::testing;
    use crate::{Extraction, PageSource, PageText};

    /// Un livre relu pendant qu'on cherchait dans son ancien texte : ce qu'on y a trouvé ne vaut plus, et
    /// il reste à chercher.
    #[test]
    fn un_livre_relu_pendant_la_recherche_ne_recoit_pas_l_ancienne_table() {
        let db = testing::db();
        let id = db.upsert_doc(&testing::record("livre.pdf")).unwrap();
        let read = |text: &str| {
            let pages = vec![PageText { page: 1, text: text.into(), source: PageSource::Native }];
            db.store_extraction(id, &Extraction { pages, page_count: 1, ocr_candidates: vec![], meta: DocMeta::default() }, 1).unwrap();
        };
        read("un");
        let old = db.without_contents(1, 1).unwrap().remove(0);
        std::thread::sleep(std::time::Duration::from_millis(5));
        read("autre");
        db.file_contents(&[(old, vec![Chapter { page: 2, level: 1, title: "Ancien".into() }])]).unwrap();
        assert!(db.chapters(id).unwrap().is_empty());
        let again = db.without_contents(1, 1).unwrap();
        assert_eq!(again.len(), 1);
        db.file_contents(&[(again[0].clone(), vec![Chapter { page: 1, level: 1, title: "Neuf".into() }])]).unwrap();
        assert_eq!(db.chapters(id).unwrap().len(), 1);
    }
}
