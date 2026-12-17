//! Rattrapage des langues, depuis le texte déjà en base. La détection est à l'appelant.
use super::Store;
use crate::{DocState, PageSource, PageText, Result, query::UNDETERMINED_LANGUAGE, schema};
use rusqlite::Connection;
use serde::Serialize;
use std::collections::BTreeMap;
use std::time::Instant;

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct LanguageReport {
    pub scanned: usize,
    pub determined: usize,
    pub remaining: i64,
    pub languages: BTreeMap<String, usize>,
    pub elapsed_ms: u64,
}

impl LanguageReport {
    /// `fr 812 · en 640`, la plus fréquente d'abord.
    pub fn distribution(&self) -> String {
        let mut v: Vec<_> = self.languages.iter().collect();
        v.sort_by_key(|(lang, n)| (std::cmp::Reverse(**n), (*lang).clone()));
        v.iter().map(|(l, n)| format!("{l} {n}")).collect::<Vec<_>>().join(" · ")
    }
}

/// Sans texte (un scan avant l'OCR), il n'y a rien à détecter : le document reste à faire, il
/// n'est ni marqué « und » ni relu en boucle.
const WITHOUT: &str = "(lang IS NULL OR lang = '') AND state = 1 AND n_pages > 0
    AND EXISTS (SELECT 1 FROM page_fts_docsize p WHERE p.id BETWEEN docs.id * 100000 AND docs.id * 100000 + 99999)";

impl Store {
    pub fn documents_without_language(&self) -> Result<i64> {
        self.read(|c| Ok(c.query_row(&format!("SELECT count(*) FROM docs WHERE {WITHOUT}"), [], |r| r.get(0))?))
    }

    pub fn reset_all_languages(&self) -> Result<usize> {
        self.write(|c| Ok(c.execute("UPDATE docs SET lang = NULL WHERE state = ? AND n_pages > 0", [DocState::Extracted.code()])?))
    }

    /// Par paquets de 100, pour rendre le verrou entre deux. `detect` reçoit trois tranches du
    /// document, d'environ `sample_chars / 3` caractères chacune.
    pub fn backfill_languages(&self, limit: usize, sample_chars: usize, detect: impl Fn(&[PageText]) -> Option<String>) -> Result<LanguageReport> {
        let start = Instant::now();
        let mut r = LanguageReport::default();
        while r.scanned < limit {
            let chunk = (limit - r.scanned).min(100);
            let samples = self.read(|c| {
                let ids: Vec<i64> = c.prepare(&format!("SELECT id FROM docs WHERE {WITHOUT} ORDER BY id LIMIT {chunk}"))?
                    .query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
                ids.into_iter().map(|id| Ok((id, sample(c, id, sample_chars)?))).collect::<Result<Vec<_>>>()
            })?;
            if samples.is_empty() { break }
            // « und » plutôt que rien : sinon le même document serait relu à chaque passe.
            let found: Vec<(i64, String)> = samples.iter().map(|(id, pages)| (*id, detect(pages)
                .map(|l| l.trim().to_lowercase()).filter(|l| !l.is_empty()).unwrap_or_else(|| UNDETERMINED_LANGUAGE.into()))).collect();
            self.write(|c| {
                for (id, lang) in &found { c.prepare_cached("UPDATE docs SET lang = ? WHERE id = ?")?.execute((lang, id))?; }
                Ok(())
            })?;
            r.scanned += found.len();
            for (_, lang) in found { *r.languages.entry(lang).or_default() += 1; }
        }
        r.determined = r.scanned - r.languages.get(UNDETERMINED_LANGUAGE).copied().unwrap_or(0);
        r.remaining = self.documents_without_language()?;
        r.elapsed_ms = start.elapsed().as_millis() as u64;
        Ok(r)
    }
}

fn sample(c: &Connection, id: i64, chars: usize) -> Result<Vec<PageText>> {
    let rowids: Vec<i64> = c.prepare_cached("SELECT id FROM page_fts_docsize WHERE id BETWEEN ? AND ? ORDER BY id")?
        .query_map(schema::rowid_range(id), |r| r.get(0))?.collect::<Result<_, _>>()?;
    let regions = regions(rowids.len());
    let each = if regions.len() > 1 { (chars / regions.len()).max(1) } else { chars * 3 };
    let mut st = c.prepare_cached("SELECT substr(body, 1, ?) FROM page_fts WHERE rowid = ?")?;
    let mut out = Vec::new();
    for region in regions {
        let mut taken = 0;
        for i in region {
            if taken >= each { break }
            let text: String = st.query_row(((each - taken) as i64, rowids[i]), |r| r.get(0))?;
            taken += text.chars().count();
            out.push(PageText { page: (rowids[i] % schema::PAGES_PER_DOC) as u32, text, source: PageSource::Native });
        }
    }
    Ok(out)
}

/// Tout un petit document ; sinon deux pages à 10, 50 et 90 % : la couverture et la
/// bibliographie d'un livre français sont souvent en anglais.
fn regions(count: usize) -> Vec<std::ops::Range<usize>> {
    if count <= 6 { return std::iter::once(0..count).collect() }
    let mut next = 0;
    [0.10, 0.50, 0.90].iter().filter_map(|r| {
        let start = (((count - 1) as f64 * r) as usize).max(next);
        next = start + 3;
        (start < count).then(|| start..(start + 2).min(count))
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::super::testing::*;
    use super::*;
    #[test]
    fn tranches() {
        assert_eq!(regions(6).len(), 1);
        assert_eq!(regions(7), [0..2, 3..5, 6..7]);
        assert_eq!(regions(100), [9..11, 49..51, 89..91]);
    }
    #[test]
    fn rattrapage() {
        let db = db();
        for n in ["a.pdf", "b.pdf", "c.pdf"] {
            let id = db.doc(n, &[if n == "c.pdf" { "12" } else { "le texte" }]);
            db.write(|c| Ok(c.execute("UPDATE docs SET n_pages = 1, state = 1 WHERE id = ?", [id])?)).unwrap();
        }
        let r = db.backfill_languages(usize::MAX, 600, |p| p[0].text.contains("le").then(|| " FR ".into())).unwrap();
        assert_eq!((r.scanned, r.determined, r.remaining, r.distribution().as_str()), (3, 2, 0, "fr 2 · und 1"));
        assert_eq!(db.reset_all_languages().unwrap(), 3);
        db.backfill_languages(usize::MAX, 600, |_| Some("fr".into())).unwrap();
        let scan = db.upsert_doc(&record("scan.pdf")).unwrap();
        db.store_extraction(scan, &crate::Extraction { page_count: 1, ocr_candidates: vec![1], ..Default::default() }, 1).unwrap();
        assert_eq!(db.backfill_languages(usize::MAX, 600, |_| None).unwrap().scanned, 0);
        assert_eq!(db.doc_row(scan).unwrap().unwrap().record.lang, None, "sans texte : à faire, pas « und »");
        db.complete_ocr(scan, 1, &ocr_page("une page bien reconnue ici", 0.9)).unwrap();
        assert_eq!(db.backfill_languages(usize::MAX, 600, |_| Some("fr".into())).unwrap().scanned, 1);
        db.reset_all_languages().unwrap();
        assert_eq!(db.backfill_languages(2, 600, |_| None).unwrap().remaining, 2);
    }
}
