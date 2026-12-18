//! `TextEncodingTests.swift` : encodages des textes, suites sans blanc, cibles des liens.
//!
//! L'attribut macOS `com.apple.TextEncoding` n'existe pas ici : le MacRoman se reconnaît à ses
//! octets, et c'est l'annonce d'un document (`charset=`) qui tient le rôle de l'attribut.
use super::*;
use crate::{decode::{decode, longest_run}, html::to_text};
use encoding_rs::{MACINTOSH, WINDOWS_1252};
use fouine_core::FouineError;

fn latin1(s: &str) -> Vec<u8> { s.chars().map(|c| u8::try_from(u32::from(c)).unwrap()).collect() }

#[test]
fn les_octets_windows_1252_se_lisent_exactement() {
    let mut bytes = b"Prix : 12 ".to_vec();
    bytes.extend([0x80, 0x20, 0x97, 0x20, b'l', 0x92, 0x9C]);
    bytes.extend(b"uvre");
    assert_eq!(decode(&bytes, None).unwrap(), "Prix : 12 € — l’œuvre");
}

#[test]
fn les_guillemets_windows_ne_deviennent_pas_des_commandes() {
    let mut bytes = b"Une phrase ordinaire ".to_vec();
    bytes.push(0x93);
    bytes.extend(latin1("citée"));
    bytes.push(0x94);
    assert_eq!(decode(&bytes, None).unwrap(), "Une phrase ordinaire “citée”");
}

#[test]
fn un_latin1_pur_ressort_a_l_identique() {
    let original = "Été 1998 : « cinétique », à 25 °C - ½ litre, ÿ, ß";
    let data = latin1(original);
    assert!(!data.iter().any(|b| (0x80..=0x9F).contains(b)));
    assert_eq!(decode(&data, None).unwrap(), original);
}

#[test]
fn le_macroman_se_reconnait_sans_attribut() {
    // Le Swift avait besoin de l'attribut de TextEdit ; ici les octets suffisent.
    let original = "Café crème — naïveté, œuvre";
    let (data, _, lossy) = MACINTOSH.encode(original);
    assert!(!lossy);
    assert_eq!(decode(&data, None).unwrap(), original);
    let d = tmp();
    assert_eq!(joined(&read(&write(d.path(), "note.txt", &data)).unwrap()), original);
}

#[test]
fn un_encodage_annonce_inconnu_est_ignore() {
    let data = MACINTOSH.encode("Café crème — naïveté, œuvre").0;
    assert_eq!(decode(&data, Some("x-inexistant")), decode(&data, None));
}

#[test]
fn une_annonce_fausse_retombe_sur_la_chaine() {
    let original = "Été à 25 °C";
    assert_eq!(decode(&latin1(original), Some("utf-8")).unwrap(), original);
    // Une annonce juste départage ce que les octets seuls laissent ouvert.
    assert_eq!(decode(&WINDOWS_1252.encode("Tête-à-tête").0, Some("windows-1252")).unwrap(), "Tête-à-tête");
}

#[test]
fn les_sous_titres_passent_par_le_meme_decodage() {
    let srt = MACINTOSH.encode("1\n00:00:01,000 --> 00:00:02,000\nCafé crème — naïveté\n").0;
    let d = tmp();
    assert!(joined(&read(&write(d.path(), "film.srt", &srt)).unwrap()).contains("Café crème — naïveté"));
}

#[test]
fn une_suite_de_2000_caracteres_est_refusee_par_son_nom() {
    let d = tmp();
    assert_eq!(read(&write(d.path(), "export.json", "A".repeat(2_000).as_bytes())),
               Err(FouineError::Skipped("no readable text: 2000-character run without a space — data dump?".into())));
}

#[test]
fn une_suite_de_1999_caracteres_passe() {
    let d = tmp();
    assert!(!read(&write(d.path(), "presque.txt", format!("début {} fin", "b".repeat(1_999)).as_bytes())).unwrap().pages.is_empty());
}

#[test]
fn les_sources_gardent_leur_regle_du_minifie() {
    let d = tmp();
    assert_eq!(read(&write(d.path(), "paquet.js", format!("var x={};", "a".repeat(4_000)).as_bytes())),
               Err(FouineError::Skipped("minified source".into())));
}

#[test]
fn la_plus_longue_suite_se_mesure() {
    assert_eq!(longest_run(""), 0);
    assert_eq!(longest_run("ab cde\tf\ngh"), 3);
    assert_eq!(longest_run("x\u{A0}yy"), 2);
}

#[test]
fn une_image_incorporee_n_est_pas_un_vidage() {
    let d = tmp();
    let blob = "iVBORw0KGgoAAAANSUhEUg".repeat(500);
    let md = format!("# Compte rendu\n\nLe reacteur a piston a tourne trois heures.\n\n![courbe](data:image/png;base64,{blob})\n\nFin.\n");
    assert!(joined(&read(&write(d.path(), "reunion.md", md.as_bytes())).unwrap()).contains("reacteur"));
    assert_eq!(longest_run(&format!("avant data:image/png;base64,{blob} apres")), 5);
}

#[test]
fn un_json_compacte_se_lit_quelle_que_soit_sa_ligne() {
    let rows = (0..600).map(|i| format!("{{\"id\":{i},\"sku\":\"REF-{i}-XY\",\"etat\":\"livre\"}}")).collect::<Vec<_>>().join(",");
    let text = format!("{{\"commandes\":[{rows}]}}");
    assert!(!text.contains(' ') && longest_run(&text) > 2_000);
    let d = tmp();
    assert!(joined(&read(&write(d.path(), "commandes.json", text.as_bytes())).unwrap()).contains("REF-42-XY"));
}

#[test]
fn une_colonne_de_base64_reste_refusee() {
    let d = tmp();
    let blob = "QUJDREVGR0hJSktMTU5PUFFSU1RVVldYWVo=".repeat(400);
    assert_eq!(read(&write(d.path(), "sauvegarde.txt", format!("SAUVEGARDE\n{blob}\n").as_bytes())),
               Err(FouineError::Skipped(format!("no readable text: {}-character run without a space — data dump?", blob.len()))));
}

#[test]
fn la_sonde_json_a_un_plafond() {
    // Au-delà de 4 Mo, un JSON valide d'une seule suite reste un vidage.
    let d = tmp();
    let big = format!("[{}1]", "1,".repeat(3_000_000));
    assert!(big.len() > 4 << 20);
    assert!(matches!(read(&write(d.path(), "gros.json", big.as_bytes())), Err(FouineError::Skipped(m)) if m.starts_with("no readable text")));
}

#[test]
fn les_adresses_cherchables_sont_gardees() {
    assert_eq!(to_text("<p>Voir <a href=\"https://doi.org/10.1000/xyz\">Article</a>.</p>"), "Voir Article (https://doi.org/10.1000/xyz).");
    assert_eq!(to_text("<a href='http://exemple.org/depot'>le dépôt</a>"), "le dépôt (http://exemple.org/depot)");
    assert_eq!(to_text("<a class=x href=mailto:marie@exemple.fr>Écrire</a>"), "Écrire (mailto:marie@exemple.fr)");
    assert_eq!(to_text("<A HREF=\"doi:10.1000/182\">manuel</A>"), "manuel (doi:10.1000/182)");
    assert_eq!(to_text("<a href=\"https://ex.org/?a=1&amp;b=2\">requête</a>"), "requête (https://ex.org/?a=1&b=2)");
}

#[test]
fn les_liens_internes_et_les_scripts_sont_ecartes() {
    for (html, text) in [("<a href=\"#section-2\">plus bas</a>", "plus bas"), ("<a href=\"chapitre2.xhtml#p3\">chapitre 2</a>", "chapitre 2"),
                         ("<a href=\"javascript:void(0)\">ouvrir</a>", "ouvrir"), ("<a data-href=\"https://ex.org\">rien</a>", "rien")] {
        assert_eq!(to_text(html), text);
    }
}

#[test]
fn une_etiquette_egale_a_l_adresse_ne_se_repete_pas() {
    for (html, text) in [("<a href=\"https://exemple.org/\">https://exemple.org/</a>", "https://exemple.org/"),
                         ("<a href=\"https://exemple.org/\">exemple.org</a>", "exemple.org"), ("<a href=\"mailto:a@b.fr\">a@b.fr</a>", "a@b.fr")] {
        assert_eq!(to_text(html), text);
    }
}

#[test]
fn un_lien_vide_donne_son_adresse() {
    assert_eq!(to_text("<p>avant<a href=\"https://ex.org/x\"></a>après</p>"), "avant https://ex.org/x après");
    assert_eq!(to_text("<a href=\"https://ex.org/x\"><img src=\"logo.png\"></a>"), "https://ex.org/x");
}

#[test]
fn les_liens_mal_formes_ne_piegent_pas() {
    assert_eq!(to_text("<a href=\"https://ex.org\">sans fin"), "sans fin (https://ex.org)");
    assert_eq!(to_text("<a href=\"https://a.org\">un<a href=\"https://b.org\">deux</a>"), "un (https://a.org)deux (https://b.org)");
    for html in ["<a href=\"https://ex.org>jamais fermé", "<a href=", "<a =x href>"] { to_text(html); }
    assert_eq!(to_text("<a href=\"https://\">vide</a>"), "vide");
}
