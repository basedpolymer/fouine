//! La liste des documents, les valeurs proposées par les filtres, les statistiques.
use super::{DOUBTFUL_CONFIDENCE, Store};
use crate::{DocState, OcrState, PageSource, Result, relpath, schema, volumes};
use rusqlite::types::Value;
use rusqlite::{Connection, OptionalExtension, Row, params_from_iter};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::Path;

#[derive(Debug, Clone, PartialEq)]
pub struct DocumentListing {
    pub id: i64,
    pub vol_uuid: String,
    pub rel_path: String,
    pub ext: String,
    pub top_folder: String,
    pub n_pages: i64,
    pub mtime: f64,
    pub state: DocState,
    pub err: Option<String>,
    pub doc_date: Option<f64>,
}

impl DocumentListing {
    /// À lire sur `docs d`, dans l'ordre attendu par [`Self::from_row`].
    pub(crate) const COLUMNS: &str =
        "d.id, d.vol_uuid, d.rel_path, d.ext, d.top_folder, d.n_pages, d.mtime, d.state, d.err, d.doc_date";
    pub(crate) fn from_row(r: &Row) -> rusqlite::Result<Self> {
        Ok(Self {
            id: r.get(0)?, vol_uuid: r.get(1)?, rel_path: r.get(2)?, ext: r.get(3)?, top_folder: r.get(4)?,
            n_pages: r.get(5)?, mtime: r.get(6)?, state: DocState::from_code(r.get(7)?).unwrap_or(DocState::Discovered),
            err: r.get(8)?, doc_date: r.get(9)?,
        })
    }
    pub fn file_name(&self) -> &str { self.rel_path.rsplit('/').next().unwrap_or(&self.rel_path) }
}

#[derive(Debug, Clone, Default)]
pub struct DocumentFilter {
    pub folder: Option<String>,
    pub ext: Option<String>,
    /// Contenu tel quel dans le chemin relatif (casse ASCII ignorée).
    pub path_contains: Option<String>,
    /// `Some(vec![])` : aucun document.
    pub states: Option<Vec<DocState>>,
    /// Les documents qui devraient se lire et ne se lisent pas ([`NOTHING_TO_READ`] mis à part).
    pub unreadable: bool,
}

/// Mis de côté faute de texte, sans rien à corriger : images trop petites, fichiers vides, données
/// brutes. Un dossier personnel en a des milliers, qui cachaient la poignée de vrais échecs.
/// `coalesce` : un refus sans motif écrit n'est ni vrai ni faux pour SQL, et sortirait des deux comptes.
const NOTHING_TO_READ: &str = "coalesce(state = 3 AND (err IN ('no text', 'minified source', 'empty subtitle file') \
    OR err LIKE 'image below the OCR size floor%' OR err LIKE 'image file below the OCR weight floor%' \
    OR err LIKE 'no readable text in this%' OR err LIKE 'no readable text: %-character run without a space%' \
    OR (err LIKE 'no metadata (%' AND err NOT LIKE 'no metadata (longer than%')), 0)";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DocumentOrder { #[default] Path, Pages, Recent }

#[derive(Debug, Clone, PartialEq)]
pub struct DocumentChange {
    pub id: i64,
    pub vol_uuid: String,
    pub rel_path: String,
    pub ext: String,
    pub top_folder: String,
    pub state: DocState,
    pub ocr_state: OcrState,
    pub indexed_at: f64,
    pub scanned_pages: i64,
    pub transcribed_pages: i64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Stats {
    pub docs_total: i64,
    pub docs_discovered: i64,
    pub docs_extracted: i64,
    pub docs_failed: i64,
    pub docs_skipped: i64,
    /// Parmi `docs_skipped`, ceux où il n'y a rien à lire ni à corriger.
    pub docs_nothing_to_read: i64,
    pub pages_indexed: i64,
    pub pages_native: i64,
    pub pages_ocr: i64,
    pub pages_transcript: i64,
    pub pages_ocr_low_conf: i64,
    pub pages_ocr_no_lines: i64,
    pub ocr_queue_len: i64,
    pub db_bytes: i64,
}

fn clause(f: &DocumentFilter) -> (String, Vec<Value>) {
    let (mut sql, mut args) = (vec!["1".to_owned()], Vec::new());
    if let Some(v) = f.folder.as_ref().filter(|v| !v.is_empty()) { sql.push("d.top_folder = ?".into()); args.push(v.clone().into()); }
    if let Some(v) = f.ext.as_ref().filter(|v| !v.is_empty()) {
        sql.push("d.ext = ?".into());
        args.push(v.to_lowercase().trim_matches('.').to_owned().into());
    }
    if let Some(v) = f.path_contains.as_ref().filter(|v| !v.is_empty()) {
        sql.push("d.rel_path LIKE ? ESCAPE '\\'".into());
        let v = relpath::normalized(v).replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
        args.push(format!("%{v}%").into());
    }
    if let Some(v) = &f.states { sql.push(format!("d.state IN ({})", ints(v.iter().map(|s| s.code())))); }
    if f.unreadable { sql.push(format!("d.state IN (2, 3) AND NOT {NOTHING_TO_READ}")); }
    (sql.join(" AND "), args)
}

fn within(folders: &[String]) -> String {
    if folders.is_empty() { String::new() } else { format!(" AND top_folder IN ({})", vec!["?"; folders.len()].join(",")) }
}

pub(super) fn ints(v: impl IntoIterator<Item = i64>) -> String {
    v.into_iter().map(|n| n.to_string()).collect::<Vec<_>>().join(",")
}

/// `SELECT clé, valeur`, rangé.
fn map(c: &Connection, sql: &str) -> Result<HashMap<i64, i64>> {
    Ok(c.prepare(sql)?.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?)
}

impl Stats {
    /// Échecs, et refus qui ont quelque chose à dire à l'utilisateur.
    pub fn docs_unreadable(&self) -> i64 { self.docs_failed + self.docs_skipped - self.docs_nothing_to_read }
}

impl Store {
    pub fn list_documents(&self, f: &DocumentFilter, order: DocumentOrder, limit: usize, offset: usize) -> Result<Vec<DocumentListing>> {
        let (clause, args) = clause(f);
        let order = match order {
            DocumentOrder::Path => "d.rel_path, d.id",
            DocumentOrder::Pages => "d.n_pages DESC, d.id",
            DocumentOrder::Recent => "d.mtime DESC, d.id",
        };
        self.read(|c| {
            let mut st = c.prepare(&format!("SELECT {} FROM docs d WHERE {clause} ORDER BY {order} LIMIT {limit} OFFSET {offset}", DocumentListing::COLUMNS))?;
            Ok(st.query_map(params_from_iter(&args), DocumentListing::from_row)?.collect::<Result<_, _>>()?)
        })
    }

    pub fn count_documents(&self, f: &DocumentFilter) -> Result<i64> {
        let (clause, args) = clause(f);
        self.read(|c| Ok(c.query_row(&format!("SELECT count(*) FROM docs d WHERE {clause}"), params_from_iter(&args), |r| r.get(0))?))
    }

    /// Pages reconnues (OCR) par dossier : des heures de carte graphique, à dire avant de l'oublier.
    pub fn recognised_pages(&self) -> Result<HashMap<String, i64>> {
        self.read(|c| Ok(c.prepare("SELECT d.top_folder, count(*) FROM page_src p JOIN docs d ON d.id = p.doc_id WHERE p.src = 2 GROUP BY 1")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?))
    }

    /// Échecs et refus, dossier par dossier.
    pub fn unreadable_documents(&self, limit: usize) -> Result<Vec<DocumentListing>> {
        self.read(|c| {
            let mut st = c.prepare(&format!("SELECT {} FROM docs d WHERE d.state IN ({}, {}) ORDER BY d.top_folder, d.rel_path, d.id LIMIT {limit}",
                DocumentListing::COLUMNS, DocState::Failed.code(), DocState::Skipped.code()))?;
            Ok(st.query_map([], DocumentListing::from_row)?.collect::<Result<_, _>>()?)
        })
    }

    /// Les extensions présentes, la plus fréquente d'abord, dans ces dossiers s'il y en a.
    pub fn document_extensions(&self, folders: &[String], limit: usize) -> Result<Vec<String>> {
        let only = within(folders);
        self.read(|c| {
            let mut st = c.prepare(&format!("SELECT ext FROM docs WHERE ext <> ''{only} GROUP BY ext ORDER BY count(*) DESC, ext LIMIT {limit}"))?;
            Ok(st.query_map(params_from_iter(folders), |r| r.get(0))?.collect::<Result<_, _>>()?)
        })
    }

    /// Langues présentes, dans ces dossiers s'il y en a.
    pub fn known_languages(&self, folders: &[String]) -> Result<Vec<String>> {
        let only = within(folders);
        self.read(|c| {
            let mut st = c.prepare(&format!("SELECT DISTINCT lang FROM docs WHERE lang IS NOT NULL AND lang != ''{only} ORDER BY lang"))?;
            Ok(st.query_map(params_from_iter(folders), |r| r.get(0))?.collect::<Result<_, _>>()?)
        })
    }

    /// Ceux de ces identifiants qu'aucun document ne porte, sans répétition.
    pub fn unknown_doc_ids(&self, ids: &[i64]) -> Result<Vec<i64>> {
        if ids.is_empty() { return Ok(vec![]) }
        let mut seen: HashSet<i64> = self.read(|c| Ok(c.prepare(&format!("SELECT id FROM docs WHERE id IN ({})", ints(ids.iter().copied())))?
            .query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?))?;
        Ok(ids.iter().copied().filter(|id| seen.insert(*id)).collect())
    }

    /// Le document d'un fichier ouvert ailleurs. `None` s'il n'est pas indexé.
    pub fn doc_id_for_path(&self, path: &Path) -> Result<Option<i64>> {
        let Ok(r) = volumes::resolve(path) else { return Ok(None) };
        self.doc_id(&r.volume.uuid, &r.rel_path)
    }

    /// Ce qui a changé depuis un instant, dans l'ordre d'indexation.
    pub fn documents_changed(&self, since: f64, limit: usize) -> Result<Vec<DocumentChange>> {
        let pages = |s: PageSource| format!("(SELECT count(*) FROM page_src s WHERE s.doc_id = d.id AND s.src = {})", s.code());
        self.read(|c| {
            let mut st = c.prepare(&format!("SELECT d.id, d.vol_uuid, d.rel_path, d.ext, d.top_folder, d.state, d.ocr_state,
                    coalesce(d.indexed_at, 0) AS at, {}, {}
                FROM docs d WHERE coalesce(d.indexed_at, 0) >= ? ORDER BY at, d.id LIMIT {limit}",
                pages(PageSource::Ocr), pages(PageSource::Transcript)))?;
            let rows = st.query_map([since], |r| Ok(DocumentChange {
                id: r.get(0)?, vol_uuid: r.get(1)?, rel_path: r.get(2)?, ext: r.get(3)?, top_folder: r.get(4)?,
                state: DocState::from_code(r.get(5)?).unwrap_or(DocState::Discovered),
                ocr_state: OcrState::from_code(r.get(6)?).unwrap_or(OcrState::NotNeeded),
                indexed_at: r.get(7)?, scanned_pages: r.get(8)?, transcribed_pages: r.get(9)?,
            }))?;
            Ok(rows.collect::<Result<_, _>>()?)
        })
    }

    /// Pages reconnues par document.
    pub fn ocr_page_counts(&self, ids: &[i64]) -> Result<HashMap<i64, i64>> {
        self.read(|c| map(c, &format!("SELECT doc_id, count(*) FROM page_src WHERE doc_id IN ({}) AND src = {} GROUP BY doc_id",
                                      ints(ids.iter().copied()), PageSource::Ocr.code())))
    }

    /// Dernière page de texte par document : au-delà, ce sont ses images incorporées.
    pub fn text_page_counts(&self, ids: &[i64]) -> Result<HashMap<i64, i64>> {
        self.read(|c| map(c, &format!("SELECT doc_id, max(page) FROM page_src WHERE doc_id IN ({}) AND src = {} GROUP BY doc_id",
                                      ints(ids.iter().copied()), PageSource::Native.code())))
    }

    /// Pages qui portent du texte, par document. Absent = aucune.
    pub fn indexed_page_counts(&self, ids: &[i64]) -> Result<HashMap<i64, i64>> {
        self.read(|c| {
            let mut st = c.prepare("SELECT count(*) FROM page_fts_docsize WHERE id BETWEEN ? AND ?")?;
            let mut out = HashMap::new();
            for id in ids {
                let n: i64 = st.query_row(schema::rowid_range(*id), |r| r.get(0))?;
                if n > 0 { out.insert(*id, n); }
            }
            Ok(out)
        })
    }

    pub fn stats(&self) -> Result<Stats> {
        let mut s = self.read(|c| {
            let mut s = Stats::default();
            for (state, n) in map(c, "SELECT state, count(*) FROM docs GROUP BY state")? {
                s.docs_total += n;
                match DocState::from_code(state) {
                    Some(DocState::Discovered) => s.docs_discovered = n,
                    Some(DocState::Extracted) => s.docs_extracted = n,
                    Some(DocState::Failed) => s.docs_failed = n,
                    Some(DocState::Skipped) => s.docs_skipped = n,
                    None => {}
                }
            }
            let by_source = map(c, "SELECT src, count(*) FROM page_src GROUP BY src")?;
            let of = |s: PageSource| by_source.get(&s.code()).copied().unwrap_or(0);
            (s.pages_native, s.pages_ocr, s.pages_transcript) = (of(PageSource::Native), of(PageSource::Ocr), of(PageSource::Transcript));
            let count = |sql: &str| c.query_row(sql, [], |r| r.get::<_, i64>(0));
            s.docs_nothing_to_read = count(&format!("SELECT count(*) FROM docs WHERE {NOTHING_TO_READ}"))?;
            s.pages_indexed = count("SELECT count(*) FROM page_fts_docsize")?;
            s.pages_ocr_low_conf = count(&format!("SELECT count(*) FROM page_src WHERE src = 2 AND conf > 0 AND conf < {DOUBTFUL_CONFIDENCE}"))?;
            s.pages_ocr_no_lines = count("SELECT count(*) FROM page_src WHERE src = 2 AND (conf IS NULL OR conf <= 0)")?;
            s.ocr_queue_len = count("SELECT count(*) FROM ocr_queue")?;
            Ok(s)
        })?;
        s.db_bytes = self.database_bytes() as i64;
        Ok(s)
    }

    /// Dernier document rangé, et pages en attente d'OCR : assez léger pour être relu souvent.
    pub fn index_freshness(&self) -> Result<(Option<f64>, i64)> {
        self.read(|c| Ok(c.query_row("SELECT (SELECT max(indexed_at) FROM docs), (SELECT count(*) FROM ocr_queue)", [], |r| Ok((r.get(0)?, r.get(1)?)))?))
    }

    /// Les mots les plus fréquents, pour guider l'OCR.
    pub fn top_vocabulary(&self, limit: usize, min_length: usize) -> Result<Vec<String>> {
        self.read(|c| strings(c, &format!("SELECT term FROM vocab WHERE length(term) >= {min_length} ORDER BY cnt DESC LIMIT {limit}")))
    }

    pub fn meta_value(&self, key: &str) -> Result<Option<String>> {
        self.read(|c| Ok(c.query_row("SELECT v FROM meta WHERE k = ?", [key], |r| r.get(0)).optional()?))
    }
    pub fn set_meta_value(&self, key: &str, value: &str) -> Result<()> {
        self.write(|c| { c.execute("INSERT OR REPLACE INTO meta(k, v) VALUES (?, ?)", (key, value))?; Ok(()) })
    }
}

fn strings(c: &Connection, sql: &str) -> Result<Vec<String>> {
    Ok(c.prepare(sql)?.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?)
}
