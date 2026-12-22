//! Les essais Swift de `Tests/FouineCoreTests`, portés un fichier par module, avec les mêmes
//! données et les mêmes attentes : la parité se prouve ici. Un nom de test reprend celui du Swift.
mod deep_link;
mod diversity_morphology;
mod document_date_store;
mod exclusion_refusal;
mod filter_values;
mod fix_regression;
mod fuzzy;
mod hit_explanation;
mod hit_relevance;
mod ignore_rules_store;
mod lang_date_filter;
mod language_backfill;
mod lock;
mod maintenance;
mod morphology;
mod name_channel_filter;
mod name_prefix_search;
mod ocr_layout_storage;
mod ocr_requeue;
mod open_diagnosis;
mod p8_real_vocabulary;
mod page_label;
mod page_layout;
mod path_filter;
mod query_parser;
mod quorum;
mod ranking_boost;
mod root_label;
mod schema_creation;
mod search;
mod settings;
mod snippet_marker;
mod source_filter;
mod status_json;
mod store;
mod table_of_contents_probe;
mod transcript_time;
mod typed_form_boost;

use crate::store::testing;
pub(crate) use testing::{TempDb, db, ocr_page};
use crate::*;

/// `addDoc` du Swift : PDF du dossier « Livres », 1 000 octets, modifié le 14/11/2023.
pub(crate) fn add(db: &Store, rel: &str) -> i64 { add_doc(db, rel, "pdf", "Livres", 1_700_000_000.0, None) }

pub(crate) fn add_doc(db: &Store, rel: &str, ext: &str, folder: &str, mtime: f64, lang: Option<&str>) -> i64 {
    db.upsert_doc(&DocRecord {
        ext: ext.into(), top_folder: folder.into(), mtime, lang: lang.map(Into::into), ..testing::record(rel)
    }).unwrap()
}

pub(crate) fn page(n: u32, text: &str) -> PageText { testing::page(n, text) }

pub(crate) fn set_pages(db: &Store, doc: i64, pages: &[(u32, &str)]) {
    db.replace_pages(doc, &pages.iter().map(|(n, t)| page(*n, t)).collect::<Vec<_>>()).unwrap();
}

/// `query` du Swift : la tolérance aux fautes y est ÉTEINTE par défaut.
pub(crate) fn q(input: &str) -> SearchQuery { SearchQuery { fuzzy: FuzzyMode::Off, ..query(input).unwrap() } }

pub(crate) fn find(db: &Store, input: &str) -> SearchResults { db.search(&q(input)).unwrap() }

pub(crate) fn pages_of(r: &SearchResults) -> Vec<u32> { r.hits.iter().map(|h| h.page).collect() }
pub(crate) fn docs_of(r: &SearchResults) -> Vec<i64> { r.hits.iter().map(|h| h.doc_id).collect() }

pub(crate) fn hit(doc_id: i64, path: &str, page: u32, score: f64) -> Hit {
    Hit { doc_id, path: path.into(), page, score, snippet: String::new(), source: PageSource::Native, translated: false,
          fuzzy_distance: 0, table_of_contents: false }
}

pub(crate) fn sorted<T: Ord + Clone>(v: &[T]) -> Vec<T> { let mut v = v.to_vec(); v.sort(); v }

pub(crate) fn strings(db: &Store, sql: &str) -> Vec<String> {
    db.read(|c| Ok(c.prepare(sql)?.query_map([], |r| r.get(0))?.collect::<std::result::Result<_, _>>()?)).unwrap()
}

pub(crate) fn ints(db: &Store, sql: &str) -> Vec<i64> {
    db.read(|c| Ok(c.prepare(sql)?.query_map([], |r| r.get(0))?.collect::<std::result::Result<_, _>>()?)).unwrap()
}

/// `"mot mot mot"` : `n` fois le même mot.
pub(crate) fn repeat(word: &str, n: usize) -> String { vec![word; n].join(" ") }
