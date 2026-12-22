//! File d'OCR, pages reconnues et boîtes de lignes.
use super::docs::check_page;
use super::{DOUBTFUL_CONFIDENCE, MIN_INDEXED_CHARS, Store, now};
use crate::{DocState, FouineError, OcrEngineId, OcrLine, OcrPage, OcrState, PageSource, Result, WordBox, schema, text};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{Read, Write};

#[derive(Debug, Clone, PartialEq)]
pub struct PendingOcr {
    pub doc_id: i64,
    pub page: u32,
    pub vol_uuid: String,
    pub rel_path: String,
    pub ext: String,
    pub priority: i64,
    /// Confiance de la reconnaissance déjà faite, pour une page à revoir.
    pub conf: Option<f64>,
}

/// Quelles pages de la file. Vide : toutes.
#[derive(Debug, Clone, Default)]
pub struct OcrFilter {
    pub document: Option<i64>,
    /// `docs.top_folder` : l'étiquette d'une racine.
    pub folder: Option<String>,
    pub only_ext: Vec<String>,
    pub not_ext: Vec<String>,
    /// Volumes débranchés : leurs pages attendent leur retour.
    pub not_volumes: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PageMeta { pub source: PageSource, pub engine: OcrEngineId, pub conf: Option<f64> }

/// Les pages déjà reconnues qu'on peut vouloir relire.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OcrPopulation { /// Aucune ligne reconnue.
    NoLines, /// Confiance sous le seuil.
    Doubtful }

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct OcrRequeue { pub requeued: usize, pub already_queued: usize, pub total_candidates: usize }

/// Après tout ce qui n'a pas encore été lu une première fois.
const REQUEUE_PRIORITY: i64 = 3;

fn requeue(c: &Connection, pages: &[(i64, u32)]) -> Result<OcrRequeue> {
    let mut out = OcrRequeue { total_candidates: pages.len(), ..Default::default() };
    for (doc, page) in pages {
        let new = c.prepare_cached("INSERT OR IGNORE INTO ocr_queue(doc_id, page, prio, attempts) VALUES (?, ?, ?, 0)")?
            .execute((doc, page, REQUEUE_PRIORITY))?;
        if new == 0 { out.already_queued += 1; continue }
        out.requeued += 1;
        c.prepare_cached("UPDATE docs SET ocr_state = ? WHERE id = ?")?.execute((OcrState::Queued.code(), doc))?;
    }
    Ok(out)
}

impl OcrPopulation {
    pub(super) fn clause(self) -> &'static str {
        match self {
            Self::NoLines => "s.src = 2 AND (s.conf IS NULL OR s.conf <= 0) AND ?1 = ?1",
            Self::Doubtful => "s.src = 2 AND s.conf > 0 AND s.conf < ?1",
        }
    }
}

impl Store {
    pub fn enqueue_ocr(&self, doc_id: i64, pages: &[u32], priority: i64) -> Result<()> {
        self.write(|c| enqueue(c, doc_id, pages, priority))
    }

    /// Les plus urgentes d'abord, puis le document le plus près d'être fini.
    pub fn pending_ocr_pages(&self, filter: &OcrFilter, limit: usize) -> Result<Vec<PendingOcr>> {
        let list = |v: &[String]| serde_json::to_string(v).expect("des mots");
        self.read(|c| {
            let mut st = c.prepare_cached(
                "SELECT q.doc_id, q.page, d.vol_uuid, d.rel_path, d.ext, q.prio, NULL,
                        (SELECT count(*) FROM ocr_queue q2 WHERE q2.doc_id = q.doc_id) AS remaining
                 FROM ocr_queue q JOIN docs d ON d.id = q.doc_id
                 WHERE (?1 IS NULL OR q.doc_id = ?1) AND (?2 IS NULL OR d.top_folder = ?2)
                   AND (?3 = '[]' OR d.ext IN (SELECT value FROM json_each(?3)))
                   AND d.ext NOT IN (SELECT value FROM json_each(?4)) AND d.vol_uuid NOT IN (SELECT value FROM json_each(?5))
                 ORDER BY q.prio, q.attempts, remaining ASC, q.doc_id DESC, q.page LIMIT ?6")?;
            let rows = st.query_map((filter.document, &filter.folder, list(&filter.only_ext), list(&filter.not_ext), list(&filter.not_volumes),
                                     limit as i64), pending)?;
            Ok(rows.collect::<Result<_, _>>()?)
        })
    }

    /// Combien de pages de la file voit `filter`.
    pub fn pending_ocr_count(&self, filter: &OcrFilter) -> Result<i64> {
        let list = |v: &[String]| serde_json::to_string(v).expect("des mots");
        self.read(|c| Ok(c.prepare_cached(
            "SELECT count(*) FROM ocr_queue q JOIN docs d ON d.id = q.doc_id
             WHERE (?1 IS NULL OR q.doc_id = ?1) AND (?2 IS NULL OR d.top_folder = ?2)
               AND (?3 = '[]' OR d.ext IN (SELECT value FROM json_each(?3)))
               AND d.ext NOT IN (SELECT value FROM json_each(?4)) AND d.vol_uuid NOT IN (SELECT value FROM json_each(?5))")?
            .query_row((filter.document, &filter.folder, list(&filter.only_ext), list(&filter.not_ext), list(&filter.not_volumes)), |r| r.get(0))?))
    }

    pub fn ocr_pages_to_revisit(&self, which: OcrPopulation, below: Option<f64>, limit: usize) -> Result<Vec<PendingOcr>> {
        self.read(|c| {
            let mut st = c.prepare(&format!(
                "SELECT s.doc_id, s.page, d.vol_uuid, d.rel_path, d.ext, 0, s.conf
                 FROM page_src s JOIN docs d ON d.id = s.doc_id
                 WHERE {} ORDER BY s.conf, s.doc_id, s.page LIMIT ?2", which.clause()))?;
            let rows = st.query_map((below.unwrap_or(DOUBTFUL_CONFIDENCE), limit as i64), pending)?;
            Ok(rows.collect::<Result<_, _>>()?)
        })
    }

    /// Range une page reconnue. Trop courte, elle compte comme faite sans entrer dans l'index.
    pub fn complete_ocr(&self, doc_id: i64, page: u32, result: &OcrPage) -> Result<()> {
        check_page(doc_id, page)?;
        let layout = encode_layout(&result.lines)?;
        let indexed = text::char_count(&result.text) >= MIN_INDEXED_CHARS;
        self.write(|c| complete(c, doc_id, page, &Recognized {
            text: if indexed { &result.text } else { "" }, source: PageSource::Ocr, engine: result.engine, revision: &result.engine_rev,
            confidence: Some(result.mean_confidence), layout,
        }))
    }

    /// Range un morceau d'enregistrement, une « page » de l'index. `times` : l'instant de chaque mot de
    /// `text`, en secondes depuis le début de l'enregistrement, repères `[mm:ss]` exclus.
    pub fn complete_transcript(&self, doc_id: i64, page: u32, text: &str, times: &[f64], revision: &str) -> Result<()> {
        check_page(doc_id, page)?;
        let layout = encode_times(times)?;
        self.write(|c| {
            complete(c, doc_id, page, &Recognized { text, source: PageSource::Transcript, engine: OcrEngineId::None, revision, confidence: None, layout })?;
            if remaining(c, doc_id)? > 0 { return Ok(()) }
            // La langue se lisait dans les seules balises : elle se relit dans la parole.
            c.prepare_cached("UPDATE docs SET lang = NULL WHERE id = ?")?.execute([doc_id])?;
            // Ni balise ni parole : rien à chercher, comme un enregistrement sans piste son.
            let (lo, hi) = schema::rowid_range(doc_id);
            c.prepare_cached("UPDATE docs SET state = ?1, err = ?2 WHERE id = ?3 AND err IS NULL
                              AND NOT EXISTS (SELECT 1 FROM page_fts_docsize WHERE id BETWEEN ?4 AND ?5)")?
                .execute((DocState::Skipped.code(), "no metadata (no speech)", doc_id, lo, hi))?;
            Ok(())
        })
    }

    /// Trois échecs, et la page quitte la file. `why` : ce qui n'a pas marché.
    pub fn fail_ocr(&self, doc_id: i64, page: u32, why: &str) -> Result<()> {
        self.write(|c| {
            let attempts: i64 = c.query_row(
                "UPDATE ocr_queue SET attempts = attempts + 1 WHERE doc_id = ? AND page = ? RETURNING attempts",
                (doc_id, page), |r| r.get(0)).optional()?.unwrap_or(0);
            if attempts >= 3 {
                c.execute("DELETE FROM ocr_queue WHERE doc_id = ? AND page = ?", (doc_id, page))?;
                c.execute("UPDATE docs SET err = ? WHERE id = ?",
                          (format!("OCR gave up after 3 attempts (page {page}): {why}"), doc_id))?;
            }
            if remaining(c, doc_id)? == 0 {
                // `err` porte aussi les remarques d'extraction, qui ne sont pas des échecs.
                c.execute("UPDATE docs SET ocr_state = ? WHERE id = ? AND err LIKE 'OCR gave up after %'",
                          (OcrState::Failed.code(), doc_id))?;
            }
            Ok(())
        })
    }

    /// Remet en file les pages de ce document abandonnées après trois échecs : celles dont l'index n'a rien.
    /// Le programme, le modèle ou le fichier ont pu changer depuis. Rend leur nombre.
    pub fn retry_given_up(&self, doc_id: i64) -> Result<usize> {
        self.write(|c| {
            let n = c.execute(&format!("WITH RECURSIVE pages(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM pages WHERE n < (SELECT n_pages FROM docs WHERE id = ?1))
                INSERT OR IGNORE INTO ocr_queue(doc_id, page, prio, attempts)
                SELECT d.id, n, {REQUEUE_PRIORITY}, 0 FROM docs d, pages WHERE d.id = ?1 AND d.n_pages > 0 AND d.err LIKE 'OCR gave up after %'
                AND NOT EXISTS (SELECT 1 FROM page_src s WHERE s.doc_id = ?1 AND s.page = n)"), [doc_id])?;
            if n > 0 { c.execute("UPDATE docs SET ocr_state = ?, err = NULL WHERE id = ?", (OcrState::Queued.code(), doc_id))?; }
            Ok(n)
        })
    }

    /// Accorde la file au réglage de la transcription (`max_minutes` nul : éteinte). Les enregistrements
    /// lus quand elle l'était, ou jugés trop longs pour une autre limite, redeviennent à lire ; éteinte,
    /// ceux qui attendaient sortent de la file. Ce qui est déjà écrit reste. Rend le nombre de
    /// documents changés. L'extension se compare sans la casse : un index venu d'ailleurs peut en avoir.
    /// Un fichier relu comme ce que dit son contenu (un relevé XML nommé `.mp3`) n'est pas un
    /// enregistrement : il ne revient pas.
    pub fn refresh_transcription(&self, media: &[&str], max_minutes: u32) -> Result<usize> {
        let media = serde_json::to_string(media).expect("des mots");
        let waiting = "id IN (SELECT doc_id FROM ocr_queue)";
        self.write(|c| {
            if max_minutes == 0 {
                let n = c.execute(&format!("UPDATE docs SET ocr_state = 0 WHERE lower(ext) IN (SELECT value FROM json_each(?1)) AND {waiting}"), [&media])?;
                c.execute("DELETE FROM ocr_queue WHERE doc_id IN (SELECT id FROM docs WHERE lower(ext) IN (SELECT value FROM json_each(?1)))", [&media])?;
                return Ok(n)
            }
            Ok(c.execute(&format!("UPDATE docs SET state = 0, err = NULL WHERE lower(ext) IN (SELECT value FROM json_each(?1)) AND state IN (1, 3)
                AND (state = 1 AND coalesce(err, '') NOT LIKE '%not transcribed:%'
                     AND coalesce(err, '') NOT LIKE '%the content does not match the extension%' OR err = 'no metadata'
                     OR err LIKE '%longer than % min%' AND err NOT LIKE ?2)
                AND NOT {waiting} AND NOT EXISTS (SELECT 1 FROM page_src s WHERE s.doc_id = docs.id AND s.src = 3)"),
                (media, format!("%longer than {max_minutes} min%")))?)
        })
    }

    /// Remet en file des pages déjà reconnues ; leur texte reste cherchable en attendant.
    pub fn requeue_ocr(&self, which: OcrPopulation, below: Option<f64>, limit: usize) -> Result<OcrRequeue> {
        self.write(|c| {
            let pages: Vec<(i64, u32)> = c.prepare(&format!(
                "SELECT s.doc_id, s.page FROM page_src s WHERE {} ORDER BY s.conf, s.doc_id, s.page LIMIT ?2", which.clause()))?
                .query_map((below.unwrap_or(DOUBTFUL_CONFIDENCE), limit as i64), |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<_, _>>()?;
            requeue(c, &pages)
        })
    }

    pub fn requeue_ocr_page(&self, doc_id: i64, page: u32) -> Result<OcrRequeue> {
        self.write(|c| {
            let src: Option<i64> = c.query_row("SELECT src FROM page_src WHERE doc_id = ? AND page = ?", (doc_id, page), |r| r.get(0)).optional()?;
            if src != Some(PageSource::Ocr.code()) {
                return Err(FouineError::Ocr(format!(
                    "page {page} of document {doc_id} does not come from OCR: there is no scanned image to read again")));
            }
            requeue(c, &[(doc_id, page)])
        })
    }

    /// Documents en file sous cette racine : (document, extension, pages).
    pub fn queued_documents(&self, root_id: i64) -> Result<Vec<(i64, String, i64)>> {
        self.read(|c| {
            let Some((vol, rel)) = super::roots::root_place(c, root_id)? else { return Ok(vec![]) };
            let (n, prefix) = super::roots::prefix(&rel);
            let mut st = c.prepare(&format!("SELECT id, ext, n_pages FROM docs WHERE {} AND id IN (SELECT doc_id FROM ocr_queue) ORDER BY id",
                                            super::roots::UNDER))?;
            Ok(st.query_map((vol, n, prefix), |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<Result<_, _>>()?)
        })
    }

    /// Rend le nombre de pages dont la priorité a été écrite.
    pub fn set_ocr_priorities(&self, priorities: &[(i64, i64)]) -> Result<usize> {
        if priorities.is_empty() { return Ok(0) }
        self.write(|c| {
            let mut st = c.prepare_cached("UPDATE ocr_queue SET prio = ? WHERE doc_id = ?")?;
            let mut n = 0;
            for (doc, prio) in priorities { n += st.execute((prio, doc))?; }
            Ok(n)
        })
    }

    /// La page attend-elle encore ? Une passe qui ne garde pas le verrou entre deux pages le
    /// demande avant d'écrire : le document a pu être relu, ou effacé, entre-temps.
    pub fn ocr_queued(&self, doc_id: i64, page: u32) -> Result<bool> {
        self.read(|c| Ok(c.prepare_cached("SELECT 1 FROM ocr_queue WHERE doc_id = ? AND page = ?")?.exists((doc_id, page))?))
    }

    pub fn ocr_queue_length(&self) -> Result<i64> {
        self.read(|c| Ok(c.query_row("SELECT count(*) FROM ocr_queue", [], |r| r.get(0))?))
    }

    /// Les lignes d'une page reconnue, y compris rejetées, pour surligner sur l'image.
    pub fn ocr_layout(&self, doc_id: i64, page: u32) -> Result<Option<Vec<OcrLine>>> {
        self.layout(doc_id, page, false)?.map(|b| decode_layout(&b)).transpose()
    }

    /// L'instant de chaque mot d'une page transcrite, en secondes, dans l'ordre du texte : les mots y
    /// sont séparés par des blancs, et les repères `[mm:ss]` ne comptent pas.
    pub fn word_times(&self, doc_id: i64, page: u32) -> Result<Option<Vec<f64>>> {
        self.layout(doc_id, page, true)?.map(|b| decode_times(&b)).transpose()
    }

    /// La même table range la place des mots sur l'image et leur place dans le temps.
    fn layout(&self, doc_id: i64, page: u32, heard: bool) -> Result<Option<Vec<u8>>> {
        self.read(|c| Ok(c
            .prepare_cached("SELECT blob FROM ocr_layout l WHERE rowid = ?1 AND ?2 = EXISTS
                             (SELECT 1 FROM page_src WHERE doc_id = ?3 AND page = ?4 AND src = 3)")?
            .query_row((schema::rowid(doc_id, page), heard, doc_id, page), |r| r.get(0)).optional()?))
    }

    /// Provenance de pages, par rowid structuré.
    pub fn page_meta(&self, keys: &[(i64, u32)]) -> Result<HashMap<i64, PageMeta>> {
        self.read(|c| page_meta(c, keys))
    }
}

/// Par la clé primaire de `page_src` : `(doc_id * 100000 + page) IN (…)` la balaierait toute.
pub(crate) fn page_meta_sql(keys: &[(i64, u32)]) -> String {
    let values = keys.iter().map(|(d, p)| format!("({d},{p})")).collect::<Vec<_>>().join(",");
    format!("SELECT doc_id, page, src, engine, conf FROM page_src WHERE (doc_id, page) IN (VALUES {values})")
}

/// Une page lue ou entendue ; `text` vide : rien à indexer.
struct Recognized<'a> { text: &'a str, source: PageSource, engine: OcrEngineId, revision: &'a str, confidence: Option<f64>, layout: Vec<u8> }

fn complete(c: &Connection, doc_id: i64, page: u32, r: &Recognized) -> Result<()> {
    let rowid = schema::rowid(doc_id, page);
    // Une page au peu de texte écrit attendait d'être lue comme une image : moins lu qu'écrit, l'écrit reste.
    let written: Option<i64> = c.prepare_cached("SELECT nchars FROM page_src WHERE doc_id = ? AND page = ? AND src = ?")?
        .query_row((doc_id, page, PageSource::Native.code()), |r| r.get(0)).optional()?;
    if written.is_some_and(|n| n > text::char_count(r.text) as i64) { return done(c, doc_id, page) }
    c.prepare_cached("DELETE FROM page_fts WHERE rowid = ?")?.execute([rowid])?;
    if !r.text.is_empty() {
        c.prepare_cached("INSERT INTO page_fts(rowid, body, doc_id, page) VALUES (?,?,?,?)")?
            .execute((rowid, r.text, doc_id, page))?;
        // Un scan sans langue en a peut-être une maintenant qu'il a du texte.
        c.prepare_cached("UPDATE docs SET lang = NULL WHERE id = ? AND lang IN ('und', '')")?.execute([doc_id])?;
    }
    c.prepare_cached("INSERT OR REPLACE INTO page_src(doc_id, page, src, nchars, engine, engine_rev, conf)
                      VALUES (?,?,?,?,?,?,?)")?
        .execute(params![doc_id, page, r.source.code(), text::char_count(r.text) as i64, r.engine.code(), r.revision, r.confidence])?;
    c.prepare_cached("INSERT OR REPLACE INTO ocr_layout(rowid, blob) VALUES (?,?)")?.execute((rowid, &r.layout))?;
    done(c, doc_id, page)
}

/// La page quitte la file.
fn done(c: &Connection, doc_id: i64, page: u32) -> Result<()> {
    c.prepare_cached("DELETE FROM ocr_queue WHERE doc_id = ? AND page = ?")?.execute((doc_id, page))?;
    let state = if remaining(c, doc_id)? == 0 { OcrState::Done } else { OcrState::Partial };
    c.prepare_cached("UPDATE docs SET ocr_state = ?, indexed_at = ? WHERE id = ?")?
        .execute((state.code(), now(), doc_id))?;
    Ok(())
}

pub(crate) fn page_meta(c: &Connection, keys: &[(i64, u32)]) -> Result<HashMap<i64, PageMeta>> {
    if keys.is_empty() { return Ok(HashMap::new()) }
    let mut st = c.prepare(&page_meta_sql(keys))?;
    let rows = st.query_map([], |r| Ok((schema::rowid(r.get(0)?, r.get(1)?), PageMeta {
        source: PageSource::from_code(r.get(2)?).unwrap_or(PageSource::Native),
        engine: OcrEngineId::from_code(r.get(3)?).unwrap_or(OcrEngineId::None),
        conf: r.get(4)?,
    })))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

fn pending(r: &rusqlite::Row) -> rusqlite::Result<PendingOcr> {
    Ok(PendingOcr { doc_id: r.get(0)?, page: r.get(1)?, vol_uuid: r.get(2)?, rel_path: r.get(3)?, ext: r.get(4)?,
                    priority: r.get(5)?, conf: r.get(6)? })
}

pub(super) fn enqueue(c: &Connection, doc_id: i64, pages: &[u32], priority: i64) -> Result<()> {
    if pages.is_empty() { return Ok(()) }
    for p in pages {
        c.prepare_cached("INSERT INTO ocr_queue(doc_id, page, prio, attempts) VALUES (?,?,?,0)
                          ON CONFLICT(doc_id, page) DO UPDATE SET prio = excluded.prio")?
            .execute((doc_id, p, priority))?;
    }
    c.prepare_cached("UPDATE docs SET ocr_state = ? WHERE id = ?")?.execute((OcrState::Queued.code(), doc_id))?;
    Ok(())
}

fn remaining(c: &Connection, doc_id: i64) -> Result<i64> {
    Ok(c.prepare_cached("SELECT count(*) FROM ocr_queue WHERE doc_id = ?")?.query_row([doc_id], |r| r.get(0))?)
}

/// Une ligne telle que rangée : JSON en DEFLATE brut (sans en-tête zlib). `m`, les
/// mots, en dix-millièmes : abscisse et largeur quand ils ont la hauteur de la ligne, les quatre
/// nombres sinon (une page lue de côté).
#[derive(Serialize, Deserialize)]
struct Packed { t: String, x: f64, y: f64, w: f64, h: f64, c: f64, #[serde(default, skip_serializing_if = "Vec::is_empty")] m: Vec<i32> }

const UNIT: f64 = 10_000.0;

fn pack_words(l: &OcrLine) -> Vec<i32> {
    let n = |v: f64| (v * UNIT).round() as i32;
    let flat = l.words.iter().all(|w| (n(w.y), n(w.h)) == (n(l.y), n(l.h)));
    l.words.iter().flat_map(|w| if flat { vec![n(w.x), n(w.w)] } else { vec![n(w.x), n(w.y), n(w.w), n(w.h)] }).collect()
}

fn unpack_words(p: &Packed) -> Vec<WordBox> {
    let (count, f) = (p.t.split_whitespace().count(), |v: i32| f64::from(v) / UNIT);
    if count == 0 { return vec![] }
    match p.m.len() {
        n if n == 2 * count => p.m.as_chunks::<2>().0.iter().map(|w| WordBox { x: f(w[0]), y: p.y, w: f(w[1]), h: p.h }).collect(),
        n if n == 4 * count => p.m.as_chunks::<4>().0.iter().map(|w| WordBox { x: f(w[0]), y: f(w[1]), w: f(w[2]), h: f(w[3]) }).collect(),
        _ => vec![],
    }
}

pub fn encode_layout(lines: &[OcrLine]) -> Result<Vec<u8>> {
    let r = |v: f64| (v * UNIT).round() / UNIT;
    let packed: Vec<_> = lines.iter().map(|l| Packed {
        t: l.text.clone(), x: r(l.x), y: r(l.y), w: r(l.w), h: r(l.h), c: r(l.confidence), m: pack_words(l),
    }).collect();
    pack(&packed)
}

pub fn decode_layout(blob: &[u8]) -> Result<Vec<OcrLine>> {
    let packed: Vec<Packed> = unpack(blob)?;
    Ok(packed.into_iter().map(|p| OcrLine { words: unpack_words(&p), text: p.t, x: p.x, y: p.y, w: p.w, h: p.h, confidence: p.c }).collect())
}

/// Des centièmes de seconde, chacun compté depuis le précédent : petits, donc bien compressés.
fn encode_times(times: &[f64]) -> Result<Vec<u8>> {
    let mut last = 0;
    pack(&times.iter().map(|t| { let t = (t * 100.0).round() as i64; t - std::mem::replace(&mut last, t) }).collect::<Vec<_>>())
}

fn decode_times(blob: &[u8]) -> Result<Vec<f64>> {
    let steps: Vec<i64> = unpack(blob)?;
    Ok(steps.iter().scan(0, |t, step| { *t += step; Some(*t as f64 / 100.0) }).collect())
}

fn broken(e: impl std::fmt::Display) -> FouineError { FouineError::Database(format!("ocr_layout: {e}")) }

fn pack(value: &impl Serialize) -> Result<Vec<u8>> {
    let mut z = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
    z.write_all(&serde_json::to_vec(value).map_err(broken)?).and_then(|()| z.finish()).map_err(broken)
}

fn unpack<T: serde::de::DeserializeOwned>(blob: &[u8]) -> Result<T> {
    let mut json = Vec::new();
    flate2::read::DeflateDecoder::new(blob).read_to_end(&mut json).map_err(broken)?;
    serde_json::from_slice(&json).map_err(broken)
}
