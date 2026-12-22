//! `SpreadsheetFormatTests.swift` : la valeur affichée d'une cellule.
use crate::sheet::Formats;

/// `xl/styles.xml` tel qu'openpyxl l'écrit : un format personnalisé (164) et deux prédéfinis.
const STYLES: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <numFmts count="1"><numFmt numFmtId="164" formatCode="#,##0.00\ &quot;€&quot;"/></numFmts>
  <cellXfs count="4">
    <xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/>
    <xf numFmtId="14" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/>
    <xf numFmtId="164" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/>
    <xf numFmtId="22" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/>
  </cellXfs>
</styleSheet>"##;

fn shown(f: &Formats, raw: &str, style: Option<usize>) -> String { let mut s = String::new(); f.push(&mut s, raw, style); s }

#[test]
fn les_trois_cas_de_l_audit() {
    let f = Formats::parse(Some(STYLES.as_bytes()), false);
    assert_eq!(shown(&f, "46027", Some(1)), "05/01/2026");
    assert_eq!(shown(&f, "46086", Some(1)), "05/03/2026");
    assert_eq!(shown(&f, "1512.5", Some(2)), "1 512,50 €\u{205F}(1512,5)");
    assert_eq!(shown(&f, "775", Some(2)), "775,00 €");
    for (raw, style) in [("775", Some(0)), ("775", None), ("775", Some(99)), ("Échantillon", Some(1))] { assert_eq!(shown(&f, raw, style), raw); }
}

#[test]
fn date_et_heure_ensemble() {
    assert_eq!(shown(&Formats::parse(Some(STYLES.as_bytes()), false), "46027.5", Some(3)), "05/01/2026 12:00");
}

#[test]
fn la_convention_de_1904() {
    assert_eq!(shown(&Formats::parse(Some(STYLES.as_bytes()), true), "44565", Some(1)), "05/01/2026");
}

#[test]
fn un_classeur_sans_styles_garde_la_valeur() {
    assert_eq!(shown(&Formats::parse(None, false), "46027", Some(1)), "46027");
}

#[test]
fn le_calendrier_civil() {
    assert_eq!(crate::date::civil_from_days(0), (1970, 1, 1));
    assert_eq!(crate::date::civil_from_days(19_782), (2024, 2, 29));
}
