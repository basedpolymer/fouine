//! `CorpusFixturesTests.swift` : le corpus versionné, son manifeste, et ce que chaque fichier rend.
use super::*;
use fouine_core::{ExtractLimits, FouineError};
use serde_json::Value;
use std::collections::BTreeSet;
use unicode_normalization::UnicodeNormalization;

fn dir() -> PathBuf { Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Tests/Fixtures/corpus") }
fn manifest() -> Value { serde_json::from_slice(&std::fs::read(dir().join("manifest.json")).unwrap()).unwrap() }
fn files() -> Vec<Value> { manifest()["files"].as_array().unwrap().clone() }
fn s<'a>(f: &'a Value, k: &str) -> &'a str { f[k].as_str().unwrap_or("") }

/// `foldedForWitness` : sans accents ni casse.
fn fold(t: &str) -> String { t.nfd().filter(|c| !unicode_normalization::char::is_combining_mark(*c)).collect::<String>().to_lowercase() }

/// Les fichiers du dossier ; un paquet (`.pages`, `.rtfd`…) compte pour un.
fn on_disk() -> BTreeSet<String> {
    fn walk(base: &Path, at: &Path, found: &mut BTreeSet<String>) {
        for e in std::fs::read_dir(at).unwrap().flatten() {
            let path = e.path();
            let rel = path.strip_prefix(base).unwrap().to_string_lossy().into_owned();
            let ext = crate::archive::extension(&rel);
            if path.is_dir() && !["rtfd", "pages", "numbers", "key"].contains(&ext.as_str()) { walk(base, &path, found) }
            else if rel != "manifest.json" && rel != "README.md" { found.insert(rel); }
        }
    }
    let mut found = BTreeSet::new();
    walk(&dir(), &dir(), &mut found);
    found
}

/// Le registre par défaut du Swift : ni images ni médias, que des réglages allument.
fn plain() -> crate::ExtractOptions { crate::ExtractOptions::default() }
fn supported() -> BTreeSet<&'static str> { crate::supported_extensions(&plain()) }
fn read(path: &Path) -> Result<fouine_core::Extraction> { read_with(path, &plain()) }

#[test]
fn le_manifeste_et_le_disque_s_accordent() {
    let disk = on_disk();
    let declared: BTreeSet<String> = files().iter().map(|f| s(f, "name").to_string()).collect();
    assert!(disk.difference(&declared).next().is_none(), "absents du manifeste : {:?}", disk.difference(&declared).collect::<Vec<_>>());
    for f in files().iter().filter(|f| !disk.contains(s(f, "name"))) { assert!(!f["requires"].is_null(), "{}", s(f, "name")); }
}

#[test]
fn le_compte_des_fichiers_indexes() {
    let m = manifest();
    let indexable = files().iter().filter(|f| s(f, "kind") != "ignored").count();
    assert_eq!(m["indexed_files"].as_u64(), Some(indexable as u64));
    assert_eq!((m["schema"].as_u64(), s(&m, "generator")), (Some(1), "Tools/make_fixtures.swift"));
}

#[test]
fn le_corpus_reste_petit() {
    let total: u64 = on_disk().iter().map(|n| std::fs::metadata(dir().join(n)).map(|m| m.len()).unwrap_or(0)).sum();
    assert!(total < 2 << 20 && total > 50 << 10, "{total} o");
}

#[test]
fn les_extensions_declarees_sont_celles_des_lecteurs() {
    let known = supported();
    for f in files() {
        assert_eq!(known.contains(s(&f, "ext")), s(&f, "kind") != "ignored", "{}", s(&f, "name"));
    }
}

#[test]
fn le_corpus_couvre_les_lecteurs_sauf_les_trous_connus() {
    let covered: BTreeSet<String> = files().iter().filter(|f| s(f, "kind") != "ignored").map(|f| s(f, "ext").to_string()).collect();
    let mut known: BTreeSet<&str> = ["rtfd", "webarchive", "cbr", "tsv", "ods", "odp", "eml", "srt", "vtt", "ipynb"].into();
    known.extend(crate::plain::SOURCES);
    known.extend(["xml", "xsd", "xsl", "xslt", "svg", "plist"]);
    // Autres trous du Rust, sans fixture dans le corpus du Swift non plus.
    known.extend(["markdown", "mkd", "mdx", "djv", "cb7", "msg", "eml"]);
    let missing: Vec<_> = supported().into_iter().filter(|e| !covered.contains(*e) && !known.contains(e)).collect();
    assert!(missing.is_empty(), "sans fixture : {missing:?}");
}

#[test]
fn chaque_fixture_se_lit_comme_le_dit_le_manifeste() {
    let mut checked = 0;
    for f in files().iter().filter(|f| s(f, "state") == "extracted") {
        let (name, path) = (s(f, "name"), dir().join(s(f, "name")));
        if !path.exists() { assert!(!f["requires"].is_null(), "{name}"); continue }
        let r = read(&path).unwrap_or_else(|e| panic!("{name}: {e:?}"));
        if let Some(pages) = f["pages"].as_u64() { assert_eq!(u64::from(r.page_count), pages, "{name}"); }
        let by_page: Vec<(u32, String)> = r.pages.iter().map(|p| (p.page, fold(&p.text))).collect();
        for w in f["witnesses"].as_array().into_iter().flatten() {
            let term = s(w, "term");
            if s(w, "source") != "native" || term.contains([' ', '*', ':', '"', '-']) { continue }
            let (needle, want): (String, Vec<u32>) = (fold(term), w["pages"].as_array().unwrap().iter().map(|p| p.as_u64().unwrap() as u32).collect());
            for page in &want {
                assert!(by_page.iter().any(|(p, b)| p == page && b.contains(&needle)), "{name} p.{page} : « {term} » absent");
            }
            for (page, body) in by_page.iter().filter(|(p, _)| !want.contains(p)) {
                assert!(!body.contains(&needle), "{name} p.{page} : « {term} » ne devrait pas y être");
            }
            checked += 1;
        }
        if s(f, "kind") == "scanned" {
            assert!(r.pages.iter().all(|p| p.text.chars().count() < 100), "{name}");
            assert_eq!(r.ocr_candidates.len() as u64, f["pages"].as_u64().unwrap_or(0), "{name}");
        }
    }
    assert!(checked >= 15, "{checked} témoins");
}

#[test]
fn les_refus_disent_leur_motif() {
    let mut seen = 0;
    for f in files().iter().filter(|f| s(f, "state") == "skipped") {
        let name = s(f, "name");
        match read(&dir().join(name)) {
            Err(FouineError::Skipped(m)) => if let Some(want) = f["err"].as_str() { assert_eq!(m, want, "{name}") },
            other => panic!("{name}: attendu un refus, obtenu {other:?}"),
        }
        seen += 1;
    }
    assert!(seen >= 3);
}

#[test]
fn les_pieges_echouent_avec_le_motif_annonce() {
    let mut seen = 0;
    for f in files().iter().filter(|f| s(f, "state") == "failed") {
        let name = s(f, "name");
        let started = std::time::Instant::now();
        match read(&dir().join(name)) {
            Err(FouineError::Extraction(m)) => if let Some(want) = f["err"].as_str() { assert!(m.contains(want), "{name}: « {m} » sans « {want} »") },
            other => panic!("{name}: attendu un échec, obtenu {other:?}"),
        }
        assert!(started.elapsed().as_secs() < 10, "{name}");
        seen += 1;
    }
    assert!(seen >= 1);
}

#[test]
fn un_doc_se_reconnait_a_ses_premiers_octets() {
    use crate::word::{Shape, shape};
    for (name, want) in [("vrai-word97.doc", Some(Shape::Word97)), ("faux-nom.doc", Some(Shape::Ooxml)),
                         ("rtf-nomme-doc.doc", Some(Shape::Rtf)), ("pieges/balise-reseau.doc", None)] {
        assert_eq!(shape(&dir().join(name), "doc"), want, "{name}");
    }
    assert_eq!(shape(Path::new("/nowhere/x.rtfd"), "rtfd"), Some(Shape::Rtfd));
}

#[test]
fn un_conteneur_mal_nomme_garde_ses_accents() {
    let text: Vec<String> = read(&dir().join("faux-nom.doc")).unwrap().pages.into_iter().map(|p| p.text).collect();
    let text = text.join("\n");
    assert!(text.contains("QUINQUENNAT") && text.contains("éàçûî"), "{text}");
}

#[test]
fn hors_des_lecteurs_aucun_lecteur() {
    for f in files().iter().filter(|f| s(f, "kind") == "ignored") {
        let path = dir().join(s(f, "name"));
        assert!(path.exists());
        assert_eq!(read(&path), Err(FouineError::Unsupported { ext: s(f, "ext").into() }));
    }
}

#[test]
fn trop_gros_est_un_refus() {
    let pdf = files().into_iter().find(|f| s(f, "name").ends_with(".pdf")).unwrap();
    let path = dir().join(s(&pdf, "name"));
    let small = crate::ExtractOptions { limits: ExtractLimits { max_file_bytes: 64, ..Default::default() }, ..plain() };
    assert!(matches!(read_with(&path, &small), Err(FouineError::FileTooLarge { bytes }) if bytes > 64));
    assert!(read(&path).is_ok());
}
