//! Le moteur pour de vrai (`VisionEngineTests` du Swift) : une page dont on connaît la place des mots, ses
//! lignes lues, placées depuis le bas à gauche, mot par mot, avec une confiance entre 0 et 1. Modèles dans
//! `FOUINE_MODELS`, sauf sous macOS ; le programme `fouine-ocr` est celui que Cargo vient de bâtir.
use fouine_extract::{ExtractOptions, render};

const SIZE: f64 = 24.0;
/// Une lettre de Courier : six dixièmes de sa taille, toujours.
const LETTER: f64 = 0.6 * SIZE;
/// En points, sur une page de 612 × 792 : en haut à gauche, puis en bas à droite.
const LINES: [(&str, f64, f64); 2] = [("Chromatographie en phase liquide", 50.0, 700.0), ("Enthalpie libre", 350.0, 60.0)];

/// Un PDF d'une page, sans table des objets : PDFium la refait.
fn page() -> String {
    let drawn: String = LINES.iter().map(|(t, x, y)| format!("BT /F {SIZE} Tf {x} {y} Td ({t}) Tj ET\n")).collect();
    format!("%PDF-1.4\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n2 0 obj<</Type/Pages/Kids[3 0 R]/Count 1>>endobj\n\
        3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 612 792]/Contents 4 0 R/Resources<</Font<</F 5 0 R>>>>>>endobj\n\
        4 0 obj<</Length {}>>stream\n{drawn}endstream endobj\n5 0 obj<</Type/Font/Subtype/Type1/BaseFont/Courier>>endobj\n\
        trailer<</Root 1 0 R>>\n%%EOF\n", drawn.len())
}

#[test]
#[cfg_attr(not(target_os = "macos"), ignore = "demande les modèles")]
fn lit_et_place_les_mots() {
    let d = tempfile::tempdir().unwrap();
    let pdf = d.path().join("page.pdf");
    std::fs::write(&pdf, page()).unwrap();
    let raster = render(&pdf, "pdf", 1, &ExtractOptions::default()).unwrap();
    // SAFETY : seul essai de ce fichier, avant tout fil.
    unsafe { std::env::set_var("FOUINE_ENGINES", std::path::Path::new(env!("CARGO_BIN_EXE_fouine-ocr")).parent().unwrap()) };
    for gpu in ["1", "0"] {
        unsafe { std::env::set_var("FOUINE_GPU", gpu) };
        let mut ocr = fouine_engine::Ocr::new(2).unwrap();
        ocr.load(&|| false).unwrap();
        let page = ocr.read(&raster, &["fr-FR".into()], &|| false).unwrap().unwrap();
        for (text, x, y) in LINES {
            let l = page.lines.iter().find(|l| l.text == text).unwrap_or_else(|| panic!("{text} : {:?}", page.lines));
            assert!(l.confidence > 0.3 && l.confidence <= 1.0, "{l:?}");
            assert_eq!(l.words.len(), text.split_whitespace().count(), "{l:?}");
            let mut at = 0;
            for (word, b) in text.split_whitespace().zip(&l.words) {
                // Les deux bords à moins d'une lettre près, et la ligne de base dans la boîte.
                let (left, right) = (x + at as f64 * LETTER, x + (at + word.len()) as f64 * LETTER);
                assert!((b.x * 612.0 - left).abs() < LETTER && ((b.x + b.w) * 612.0 - right).abs() < LETTER, "{word} : {b:?}, attendu {left} à {right}");
                let base = y + SIZE / 4.0;
                assert!(b.y * 792.0 < base && base < (b.y + b.h) * 792.0 && b.h * 792.0 < 2.0 * SIZE, "{word} : {b:?}");
                at += word.len() + 1;
            }
        }
    }
}
