//! Une passe complète sur des dossiers, dans une base jetable : temps par étape et comptes, aucun nom.
//!
//! `cargo run --release -p fouine-index --example debit -- <base.db> <lecteurs> <dossier>… [-x règle]…`
//!
//! Les dossiers deviennent des racines (sans la politique de `fouine root add`) ; `-x` y pose une
//! règle gardée. Relancé sur la même base, c'est une mise à jour : seul ce qui a bougé est relu.
use fouine_core::{LockRole, Store};
use fouine_extract::WorkerPool;
use fouine_index::{Event, Options, Pass, Reading};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::time::Instant;

fn main() {
    if std::env::args().nth(1).as_deref() == Some(fouine_extract::WORKER_ARG) { fouine_extract::worker_main() }
    let mut args = std::env::args().skip(1);
    let db = PathBuf::from(args.next().expect("une base"));
    let jobs: usize = args.next().expect("un nombre de lecteurs").parse().expect("un nombre");
    let (mut folders, mut rules) = (vec![], vec![]);
    while let Some(a) = args.next() {
        if a == "-x" { rules.push(args.next().expect("une règle")) } else { folders.push(PathBuf::from(a).canonicalize().expect("un dossier")) }
    }
    let store = Store::open(&db).expect("la base");
    for f in &folders {
        let known = store.roots().unwrap().into_iter().any(|r| fouine_core::volumes::absolute(&r.vol_uuid, &r.rel_path).is_ok_and(|p| p == *f));
        if !known { store.add_root(f, None).expect("une racine"); }
    }
    if !rules.is_empty() {
        let json = serde_json::to_string(&rules).unwrap();
        for r in store.roots().unwrap() { store.set_ignore_rules_json(r.id, Some(&json)).unwrap(); }
    }
    let reading = Reading::load(&store, &fouine_core::settings::EXTRACT_JOBS);
    let readers = WorkerPool::new(&std::env::current_exe().unwrap(), jobs, reading.options.clone()).expect("les lecteurs");
    let options = Options { crawl: true, extract: true, only: None, jobs, deadline: None, consolidate: true,
                            pinned_roots: BTreeSet::new(), role: LockRole::Cli };
    let start = Instant::now();
    let (mut read_at, mut merge_at) = (None, None);
    // Par extension : documents et secondes de lecture.
    let mut by_ext = BTreeMap::<String, (usize, f64)>::new();
    let ext = |p: &str| p.rsplit_once('.').map_or("", |e| e.1).to_lowercase();
    // Pour l'atelier seulement : une ligne par document (ms, issue, pages, pages en file, chemin), hors du dépôt.
    let mut journal = std::env::var_os("FOUINE_DEBIT_JOURNAL").map(|p| std::io::BufWriter::new(std::fs::File::create(p).expect("le journal")));
    let sum = Pass { store: &store, extensions: &reading.extensions, readers: &readers, stop: &|| false }
        .run(&store.roots().unwrap(), &options, &mut |e| match e {
            Event::ExtractionStarts { .. } => read_at = Some(start.elapsed()),
            Event::Consolidating => merge_at = Some(start.elapsed()),
            Event::Document { rel_path, read_in, outcome, .. } => {
                if let Some(j) = &mut journal {
                    use std::io::Write;
                    let (what, pages, queued) = match outcome {
                        fouine_index::Outcome::Extracted { pages, queued } => ("ok".to_string(), *pages, *queued),
                        fouine_index::Outcome::Skipped(why) => (format!("skipped: {why}"), 0, 0),
                        fouine_index::Outcome::Failed(why) => (format!("failed: {why}"), 0, 0),
                    };
                    let _ = writeln!(j, "{}\t{what}\t{pages}\t{queued}\t{rel_path}", read_in.as_millis());
                }
                let e = by_ext.entry(ext(rel_path)).or_default();
                (e.0, e.1) = (e.0 + 1, e.1 + read_in.as_secs_f64());
            }
            _ => {}
        }).expect("la passe");
    let by_ext_total: f64 = by_ext.values().map(|v| v.1).sum();
    let mut heavy: Vec<_> = by_ext.into_iter().collect();
    heavy.sort_by(|a, b| b.1.1.total_cmp(&a.1.1));
    let heavy: Vec<String> = heavy.iter().take(8).map(|(e, (n, t))| format!("{e} {n} {t:.1}s")).collect();
    let end = start.elapsed();
    let read_at = read_at.unwrap_or(end);
    let merge_at = merge_at.unwrap_or(end);
    let c = sum.counters;
    let s = |d: std::time::Duration| d.as_secs_f64();
    println!("{}", serde_json::json!({
        "jobs": jobs, "crawl_s": s(read_at), "extract_s": s(merge_at - read_at), "consolidate_s": s(end - merge_at), "total_s": s(end),
        "seen": sum.crawl.seen, "added": sum.crawl.added, "updated": sum.crawl.updated, "moved": sum.crawl.moved, "removed": sum.crawl.removed,
        "documents": c.total, "extracted": c.extracted, "failed": c.failed, "skipped": c.skipped, "pages": c.pages, "queued": c.queued,
        "docs_per_s": c.done as f64 / s(merge_at - read_at).max(1e-9), "writing_s": s(sum.writing), "batches": sum.batches, "waiting_s": s(sum.waiting), "reading_s": by_ext_total, "heavy": heavy, "database_mb": store.database_bytes() as f64 / 1e6,
    }));
}
