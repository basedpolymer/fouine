//! Le carnet : les passages gardés, et leurs citations.
//!
//! Il vit dans un fichier à lui, à côté de l'index : un index se supprime et se refait, pas un
//! carnet. Un passage désigne donc son document par ce qui survit à une réindexation, le volume et
//! le chemin, puis l'empreinte du texte. Un `Store` en lecture seule peut y écrire : le service
//! d'arrière-plan est seul à écrire dans l'index, pas ici.
use super::{Store, now, restrict};
use crate::{FouineError, Result, cite::Reference, paths};
use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use std::fs::OpenOptions;
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::time::Duration;

/// 2 : le sujet. Un carnet ne se refait pas : une version neuve ajoute sa colonne à celui qui existe.
const VERSION: i64 = 2;
const DDL: &str = "
CREATE TABLE IF NOT EXISTS passages(
  id INTEGER PRIMARY KEY, vol_uuid TEXT NOT NULL, rel_path TEXT NOT NULL, fingerprint TEXT,
  page INTEGER NOT NULL, page_label TEXT, chapter TEXT, text TEXT NOT NULL, note TEXT,
  title TEXT, author TEXT, doi TEXT, isbn TEXT, doc_date REAL, created_at REAL NOT NULL, topic TEXT
);
CREATE INDEX IF NOT EXISTS idx_passages_place ON passages(vol_uuid, rel_path);
CREATE INDEX IF NOT EXISTS idx_passages_fingerprint ON passages(fingerprint) WHERE fingerprint IS NOT NULL;
PRAGMA user_version = 2;";
const ADD_TOPIC: &str = "ALTER TABLE passages ADD COLUMN topic TEXT; PRAGMA user_version = 2;";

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
    /// Une étiquette libre, une par passage, pour rassembler ce qui parle de la même chose.
    pub topic: Option<String>,
    pub reference: Reference,
    pub created_at: f64,
}

impl Store {
    /// Le fichier du carnet. Il n'existe qu'à partir du premier passage gardé.
    pub fn notebook_path(&self) -> PathBuf { paths::notebook(&self.path) }

    /// `None` : pas encore de carnet, et on ne demande pas d'en créer un.
    fn notebook(&self, create: bool) -> Result<Option<Connection>> {
        let path = self.notebook_path();
        let fail = |e: String| FouineError::Database(format!("notebook {}: {e}", path.display()));
        if create {
            if self.immutable { return Err(super::read_only()) }
            OpenOptions::new().create(true).append(true).mode(0o600).open(&path).map_err(|e| fail(e.to_string()))?;
            restrict(&path, 0o600);
        } else if !path.exists() { return Ok(None) }
        let c = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX)
            .map_err(|e| fail(e.to_string()))?;
        c.busy_timeout(Duration::from_secs(5))?;
        let version: i64 = c.query_row("PRAGMA user_version", [], |r| r.get(0)).map_err(|e| fail(e.to_string()))?;
        if version > VERSION { return Err(fail("written by a newer version of Fouine — update it".into())) }
        // Un carnet plus ancien se lit tel quel : sa colonne ne s'ajoute qu'à la première écriture.
        if version == VERSION || version > 0 && !create { return Ok(Some(c)) }
        if !create { return Ok(None) }
        let mut c = c;
        let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        // Relue sous le verrou : un autre programme a pu faire le même pas entre-temps.
        match tx.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? {
            0 => tx.execute_batch(DDL)?,
            1 => tx.execute_batch(ADD_TOPIC)?,
            _ => {}
        }
        tx.commit()?;
        Ok(Some(c))
    }

    /// Garde un passage, avec de quoi le citer même si le document disparaît.
    pub fn keep_passage(&self, doc_id: i64, page: u32, text: &str, note: Option<&str>) -> Result<i64> {
        let text = text.trim();
        if text.is_empty() { return Err(FouineError::Usage("nothing to keep: the passage is empty".into())) }
        let d = self.doc_row(doc_id)?.ok_or_else(|| FouineError::Usage(format!("no document {doc_id} in this index")))?.record;
        let (i, key) = (self.doc_info(doc_id)?, (doc_id, page));
        let (label, chapter) = (self.page_labels(&[key])?.remove(&key), self.chapter_titles(&[key])?.remove(&key));
        let c = self.notebook(true)?.expect("carnet créé");
        Ok(c.query_row("INSERT INTO passages(vol_uuid, rel_path, fingerprint, page, page_label, chapter, text, note,
                                             title, author, doi, isbn, doc_date, created_at)
                        VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?) RETURNING id",
            (d.vol_uuid, d.rel_path, i.fingerprint, page, label, chapter, text, note.map(str::trim).filter(|n| !n.is_empty()),
             i.title, i.author, i.doi, i.isbn, d.doc_date, now()), |r| r.get(0))?)
    }

    /// Du plus récent au plus ancien, d'un document ou de tous.
    pub fn passages(&self, doc_id: Option<i64>) -> Result<Vec<Passage>> {
        let Some(c) = self.notebook(false)? else { return Ok(vec![]) };
        let mut filter = (None, None, None);
        if let Some(id) = doc_id {
            let Some(d) = self.doc_row(id)? else { return Ok(vec![]) };
            filter = (Some(d.record.vol_uuid), Some(d.record.rel_path), self.doc_info(id)?.fingerprint);
        }
        let topic = if c.prepare("SELECT topic FROM passages").is_ok() { "topic" } else { "NULL" };
        let mut st = c.prepare(&format!("SELECT id, fingerprint, vol_uuid, rel_path, page, page_label, chapter, text, note,
                                       title, author, doi, isbn, doc_date, created_at, {topic} FROM passages
            WHERE ?1 IS NULL OR vol_uuid = ?1 AND rel_path = ?2 OR fingerprint = ?3 ORDER BY created_at DESC, id DESC"))?;
        let rows = st.query_map(filter, |r| Ok((r.get::<_, Option<String>>(1)?, Passage {
            id: r.get(0)?, doc_id: None, vol_uuid: r.get(2)?, rel_path: r.get(3)?, page: r.get(4)?, page_label: r.get(5)?,
            chapter: r.get(6)?, text: r.get(7)?, note: r.get(8)?, created_at: r.get(14)?, topic: r.get(15)?,
            reference: Reference { title: r.get(9)?, author: r.get(10)?, doi: r.get(11)?, isbn: r.get(12)?, doc_date: r.get(13)?,
                                   file_name: String::new() },
        })))?;
        let mut out = vec![];
        for row in rows {
            let (fingerprint, mut p) = row?;
            if let Some((id, vol, rel)) = self.document_of(&p.vol_uuid, &p.rel_path, fingerprint.as_deref())? {
                (p.doc_id, p.vol_uuid, p.rel_path) = (Some(id), vol, rel);
            }
            if doc_id.is_some() && p.doc_id != doc_id { continue }
            p.reference.file_name = p.rel_path.rsplit('/').next().unwrap_or("").into();
            out.push(p);
        }
        Ok(out)
    }

    /// Le document d'un passage : au même endroit avec le même texte, sinon le même texte ailleurs,
    /// sinon ce qui se trouve au même endroit.
    fn document_of(&self, vol: &str, rel: &str, fingerprint: Option<&str>) -> Result<Option<(i64, String, String)>> {
        self.read(|c| {
            Ok(c.prepare_cached("SELECT d.id, d.vol_uuid, d.rel_path FROM docs d LEFT JOIN doc_info i ON i.doc_id = d.id
                    WHERE d.vol_uuid = ?1 AND d.rel_path = ?2
                       OR ?3 IS NOT NULL AND d.id IN (SELECT doc_id FROM doc_info WHERE fingerprint = ?3)
                    ORDER BY coalesce(i.fingerprint = ?3, 0) DESC, d.vol_uuid = ?1 AND d.rel_path = ?2 DESC, d.id LIMIT 1")?
                .query_row((vol, rel, fingerprint), |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional()?)
        })
    }

    pub fn set_passage_note(&self, id: i64, note: Option<&str>) -> Result<()> {
        let note = note.map(str::trim).filter(|n| !n.is_empty());
        let c = self.notebook(true)?.expect("carnet créé");
        found(c.execute("UPDATE passages SET note = ? WHERE id = ?", (note, id))?, id)
    }

    /// Un sujet se compare tel qu'écrit, aux espaces près ; vide, il s'enlève.
    pub fn set_passage_topic(&self, id: i64, topic: Option<&str>) -> Result<()> {
        let topic = topic.map(|t| t.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|t| !t.is_empty());
        let c = self.notebook(true)?.expect("carnet créé");
        found(c.execute("UPDATE passages SET topic = ? WHERE id = ?", (topic, id))?, id)
    }

    pub fn remove_passage(&self, id: i64) -> Result<()> {
        let c = self.notebook(true)?.expect("carnet créé");
        found(c.execute("DELETE FROM passages WHERE id = ?", [id])?, id)
    }

    /// Les passages suivent un document déplacé. `moves` : volume, ancien chemin, nouveau.
    pub(super) fn move_passages(&self, moves: &[(String, String, String)]) -> Result<()> {
        let Some(mut c) = self.notebook(false)? else { return Ok(()) };
        let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        // Tous repérés avant d'écrire : deux documents ont pu échanger leurs noms.
        let mut ids: Vec<(i64, &str)> = vec![];
        for (vol, from, to) in moves {
            let mut st = tx.prepare_cached("SELECT id FROM passages WHERE vol_uuid = ? AND rel_path = ?")?;
            for id in st.query_map((vol, from), |r| r.get(0))? { ids.push((id?, to)); }
        }
        for (id, to) in ids { tx.prepare_cached("UPDATE passages SET rel_path = ? WHERE id = ?")?.execute((to, id))?; }
        Ok(tx.commit()?)
    }

    /// De quoi citer ces documents, dans l'ordre demandé.
    pub fn references(&self, ids: &[i64]) -> Result<Vec<Reference>> {
        self.read(|c| {
            let mut st = c.prepare("SELECT i.title, i.author, i.doi, i.isbn, d.doc_date, d.rel_path
                FROM docs d LEFT JOIN doc_info i ON i.doc_id = d.id WHERE d.id = ?")?;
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
