//! `bm25(page_fts)` refait au bit près, plus vite sur les mots présents partout. FTS5 relance une
//! requête SQL par page pour en lire la longueur (0,8 µs, plus que tout le reste) : ici un curseur
//! avance dans `page_fts_docsize` au pas des pages trouvées. Les fréquences se comptent phrase par
//! phrase, sans le tableau trié de toutes les occurrences. Même formule, mêmes opérations dans le
//! même ordre que `fts5Bm25Function` : le classement ne bouge pas d'un bit (`meme_score_que_fts5`).
//!
//! L'IDF coûte un passage sur chaque phrase (20 ms pour deux mots présents partout) : une lecture
//! en tranches la calcule une fois et la donne aux autres, `fouine_bm25(page_fts, idf)`.
use rusqlite::{Connection, ffi};
use std::cell::RefCell;
use std::ffi::{c_int, c_void};
use std::ptr::{null, null_mut};

/// `fouine_bm25(page_fts [, idf])`, sur `page_fts` seulement : la longueur se lit dans `page_fts_docsize`.
pub(crate) const NAME: &str = "fouine_bm25";
/// Pas du curseur des longueurs avant de se replacer par une recherche.
const SIZE_STEPS: u32 = 8;

thread_local! {
    /// L'IDF de la dernière requête de ce fil qui l'a calculée : `[longueur moyenne, idf…]`.
    static LAST: RefCell<Option<Vec<f64>>> = const { RefCell::new(None) };
}

/// Efface l'IDF retenue ; après une lecture, `take_idf` rend celle qu'elle a calculée.
pub(crate) fn forget_idf() { LAST.with(|l| l.borrow_mut().take()); }
/// En octets, pour la passer en paramètre aux lectures suivantes de la même requête.
pub(crate) fn take_idf() -> Option<Vec<u8>> {
    LAST.with(|l| l.borrow_mut().take()).map(|v| v.iter().flat_map(|x| x.to_le_bytes()).collect())
}

struct Query { avgdl: f64, idf: Vec<f64>, freq: Vec<f64>, sizes: *mut ffi::sqlite3_stmt, at: Option<i64> }

impl Drop for Query {
    fn drop(&mut self) { unsafe { ffi::sqlite3_finalize(self.sizes); } }
}

unsafe extern "C" fn free_query(p: *mut c_void) { drop(unsafe { Box::from_raw(p.cast::<Query>()) }) }

unsafe extern "C" fn count_row(_: *const ffi::Fts5ExtensionApi, _: *mut ffi::Fts5Context, n: *mut c_void) -> c_int {
    unsafe { *n.cast::<i64>() += 1 }
    ffi::SQLITE_OK
}

fn ok(rc: c_int) -> Result<(), c_int> { if rc == ffi::SQLITE_OK { Ok(()) } else { Err(rc) } }

/// L'IDF de chaque phrase et la longueur moyenne, une fois par requête (`fts5Bm25GetData`), ou
/// reçues d'une lecture précédente de la même requête.
unsafe fn query<'a>(api: &ffi::Fts5ExtensionApi, fts: *mut ffi::Fts5Context, given: Option<&[u8]>) -> Result<&'a mut Query, c_int> {
    unsafe {
        let p = (api.xGetAuxdata.ok_or(ffi::SQLITE_MISUSE)?)(fts, 0).cast::<Query>();
        if let Some(q) = p.as_mut() { return Ok(q) }
        let phrases = (api.xPhraseCount.ok_or(ffi::SQLITE_MISUSE)?)(fts);
        let data = match given {
            Some(b) => {
                let v: Vec<f64> = b.as_chunks::<8>().0.iter().map(|c| f64::from_le_bytes(*c)).collect();
                if b.len() % 8 != 0 || v.len() != phrases as usize + 1 { return Err(ffi::SQLITE_MISMATCH) }
                v
            }
            None => {
                let (mut rows, mut tokens) = (0i64, 0i64);
                ok((api.xRowCount.ok_or(ffi::SQLITE_MISUSE)?)(fts, &mut rows))?;
                ok((api.xColumnTotalSize.ok_or(ffi::SQLITE_MISUSE)?)(fts, -1, &mut tokens))?;
                let mut v = vec![tokens as f64 / rows as f64];
                for i in 0..phrases {
                    let mut hit = 0i64;
                    ok((api.xQueryPhrase.ok_or(ffi::SQLITE_MISUSE)?)(fts, i, (&raw mut hit).cast(), Some(count_row)))?;
                    let x = (((rows - hit) as f64 + 0.5) / (hit as f64 + 0.5)).ln();
                    v.push(if x <= 0.0 { 1e-6 } else { x });
                }
                LAST.with(|l| *l.borrow_mut() = Some(v.clone()));
                v
            }
        };
        let q = Box::into_raw(Box::new(Query { avgdl: data[0], freq: vec![0.0; data.len() - 1], idf: data[1..].to_vec(), sizes: null_mut(), at: None }));
        ok((api.xSetAuxdata.ok_or(ffi::SQLITE_MISUSE)?)(fts, q.cast(), Some(free_query)))?;
        Ok(&mut *q)
    }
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

unsafe fn score(api: &ffi::Fts5ExtensionApi, fts: *mut ffi::Fts5Context, db: *mut ffi::sqlite3, given: Option<&[u8]>) -> Result<f64, c_int> {
    const K1: f64 = 1.2;
    const B: f64 = 0.75;
    unsafe {
        let q = query(api, fts, given)?;
        let (first, next) = (api.xPhraseFirst.ok_or(ffi::SQLITE_MISUSE)?, api.xPhraseNext.ok_or(ffi::SQLITE_MISUSE)?);
        for (i, f) in q.freq.iter_mut().enumerate() {
            let mut it = ffi::Fts5PhraseIter { a: null(), b: null() };
            let (mut col, mut off) = (0, 0);
            ok(first(fts, i as c_int, &mut it, &mut col, &mut off))?;
            let mut n = 0.0;
            while col >= 0 { n += 1.0; next(fts, &mut it, &mut col, &mut off); }
            *f = n;
        }
        let d = length(q, db, (api.xRowid.ok_or(ffi::SQLITE_MISUSE)?)(fts))? as f64;
        let mut score = 0.0;
        for (idf, f) in q.idf.iter().zip(&q.freq) { score += idf * ((f * (K1 + 1.0)) / (f + K1 * (1.0 - B + B * d / q.avgdl))); }
        Ok(-score)
    }
}

unsafe extern "C" fn function(api: *const ffi::Fts5ExtensionApi, fts: *mut ffi::Fts5Context, ctx: *mut ffi::sqlite3_context,
                              n: c_int, args: *mut *mut ffi::sqlite3_value) {
    unsafe {
        let given = (n >= 1).then(|| {
            let v = *args;
            let (p, len) = (ffi::sqlite3_value_blob(v).cast::<u8>(), ffi::sqlite3_value_bytes(v));
            if p.is_null() { &[][..] } else { std::slice::from_raw_parts(p, len.max(0) as usize) }
        });
        match score(&*api, fts, ffi::sqlite3_context_db_handle(ctx), given) {
            Ok(s) => ffi::sqlite3_result_double(ctx, s),
            Err(rc) => ffi::sqlite3_result_error_code(ctx, rc),
        }
    }
}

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
        let name = std::ffi::CString::new(NAME).map_err(|_| failed())?;
        if create(api, name.as_ptr(), null_mut(), Some(function), None) != ffi::SQLITE_OK { return Err(failed()) }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::store::testing::db;

    /// Au bit près, sur des pages de longueurs et de fréquences variées et des requêtes de toutes
    /// les formes ; l'IDF reçue d'une autre lecture donne le même score, sur une plage de pages
    /// ou à rebours (le curseur des longueurs se replace).
    #[test]
    fn meme_score_que_fts5() {
        let db = db();
        let words = ["azote", "carbone", "le", "de", "oxyde", "acide", "base", "sel"];
        for d in 0..6 {
            let pages: Vec<String> = (0..30).map(|p| (0..(3 + (d * 7 + p * 5) % 40))
                .map(|i| words[(i * (d + 2) + p * 3 + i / 3) % words.len()]).collect::<Vec<_>>().join(" ")).collect();
            db.doc(&format!("d{d}.pdf"), &pages.iter().map(String::as_str).collect::<Vec<_>>());
        }
        for q in ["le", "le de", "azote", "\"oxyde de\"", "NEAR(acide base, 3)", "car*", "le NOT sel", "azote OR sel", "de le acide"] {
            let rows = |sql: &str, idf: Option<&Vec<u8>>| -> Vec<(i64, f64, f64)> {
                db.read(|c| {
                    let mut st = c.prepare(&sql.replace("F(", &format!("{}(", super::NAME)))?;
                    let found = match idf {
                        Some(b) => st.query_map(rusqlite::params![b, q], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<Result<_, _>>()?,
                        None => st.query_map([q], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<Result<_, _>>()?,
                    };
                    Ok(found)
                }).unwrap()
            };
            super::forget_idf();
            let all = rows("SELECT rowid, bm25(page_fts), F(page_fts) FROM page_fts WHERE page_fts MATCH ?", None);
            let idf = super::take_idf().unwrap();
            assert!(all.len() > 3, "{q}");
            for (rowid, a, b) in &all { assert_eq!(a.to_bits(), b.to_bits(), "{q} {rowid} : {a} / {b}"); }
            let (lo, hi) = (all[all.len() / 3].0, all[2 * all.len() / 3].0);
            let part = rows(&format!("SELECT rowid, bm25(page_fts), F(page_fts, ?1) FROM page_fts WHERE page_fts MATCH ?2 AND rowid BETWEEN {lo} AND {hi}"), Some(&idf));
            let back = rows("SELECT rowid, bm25(page_fts), F(page_fts, ?1) FROM page_fts WHERE page_fts MATCH ?2 ORDER BY rowid DESC", Some(&idf));
            assert!(!part.is_empty() && back.len() == all.len(), "{q}");
            for (rowid, a, b) in part.iter().chain(&back) { assert_eq!(a.to_bits(), b.to_bits(), "{q} {rowid} : {a} / {b}"); }
        }
    }
}
