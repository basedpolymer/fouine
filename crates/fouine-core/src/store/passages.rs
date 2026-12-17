//! Le carnet : les passages gardés, et leurs citations.
use super::{Store, now};
use crate::{FouineError, Result, cite::Reference};
use rusqlite::{Connection, OptionalExtension};

#[derive(Debug, Clone, PartialEq)]
pub struct Passage {
    pub id: i64,
    /// `None` quand le document n'est plus dans l'index : le passage reste.
    pub doc_id: Option<i64>,
    pub vol_uuid: String,
    pub rel_path: String,
    pub page: u32,
    pub page_label: Option<String>,
    pub chapter: Option<String>,
    pub text: String,
    pub note: Option<String>,
    pub reference: Reference,
    pub created_at: f64,
}

impl Store {
    /// Garde un passage, avec de quoi le citer même si le document disparaît.
    pub fn keep_passage(&self, doc_id: i64, page: u32, text: &str, note: Option<&str>) -> Result<i64> {
        let text = text.trim();
        if text.is_empty() { return Err(FouineError::Usage("nothing to keep: the passage is empty".into())) }
        let note = note.map(str::trim).filter(|n| !n.is_empty());
        // Comme un réglage : garder une phrase n'attend pas la fin d'une longue passe.
        self.write_unnamed(|c| {
            c.query_row("INSERT INTO passages(doc_id, vol_uuid, rel_path, page, page_label, chapter, text, note,
                                              title, author, doi, isbn, doc_date, created_at)
                SELECT d.id, d.vol_uuid, d.rel_path, ?2, (SELECT label FROM page_labels WHERE doc_id = d.id AND page = ?2),
                       (SELECT title FROM chapters WHERE doc_id = d.id AND page <= ?2 ORDER BY page DESC, seq DESC LIMIT 1),
                       ?3, ?4, i.title, i.author, i.doi, i.isbn, d.doc_date, ?5
                FROM docs d LEFT JOIN doc_info i ON i.doc_id = d.id WHERE d.id = ?1 RETURNING id",
                (doc_id, page, text, note, now()), |r| r.get(0))
                .optional()?.ok_or_else(|| FouineError::Usage(format!("no document {doc_id} in this index")))
        })
    }

    /// Du plus récent au plus ancien, d'un document ou de tous.
    pub fn passages(&self, doc_id: Option<i64>) -> Result<Vec<Passage>> {
        self.read(|c| {
            if !super::extras::present(c)? { return Ok(vec![]) }
            let mut st = c.prepare_cached("SELECT p.id, p.doc_id, coalesce(d.vol_uuid, p.vol_uuid), coalesce(d.rel_path, p.rel_path),
                    p.page, p.page_label, p.chapter, p.text, p.note, p.title, p.author, p.doi, p.isbn, p.doc_date, p.created_at
                FROM passages p LEFT JOIN docs d ON d.id = p.doc_id
                WHERE ?1 IS NULL OR p.doc_id = ?1 ORDER BY p.created_at DESC, p.id DESC")?;
            let rows = st.query_map([doc_id], |r| {
                let rel_path: String = r.get(3)?;
                Ok(Passage {
                    id: r.get(0)?, doc_id: r.get(1)?, vol_uuid: r.get(2)?, page: r.get(4)?, page_label: r.get(5)?, chapter: r.get(6)?,
                    text: r.get(7)?, note: r.get(8)?, created_at: r.get(14)?,
                    reference: Reference { title: r.get(9)?, author: r.get(10)?, doi: r.get(11)?, isbn: r.get(12)?, doc_date: r.get(13)?,
                                           file_name: rel_path.rsplit('/').next().unwrap_or("").into() },
                    rel_path,
                })
            })?;
            Ok(rows.collect::<Result<_, _>>()?)
        })
    }

    pub fn set_passage_note(&self, id: i64, note: Option<&str>) -> Result<()> {
        let note = note.map(str::trim).filter(|n| !n.is_empty());
        self.write_unnamed(|c| found(c.execute("UPDATE passages SET note = ? WHERE id = ?", (note, id))?, id))
    }

    pub fn remove_passage(&self, id: i64) -> Result<()> {
        self.write_unnamed(|c| found(c.execute("DELETE FROM passages WHERE id = ?", [id])?, id))
    }

    /// De quoi citer ces documents, dans l'ordre demandé.
    pub fn references(&self, ids: &[i64]) -> Result<Vec<Reference>> {
        self.read(|c| {
            let extras = super::extras::present(c)?;
            let (info, join) = if extras { ("i.title, i.author, i.doi, i.isbn", "LEFT JOIN doc_info i ON i.doc_id = d.id") }
                               else { ("NULL, NULL, NULL, NULL", "") };
            let mut st = c.prepare(&format!("SELECT {info}, d.doc_date, d.rel_path FROM docs d {join} WHERE d.id = ?"))?;
            let mut out = Vec::new();
            for id in ids {
                out.extend(st.query_row([id], |r| Ok(Reference {
                    title: r.get(0)?, author: r.get(1)?, doi: r.get(2)?, isbn: r.get(3)?, doc_date: r.get(4)?,
                    file_name: r.get::<_, String>(5)?.rsplit('/').next().unwrap_or("").into(),
                })).optional()?);
            }
            Ok(out)
        })
    }
}

fn found(n: usize, id: i64) -> Result<()> {
    if n == 0 { Err(FouineError::Usage(format!("no passage {id} in the notebook"))) } else { Ok(()) }
}

/// Le document s'en va : ses passages gardent son dernier chemin.
pub(super) fn detach(c: &Connection, doc_id: i64) -> Result<()> {
    c.prepare_cached("UPDATE passages SET (vol_uuid, rel_path) = (SELECT vol_uuid, rel_path FROM docs WHERE id = ?1), doc_id = NULL
                      WHERE doc_id = ?1")?.execute([doc_id])?;
    Ok(())
}

/// Un document revient au même endroit (racine retirée puis remise) : il retrouve ses passages.
pub(super) fn attach(c: &Connection, doc_id: i64, vol_uuid: &str, rel_path: &str) -> Result<()> {
    c.prepare_cached("UPDATE passages SET doc_id = ? WHERE doc_id IS NULL AND vol_uuid = ? AND rel_path = ?")?
        .execute((doc_id, vol_uuid, rel_path))?;
    Ok(())
}
