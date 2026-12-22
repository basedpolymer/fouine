//! La recette sur un vrai index, sur demande : `FOUINE_TEST_DB` désigne une COPIE d'un index
//! peuplé (`CorpusSearchTests.swift`, `SearchPerformanceTests.swift`). Sans elle, chaque essai
//! passe sans rien faire. Les temps ne se jugent qu'en release :
//! `FOUINE_TEST_DB=/tmp/copie.db cargo test --release -p fouine-cli --test recette -- --nocapture`.
//! T1 et T2 citaient des livres d'un corpus personnel (`paths.json`) : sans objet ici.
use serde_json::Value;
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::process::{Command, Output};

fn database() -> Option<PathBuf> {
    let db = PathBuf::from(std::env::var_os("FOUINE_TEST_DB")?);
    assert!(db.is_file(), "FOUINE_TEST_DB ne désigne pas un fichier : {}", db.display());
    Some(db)
}

fn run(db: &PathBuf, args: &[&str]) -> Output {
    let tmp = tempfile::tempdir().unwrap();
    Command::new(env!("CARGO_BIN_EXE_fouine")).args(args).env("FOUINE_DB", db).env("HOME", tmp.path())
        .env("XDG_RUNTIME_DIR", tmp.path()).env("XDG_CONFIG_HOME", tmp.path()).output().unwrap()
}

fn search(db: &PathBuf, query: &str, extra: &[&str], limit: usize) -> Value {
    let limit = limit.to_string();
    let mut args = vec!["search", "--json", "--limit", &limit];
    args.extend_from_slice(extra);
    args.extend(["--", query]);
    let o = run(db, &args);
    assert!(o.status.success(), "{query}: {}", String::from_utf8_lossy(&o.stderr));
    serde_json::from_slice(&o.stdout).unwrap()
}

fn hits(v: &Value) -> &Vec<Value> { v["hits"].as_array().unwrap() }
fn keys(v: &Value) -> BTreeSet<(i64, i64)> { hits(v).iter().map(|h| (h["doc_id"].as_i64().unwrap(), h["page"].as_i64().unwrap())).collect() }
fn total(v: &Value) -> i64 { v["total_pages"].as_i64().unwrap() }
const OFF: &[&str] = &["--fuzzy", "off"];

#[test]
fn t3_diacritics() {
    let Some(db) = database() else { return };
    let plain = search(&db, "polymere", OFF, 500);
    assert!(total(&plain) > 0);
    assert!(hits(&plain).iter().any(|h| h["snippet"].as_str().unwrap().to_lowercase().contains("polymère")));
    let accented = search(&db, "polymère", OFF, 500);
    assert_eq!((total(&plain), &plain["total_docs"]), (total(&accented), &accented["total_docs"]));
}

#[test]
fn t4_folder_facets_use_the_root_labels() {
    let Some(db) = database() else { return };
    let v = search(&db, "chromatographie", &["--facet", "folder"], 500);
    let buckets = v["facets"]["folder"].as_object().expect("une facette folder");
    assert!(!buckets.is_empty() && !buckets.contains_key("Users"), "{buckets:?}");
}

#[test]
fn t5_exclusion() {
    let Some(db) = database() else { return };
    let v = search(&db, "enthalpie -biologie", OFF, 500);
    assert!(!hits(&v).is_empty());
    assert!(hits(&v).iter().all(|h| !h["snippet"].as_str().unwrap().to_lowercase().contains("biologie")));
    // L'exclusion vaut pour le document entier : aucune autre de ses pages ne porte le mot.
    let ids: BTreeSet<i64> = keys(&v).iter().map(|k| k.0).collect();
    // Ce mot-là : une exclusion ne se traduit pas, « biology » peut y être.
    let mut extra: Vec<String> = OFF.iter().chain(&["--no-bilingual"]).map(|s| s.to_string()).collect();
    for id in &ids { extra.extend(["--in".into(), id.to_string()]); }
    let extra: Vec<&str> = extra.iter().map(String::as_str).collect();
    assert_eq!(total(&search(&db, "biologie", &extra, 500)), 0);
}

#[test]
fn t12_in_document_filter() {
    let Some(db) = database() else { return };
    let broad = search(&db, "chimie", OFF, 500);
    let ids: Vec<i64> = keys(&broad).iter().map(|k| k.0).collect::<BTreeSet<_>>().into_iter().collect();
    if ids.len() < 2 { return }
    let (a, b) = (ids[0].to_string(), ids[1].to_string());
    let one = search(&db, "chimie", &["--fuzzy", "off", "--in", &a], 500);
    assert!(total(&one) > 0 && one["total_docs"] == 1);
    assert!(keys(&one).iter().all(|k| k.0 == ids[0]));
    let two = search(&db, "chimie", &["--fuzzy", "off", "--in", &a, "--in", &b], 500);
    assert!(keys(&two).iter().all(|k| k.0 == ids[0] || k.0 == ids[1]));
    assert!(total(&two) >= total(&one) && two["total_docs"].as_i64().unwrap() <= 2);
}

#[test]
fn raw_fts_goes_to_fts5_untouched() {
    let Some(db) = database() else { return };
    let plain = search(&db, "fichier", OFF, 500);
    let bare = search(&db, "fichier", &["--fuzzy", "off", "--no-morphology"], 500);
    let raw = search(&db, "fichier", &["--fuzzy", "off", "--raw-fts"], 500);
    assert_eq!(total(&raw), total(&bare), "brut = sans morphologie");
    assert!(total(&plain) >= total(&raw) && total(&plain) > 0);
    for expression in ["body:fichier", "^fichier", "fichier + temoin"] {
        let o = run(&db, &["search", expression, "--raw-fts", "--json", "--fuzzy", "off", "--limit", "5"]);
        assert!(o.status.success(), "{expression}: {}", String::from_utf8_lossy(&o.stderr));
    }
    assert_eq!(total(&search(&db, "body:fichier", &["--fuzzy", "off", "--raw-fts"], 500)), total(&raw));
}

/// Sans diversité, sans relecture : l'ordre change, jamais l'ensemble.
#[test]
fn ranking_flags_keep_the_set() {
    let Some(db) = database() else { return };
    let plain = search(&db, "fichier", OFF, 500);
    for flag in ["--no-diversity", "--no-rerank"] {
        let other = search(&db, "fichier", &["--fuzzy", "off", flag], 500);
        assert_eq!((total(&other), &other["total_docs"]), (total(&plain), &plain["total_docs"]), "{flag}");
        if total(&plain) <= 500 { assert_eq!(keys(&other), keys(&plain), "{flag}"); }
    }
}

#[test]
fn t14_fuzzy_auto_stays_bounded_and_on_orders_and_deduplicates() {
    let Some(db) = database() else { return };
    let exact = search(&db, "polymere", OFF, 500);
    assert!(total(&search(&db, "polymere", &[], 500)) <= 2 * total(&exact).max(1));
    let on = search(&db, "polymere", &["--fuzzy", "on", "--fuzzy-scope", "all"], 500);
    let relevance: Vec<i64> = hits(&on).iter().map(|h| h["relevance_pct"].as_i64().unwrap()).collect();
    assert!(relevance.windows(2).all(|w| w[0] >= w[1]), "{relevance:?}");
    assert_eq!(keys(&on).len(), hits(&on).len(), "une page deux fois");
}

#[test]
fn t15_short_terms_are_never_expanded_long_ones_are() {
    let Some(db) = database() else { return };
    let on = ["--fuzzy", "on", "--fuzzy-scope", "all"];
    for term in ["mayer", "gibbs"] {
        let (a, b) = (search(&db, term, OFF, 500), search(&db, term, &on, 500));
        assert_eq!((total(&a), keys(&a)), (total(&b), keys(&b)), "{term}");
        assert!(hits(&b).iter().all(|h| h.get("fuzzy_distance").is_none()));
    }
    let (off, wide) = (search(&db, "enthalpie", OFF, 2000), search(&db, "enthalpie", &on, 2000));
    assert!(total(&wide) > total(&off), "« enthalpie » doit s'étendre");
    let reached = ["enthalpic", "enthalpies", "enthalpique", "enthalpy"].iter()
        .any(|n| !keys(&search(&db, n, OFF, 2000)).is_disjoint(&keys(&wide)));
    assert!(reached, "aucun voisin atteint");
}

#[test]
fn pagination_is_disjoint_and_ends() {
    let Some(db) = database() else { return };
    let first = search(&db, "markovnikov", &["--offset", "0"], 2);
    assert_eq!(hits(&first).len() as i64, total(&first).min(2));
    if total(&first) > 2 {
        assert_eq!(first["next_offset"], 2);
        assert!(keys(&first).is_disjoint(&keys(&search(&db, "markovnikov", &["--offset", "2"], 2))));
        let end = total(&first).to_string();
        assert!(search(&db, "markovnikov", &["--offset", &end], 2).get("next_offset").is_none());
    }
    for bad in ["-1", "abc"] { assert_eq!(run(&db, &["search", "test", "--offset", bad]).status.code(), Some(64), "{bad}"); }
}

#[test]
fn the_name_channel_finds_a_document_by_its_name() {
    let Some(db) = database() else { return };
    let listed: Value = serde_json::from_slice(&run(&db, &["list", "--json", "--limit", "400", "--order", "path"]).stdout).unwrap();
    let probe = listed["documents"].as_array().unwrap().iter().find_map(|d| {
        let stem = std::path::Path::new(d["path"].as_str()?).file_stem()?.to_str()?.to_owned();
        stem.split(|c: char| !c.is_alphanumeric()).find(|w| w.chars().count() >= 6 && w.chars().any(char::is_alphabetic)).map(str::to_owned)
    });
    let Some(word) = probe else { return };
    let v = search(&db, &word, OFF, 5);
    let names = v["name_matches"].as_array().expect("le canal des noms répond");
    assert!(!names.is_empty() && names.len() <= 5);
    let fold = |s: &str| s.to_lowercase();
    for id in names {
        let d = &v["documents"][id.to_string()];
        let path = d["path"].as_str().unwrap();
        // Un volume absent (un index venu d'une autre machine) ne donne que le chemin relatif.
        assert!(path.starts_with('/') || d["unmounted"] == true, "{path}");
        let stem = std::path::Path::new(path).file_stem().unwrap().to_str().unwrap();
        assert!(fold(&fouine_core::text::fold(stem)).contains(&fold(&fouine_core::text::fold(&word))), "le NOM porte le mot");
    }
    let o = run(&db, &["search", &word, "--fuzzy", "off", "--limit", "5"]);
    assert!(String::from_utf8_lossy(&o.stdout).contains("file names that match:"));
}

#[test]
fn english_aliases_and_a_false_filter() {
    let Some(db) = database() else { return };
    let (fr, en) = (search(&db, "pres:5 energie libre", OFF, 20), search(&db, "near:5 energie libre", OFF, 20));
    assert_eq!((total(&fr), hits(&fr)), (total(&en), hits(&en)));
    let status: Value = serde_json::from_slice(&run(&db, &["status", "--json"]).stdout).unwrap();
    if let Some(label) = status["roots"].as_array().and_then(|r| r.first()).and_then(|r| r["label"].as_str()) {
        let (a, b) = (search(&db, &format!("dossier:{label} energie"), OFF, 20), search(&db, &format!("folder:{label} energie"), OFF, 20));
        assert_eq!(total(&a), total(&b));
    }
    let o = run(&db, &["search", "type:pdf azote", "--json"]);
    assert!(o.status.code() == Some(64) && String::from_utf8_lossy(&o.stderr).contains("is not a filter"));
}

#[test]
fn the_fuzzy_fallback_answers_and_says_so() {
    let Some(db) = database() else { return };
    let found = ["Villeurbanx", "thermodynamiqx", "chromatographix", "electrolysx", "polymerisatiox", "fichieqr"].into_iter()
        .filter(|w| total(&search(&db, w, OFF, 1)) == 0)
        .find_map(|w| { let v = search(&db, w, &[], 5); (v["fuzzy_fallback"] == true).then_some((w, v)) });
    let Some((word, v)) = found else { return };
    assert!(total(&v) > 0 && hits(&v).iter().all(|h| h["fuzzy_distance"].as_i64().unwrap_or(0) > 0));
    let text = String::from_utf8(run(&db, &["search", word, "--limit", "5"]).stdout).unwrap();
    assert!(text.contains("No exact match"), "{text}");
    let off = search(&db, word, OFF, 5);
    assert!(off.get("fuzzy_fallback").is_none() && total(&off) == 0);
}

fn median_p95(mut v: Vec<f64>) -> (f64, f64) {
    v.sort_by(f64::total_cmp);
    (v[v.len() / 2], v[((v.len() as f64 * 0.95).ceil() as usize).saturating_sub(1)])
}

/// Cinq passes : une machine chargée par ailleurs gâche une passe, rarement trois.
const PASSES: usize = 5;

/// La médiane des médianes des passes, et celle de leurs p95.
fn over_passes(passes: impl Iterator<Item = Vec<f64>>) -> (f64, f64) {
    let (mut m, mut p): (Vec<f64>, Vec<f64>) = passes.map(median_p95).unzip();
    m.sort_by(f64::total_cmp);
    p.sort_by(f64::total_cmp);
    (m[m.len() / 2], p[p.len() / 2])
}

/// P4 : à chaque passe, chaque forme quatre fois, la première écartée ; la médiane des p95 des
/// passes sous 50 ms hors préfixe. Le temps est celui que la recherche annonce (`elapsed_ms`),
/// sans le lancement du processus.
#[test]
fn p4_search_latency() {
    let Some(db) = database() else { return };
    let status: Value = serde_json::from_slice(&run(&db, &["status", "--json"]).stdout).unwrap();
    let root = status["roots"][0]["label"].as_str().unwrap_or("Livres").to_owned();
    let forms: [(&str, String, &[&str]); 11] = [
        ("terme seul", "chromatographie".into(), &[]), ("terme fréquent", "chimie".into(), &[]),
        ("phrase", "\"règle de Markovnikov\"".into(), &[]), ("phrase courante", "\"énergie libre\"".into(), &[]),
        ("proximité", "pres:10 energie libre gibbs".into(), &[]), ("préfixe", "spectro*".into(), &[]),
        ("ET implicite", "azote reduction".into(), &[]), ("exclusion", "enthalpie -biologie".into(), &[]),
        ("filtre racine", format!("dossier:{root} enthalpie"), &[]), ("filtre ext", "ext:pdf catalyseur".into(), &[]),
        ("facette folder", "chromatographie".into(), &["--facet", "folder"]),
    ];
    let time = |query: &str, extra: &[&str]| -> Vec<f64> {
        let args: Vec<&str> = extra.iter().copied().chain(OFF.iter().copied()).collect();
        (0..4).map(|_| search(&db, query, &args, 50)["elapsed_ms"].as_f64().unwrap()).skip(1).collect()
    };
    // [passe][forme]
    let samples: Vec<Vec<Vec<f64>>> = (0..PASSES).map(|_| forms.iter().map(|(_, q, e)| time(q, e)).collect()).collect();
    for (i, (name, ..)) in forms.iter().enumerate() {
        let (m, p) = over_passes(samples.iter().map(|pass| pass[i].clone()));
        println!("  {name:16} méd {m:.2} ms · p95 {p:.2} ms");
    }
    let (m, p95) = over_passes(samples.iter().map(|pass| {
        pass.iter().zip(&forms).filter(|(_, f)| f.0 != "préfixe").flat_map(|(s, _)| s.iter().copied()).collect()
    }));
    println!("P4 — méd {m:.2} ms, p95 hors préfixe {p95:.2} ms ({PASSES} passes)");
    if !cfg!(debug_assertions) { assert!(p95 < 50.0, "P4 : p95 {p95:.1} ms"); }
}

#[test]
fn p4_default_mode_on_low_yield_queries_and_p8_forced_fuzzy() {
    let Some(db) = database() else { return };
    let (m, p95) = over_passes((0..PASSES).map(|_| ["\"règle de Markovnikov\"", "pres:10 energie libre gibbs", "tellurium markovnikov", "\"énergie de Gibbs\""]
        .iter().flat_map(|q| (0..4).map(|_| search(&db, q, &[], 50)["elapsed_ms"].as_f64().unwrap()).skip(1)).collect()));
    println!("P4 (auto) — méd {m:.2} ms, p95 {p95:.2} ms");
    for term in ["enthalpie", "polymere", "catalyseur", "chromatographie"] {
        let time = |extra: &[&str]| median_p95((0..8).map(|_| search(&db, term, extra, 50)["elapsed_ms"].as_f64().unwrap()).skip(1).collect()).0;
        let (exact, fuzzy) = (time(OFF), time(&["--fuzzy", "on"]));
        println!("  flou forcé — {term:16} exact {exact:.2} ms · flou {fuzzy:.2} ms");
        assert!(fuzzy < 3_000.0, "{term}");
    }
    if !cfg!(debug_assertions) { assert!(p95 < 50.0, "P4 (auto) : p95 {p95:.1} ms"); }
}
