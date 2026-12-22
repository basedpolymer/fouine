//! Le vrai programme, en dessinateur. Demande `FOUINE_PDFIUM`.
use fouine_extract::process::{Failure, Process};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::Duration;

const PATIENCE: Duration = Duration::from_secs(20);
fn lance() -> Process { Process::start(Path::new(env!("CARGO_BIN_EXE_fouine-app")), ["__dessin"]).unwrap() }
fn demande(p: &mut Process, d: Value) -> Result<(Value, Vec<u8>), Failure> { p.ask(&d, &[], PATIENCE, &|| false) }
fn ouvre(p: &mut Process, chemin: &Path) -> Value {
    let ext = chemin.extension().unwrap().to_str().unwrap();
    demande(p, json!({ "Ouvre": { "chemin": std::ffi::OsString::from(chemin), "ext": ext } })).unwrap().0
}

#[test]
fn dessine_puis_refuse_puis_dessine_encore() {
    let bon = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../Tests/Fixtures/corpus/chimie-organique.pdf");
    let dir = tempfile::tempdir().unwrap();
    let faux = dir.path().join("faux.pdf");
    std::fs::write(&faux, b"%PDF-1.7\n1 0 obj << /Type /Catalog >>\nrien").unwrap();
    let mut p = lance();
    assert_eq!(ouvre(&mut p, &bon)["Ouvert"].as_array().unwrap().len(), 4);
    let (r, pixels) = demande(&mut p, json!({ "Page": { "page": 4, "largeur": 300, "texte": true } })).unwrap();
    let r = &r["Page"];
    assert_eq!(pixels.len() as u64, r["largeur"].as_u64().unwrap() * r["hauteur"].as_u64().unwrap() * 4);
    assert!(r["texte"][0].as_str().unwrap().contains("polymere"));
    assert!(demande(&mut p, json!({ "Page": { "page": 99, "largeur": 300, "texte": true } })).unwrap().0["Echec"].is_string());
    assert!(ouvre(&mut p, &faux)["Echec"].is_string());
    assert!(ouvre(&mut p, &bon)["Ouvert"].is_array());
}

/// L'enfant meurt : le parent le sait, et le suivant repart.
#[test]
fn une_chute_se_voit() {
    let mut p = lance();
    std::process::Command::new("kill").args(["-KILL", &p.id().to_string()]).status().unwrap();
    assert!(matches!(demande(&mut p, json!({ "Ouvre": { "chemin": { "Unix": [97] }, "ext": "pdf" } })), Err(Failure::Died(_))));
    assert!(ouvre(&mut lance(), Path::new("/rien.pdf"))["Echec"].is_string());
}

/// Une page recadrée (CropBox décalée) ou tournée : la boîte d'une lettre est là où l'image la montre.
#[test]
fn les_boites_suivent_la_page_recadree_et_tournee() {
    let dir = tempfile::tempdir().unwrap();
    let pdf = |page: &str| {
        let texte = "BT /F1 20 Tf 150 600 Td (polymere) Tj ET";
        format!("%PDF-1.4\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj\n\
                 3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 600 800] {page} /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >> endobj\n\
                 4 0 obj << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> endobj\n\
                 5 0 obj << /Length {} >> stream\n{texte}\nendstream endobj\ntrailer << /Root 1 0 R >>\n%%EOF\n", texte.len())
    };
    let premiere = |page: &str| {
        let chemin = dir.path().join("p.pdf");
        std::fs::write(&chemin, pdf(page)).unwrap();
        let mut p = lance();
        let taille = ouvre(&mut p, &chemin)["Ouvert"][0].clone();
        let (r, _) = demande(&mut p, json!({ "Page": { "page": 1, "largeur": 400, "texte": true } })).unwrap();
        let t = &r["Page"]["texte"];
        assert_eq!(t[0].as_str().unwrap().trim(), "polymere");
        (taille, t[1][0].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect::<Vec<_>>())
    };
    // La page montrée commence à (100, 200) : le « p » posé en (150, 600) est à 50 du bord gauche, et
    // son haut à un peu moins de 700 − 600 du haut.
    let (taille, b) = premiere("/CropBox [100 200 500 700]");
    assert_eq!(taille, json!([400.0, 500.0]));
    assert!((45. ..60.).contains(&b[0]) && (65. ..100.).contains(&b[1]), "{b:?}");
    // Un quart de tour : la ligne descend, le « p » est en haut, à 600 du bord gauche.
    let (taille, b) = premiere("/Rotate 90");
    assert_eq!(taille, json!([800.0, 600.0]));
    assert!((595. ..625.).contains(&b[0]) && (145. ..160.).contains(&b[1]) && b[3] > 5., "{b:?}");
}

/// Une photo passe par le même enfant qu'un PDF : son image, et un texte vide que l'index remplace.
#[test]
fn une_photo_se_dessine_entre_deux_pdf() {
    let bon = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../Tests/Fixtures/corpus/chimie-organique.pdf");
    let dir = tempfile::tempdir().unwrap();
    let photo = dir.path().join("p.bmp");
    // 8 × 4, tout en rouge : l'en-tête d'un BMP, puis bleu, vert, rouge.
    let mut bmp = [&b"BM"[..], &150u32.to_le_bytes(), &[0; 4], &54u32.to_le_bytes(), &40u32.to_le_bytes(), &8u32.to_le_bytes(), &4u32.to_le_bytes(),
                   &1u16.to_le_bytes(), &24u16.to_le_bytes(), &[0; 24]].concat();
    bmp.extend([0, 0, 255].repeat(32));
    std::fs::write(&photo, bmp).unwrap();
    let mut p = lance();
    assert_eq!(ouvre(&mut p, &bon)["Ouvert"].as_array().unwrap().len(), 4);
    assert_eq!(ouvre(&mut p, &photo)["Ouvert"], json!([[8.0, 4.0]]));
    let (r, pixels) = demande(&mut p, json!({ "Page": { "page": 1, "largeur": 4, "texte": true } })).unwrap();
    assert_eq!(r["Page"], json!({ "largeur": 4, "hauteur": 2, "texte": ["", []] }));
    assert_eq!(pixels, [255, 0, 0, 255].repeat(8));
    assert!(demande(&mut p, json!({ "Page": { "page": 2, "largeur": 4, "texte": true } })).unwrap().0["Echec"].is_string());
    assert_eq!(ouvre(&mut p, &bon)["Ouvert"].as_array().unwrap().len(), 4);
}
