//! `TechnicalFilesTests.swift` : code source, XML, listes de propriétés.
use super::*;
use fouine_core::FouineError;

#[test]
fn une_source_s_indexe_comme_du_texte() {
    let d = tmp();
    for (name, body) in [("mesure.py", "# calcul de la polarimétrie\ndef mesurer():\n    return 42\n"),
                         ("Composant.tsx", "export const Titre = () => <h1>Tensiométrie</h1>;\n"),
                         ("reglages.yaml", "titre: néphélométrie\nvaleur: 3\n"),
                         ("requete.sql", "SELECT sonometrie FROM mesures;\n"),
                         ("script.sh", "#!/bin/sh\necho \"gravimétrie\"\n")] {
        let r = read(&write(d.path(), name, body.as_bytes())).unwrap();
        assert_eq!(r.pages.len(), 1, "{name}");
        assert!(joined(&r).contains(body.lines().next().unwrap()), "{name}");
    }
}

#[test]
fn une_source_minifiee_est_refusee_par_son_nom() {
    let d = tmp();
    assert_eq!(read(&write(d.path(), "bibliotheque.min.js", b"var a=1;\nvar b=2;\n")), Err(FouineError::Skipped("minified source".into())));
    assert_eq!(read(&write(d.path(), "style.MIN.CSS", b"a{}")), Err(FouineError::Skipped("minified source".into())));
    assert!(read(&write(d.path(), "index.js", b"let a = 1;\nlet b = 2;\n")).is_ok());
    assert!(read(&write(d.path(), "vide.js", b"")).is_ok());
}

#[test]
fn une_source_minifiee_est_refusee_par_sa_forme_pas_un_document() {
    let d = tmp();
    assert!(read(&write(d.path(), "paquet.js", format!("var x={};", "a".repeat(4_000)).as_bytes())).is_err());
    // Un journal tient légitimement sur une ligne de mots.
    assert!(read(&write(d.path(), "journal.log", format!("date {}", "bb ".repeat(1_400)).as_bytes())).is_ok());
}

#[test]
fn le_texte_des_noeuds_sans_les_attributs() {
    let d = tmp();
    let xml = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<reglages identifiant=\"ne-doit-pas-entrer\"><titre>Néphélométrie</titre><valeur unite=\"mg\">12</valeur></reglages>";
    let text = joined(&read(&write(d.path(), "configuration.xml", xml.as_bytes())).unwrap());
    assert!(text.contains("Néphélométrie") && text.contains("12"), "{text}");
    assert!(!text.contains("ne-doit-pas-entrer") && !text.contains("Néphélométrie12"), "{text}");
}

#[test]
fn un_xml_mal_forme_se_lit_comme_du_texte() {
    let d = tmp();
    assert!(joined(&read(&write(d.path(), "casse.xml", "<notes><note>Ellipsométrie & mesure</note>".as_bytes())).unwrap()).contains("Ellipsométrie"));
}

#[test]
fn un_svg_sans_texte_est_refuse() {
    let d = tmp();
    assert!(matches!(read(&write(d.path(), "schema.svg", b"<svg xmlns=\"http://www.w3.org/2000/svg\"><path d=\"M0 0\"/></svg>")),
                     Err(FouineError::Skipped(m)) if m.contains("no text")));
    assert!(joined(&read(&write(d.path(), "courbe.svg", "<svg><text>Conductimétrie</text></svg>".as_bytes())).unwrap()).contains("Conductimétrie"));
}

fn plist(entries: &[(&str, plist::Value)], binary: bool) -> Vec<u8> {
    let dict: plist::Dictionary = entries.iter().map(|(k, v)| (k.to_string(), v.clone())).collect();
    let mut out = Vec::new();
    if binary { plist::Value::Dictionary(dict).to_writer_binary(&mut out).unwrap() } else { plist::Value::Dictionary(dict).to_writer_xml(&mut out).unwrap() }
    out
}

#[test]
fn une_liste_de_proprietes_binaire_se_lit_en_cle_valeur() {
    let d = tmp();
    let data = plist(&[("titre", "Sonométrie".into()), ("seuil", 3.into())], true);
    assert!(data.starts_with(b"bplist00"));
    let text = joined(&read(&write(d.path(), "reglages.plist", &data)).unwrap());
    assert!(text.contains("titre : Sonométrie") && text.contains("seuil"), "{text}");
}

#[test]
fn une_liste_de_proprietes_xml_aussi() {
    let d = tmp();
    assert!(joined(&read(&write(d.path(), "reglages-xml.plist", &plist(&[("auteur", "Colorimétrie".into())], false))).unwrap()).contains("Colorimétrie"));
}
