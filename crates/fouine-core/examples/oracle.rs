//! Rejoue les requêtes de la version Swift et compare les réponses, sans rien afficher du
//! contenu : `cargo run --release --example oracle -- <fouine.db> <oracle/> [série]`. Chaque
//! requête se chronomètre encore cinq fois, la médiane est gardée ; `FOUINE_TIMES=1` imprime le
//! temps de chaque fichier. Sans oracle : `-- <fouine.db> --bench <requêtes.txt>`. Une copie
//! de l'index de l'oracle (schéma v10, venu du Mac) : `-- <copie.db> --upgrade` la met au schéma
//! d'aujourd'hui, ici seulement : Fouine, lui, refuse un index d'une autre version.
use fouine_core::query::{digest::DigestOptions, explain, parser};
use fouine_core::{FacetKey, FuzzyMode, FuzzyScope, Store};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;
use std::time::Instant;

/// v10 → v11 sans relire un document : le vocabulaire trigramme reprend ses mots dans le même ordre,
/// leur longueur dans le rowid ; les tables qu'un index du Mac n'avait pas sont copiées d'un index
/// neuf, la colonne FSEvents s'en va.
fn upgrade(path: &Path) {
    let dir = tempfile::tempdir().unwrap();
    drop(Store::open(&dir.path().join("neuf.db")).unwrap());
    let c = rusqlite::Connection::open(path).unwrap();
    c.execute("ATTACH ?1 AS neuf", [dir.path().join("neuf.db").to_str().unwrap()]).unwrap();
    let added: Vec<String> = c.prepare("SELECT sql FROM neuf.sqlite_master WHERE tbl_name IN ('doc_info', 'chapters', 'page_labels') AND sql IS NOT NULL
                                        AND name NOT IN (SELECT name FROM main.sqlite_master) ORDER BY type DESC").unwrap()
        .query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
    let version: String = c.query_row("SELECT v FROM neuf.meta WHERE k = 'schema_version'", [], |r| r.get(0)).unwrap();
    let has = |table: &str, column: &str| -> bool {
        c.query_row("SELECT count(*) > 0 FROM pragma_table_info(?) WHERE name = ?", [table, column], |r| r.get(0)).unwrap()
    };
    let mut sql = String::from("BEGIN;
        CREATE TEMP TABLE vocab_v10 AS SELECT id, c0 FROM vocab_tri_content;
        DROP TABLE vocab_tri;
        CREATE VIRTUAL TABLE vocab_tri USING fts5(term, tokenize = 'trigram');
        INSERT INTO vocab_tri(rowid, term) SELECT id * 64 + min(length(c0), 63), c0 FROM temp.vocab_v10 ORDER BY id;
        DROP TABLE temp.vocab_v10;
        INSERT INTO vocab_tri(vocab_tri) VALUES('optimize');");
    for table in added { sql += &format!("{table};"); }
    if !has("roots", "ignore_rules") { sql += "ALTER TABLE roots ADD COLUMN ignore_rules TEXT;"; }
    if has("volumes", "fsevent_id") { sql += "ALTER TABLE volumes DROP COLUMN fsevent_id;"; }
    sql += &format!("UPDATE meta SET v = '{version}' WHERE k = 'schema_version'; COMMIT;");
    c.execute_batch(&sql).unwrap();
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args[1] == "--upgrade" { return upgrade(Path::new(&args[0])) }
    let store = Store::open_immutable(Path::new(&args[0])).unwrap();
    if args[1] == "--bench" { return bench(&store, &args[2]) }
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
        let ours = run(&store, e["query"].as_str().unwrap(), &options);
        let theirs: Option<Value> = serde_json::from_slice(&std::fs::read(dir.join(file)).unwrap()).ok();
        match (ours, theirs) {
            (Ok(a), Some(b)) => {
                let ours = median_of(5, || { let t = Instant::now(); let _ = run(&store, e["query"].as_str().unwrap(), &options); t.elapsed() });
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

fn bench(store: &Store, file: &str) {
    let text = std::fs::read_to_string(file).unwrap();
    let mut times = Vec::new();
    for q in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        let mut best = f64::INFINITY;
        for _ in 0..8 {
            let t = Instant::now();
            run(store, q, &["--limit", "50"]).unwrap();
            best = best.min(t.elapsed().as_secs_f64() * 1000.0);
        }
        println!("{best:8.1} ms  {q}");
        times.push(best);
    }
    times.sort_by(f64::total_cmp);
    spread("rust", &times);
}
