//! `bm25(page_fts)` refait au bit près, plus vite sur les mots présents partout. FTS5 relance une
//! requête SQL par page pour en lire la longueur (0,8 µs, plus que tout le reste) : ici un curseur
//! avance dans `page_fts_docsize` au pas des pages trouvées. Les fréquences se comptent phrase par
//! phrase, sans le tableau trié de toutes les occurrences. Même formule, mêmes opérations dans le
//! même ordre que `fts5Bm25Function` : le classement ne bouge pas d'un bit (`meme_score_que_fts5`).
//!
//! L'IDF coûte un passage sur chaque phrase (20 ms pour deux mots présents partout). Une grande
//! lecture ne l'attend pas : `fouine_bm25_parts` range pour chaque page ses fréquences et sa
//! longueur, `fouine_bm25_idf` calcule l'IDF à côté, et `combine` fait le score après.
use rusqlite::{Connection, ffi};
use std::cell::RefCell;
use std::ffi::{CStr, c_int, c_void};
use std::ptr::{null, null_mut};

/// `fouine_bm25(page_fts)`, sur `page_fts` seulement : la longueur se lit dans `page_fts_docsize`.
pub(crate) const NAME: &str = "fouine_bm25";
/// `fouine_bm25_parts(page_fts)` : rend NULL, range les fréquences puis la longueur de la page.
pub(crate) const PARTS: &str = "fouine_bm25_parts";
/// `fouine_bm25_idf(page_fts)` : `[longueur moyenne, idf de chaque phrase]`, en octets.
pub(crate) const IDF: &str = "fouine_bm25_idf";
/// Pas du curseur des longueurs avant de se replacer par une recherche.
const SIZE_STEPS: u32 = 8;
const K1: f64 = 1.2;
const B: f64 = 0.75;

thread_local! {
    /// Ce que `fouine_bm25_parts` a rangé dans ce fil, page après page.
    static PARTS_FOUND: RefCell<Vec<f64>> = const { RefCell::new(Vec::new()) };
}

/// Avant une lecture par `fouine_bm25_parts` ; `take_parts` rend ce qu'elle a rangé.
pub(crate) fn begin_parts() { PARTS_FOUND.with(|p| p.borrow_mut().clear()) }
pub(crate) fn take_parts() -> Vec<f64> { PARTS_FOUND.with(|p| std::mem::take(&mut *p.borrow_mut())) }

/// L'IDF rendue par `fouine_bm25_idf`.
pub(crate) fn decode_idf(b: &[u8]) -> Vec<f64> { b.as_chunks::<8>().0.iter().map(|c| f64::from_le_bytes(*c)).collect() }

/// Le score d'une page : `idf` = `[longueur moyenne, idf…]`, `freq` celle de chaque phrase,
/// `d` sa longueur.
pub(crate) fn combine(idf: &[f64], freq: &[f64], d: f64) -> f64 {
    let (avgdl, mut score) = (idf[0], 0.0);
    for (w, f) in idf[1..].iter().zip(freq) { score += w * ((f * (K1 + 1.0)) / (f + K1 * (1.0 - B + B * d / avgdl))); }
    -score
}

struct Query { idf: Option<Vec<f64>>, freq: Vec<f64>, sizes: *mut ffi::sqlite3_stmt, at: Option<i64> }

impl Drop for Query {
    fn drop(&mut self) { unsafe { ffi::sqlite3_finalize(self.sizes); } }
}

unsafe extern "C" fn free_query(p: *mut c_void) { drop(unsafe { Box::from_raw(p.cast::<Query>()) }) }

unsafe extern "C" fn count_row(_: *const ffi::Fts5ExtensionApi, _: *mut ffi::Fts5Context, n: *mut c_void) -> c_int {
    unsafe { *n.cast::<i64>() += 1 }
    ffi::SQLITE_OK
}

fn ok(rc: c_int) -> Result<(), c_int> { if rc == ffi::SQLITE_OK { Ok(()) } else { Err(rc) } }

/// L'état de la requête en cours, créé à sa première page.
unsafe fn query<'a>(api: &ffi::Fts5ExtensionApi, fts: *mut ffi::Fts5Context) -> Result<&'a mut Query, c_int> {
    unsafe {
        let p = (api.xGetAuxdata.ok_or(ffi::SQLITE_MISUSE)?)(fts, 0).cast::<Query>();
        if let Some(q) = p.as_mut() { return Ok(q) }
        let phrases = (api.xPhraseCount.ok_or(ffi::SQLITE_MISUSE)?)(fts).max(0) as usize;
        let q = Box::into_raw(Box::new(Query { idf: None, freq: vec![0.0; phrases], sizes: null_mut(), at: None }));
        ok((api.xSetAuxdata.ok_or(ffi::SQLITE_MISUSE)?)(fts, q.cast(), Some(free_query)))?;
        Ok(&mut *q)
    }
}

/// L'IDF de chaque phrase et la longueur moyenne (`fts5Bm25GetData`).
unsafe fn idf(api: &ffi::Fts5ExtensionApi, fts: *mut ffi::Fts5Context) -> Result<Vec<f64>, c_int> {
    unsafe {
        let (mut rows, mut tokens) = (0i64, 0i64);
        ok((api.xRowCount.ok_or(ffi::SQLITE_MISUSE)?)(fts, &mut rows))?;
        ok((api.xColumnTotalSize.ok_or(ffi::SQLITE_MISUSE)?)(fts, -1, &mut tokens))?;
        let mut v = vec![tokens as f64 / rows as f64];
        for i in 0..(api.xPhraseCount.ok_or(ffi::SQLITE_MISUSE)?)(fts) {
            let mut hit = 0i64;
            ok((api.xQueryPhrase.ok_or(ffi::SQLITE_MISUSE)?)(fts, i, (&raw mut hit).cast(), Some(count_row)))?;
            v.push(weight(rows, hit));
        }
        Ok(v)
    }
}

/// L'IDF d'une phrase que portent `hit` pages sur `rows`.
fn weight(rows: i64, hit: i64) -> f64 {
    let x = (((rows - hit) as f64 + 0.5) / (hit as f64 + 0.5)).ln();
    if x <= 0.0 { 1e-6 } else { x }
}

/// Pages de l'index, et mots par page en moyenne. Lus où FTS5 les range : l'enregistrement 1 de
/// `page_fts_data`, des varints — les pages, puis les mots de chaque colonne
/// (`sqlite3Fts5IndexGetAverages`).
pub(crate) fn averages(c: &Connection) -> crate::Result<(i64, f64)> {
    let block: Vec<u8> = c.prepare_cached("SELECT block FROM page_fts_data WHERE id = 1")?.query_row([], |r| r.get(0))?;
    let (mut values, mut v, mut n) = (Vec::new(), 0u64, 0);
    for &b in &block {
        // Une varint de SQLite : sept bits par octet, le neuvième entier.
        n += 1;
        if n == 9 { values.push((v << 8) | u64::from(b)); (v, n) = (0, 0); continue }
        v = (v << 7) | u64::from(b & 0x7f);
        if b & 0x80 == 0 { values.push(v); (v, n) = (0, 0); }
    }
    let rows = values.first().copied().unwrap_or(0) as i64;
    let tokens = values.iter().skip(1).sum::<u64>() as i64;
    Ok((rows, tokens as f64 / rows as f64))
}

/// `[longueur moyenne, idf]` d'une requête d'UNE phrase que portent `hit` pages de tout l'index,
/// sans la parcourir : ce que rendrait `fouine_bm25_idf`, qui rejoue la phrase pour les compter
/// (pour un préfixe, toute sa mise en route une fois de plus).
pub(crate) fn idf_of_one_phrase(c: &Connection, hit: i64) -> crate::Result<Vec<f64>> {
    let (rows, average) = averages(c)?;
    Ok(vec![average, weight(rows, hit)])
}

/// Les fréquences de la page dans `q.freq`, sa longueur en retour.
unsafe fn parts(api: &ffi::Fts5ExtensionApi, fts: *mut ffi::Fts5Context, db: *mut ffi::sqlite3, q: &mut Query) -> Result<f64, c_int> {
    unsafe {
        let (first, next) = (api.xPhraseFirst.ok_or(ffi::SQLITE_MISUSE)?, api.xPhraseNext.ok_or(ffi::SQLITE_MISUSE)?);
        for (i, f) in q.freq.iter_mut().enumerate() {
            let mut it = ffi::Fts5PhraseIter { a: null(), b: null() };
            let (mut col, mut off) = (0, 0);
            ok(first(fts, i as c_int, &mut it, &mut col, &mut off))?;
            let mut n = 0.0;
            if col >= 0 && let Some(rest) = positions(it.a, it.b) { n = 1.0 + f64::from(rest) } else {
                while col >= 0 { n += 1.0; next(fts, &mut it, &mut col, &mut off); }
            }
            *f = n;
        }
        Ok(length(q, db, (api.xRowid.ok_or(ffi::SQLITE_MISUSE)?)(fts))? as f64)
    }
}

/// Les positions qui restent après la première : `Fts5PhraseIter` pointe dans la liste telle que
/// FTS5 la stocke, une varint par position, et toute varint finit par un octet sous 0x80. Compter
/// ces octets évite un appel par position (un mot présent partout en a des dizaines par page).
/// `None` si la liste change de colonne (une varint 1) : alors `xPhraseNext`, qui sait la lire.
unsafe fn positions(a: *const u8, b: *const u8) -> Option<u32> {
    if a.is_null() || b <= a { return Some(0) }
    let bytes = unsafe { std::slice::from_raw_parts(a, b.offset_from(a) as usize) };
    let (mut n, mut start) = (0, true);
    for &x in bytes {
        if start && x == 1 { return None }
        start = x < 0x80;
        n += u32::from(start);
    }
    Some(n)
}

/// Le nombre de mots de la page : la somme des varints de sa ligne de `page_fts_docsize`, une par
/// colonne (les colonnes non indexées y valent 0). Les pages viennent dans l'ordre des rowid : le
/// curseur avance de quelques lignes, ou se replace d'une recherche quand la page est loin.
unsafe fn length(q: &mut Query, db: *mut ffi::sqlite3, rowid: i64) -> Result<i64, c_int> {
    unsafe {
        if q.sizes.is_null() {
            ok(ffi::sqlite3_prepare_v2(db, c"SELECT id, sz FROM page_fts_docsize WHERE id >= ?1".as_ptr(), -1, &mut q.sizes, null_mut()))?;
        }
        let step = |st: *mut ffi::sqlite3_stmt| match ffi::sqlite3_step(st) {
            ffi::SQLITE_ROW => Ok(Some(ffi::sqlite3_column_int64(st, 0))),
            ffi::SQLITE_DONE => Ok(None),
            rc => Err(rc),
        };
        let mut steps = 0;
        while q.at != Some(rowid) {
            if steps > SIZE_STEPS { return Err(ffi::SQLITE_CORRUPT_VTAB) }
            if q.at.is_none_or(|at| at > rowid) || steps == SIZE_STEPS {
                ffi::sqlite3_reset(q.sizes);
                ok(ffi::sqlite3_bind_int64(q.sizes, 1, rowid))?;
                q.at = step(q.sizes)?;
                steps = SIZE_STEPS + 1;
            } else {
                q.at = step(q.sizes)?;
                steps += 1;
            }
        }
        let (blob, n) = (ffi::sqlite3_column_blob(q.sizes, 1).cast::<u8>(), ffi::sqlite3_column_bytes(q.sizes, 1));
        let bytes = if blob.is_null() { &[][..] } else { std::slice::from_raw_parts(blob, n.max(0) as usize) };
        let (mut sum, mut v) = (0i64, 0i64);
        for &b in bytes {
            v = (v << 7) | i64::from(b & 0x7f);
            if b & 0x80 == 0 { sum += v; v = 0; }
        }
        Ok(sum)
    }
}

unsafe fn score(api: &ffi::Fts5ExtensionApi, fts: *mut ffi::Fts5Context, ctx: *mut ffi::sqlite3_context) -> Result<(), c_int> {
    unsafe {
        let q = query(api, fts)?;
        if q.idf.is_none() { q.idf = Some(idf(api, fts)?); }
        let d = parts(api, fts, ffi::sqlite3_context_db_handle(ctx), q)?;
        ffi::sqlite3_result_double(ctx, combine(q.idf.as_deref().unwrap_or_default(), &q.freq, d));
        Ok(())
    }
}

unsafe fn keep_parts(api: &ffi::Fts5ExtensionApi, fts: *mut ffi::Fts5Context, ctx: *mut ffi::sqlite3_context) -> Result<(), c_int> {
    unsafe {
        let q = query(api, fts)?;
        let d = parts(api, fts, ffi::sqlite3_context_db_handle(ctx), q)?;
        PARTS_FOUND.with(|p| { let mut p = p.borrow_mut(); p.extend_from_slice(&q.freq); p.push(d); });
        ffi::sqlite3_result_null(ctx);
        Ok(())
    }
}

unsafe fn give_idf(api: &ffi::Fts5ExtensionApi, fts: *mut ffi::Fts5Context, ctx: *mut ffi::sqlite3_context) -> Result<(), c_int> {
    unsafe {
        let bytes: Vec<u8> = idf(api, fts)?.iter().flat_map(|x| x.to_le_bytes()).collect();
        ffi::sqlite3_result_blob(ctx, bytes.as_ptr().cast(), bytes.len() as c_int, ffi::SQLITE_TRANSIENT());
        Ok(())
    }
}

type Body = unsafe fn(&ffi::Fts5ExtensionApi, *mut ffi::Fts5Context, *mut ffi::sqlite3_context) -> Result<(), c_int>;

macro_rules! function {
    ($name:ident, $body:expr) => {
        unsafe extern "C" fn $name(api: *const ffi::Fts5ExtensionApi, fts: *mut ffi::Fts5Context, ctx: *mut ffi::sqlite3_context,
                                   _: c_int, _: *mut *mut ffi::sqlite3_value) {
            const BODY: Body = $body;
            unsafe { if let Err(rc) = BODY(&*api, fts, ctx) { ffi::sqlite3_result_error_code(ctx, rc); } }
        }
    };
}
function!(score_function, score);
function!(parts_function, keep_parts);
function!(idf_function, give_idf);

/// Sur chaque connexion : une fonction FTS5 se déclare par l'API que rend `SELECT fts5(?)`.
pub(crate) fn register(c: &Connection) -> crate::Result<()> {
    let failed = || crate::FouineError::Database("FTS5 is missing from this SQLite".into());
    unsafe {
        let db = c.handle();
        let (mut api, mut st): (*mut ffi::fts5_api, *mut ffi::sqlite3_stmt) = (null_mut(), null_mut());
        if ffi::sqlite3_prepare_v2(db, c"SELECT fts5(?1)".as_ptr(), -1, &mut st, null_mut()) == ffi::SQLITE_OK {
            ffi::sqlite3_bind_pointer(st, 1, (&raw mut api).cast(), c"fts5_api_ptr".as_ptr(), None);
            ffi::sqlite3_step(st);
        }
        ffi::sqlite3_finalize(st);
        let create = api.as_ref().and_then(|a| a.xCreateFunction).ok_or_else(failed)?;
        let all: [(&CStr, ffi::fts5_extension_function); 3] =
            [(c"fouine_bm25", Some(score_function)), (c"fouine_bm25_parts", Some(parts_function)), (c"fouine_bm25_idf", Some(idf_function))];
        for (name, f) in all {
            if create(api, name.as_ptr(), null_mut(), f, None) != ffi::SQLITE_OK { return Err(failed()) }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::testing::db;

    /// Au bit près, sur des pages de longueurs et de fréquences variées et des requêtes de toutes
    /// les formes ; par les trois fonctions, sur une plage de pages ou à rebours (le curseur des
    /// longueurs se replace).
    #[test]
    fn meme_score_que_fts5() {
        assert_eq!([NAME, PARTS, IDF], ["fouine_bm25", "fouine_bm25_parts", "fouine_bm25_idf"]);
        let db = db();
        let words = ["azote", "carbone", "le", "de", "oxyde", "acide", "base", "sel"];
        for d in 0..6 {
            let pages: Vec<String> = (0..30).map(|p| (0..(3 + (d * 7 + p * 5) % 40))
                .map(|i| words[(i * (d + 2) + p * 3 + i / 3) % words.len()]).collect::<Vec<_>>().join(" ")).collect();
            db.doc(&format!("d{d}.pdf"), &pages.iter().map(String::as_str).collect::<Vec<_>>());
        }
        // Des positions loin les unes des autres : des varints de plusieurs octets.
        let long: Vec<String> = (0..4).map(|k| (0..900).map(|i| if i % (150 + 40 * k) == 0 { "azote sel" } else { "de" })
            .collect::<Vec<_>>().join(" ")).collect();
        db.doc("long.pdf", &long.iter().map(String::as_str).collect::<Vec<_>>());
        for q in ["le", "le de", "azote", "\"oxyde de\"", "NEAR(acide base, 3)", "car*", "le NOT sel", "azote OR sel", "de le acide"] {
            let all: Vec<(i64, f64, f64)> = db.read(|c| Ok(c.prepare("SELECT rowid, bm25(page_fts), fouine_bm25(page_fts) FROM page_fts WHERE page_fts MATCH ?")?
                .query_map([q], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<Result<_, _>>()?)).unwrap();
            assert!(all.len() > 3, "{q}");
            for (rowid, a, b) in &all { assert_eq!(a.to_bits(), b.to_bits(), "{q} {rowid} : {a} / {b}"); }
            let idf = decode_idf(&db.read(|c| Ok(c.query_row("SELECT fouine_bm25_idf(page_fts) FROM page_fts WHERE page_fts MATCH ? LIMIT 1",
                [q], |r| r.get::<_, Vec<u8>>(0))?)).unwrap());
            // Une seule phrase : l'IDF se fait aussi sans la rejouer, du nombre de pages trouvées.
            if !q.contains(' ') || q.starts_with('"') {
                let direct = db.read(|c| idf_of_one_phrase(c, all.len() as i64)).unwrap();
                assert_eq!(direct.iter().map(|x| x.to_bits()).collect::<Vec<_>>(), idf.iter().map(|x| x.to_bits()).collect::<Vec<_>>(), "{q}");
            }
            let (lo, hi) = (all[all.len() / 3].0, all[2 * all.len() / 3].0);
            for order in [format!("AND rowid BETWEEN {lo} AND {hi}"), "ORDER BY rowid DESC".into()] {
                begin_parts();
                let found: Vec<(i64, f64)> = db.read(|c| Ok(c.prepare(&format!(
                    "SELECT rowid, bm25(page_fts), fouine_bm25_parts(page_fts) FROM page_fts WHERE page_fts MATCH ? {order}"))?
                    .query_map([q], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?)).unwrap();
                let parts = take_parts();
                assert!(!found.is_empty() && parts.len() == found.len() * idf.len(), "{q} {order}");
                for ((rowid, a), p) in found.iter().zip(parts.chunks(idf.len())) {
                    let b = combine(&idf, &p[..idf.len() - 1], p[idf.len() - 1]);
                    assert_eq!(a.to_bits(), b.to_bits(), "{q} {order} {rowid} : {a} / {b}");
                }
            }
        }
    }
}
