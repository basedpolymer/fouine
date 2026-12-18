//! Rejoue le texte d'un index dans une base neuve, sans lecteurs : le temps de l'écrivain seul.
//! Rien n'est affiché du contenu.
//!
//! `cargo run --release -p fouine-index --example rejeu -- <index source> <base neuve> <documents par transaction>`
use fouine_core::{DocMeta, DocRecord, DocState, Extraction, Filing, OcrState, PageSource, PageText, Store};
use std::path::PathBuf;
use std::time::Instant;

fn main() {
    let mut args = std::env::args().skip(1);
    let source = args.next().expect("un index source");
    let dest = PathBuf::from(args.next().expect("une base neuve"));
    let batch: usize = args.next().expect("documents par transaction").parse().unwrap();
    let src = rusqlite::Connection::open(format!("file:{source}?immutable=1")).unwrap();
    let mut docs: Vec<(DocRecord, Extraction)> = src.prepare("SELECT id, vol_uuid, rel_path, ext, top_folder, size, mtime FROM docs WHERE state = 1 ORDER BY size, id").unwrap()
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, DocRecord {
            vol_uuid: r.get(1)?, rel_path: r.get(2)?, ext: r.get(3)?, top_folder: r.get(4)?, size: r.get(5)?, mtime: r.get(6)?,
            n_pages: 0, state: DocState::Discovered, ocr_state: OcrState::NotNeeded, lang: None, err: None, inode: 0, doc_date: None,
        }))).unwrap().map(Result::unwrap)
        .map(|(id, record)| {
            let pages: Vec<PageText> = src.prepare_cached("SELECT rowid % 100000, body FROM page_fts WHERE rowid BETWEEN ?1 * 100000 AND ?1 * 100000 + 99999").unwrap()
                .query_map([id], |r| Ok(PageText { page: r.get::<_, i64>(0)? as u32, text: r.get(1)?, source: PageSource::Native })).unwrap().map(Result::unwrap).collect();
            let page_count = pages.iter().map(|p| p.page).max().unwrap_or(0);
            (record, Extraction { pages, page_count, ocr_candidates: vec![], meta: DocMeta::default() })
        }).collect();
    let bytes: usize = docs.iter().flat_map(|d| &d.1.pages).map(|p| p.text.len()).sum();
    let store = Store::open(&dest).unwrap();
    let _lock = store.write_lock(fouine_core::LockRole::Cli).unwrap();
    if std::env::var_os("REJEU_EN_GROS").is_some() { store.bulk_writes(true).unwrap(); }
    let start = Instant::now();
    // Comme une vraie passe : les numéros suivent l'ordre des chemins (le parcours), la lecture
    // celui des tailles. FTS5 vide sa mémoire dès qu'un rowid recule.
    let mut by_path: Vec<usize> = (0..docs.len()).collect();
    by_path.sort_by(|a, b| docs[*a].0.rel_path.cmp(&docs[*b].0.rel_path));
    let mut ids = vec![0; docs.len()];
    for chunk in by_path.chunks(1000) {
        let records: Vec<DocRecord> = chunk.iter().map(|&i| docs[i].0.clone()).collect();
        for (&i, id) in chunk.iter().zip(store.upsert_docs(&records).unwrap()) { ids[i] = id; }
    }
    let crawl = start.elapsed();
    let wrote_before = std::fs::read_to_string("/proc/self/io").unwrap().lines().find_map(|l| l.strip_prefix("wchar: ")?.parse::<u64>().ok()).unwrap();
    // Le temps de processeur résiste mieux que l'horloge aux autres programmes qui tournent.
    let cpu = || { let f: Vec<u64> = std::fs::read_to_string("/proc/self/stat").unwrap().rsplit_once(')').unwrap().1.split_whitespace().skip(11).take(2).map(|v| v.parse().unwrap()).collect(); (f[0] + f[1]) as f64 / 100.0 };
    let cpu_before = cpu();
    let start = Instant::now();
    for (chunk, ids) in docs.chunks_mut(batch).zip(ids.chunks(batch)) {
        if batch == 1 {
            store.store_extraction(ids[0], &chunk[0].1, 1).unwrap();
        } else {
            let items: Vec<Filing> = chunk.iter().zip(ids).map(|(d, id)| Filing::Extracted { id: *id, extraction: &d.1, ocr_priority: 1 }).collect();
            store.file_documents(&items).unwrap();
        }
    }
    if std::env::var_os("REJEU_EN_GROS").is_some() { store.bulk_writes(false).unwrap(); }
    let write = start.elapsed();
    // Ce qu'un vrai disque aurait reçu : les octets passés à write(), journal et points de reprise compris.
    let written = || std::fs::read_to_string("/proc/self/io").unwrap().lines().find_map(|l| l.strip_prefix("wchar: ")?.parse::<u64>().ok()).unwrap();
    let wrote = written() - wrote_before;
    let cpu_write = cpu() - cpu_before;
    let start = Instant::now();
    store.optimize().unwrap();
    let optimize = start.elapsed();
    println!("{}", serde_json::json!({
        "batch": batch, "documents": ids.len(), "pages": docs.iter().map(|d| d.1.pages.len()).sum::<usize>(), "text_mb": bytes as f64 / 1e6,
        "docs_s": crawl.as_secs_f64(), "write_s": write.as_secs_f64(), "optimize_s": optimize.as_secs_f64(), "written_mb": wrote as f64 / 1e6, "write_cpu_s": cpu_write,
        "database_mb": store.database_bytes() as f64 / 1e6,
    }));
}
