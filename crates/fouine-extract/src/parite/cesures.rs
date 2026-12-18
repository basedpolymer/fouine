//! `DehyphenationTests.swift` : les mots coupés en fin de ligne gagnent leur forme entière.
use crate::paginate::{hyphenations, rejoin};

#[test]
fn un_mot_coupe_donne_ses_deux_formes() {
    let text = "Vous pouvez demander à être dispen-\nsé de cet acompte.";
    let joined = rejoin(text);
    assert!(joined.contains("dispensé") && joined.contains("dispen-"), "{joined}");
    assert_eq!(hyphenations(text), 1);
}

#[test]
fn un_mot_compose_garde_ses_deux_formes() {
    let joined = rejoin("un porte-\nmanteau ancien");
    assert!(joined.contains("portemanteau") && joined.contains("porte-\nmanteau") && joined.contains("ancien"), "{joined}");
}

#[test]
fn l_apostrophe_borne_le_mot() {
    let joined = rejoin("le montant de l'en-\nsemble des revenus");
    assert!(joined.contains("ensemble") && !joined.contains("l'ensemble"), "{joined}");
}

#[test]
fn ce_qui_ne_se_recolle_jamais() {
    for text in ["la période 1990-\n1995 fut calme", "la référence A-\nB du dossier", "le mot -\n suite du dialogue",
                 "un tiret --\nvraiment double", "rien à recoller ici"] {
        assert_eq!(rejoin(text), text);
        assert_eq!(hyphenations(text), 0, "{text}");
    }
}

#[test]
fn les_retours_chariot() {
    let joined = rejoin("le prélève-\r\nment mensuel");
    assert!(joined.contains("prélèvement"), "{joined}");
}

#[test]
fn plusieurs_coupures() {
    let text = "le prélève-\nment de l'en-\nsemble des dispen-\nses";
    assert_eq!(hyphenations(text), 3);
    let joined = rejoin(text);
    for word in ["prélèvement", "ensemble", "dispenses"] { assert!(joined.contains(word), "{word} manque : {joined}"); }
}

#[test]
fn mesure_sur_le_pdf_du_corpus() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Tests/Fixtures/corpus/chimie-organique.pdf");
    let text: String = super::read(&path).unwrap().pages.iter().map(|p| p.text.as_str()).collect::<Vec<_>>().join("\n");
    eprintln!("{} caractères, {} recollage(s)", text.chars().count(), hyphenations(&text));
}
