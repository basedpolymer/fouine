//! `DesignFormatsTests.swift` : Illustrator, Sketch, Figma, InDesign.
use super::*;
use fouine_core::FouineError;

const NO_PDF: &str = "ai: no PDF layer — save with “Create PDF Compatible File”";
const NO_DOCUMENT: &str = "sketch: no document.json — not a Sketch file";
const FIG: &str = "fig: no text layer readable — export the frames as PDF or SVG";
const INDD: &str = "indd: no readable text — export as PDF or IDML";

/// `ImageFixture.pngData` : un PNG gris de cette taille.
pub fn png_image(width: u32, height: u32) -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    image::GrayImage::from_pixel(width, height, image::Luma([200])).write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

fn images(on: bool) -> crate::ExtractOptions { crate::ExtractOptions { images: on, ..Default::default() } }

#[test]
fn illustrator_a_couche_pdf() {
    let d = tmp();
    let lines: Vec<String> = std::iter::once("Plan de travail 1 chromatographie".to_string()).chain(filler("AI", 8)).collect();
    let r = read(&write(d.path(), "dessin.ai", &pdf(&[lines]))).unwrap();
    assert_eq!(r.page_count, 1);
    assert!(r.pages[0].text.contains("chromatographie"), "{}", r.pages[0].text);
}

#[test]
fn illustrator_derriere_un_preambule_postscript() {
    let d = tmp();
    let lines: Vec<String> = std::iter::once("Calque enthalpie de sublimation".to_string()).chain(filler("PS", 8)).collect();
    let mut data = b"%!PS-Adobe-3.0\n%%Creator: Adobe Illustrator\n".to_vec();
    data.extend(pdf(&[lines]));
    let url = write(d.path(), "ancien.ai", &data);
    // Le PDF est trouvé, et pas au début.
    assert!(crate::design::inner_pdf(&url, "ai").unwrap().is_some_and(|inner| inner.starts_with(b"%PDF-")));
    let r = read(&url).unwrap();
    assert_eq!(r.page_count, 1);
    assert!(r.pages[0].text.contains("enthalpie"), "{}", r.pages[0].text);
}

#[test]
fn illustrator_sans_couche_pdf_refuse_par_son_nom() {
    let d = tmp();
    let mut data = b"%!PS-Adobe-2.0 EPSF-1.2\n%%BoundingBox: 0 0 100 100\n".to_vec();
    data.extend([0x20; 4_096]);
    assert_eq!(read(&write(d.path(), "vieux.ai", &data)), Err(FouineError::Skipped(NO_PDF.into())));
}

fn sketch(d: &Path, name: &str, with_preview: bool) -> PathBuf {
    let document = r#"{"_class":"document","do_objectID":"D1","name":"Maquette",
 "pages":[{"_class":"MSJSONFileReference","_ref":"pages/A"},
          {"_class":"MSJSONFileReference","_ref":"pages/B"}]}"#;
    let a = r#"{"_class":"page","do_objectID":"A","name":"Accueil","layers":[
  {"_class":"artboard","name":"Ecran de connexion","layers":[
    {"_class":"text","name":"titre",
     "attributedString":{"_class":"attributedString",
                         "string":"Bienvenue sur Fouine"}},
    {"_class":"group","layers":[
      {"_class":"text","name":"sous-titre",
       "attributedString":{"_class":"attributedString",
                           "string":"chromatographie sur colonne"}}]}]}]}"#;
    let b = r#"{"_class":"page","do_objectID":"B","name":"Reglages","layers":[
  {"_class":"symbolMaster","name":"Bouton principal","layers":[
    {"_class":"text","name":"etiquette",
     "attributedString":{"_class":"attributedString",
                         "string":"Enregistrer les preferences"}}]}]}"#;
    let preview = png_image(320, 240);
    let mut entries: Vec<(&str, &[u8])> = vec![("document.json", document.as_bytes()), ("pages/A.json", a.as_bytes()),
                                              ("pages/B.json", b.as_bytes()), ("meta.json", br#"{"app":"com.bohemiancoding.sketch3"}"#)];
    if with_preview { entries.push(("previews/preview.png", &preview)); }
    zip(d, name, &entries)
}

#[test]
fn sketch_pages_dans_l_ordre_du_document() {
    let d = tmp();
    let r = read_with(&sketch(d.path(), "maquette.sketch", false), &images(true)).unwrap();
    assert_eq!((r.page_count, r.ocr_candidates.clone()), (2, vec![]));
    assert_eq!(r.meta.title.as_deref(), Some("Maquette"));
    let page = |n| r.pages.iter().find(|p| p.page == n).unwrap().text.clone();
    assert_eq!(page(1), "Accueil\nEcran de connexion\nBienvenue sur Fouine\nchromatographie sur colonne");
    assert!(page(2).contains("Bouton principal") && page(2).contains("Enregistrer les preferences"), "{}", page(2));
    assert!(!page(1).contains("Enregistrer"));
}

#[test]
fn l_apercu_sketch_seulement_avec_les_images() {
    let d = tmp();
    let url = sketch(d.path(), "avec-apercu.sketch", true);
    let off = read_with(&url, &images(false)).unwrap();
    assert_eq!((off.page_count, off.ocr_candidates), (2, vec![]));
    let on = read_with(&url, &images(true)).unwrap();
    assert_eq!((on.page_count, on.ocr_candidates), (3, vec![3]));
}

#[test]
fn archive_sans_document_json_refusee_par_son_nom() {
    let d = tmp();
    assert_eq!(read(&zip(d.path(), "faux.sketch", &[("lisezmoi.txt", b"rien")])), Err(FouineError::Skipped(NO_DOCUMENT.into())));
}

fn fig(d: &Path, name: &str, thumbnail: bool) -> PathBuf {
    let canvas = [0u8; 512];
    let picture = png_image(640, 480);
    let mut entries: Vec<(&str, &[u8])> = vec![("meta.json", br#"{"client_meta":{}}"#), ("canvas.fig", &canvas)];
    if thumbnail { entries.push(("thumbnail.png", &picture)); }
    zip(d, name, &entries)
}

#[test]
fn figma_a_vignette_une_page_a_reconnaitre_avec_le_reglage() {
    let d = tmp();
    let url = fig(d.path(), "maquette.fig", true);
    let on = read_with(&url, &images(true)).unwrap();
    assert!(on.pages.is_empty());
    assert_eq!((on.page_count, on.ocr_candidates), (1, vec![1]));
    assert_eq!(read_with(&url, &images(false)), Err(FouineError::Skipped(FIG.into())));
}

#[test]
fn figma_sans_vignette_ou_ancien_refuse_par_son_nom() {
    let d = tmp();
    assert_eq!(read_with(&fig(d.path(), "ancien.fig", false), &images(true)), Err(FouineError::Skipped(FIG.into())));
    assert_eq!(read_with(&write(d.path(), "kiwi.fig", b"fig-kiwi\x00\x01"), &images(true)), Err(FouineError::Skipped(FIG.into())));
}

fn indd(d: &Path, name: &str, preview: bool) -> PathBuf {
    let mut data = b"Adobe InDesign".to_vec();
    data.extend([0; 4_096]);
    if preview { data.extend(png_image(512, 384)); }
    data.extend([0; 1_024]);
    write(d, name, &data)
}

#[test]
fn indesign_a_apercu_une_page_a_reconnaitre() {
    let d = tmp();
    let r = read_with(&indd(d.path(), "mise-en-page.indd", true), &images(true)).unwrap();
    assert_eq!((r.page_count, r.ocr_candidates), (1, vec![1]));
}

#[test]
fn indesign_sans_apercu_refuse_par_son_nom() {
    let d = tmp();
    assert_eq!(read_with(&indd(d.path(), "texte-seul.indd", false), &images(true)), Err(FouineError::Skipped(INDD.into())));
}

#[test]
fn une_signature_au_hasard_n_est_pas_un_apercu() {
    let d = tmp();
    let mut data = b"Adobe InDesign".to_vec();
    data.extend([0xFF, 0xD8, 0xFF]);
    data.extend([0x37; 8_192]);
    assert!(read_with(&write(d.path(), "hasard.indd", &data), &images(true)).is_err());
}

#[test]
fn les_formats_de_dessin_sont_toujours_lus_et_parcourus() {
    let known = crate::supported_extensions(&images(false));
    for ext in ["ai", "sketch", "fig", "indd"] { assert!(known.contains(ext), "{ext}"); }
    // Leurs refus sont des refus, pas des échecs : l'essai de chaque cas le vérifie au type près.
}
