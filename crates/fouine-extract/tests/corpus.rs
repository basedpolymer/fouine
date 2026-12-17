//! Le corpus du dépôt, lu par de vrais processus lecteurs, contre son manifeste.
use fouine_core::{Extraction, FouineError, Result};
use fouine_extract::{ExtractOptions, WorkerPool, supported_extensions};
use std::path::{Path, PathBuf};
use unicode_normalization::UnicodeNormalization;

/// L'exemple `lire`, que `cargo test` construit avec les tests, sait être un lecteur.
fn reader() -> PathBuf {
    let exe = std::env::current_exe().unwrap();
    exe.ancestors().map(|d| d.join("examples/lire")).find(|p| p.is_file()).expect("exemple `lire` construit")
}

fn fold(s: &str) -> String {
    let plain: String = s.nfd().filter(|c| !unicode_normalization::char::is_combining_mark(*c)).collect();
    plain.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
}

/// Les pages qui portent le témoin : une phrase entre guillemets, un mot, ou tous les mots.
fn pages_with(out: &Extraction, query: &str, term: &str) -> Vec<u32> {
    let holds = |text: &str| match query.starts_with("pres:") {
        true => {
            let words: Vec<&str> = text.split(' ').collect();
            let (a, b) = term.split_once(' ').unwrap();
            let at = |w: &str| words.iter().enumerate().filter(|x| *x.1 == w).map(|x| x.0).collect::<Vec<_>>();
            at(a).iter().any(|i| at(b).iter().any(|j| i.abs_diff(*j) <= 6))
        }
        false => text.contains(term),
    };
    out.pages.iter().filter(|p| holds(&fold(&p.text))).map(|p| p.page).collect()
}

#[test]
fn le_manifeste_est_tenu() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Tests/Fixtures/corpus");
    let manifest: serde_json::Value = serde_json::from_slice(&std::fs::read(dir.join("manifest.json")).unwrap()).unwrap();
    let options = ExtractOptions::default();
    let known = supported_extensions(&options);
    let pool = WorkerPool::new(&reader(), 4, options).unwrap();
    let mut wrong = Vec::new();
    for f in manifest["files"].as_array().unwrap() {
        let (name, ext, state) = (f["name"].as_str().unwrap(), f["ext"].as_str().unwrap(), f["state"].as_str().unwrap());
        if !known.contains(ext) { continue; }
        let got = pool.extract(&dir.join(name), ext, &|| false);
        let found = match &got { Ok(_) => "extracted", Err(FouineError::Skipped(_)) => "skipped", Err(_) => "failed" };
        if found != state { wrong.push(format!("{name}: {found}, expected {state} ({got:?})")); continue; }
        let Ok(out) = got else { continue };
        if u64::from(out.page_count) != f["pages"].as_u64().unwrap() { wrong.push(format!("{name}: {} pages, expected {}", out.page_count, f["pages"])); }
        for w in f["witnesses"].as_array().into_iter().flatten() {
            let want: Vec<u32> = w["pages"].as_array().unwrap().iter().map(|n| n.as_u64().unwrap() as u32).collect();
            if w["source"] != "native" {
                if want.iter().any(|p| !out.ocr_candidates.contains(p)) { wrong.push(format!("{name}: {want:?} not queued for ocr")); }
                continue;
            }
            let pages = pages_with(&out, w["query"].as_str().unwrap_or(""), &fold(w["term"].as_str().unwrap()));
            if pages != want { wrong.push(format!("{name}: {} on {pages:?}, expected {want:?}", w["term"])); }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join(name);
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

#[test]
fn un_lecteur_bloque_ou_mort_ne_bloque_pas_la_passe() {
    let dir = tempfile::tempdir().unwrap();
    let doc = dir.path().join("a.txt");
    std::fs::write(&doc, "bonjour").unwrap();
    let read = |program: &Path, stop: &(dyn Fn() -> bool + Sync)| -> Result<Extraction> {
        WorkerPool::new(program, 1, ExtractOptions::default()).unwrap().extract(&doc, "txt", stop)
    };
    let dead = read(&script(dir.path(), "mort", "kill -SEGV $$"), &|| false);
    assert_eq!(dead, Err(FouineError::Extraction("the reader died on this document (signal 11)".into())));
    let slow = script(dir.path(), "lent", "sleep 60");
    let start = std::time::Instant::now();
    assert_eq!(read(&slow, &|| start.elapsed().as_millis() > 200), Err(FouineError::Cancelled));
    assert!(start.elapsed().as_secs() < 5);
    assert!(matches!(WorkerPool::new(Path::new("/n/existe/pas"), 1, ExtractOptions::default()), Err(FouineError::Usage(_))));

    // Tombé d'un document précédent : le suivant a droit à un lecteur neuf.
    let pool = WorkerPool::new(&reader(), 1, ExtractOptions::default()).unwrap();
    for _ in 0..3 { assert_eq!(pool.extract(&doc, "txt", &|| false).unwrap().pages[0].text, "bonjour"); }
    assert_eq!(pool.extract(&doc, "xyz", &|| false), Err(FouineError::Unsupported { ext: "xyz".into() }));
}

#[test]
fn echeance() {
    let dir = tempfile::tempdir().unwrap();
    let doc = dir.path().join("a.txt");
    std::fs::write(&doc, "bonjour").unwrap();
    let pool = WorkerPool::new(&script(dir.path(), "lent", "sleep 60"), 1, ExtractOptions::default()).unwrap()
        .with_timeout(std::time::Duration::from_millis(300));
    assert_eq!(pool.extract(&doc, "txt", &|| false), Err(FouineError::Extraction("reading gave up after 0 s".into())));
}
