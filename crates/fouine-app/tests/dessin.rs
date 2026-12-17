//! Le vrai programme, en dessinateur. Demande `FOUINE_PDFIUM`.
use fouine_extract::process::{Failure, Process};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::Duration;

const PATIENCE: Duration = Duration::from_secs(20);
fn lance() -> Process { Process::start(Path::new(env!("CARGO_BIN_EXE_fouine-app")), ["__dessin"]).unwrap() }
fn demande(p: &mut Process, d: Value) -> Result<(Value, Vec<u8>), Failure> { p.ask(&d, &[], PATIENCE, &|| false) }
fn ouvre(p: &mut Process, chemin: &Path) -> Value { demande(p, json!({ "Ouvre": std::ffi::OsString::from(chemin) })).unwrap().0 }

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
    std::process::Command::new("kill").args(["-SEGV", &p.id().to_string()]).status().unwrap();
    assert!(matches!(demande(&mut p, json!({ "Ouvre": { "Unix": [97] } })), Err(Failure::Died(_))));
    assert!(ouvre(&mut lance(), Path::new("/rien.pdf"))["Echec"].is_string());
}
