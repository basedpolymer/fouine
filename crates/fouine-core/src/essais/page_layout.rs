//! `PageLayoutTests.swift` : ce qu'un numéro de page désigne (diapositive, image incorporée).
use super::*;
use crate::query::place::Place;

fn at(page: u32, ext: &str, text_pages: Option<u32>) -> (Option<u32>, Option<u32>) {
    let p = Place::of(page, ext, text_pages);
    (p.slide, p.embedded_image)
}

#[test]
fn une_diapositive_est_une_diapositive_et_une_image_est_une_image() {
    assert_eq!(at(53, "pptx", Some(53)), (Some(53), None));
    assert_eq!(at(170, "pptx", Some(53)), (None, Some(117)));
}

#[test]
fn seul_un_diaporama_a_des_diapositives() {
    assert_eq!(at(2, "xlsx", Some(4)).0, None);
    assert_eq!(at(6, "xlsx", Some(4)).1, Some(2));
    assert_eq!(at(2, "odp", Some(4)).0, Some(2));
}

#[test]
fn un_pdf_n_a_jamais_ni_diapositive_ni_image_incorporee() {
    assert_eq!(at(233, "pdf", Some(100)), (None, None));
    assert_eq!(at(3, "pptx", None), (None, None));
}

#[test]
fn la_frontiere_se_lit_dans_page_src() {
    let db = db();
    let cours = add_doc(&db, "Users/a/M2SU/cours.pptx", "pptx", "Livres", 1.0, None);
    let livre = add(&db, "Users/a/Livres/manuel.pdf");
    let scanned = |n, t: &str| PageText { page: n, text: t.into(), source: PageSource::Ocr };
    db.replace_pages(cours, &[page(1, "titre du cours"), page(2, "bilan de matiere"), scanned(3, "figure scannee"), scanned(4, "schema scanne")]).unwrap();
    set_pages(&db, livre, &[(1, "chapitre premier")]);
    let counts = db.text_page_counts(&[cours, livre]).unwrap();
    assert_eq!((counts.get(&cours), counts.get(&livre)), (Some(&2), Some(&1)));
    assert_eq!(at(3, "pptx", counts.get(&cours).map(|n| *n as u32)).1, Some(1));
    assert!(db.text_page_counts(&[]).unwrap().is_empty());
}

#[test]
fn un_document_entierement_scanne_n_a_pas_de_frontiere() {
    let db = db();
    let scan = add_doc(&db, "Users/a/Livres/photocopie.pptx", "pptx", "Livres", 1.0, None);
    let scanned = |n, t: &str| PageText { page: n, text: t.into(), source: PageSource::Ocr };
    db.replace_pages(scan, &[scanned(1, "planche une"), scanned(2, "planche deux")]).unwrap();
    assert_eq!(db.text_page_counts(&[scan]).unwrap().get(&scan), None);
}
