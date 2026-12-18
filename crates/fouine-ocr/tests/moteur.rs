//! Le moteur pour de vrai (`VisionEngineTests` du Swift) : une image dessinée par ffmpeg, ses lignes
//! lues, placées depuis le bas à gauche, mot par mot, avec une confiance entre 0 et 1. Modèles dans
//! `FOUINE_MODELS` ; le programme `fouine-ocr` est celui que Cargo vient de bâtir.
use fouine_extract::{ExtractOptions, render};
use std::process::Command;

#[test]
#[ignore = "demande les modèles"]
fn lit_et_place_les_lignes() {
    let d = tempfile::tempdir().unwrap();
    let image = d.path().join("page.png");
    // En haut à gauche, puis en bas à droite, sur 1200 × 800.
    let draw = "color=c=white:s=1200x800,drawtext=text='Chromatographie liquide':fontsize=56:x=60:y=60,drawtext=text='Enthalpie libre':fontsize=56:x=640:y=680";
    assert!(Command::new("ffmpeg").args(["-v", "error", "-f", "lavfi", "-i", draw, "-frames:v", "1"]).arg(&image).status().unwrap().success());
    let raster = render(&image, "png", 1, &ExtractOptions::default()).unwrap();
    // SAFETY : seul essai de ce fichier, avant tout fil.
    unsafe { std::env::set_var("FOUINE_ENGINES", std::path::Path::new(env!("CARGO_BIN_EXE_fouine-ocr")).parent().unwrap()) };
    for gpu in ["1", "0"] {
        unsafe { std::env::set_var("FOUINE_GPU", gpu) };
        let mut ocr = fouine_engine::Ocr::new(2).unwrap();
        ocr.load(&|| false).unwrap();
        let page = ocr.read(&raster, &|| false).unwrap().unwrap();
        let line = |w: &str| page.lines.iter().find(|l| l.text.contains(w)).unwrap_or_else(|| panic!("{w} : {:?}", page.lines));
        let (top, bottom) = (line("Chromatographie"), line("Enthalpie"));
        // Origine en bas à gauche, comme Vision : la ligne du haut a le plus grand y.
        assert!(top.y > 0.8 && top.x < 0.1 && bottom.y < 0.2 && bottom.x > 0.5, "{top:?} {bottom:?}");
        for l in [top, bottom] {
            assert!(l.confidence > 0.5 && l.confidence <= 1.0, "{l:?}");
            assert_eq!(l.words.len(), l.text.split_whitespace().count(), "{l:?}");
            for w in &l.words { assert!(w.x >= l.x - 0.01 && w.x + w.w <= l.x + l.w + 0.01 && w.y >= l.y - 0.01, "{w:?} hors de {l:?}"); }
        }
    }
}
