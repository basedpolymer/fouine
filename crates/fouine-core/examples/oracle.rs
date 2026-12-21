//! Rejoue les requêtes de la version Swift et compare les réponses, sans rien afficher du
//! contenu : `cargo run --release --example oracle -- <fouine.db> <oracle/> [série]`. Chaque
//! requête se chronomètre encore cinq fois, la médiane est gardée ; `FOUINE_TIMES=1` imprime le
//! temps de chaque fichier. Sans oracle : `-- <fouine.db> --bench <requêtes.txt>` (une recherche
//! entière, les 50 premières pages), `--bench-next` (la tranche suivante, classement repris) ;
//! `FOUINE_COUNTS=1` y ajoute les six facettes et les comptes par document, comme l'application ;
//! `FOUINE_BILINGUAL=1` cherche dans les deux langues.
//!
//! L'index de référence est celui du Swift (schéma 10), que Fouine refuse : `-- <copie.db>
//! --convert` amène une COPIE au schéma courant sans relire un document, pour mesurer sur les
//! mêmes pages. C'est un outil de mesure, il ne connaît que cet index-là.
use fouine_core::query::{digest::DigestOptions, explain, parser};
use fouine_core::{FacetKey, FuzzyMode, FuzzyScope, Store};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;
use std::time::Instant;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args[1] == "--convert" { return convert(Path::new(&args[0])) }
    let store = Store::open_immutable(Path::new(&args[0])).unwrap();
    if args[1] == "--bench" { return bench(&store, &args[2], false) }
    if args[1] == "--bench-next" { return bench(&store, &args[2], true) }
    let dir = Path::new(&args[1]);
    let index: Value = serde_json::from_slice(&std::fs::read(dir.join("index.json")).unwrap()).unwrap();
    let (mut tally, mut times): (BTreeMap<String, Tally>, Vec<(f64, f64)>) = Default::default();
    for e in index.as_array().unwrap() {
        let file = e["file"].as_str().unwrap();
        let series = file.rsplit_once('-').unwrap().0;
        if args.get(2).is_some_and(|s| s != series) { continue }
        let options: Vec<&str> = e["options"].as_array().unwrap().iter().map(|o| o.as_str().unwrap()).collect();
        let t = tally.entry(series.into()).or_default();
        t.n += 1;
        store.forget_rankings();
        let ours = run(&store, e["query"].as_str().unwrap(), &options);
        let theirs: Option<Value> = serde_json::from_slice(&std::fs::read(dir.join(file)).unwrap()).ok();
        match (ours, theirs) {
            (Ok(a), Some(b)) => {
                // Une recherche entière à chaque fois : la reprise se mesure à part (`--bench-next`).
                let ours = median_of(5, || { store.forget_rankings(); let t = Instant::now(); let _ = run(&store, e["query"].as_str().unwrap(), &options); t.elapsed() });
                if std::env::var_os("FOUINE_TIMES").is_some() { println!("{file} {ours:.1}"); }
                times.push((ours, b["elapsed_ms"].as_f64().unwrap()));
                let d = differences(&a, &b);
                if d.is_empty() { t.same += 1; } else { println!("{file}: {}", d.join(" ; ")); }
            }
            (Err(_), None) => t.same += 1,
            (a, b) => println!("{file}: réponse {} ici, {} là-bas", a.is_ok(), b.is_some()),
        }
    }
    for (s, t) in &tally { println!("{s:24} {}/{} identiques", t.same, t.n); }
    let sum = |f: fn(&(f64, f64)) -> f64| { let mut v: Vec<f64> = times.iter().map(f).collect(); v.sort_by(f64::total_cmp); v };
    for (who, v) in [("rust", sum(|t| t.0)), ("swift", sum(|t| t.1))] { if !v.is_empty() { spread(who, &v); } }
}

/// Le schéma 10 du Swift au schéma courant : le vocabulaire trigramme reprend ses mots dans le même
/// ordre, leur longueur dans le rowid ; les tables et colonnes que le Rust a ajoutées se créent
/// vides, d'après un index neuf.
fn convert(copy: &Path) {
    let fresh = copy.with_extension("neuf.db");
    drop(Store::open(&fresh).unwrap());
    let c = rusqlite::Connection::open(copy).unwrap();
    c.execute_batch(&format!("ATTACH '{}' AS neuf", fresh.display())).unwrap();
    let missing: Vec<String> = c.prepare("SELECT sql FROM neuf.sqlite_master WHERE sql IS NOT NULL AND name NOT LIKE 'sqlite_%'
            AND name NOT IN (SELECT name FROM main.sqlite_master) AND sql NOT LIKE 'CREATE VIRTUAL%'").unwrap()
        .query_map([], |r| r.get(0)).unwrap().collect::<Result<_, _>>().unwrap();
    let version: String = c.query_row("SELECT v FROM neuf.meta WHERE k = 'schema_version'", [], |r| r.get(0)).unwrap();
    c.execute_batch("DETACH neuf; BEGIN;
        CREATE TEMP TABLE vocab_v10 AS SELECT id, c0 FROM vocab_tri_content;
        DROP TABLE vocab_tri;
        CREATE VIRTUAL TABLE vocab_tri USING fts5(term, tokenize = 'trigram');
        INSERT INTO vocab_tri(rowid, term) SELECT id * 64 + min(length(c0), 63), c0 FROM temp.vocab_v10 ORDER BY id;
        DROP TABLE temp.vocab_v10;
        INSERT INTO vocab_tri(vocab_tri) VALUES('optimize');
        ALTER TABLE roots ADD COLUMN ignore_rules TEXT;
        ALTER TABLE volumes DROP COLUMN fsevent_id;").unwrap();
    for sql in missing { c.execute_batch(&sql).unwrap(); }
    c.execute("UPDATE meta SET v = ? WHERE k = 'schema_version'", [version]).unwrap();
    c.execute_batch("COMMIT").unwrap();
    for suffix in ["neuf.db", "neuf.db-wal", "neuf.db-shm", "neuf.lock"] { let _ = std::fs::remove_file(copy.with_extension(suffix)); }
}

#[derive(Default)]
struct Tally { n: usize, same: usize }

/// Trié.
fn spread(who: &str, v: &[f64]) {
    let p95 = v[(v.len() * 95).div_ceil(100) - 1];
    println!("{who:6} médiane {:.1} ms, p95 {p95:.1} ms, pire {:.1} ms, total {:.0} ms", v[v.len() / 2], v[v.len() - 1], v.iter().sum::<f64>());
}

fn median_of(n: usize, mut f: impl FnMut() -> std::time::Duration) -> f64 {
    let mut v: Vec<f64> = (0..n).map(|_| f().as_secs_f64() * 1000.0).collect();
    v.sort_by(f64::total_cmp);
    v[n / 2]
}

fn run(store: &Store, input: &str, options: &[&str]) -> Result<Value, fouine_core::FouineError> {
    let mut q = parser::query(input)?;
    (q.limit, q.snippet_words) = (10, fouine_core::query::AGENT_SNIPPET_WORDS);
    q.bilingual = std::env::var_os("FOUINE_BILINGUAL").is_some();
    let mut o = DigestOptions::default();
    let mut it = options.iter();
    while let Some(opt) = it.next() {
        match *opt {
            "--limit" => q.limit = it.next().unwrap().parse().unwrap(),
            "--offset" => q.offset = it.next().unwrap().parse().unwrap(),
            "--facet" => o.facet = FacetKey::from_name(it.next().unwrap()),
            "--fuzzy" => q.fuzzy = match *it.next().unwrap() { "on" => FuzzyMode::On, "off" => FuzzyMode::Off, _ => FuzzyMode::Auto },
            "--fuzzy-scope" => q.fuzzy_scope = if *it.next().unwrap() == "all" { FuzzyScope::All } else { FuzzyScope::OcrOnly },
            "--no-proximity" => q.ranking_boosts = false,
            "--no-morphology" => q.morphology = false,
            "--no-diversity" => q.diversify_documents = false,
            "--no-typed-form" => q.typed_form_boost = false,
            "--no-quorum" => q.quorum = false,
            "--no-demote-toc" => q.demote_table_of_contents = false,
            o => panic!("option inconnue {o}"),
        }
    }
    Ok(store.digest(&q, &explain::words_of(input), o)?.json())
}

/// Ce qui diffère, nommé mais jamais cité.
fn differences(a: &Value, b: &Value) -> Vec<String> {
    let mut out = Vec::new();
    for k in ["total_pages", "total_docs", "totals_approximate", "quorum", "fuzzy_fallback", "fuzzy_expanded", "next_offset", "name_matches", "note"] {
        if a[k] != b[k] { out.push(if a[k].is_string() || b[k].is_string() { k.to_string() } else { format!("{k} {} / {}", a[k], b[k]) }); }
    }
    // Les scans s'appellent `ocr` partout (décision 2), `ocr_accurate` dans le Swift.
    let facets = |v: &Value| serde_json::from_value::<BTreeMap<String, BTreeMap<String, i64>>>(v["facets"].clone()).ok()
        .map(|f| f.into_iter().map(|(k, m)| (k, m.into_iter().map(|(v, n)| (if v == "ocr_accurate" { "ocr".into() } else { v }, n)).collect())).collect::<BTreeMap<_, BTreeMap<_, _>>>());
    if facets(a) != facets(b) { out.push("facettes".into()); }
    let hits = |v: &Value| v["hits"].as_array().unwrap().clone();
    let (a, b) = (hits(a), hits(b));
    let key = |h: &Value| (h["doc_id"].as_i64(), h["page"].as_i64());
    let (ka, kb): (Vec<_>, Vec<_>) = (a.iter().map(key).collect(), b.iter().map(key).collect());
    if ka != kb {
        let common = ka.iter().filter(|k| kb.contains(k)).count();
        let first = ka.iter().zip(&kb).position(|(x, y)| x != y).unwrap_or(ka.len().min(kb.len()));
        out.push(format!("ordre : {common}/{} pages communes, premier écart au rang {}", kb.len(), first + 1));
    }
    for k in ["snippet", "relevance_pct", "why", "source", "slide", "embedded_image", "time_seconds", "fuzzy_distance"] {
        let n = a.iter().filter(|x| b.iter().any(|y| key(x) == key(y) && x[k] != y[k])).count();
        if n > 0 { out.push(format!("{k} : {n}")); }
    }
    out
}

fn bench(store: &Store, file: &str, next: bool) {
    let counts = std::env::var_os("FOUINE_COUNTS").is_some();
    let text = std::fs::read_to_string(file).unwrap();
    let mut times = Vec::new();
    for q in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        let mut best = f64::INFINITY;
        for _ in 0..8 {
            store.forget_rankings();
            if next { run(store, q, &["--limit", "50"]).unwrap(); }
            let t = Instant::now();
            run(store, q, if next { &["--limit", "50", "--offset", "50"] } else { &["--limit", "50"] }).unwrap();
            if counts {
                let mut parsed = parser::query(q).unwrap();
                (parsed.limit, parsed.bilingual) = (50, std::env::var_os("FOUINE_BILINGUAL").is_some());
                let found = store.search(&parsed).unwrap();
                store.counts(found.widened.as_deref().unwrap_or(&parsed), &FacetKey::ALL).unwrap();
            }
            best = best.min(t.elapsed().as_secs_f64() * 1000.0);
        }
        println!("{best:8.1} ms  {q}");
        times.push(best);
    }
    times.sort_by(f64::total_cmp);
    spread("rust", &times);
}
