//! `PDFTests.swift` : seuil de reconnaissance, budget, PDF abîmé ou verrouillé, fichier intact.
//! L'arrêt entre deux pages est ici celui du processus lecteur (`tests/corpus.rs`) ; le livre du
//! corpus personnel ne se lit pas dans les essais.
use super::*;
use fouine_core::{ExtractLimits, FouineError, PageSource};

fn with_limits(path: &Path, limits: ExtractLimits) -> Result<Extraction> { read_with(path, &crate::ExtractOptions { limits, ..Default::default() }) }
fn marked(n: u32) -> Vec<Vec<String>> { (1..=n).map(|i| [vec![format!("MARQUEUR{i}")], filler(&format!("p{i}"), 4)].concat()).collect() }

#[test]
fn une_page_sous_le_seuil_part_aux_scans() {
    let d = tmp();
    let path = write(d.path(), "mixte.pdf", &pdf(&[filler("PAGEUNE", 4), vec!["ab".into()], filler("PAGETROIS", 4)]));
    let r = read(&path).unwrap();
    assert_eq!((r.page_count, r.pages.iter().map(|p| p.page).collect::<Vec<_>>(), r.ocr_candidates.clone()), (3, vec![1, 3], vec![2]));
    assert!(r.pages[0].text.contains("PAGEUNE") && r.pages[0].source == PageSource::Native);
    assert!(r.pages.iter().all(|p| p.text.trim().chars().count() >= 100));
}

/// Une page de 600 × 800 points : ces lignes en vrai texte, une image grise de `iw` × `ih` points.
fn with_picture(lines: &[String], iw: u32, ih: u32) -> Vec<u8> {
    let text: String = lines.iter().enumerate().map(|(i, l)| format!("BT /F1 9 Tf 20 {} Td ({l}) Tj ET\n", 780 - 12 * i)).collect();
    let content = format!("q {iw} 0 0 {ih} 0 0 cm /I Do Q\n{text}");
    let objects = ["<</Type/Catalog/Pages 2 0 R>>".to_string(), "<</Type/Pages/Kids[3 0 R]/Count 1>>".into(),
                   "<</Type/Page/Parent 2 0 R/MediaBox[0 0 600 800]/Resources<</Font<</F1 5 0 R>>/XObject<</I 6 0 R>>>>/Contents 4 0 R>>".into(),
                   format!("<</Length {}>>stream\n{content}\nendstream", content.len()), "<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>".into(),
                   "<</Type/XObject/Subtype/Image/Width 1/Height 1/ColorSpace/DeviceGray/BitsPerComponent 8/Length 1>>stream\n@\nendstream".into()];
    let (mut out, mut offsets) = (String::from("%PDF-1.4\n"), Vec::new());
    for (i, o) in objects.iter().enumerate() { offsets.push(out.len()); out += &format!("{} 0 obj{o}endobj\n", i + 1); }
    let start = out.len();
    out += &format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1);
    for o in offsets { out += &format!("{o:010} 00000 n \n"); }
    out += &format!("trailer<</Size {}/Root 1 0 R>>\nstartxref\n{start}\n%%EOF\n", objects.len() + 1);
    out.into_bytes()
}

/// Un livre scanné garde souvent en vrai texte son titre courant et la ligne de l'imprimeur : passé le
/// seuil de peu, son corps restait introuvable. Un logo, ou une page vraiment écrite, n'y change rien.
#[test]
fn un_scan_au_titre_courant_ecrit_part_aux_scans() {
    let d = tmp();
    let heading = ["LIVRE17.fm Page 285 Vendredi 6 aout 2004 7:33".to_string(), "Un titre courant assez long pour passer le seuil des cent caracteres, 285".into()];
    let sent = |name: &str, bytes: Vec<u8>| { let r = read(&write(d.path(), name, &bytes)).unwrap(); (r.pages.len(), r.ocr_candidates) };
    assert_eq!(sent("scan.pdf", with_picture(&heading, 600, 800)), (1, vec![1]), "ce qui est écrit reste cherchable en attendant");
    assert_eq!(sent("logo.pdf", with_picture(&heading, 150, 100)), (1, vec![]));
    let written: Vec<String> = (0..6).map(|i| format!("Une page de diapositive {i} avec son image de fond et de vraies phrases.")).collect();
    assert_eq!(sent("fond.pdf", with_picture(&written, 600, 800)), (1, vec![]));
}

#[test]
fn le_seuil_se_regle() {
    let d = tmp();
    let path = write(d.path(), "court.pdf", &pdf(&[vec!["une ligne courte mais présente".into()]]));
    let r = with_limits(&path, ExtractLimits { ocr_threshold_chars: 5, ..Default::default() }).unwrap();
    assert_eq!((r.pages.len(), r.ocr_candidates.len()), (1, 0));
}

#[test]
fn cent_vingt_pages_gardent_chacune_leur_texte() {
    // Le Swift rouvrait le document toutes les cent pages ; PDFium n'en a pas besoin.
    let d = tmp();
    let r = read(&write(d.path(), "long.pdf", &pdf(&marked(120)))).unwrap();
    assert_eq!((r.page_count, r.pages.len()), (120, 120));
    for n in [1, 99, 100, 101, 120] {
        let page = r.pages.iter().find(|p| p.page == n).unwrap();
        assert!(page.text.contains(&format!("MARQUEUR{n}\n")), "page {n} : {}", &page.text[..40]);
    }
}

#[test]
fn la_lecture_s_arrete_quand_le_budget_est_epuise() {
    let d = tmp();
    let r = with_limits(&write(d.path(), "budget.pdf", &pdf(&marked(40))), ExtractLimits { max_text_bytes: 600, ..Default::default() }).unwrap();
    assert_eq!(r.page_count, 40);
    assert!((1..10).contains(&r.pages.len()), "{}", r.pages.len());
    assert_eq!(r.pages.iter().map(|p| p.page).collect::<Vec<_>>(), (1..=r.pages.len() as u32).collect::<Vec<_>>());
    assert!(r.pages.iter().map(|p| p.text.len()).sum::<usize>() <= 600);
    assert!(r.meta.note.as_deref().is_some_and(|n| n.starts_with("text cut at page")));
    // Les pages après la coupe ne partent pas aux scans pour autant.
    assert!(r.ocr_candidates.is_empty());
}

#[test]
fn un_pdf_abime_est_un_echec_nomme() {
    let d = tmp();
    assert!(matches!(read(&write(d.path(), "corrompu.pdf", b"ceci n'est pas un PDF")), Err(FouineError::Extraction(m)) if m.contains("unreadable PDF")));
}

#[test]
fn un_pdf_verrouille_est_refuse_sans_partir_aux_scans() {
    let Some(gs) = crate::tool::find("gs") else { return };
    let d = tmp();
    let open = write(d.path(), "ouvert.pdf", &pdf(&[filler("SECRET", 4)]));
    let locked = d.path().join("verrouille.pdf");
    let ok = std::process::Command::new(gs).args(["-q", "-dNOPAUSE", "-dBATCH", "-dSAFER", "-sDEVICE=pdfwrite", "-sOwnerPassword=master", "-sUserPassword=secret"])
        .arg(format!("-sOutputFile={}", locked.display())).arg(&open).status().unwrap().success();
    assert!(ok);
    assert_eq!(read(&locked), Err(FouineError::Skipped("password-protected PDF".into())));
}

#[test]
fn la_lecture_ne_touche_pas_au_fichier() {
    use std::os::unix::fs::MetadataExt;
    let d = tmp();
    let path = write(d.path(), "intact.pdf", &pdf(&[filler("X", 4)]));
    let before = std::fs::metadata(&path).unwrap();
    read(&path).unwrap();
    let after = std::fs::metadata(&path).unwrap();
    assert_eq!((before.size(), before.mtime(), before.mtime_nsec()), (after.size(), after.mtime(), after.mtime_nsec()));
}

/// Deux colonnes de prose dessinées ligne à ligne en travers, sous un titre qui les traverse : lues
/// colonne par colonne. Le Swift le devait à PDFKit ; PDFium suit l'ordre du document.
#[test]
fn deux_colonnes_dessinees_en_travers() {
    let d = tmp();
    let left: Vec<String> = (0..20).map(|i| format!("gauche{i} la chromatographie sépare tout")).collect();
    let right: Vec<String> = (0..20).map(|i| format!("droite{i} enthalpie et entropie du système étudié")).collect();
    let mut page = vec![(40, 760, "Un titre qui traverse les deux colonnes de cette page imprimée".to_string())];
    for i in 0..20 { page.push((40, 730 - 16 * i, left[i as usize].clone())); page.push((340, 730 - 16 * i, right[i as usize].clone())); }
    let text = read(&write(d.path(), "colonnes.pdf", &placed(&[page]))).unwrap().pages[0].text.clone();
    let at = |w: &str| text.find(w).unwrap_or_else(|| panic!("{w} : {text}"));
    assert!(at("titre") < at("gauche0") && at("gauche0") < at("gauche19") && at("gauche19") < at("droite0") && at("droite0") < at("droite19"), "{text}");
    // Un tableau dessiné ligne à ligne reste lu ligne à ligne : ses cellules ne remplissent pas leur colonne.
    let mut table = vec![];
    for i in 0..20 { table.push((40, 730 - 16 * i, format!("nom{i}"))); table.push((320, 730 - 16 * i, format!("valeur{i} {}", "x".repeat(i as usize % 9)))); }
    let text = read(&write(d.path(), "tableau.pdf", &placed(&[table]))).unwrap().pages[0].text.clone();
    assert!(text.find("nom1").unwrap() < text.find("valeur0").unwrap() || text.find("valeur0").unwrap() < text.find("nom1").unwrap() && text.find("nom1").unwrap() < text.find("valeur1").unwrap(), "{text}");
}
