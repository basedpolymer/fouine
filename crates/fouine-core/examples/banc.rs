//! Le classement d'une liste de questions, pour le banc de mesure (`Tools/ranking`).
use fouine_core::Store;
use fouine_core::query::{SearchQuery, parser};
use serde_json::json;
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let s = Store::open_immutable(std::path::Path::new(&a[0])).unwrap();
    let rerank = a.get(3).is_none_or(|x| x != "bm25");
    let limit = a.get(2).and_then(|n| n.parse().ok()).unwrap_or(50);
    let mut cat = String::new();
    for l in std::fs::read_to_string(&a[1]).unwrap().lines() {
        if let Some(c) = l.strip_prefix("# ") { cat = c.into(); continue }
        let mut q = parser::query(l).unwrap();
        q.folder_excludes.extend(std::env::var("SANS_DOSSIER"));
        let r = s.search(&SearchQuery { limit, bilingual: true, rerank, ..q }).unwrap();
        println!("{}", json!({"q": l, "cat": cat, "hits": r.hits.iter().map(|h| json!([h.doc_id, h.page, h.score])).collect::<Vec<_>>(),
            "total": r.total_pages, "quorum": r.quorum, "fuzzy": r.fuzzy_fallback, "ms": r.elapsed_ms}));
    }
}
