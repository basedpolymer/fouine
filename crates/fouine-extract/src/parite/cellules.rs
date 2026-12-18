//! `SpreadsheetFormatTests.swift` : la valeur affichée d'une cellule.
use crate::sheet::{Formats, Kind, from_code, builtin, decimal};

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

fn shown(f: &Formats, raw: &str, style: Option<usize>) -> Option<String> { f.shown(raw, style) }

#[test]
fn les_trois_cas_de_l_audit() {
    let f = Formats::parse(Some(STYLES.as_bytes()), false);
    assert_eq!(shown(&f, "46027", Some(1)).as_deref(), Some("05/01/2026"));
    assert_eq!(shown(&f, "46086", Some(1)).as_deref(), Some("05/03/2026"));
    assert_eq!(shown(&f, "1512.5", Some(2)).as_deref(), Some("1 512,50"));
    assert_eq!(shown(&f, "775", Some(2)).as_deref(), Some("775,00"));
    for (raw, style) in [("775", Some(0)), ("775", None), ("775", Some(99)), ("Échantillon", Some(1))] { assert_eq!(shown(&f, raw, style), None); }
}

#[test]
fn date_et_heure_ensemble() {
    assert_eq!(shown(&Formats::parse(Some(STYLES.as_bytes()), false), "46027.5", Some(3)).as_deref(), Some("05/01/2026 12:00"));
}

#[test]
fn la_convention_de_1904() {
    assert_eq!(shown(&Formats::parse(Some(STYLES.as_bytes()), true), "44565", Some(1)).as_deref(), Some("05/01/2026"));
}

#[test]
fn les_formats_rendus() {
    assert_eq!(from_code("dd/mm/yyyy"), Some(Kind::DateTime { date: true, hours: false }));
    assert_eq!(from_code("hh:mm"), Some(Kind::DateTime { date: true, hours: true }));
    assert_eq!(from_code("#,##0.00"), Some(Kind::Decimal { places: 2, grouped: true }));
    assert_eq!(from_code("0.000"), Some(Kind::Decimal { places: 3, grouped: false }));
    assert_eq!(from_code("0.00\" m\""), Some(Kind::Decimal { places: 2, grouped: false }));
    for code in ["0.00%", "@", "General"] { assert_eq!(from_code(code), None, "{code}"); }
}

#[test]
fn les_formats_predefinis() {
    assert_eq!(builtin(14), Some(Kind::DateTime { date: true, hours: false }));
    assert_eq!(builtin(4), Some(Kind::Decimal { places: 2, grouped: true }));
    assert_eq!((builtin(0), builtin(9)), (None, None));
}

#[test]
fn un_classeur_sans_styles_ne_rend_rien() {
    assert_eq!(Formats::parse(None, false).shown("46027", Some(1)), None);
}

#[test]
fn les_nombres_decimaux() {
    assert_eq!(decimal(1512.5, 2, true), "1 512,50");
    assert_eq!(decimal(1_234_567.0, 0, true), "1 234 567");
    assert_eq!(decimal(-98.4, 2, false), "-98,40");
    assert_eq!(decimal(775.0, 0, false), "775");
}

#[test]
fn le_calendrier_civil() {
    assert_eq!(crate::date::civil_from_days(0), (1970, 1, 1));
    assert_eq!(crate::date::civil_from_days(19_782), (2024, 2, 29));
}
