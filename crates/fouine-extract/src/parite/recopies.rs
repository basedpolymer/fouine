//! `MaterializedTextTests.swift` : les fichiers que Fouine écrit pour les notes d'autres applications.
//! Les champs et images d'une carte (`MaterializedText.Page.fields/images`) ne servaient qu'à l'aperçu
//! de l'application macOS : sans objet ici. Le texte indexé, lui, est le même.
use super::*;
use crate::copied;

const HEADER: &str = "<!-- fouine-source: anki -->\n";

fn extract(text: &str, name: &str) -> Extraction {
    let d = tmp();
    read(&write(d.path(), name, text.as_bytes())).unwrap()
}
fn texts(e: &Extraction) -> Vec<&str> { e.pages.iter().map(|p| p.text.as_str()).collect() }
fn numbers(e: &Extraction) -> Vec<u32> { e.pages.iter().map(|p| p.page).collect() }

#[test]
fn un_paquet_recopie_une_page_par_carte() {
    let r = extract(&format!("{HEADER}Qu'est-ce que l'enthalpie ?\n\u{C}Unité de l'entropie ?\n\nJ/K\n\u{C}Premier principe\n"), "Paquet.md");
    assert_eq!(r.page_count, 3);
    assert_eq!(numbers(&r), [1, 2, 3]);
    assert_eq!(&texts(&r)[..2], ["Qu'est-ce que l'enthalpie ?\n", "Unité de l'entropie ?\n\nJ/K\n"]);
    assert!(!r.pages.iter().any(|p| p.text.contains('\u{C}')));
}

#[test]
fn une_carte_longue_se_coupe_sans_avaler_la_suivante() {
    let long = "polymère réticulé en solution. ".repeat(300);
    let r = extract(&format!("{HEADER}# Paquet\n\n{long}\u{C}suivante\n"), "Paquet.md");
    assert!(r.page_count > 2);
    assert_eq!(r.pages.last().unwrap().text, "suivante\n");
    assert!(r.pages.iter().all(|p| p.text.chars().count() <= 4_000));
}

#[test]
fn un_texte_ordinaire_garde_ses_sauts_de_page() {
    let text = "Network Working Group\n\u{C}Page 2\n\u{C}Page 3\n<!-- fouine-source: anki -->\n";
    let r = extract(text, "rfc.txt");
    assert_eq!(r.page_count, 1);
    assert_eq!(texts(&r), [text]);
}

#[test]
fn les_recopies_degenerees_ne_cassent_rien() {
    assert_eq!(extract(HEADER, "Paquet.md").page_count, 1);
    let bursts = extract(&format!("{HEADER}# P\n{}fin\n", "\u{C}".repeat(50)), "Paquet.md");
    assert_eq!(bursts.page_count, 51);
    assert_eq!(numbers(&bursts), [1, 51], "les pages vides ne s'indexent pas");
    assert_eq!(extract("", "vide.md").page_count, 0);
}

#[test]
fn lignes_de_champ_et_bornes_de_trou_quittent_le_texte() {
    let card = "Quelle base ?\n\n\u{E000}NaOH\u{E001}\n<!-- fouine-field -->\nExtra\nSource : cours.pdf, p. 3\n<!-- fouine-image: p3.png -->\n";
    let r = extract(&format!("{HEADER}{card}\u{C}{}\n", "long. ".repeat(900)), "Paquet.md");
    assert_eq!(r.pages[0].text, "Quelle base ?\n\nNaOH\n\nExtra\nSource : cours.pdf, p. 3\n");
    assert!(r.page_count > 2);
    assert!(!r.pages.iter().any(|p| p.text.contains("fouine-field") || p.text.contains(['\u{E000}', '\u{E001}'])));
}

#[test]
fn les_lignes_d_image_quittent_le_texte() {
    let long = "courbe de titrage. ".repeat(400);
    let text = format!("{HEADER}# Paquet\n\ncarte 1\n<!-- fouine-image: p139.png -->\n\u{C}{long}\n<!-- fouine-image: a.png -->\n<!-- fouine-image: b.svg -->\n\u{C}carte 3\n");
    let r = extract(&text, "Paquet.md");
    assert_eq!(r.pages[0].text, "# Paquet\n\ncarte 1\n");
    assert_eq!(r.pages.last().unwrap().text, "carte 3\n");
    assert!(!r.pages.iter().any(|p| p.text.contains("fouine-image") || p.text.contains(".png")));
    assert!(extract("notes\n<!-- fouine-image: x.png -->\n", "n.md").pages[0].text.contains("x.png"));
    assert_eq!(copied::image_name("<!-- fouine-image: p139.png -->"), Some("p139.png"));
}

#[test]
fn les_lignes_d_en_tete_ne_s_indexent_pas() {
    let note = "<!-- fouine-source: notes -->\r\n<!-- fouine-open: notes://showNote?identifier=A1B2 -->\n# Rendez-vous\n\nchez maître Dupont\n<!-- fouine-open: plus bas, du texte -->\n";
    assert_eq!(texts(&extract(note, "Rendez-vous-A1B2.md")), ["# Rendez-vous\n\nchez maître Dupont\n<!-- fouine-open: plus bas, du texte -->\n"]);
    assert_eq!(copied::body(HEADER), "");
    assert_eq!(copied::body("# sans en-tête\n"), "# sans en-tête\n");
}

#[test]
fn seule_la_premiere_ligne_declare_une_recopie() {
    assert!(copied::is_copied(&format!("{HEADER}# x")));
    assert!(copied::is_copied("  <!-- fouine-source: notes -->"));
    assert!(!copied::is_copied(&format!("# titre\n{HEADER}")));
    assert!(!copied::is_copied("fouine-source: anki"));
    assert!(!copied::is_copied(""));
}
