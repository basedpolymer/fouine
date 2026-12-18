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

/// Un PDF de deux pages en chiffres romains, dont le plan tourne en rond.
fn pdf() -> Vec<u8> {
    let words = "Un texte assez long pour ne pas partir a la reconnaissance, avec des mots ordinaires. ";
    let show = |extra: &str| { let s = format!("BT /F1 8 Tf 20 700 Td ({words}) Tj 0 -12 Td ({words}) Tj 0 -12 Td ({extra}) Tj ET"); format!("<</Length {}>>stream\n{s}\nendstream", s.len()) };
    let page = |content| format!("<</Type/Page/Parent 2 0 R/MediaBox[0 0 612 792]/Contents {content} 0 R/Resources<</Font<</F1 7 0 R>>>>>>");
    let objects = [
        "<</Type/Catalog/Pages 2 0 R/Outlines 8 0 R/PageLabels<</Nums[0<</S/r/St 3>>]>>>>".into(), "<</Type/Pages/Kids[3 0 R 4 0 R]/Count 2>>".into(), page(5), page(6),
        show("https://doi.org/10.1021/JA00001A001"), show("ISBN 978-0-306-40615-7"), "<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>".into(), "<</First 9 0 R/Last 10 0 R/Count 2>>".into(),
        "<</Title(Premier)/Parent 8 0 R/Next 10 0 R/Dest[3 0 R/Fit]>>".into(), "<</Title(Second)/Parent 8 0 R/Next 9 0 R/First 11 0 R/A<</S/GoTo/D[4 0 R/Fit]>>>>".into(), "<</Title(Dedans)/Parent 10 0 R/Dest[4 0 R/Fit]>>".into(),
        "<</Title(Essai)/CreationDate(D:20240305101112)>>".to_string(),
    ];
    let (mut out, mut offsets) = (String::from("%PDF-1.4\n"), Vec::new());
    for (i, o) in objects.iter().enumerate() { offsets.push(out.len()); out.push_str(&format!("{} 0 obj{o}endobj\n", i + 1)); }
    let start = out.len();
    out.push_str(&format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1));
    for o in offsets { out.push_str(&format!("{o:010} 00000 n \n")); }
    out.push_str(&format!("trailer<</Size {}/Root 1 0 R/Info 12 0 R>>\nstartxref\n{start}\n%%EOF\n", objects.len() + 1));
    out.into_bytes()
}

#[test]
fn pdf_plan_etiquettes_et_identifiants() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.pdf");
    std::fs::write(&path, pdf()).unwrap();
    let pool = WorkerPool::new(&reader(), 1, ExtractOptions::default()).unwrap();
    let meta = pool.extract(&path, "pdf", &|| false).unwrap().meta;
    let chapters: Vec<_> = meta.chapters.iter().map(|c| (c.page, c.level, c.title.as_str())).collect();
    assert_eq!(chapters, [(1, 1, "Premier"), (2, 1, "Second"), (2, 2, "Dedans")]);
    assert_eq!(meta.page_labels, [(1, "iii".into()), (2, "iv".into())]);
    assert_eq!((meta.doi.as_deref(), meta.isbn.as_deref(), meta.title.as_deref()), (Some("10.1021/ja00001a001"), Some("9780306406157"), Some("Essai")));
    assert_eq!(meta.doc_date, Some(1_709_640_000.0));
}

/// Trois pages, dont deux préliminaires en chiffres romains (`PageLabelTests.swift`).
fn labelled_pdf(labels: bool) -> Vec<u8> {
    let catalog = if labels { "<< /Type /Catalog /Pages 2 0 R /PageLabels << /Nums [ 0 << /S /r >> 2 << /S /D /St 1 >> ] >> >>" }
                  else { "<< /Type /Catalog /Pages 2 0 R >>" };
    let mut objects = vec![catalog, "<< /Type /Pages /Kids [ 3 0 R 4 0 R 5 0 R ] /Count 3 >>"];
    objects.extend(["<< /Type /Page /Parent 2 0 R /MediaBox [ 0 0 200 200 ] >>"; 3]);
    let (mut out, mut offsets) = (String::from("%PDF-1.4\n"), Vec::new());
    for (i, o) in objects.iter().enumerate() { offsets.push(out.len()); out.push_str(&format!("{} 0 obj\n{o}\nendobj\n", i + 1)); }
    let start = out.len();
    out.push_str(&format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1));
    for o in offsets { out.push_str(&format!("{o:010} 00000 n \n")); }
    out.push_str(&format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{start}\n%%EOF\n", objects.len() + 1));
    out.into_bytes()
}

/// `PageLabelTests.swift` : les numéros imprimés relus à la demande, pour un index qui ne les a
/// pas rangés. Le rang répété ne compte pas ; une page hors du document, un fichier absent ou
/// illisible ne donnent rien.
#[test]
fn numeros_imprimes_a_la_demande() {
    let dir = tempfile::tempdir().unwrap();
    let (with, without) = (dir.path().join("a.pdf"), dir.path().join("b.pdf"));
    std::fs::write(&with, labelled_pdf(true)).unwrap();
    std::fs::write(&without, labelled_pdf(false)).unwrap();
    let pool = WorkerPool::new(&reader(), 1, ExtractOptions::default()).unwrap();
    assert_eq!(pool.page_labels(&with, &[1, 2, 3], &|| false).unwrap(), [(1, "i".into()), (2, "ii".into()), (3, "1".into())]);
    assert_eq!(pool.page_labels(&without, &[1, 2, 3], &|| false).unwrap(), []);
    assert_eq!(pool.page_labels(&with, &[0, 4, 99], &|| false).unwrap(), []);
    assert!(pool.page_labels(&dir.path().join("absent.pdf"), &[1], &|| false).is_err());
}

#[test]
fn l_image_d_une_page() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.pdf");
    // La seconde page, tournée et vide. Mêmes longueurs : la table des positions reste juste.
    let turned = String::from_utf8(pdf()).unwrap().replacen("/Contents 6 0 R", "/Rotate 90     ", 1);
    std::fs::write(&path, turned).unwrap();
    let pool = WorkerPool::new(&reader(), 1, ExtractOptions::default()).unwrap();
    let draw = |page| pool.render(&path, "pdf", page, &|| false);
    let first = draw(1).unwrap();
    assert_eq!((first.width, first.height, first.pixels.len()), (1275, 1650, 1275 * 1650 * 3));
    // Des lettres noires sur du blanc, en haut à gauche, là où le texte est posé.
    let dark = |y0: usize, y1: usize| first.pixels[y0 * 1275 * 3..y1 * 1275 * 3].iter().filter(|p| **p < 100).count();
    assert!(dark(150, 260) > 500 && dark(300, 1650) == 0 && first.pixels[0] == 255);
    let second = draw(2).unwrap();
    assert_eq!((second.width, second.height), (1650, 1275));
    assert!(matches!(draw(3), Err(FouineError::Ocr(_))) && matches!(draw(0), Err(FouineError::Ocr(_))));
}
