//! La valeur AFFICHÉE d'une cellule de tableur, à côté de la valeur stockée : 46027 s'affiche
//! « 05/01/2026 », et c'est ce qu'on cherche. Rendu français en dur : l'index ne dépend pas de la machine.
use crate::{date, xml::{self, GO, Node}};
use std::collections::{BTreeMap, HashMap};

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Kind { DateTime { date: bool, hours: bool }, Decimal { places: usize, grouped: bool } }

#[derive(Default)]
pub struct Formats { kinds: Vec<Option<Kind>>, date1904: bool }

impl Formats {
    pub fn parse(styles: Option<&[u8]>, date1904: bool) -> Self {
        let (mut custom, mut kinds, mut inside) = (HashMap::new(), Vec::new(), false);
        let _ = xml::walk(styles.unwrap_or_default(), |n| {
            match n {
                Node::Start("numFmt", e) => if let (Some(id), Some(code)) = (xml::number(e, "numFmtId"), xml::attr(e, "formatCode")) { custom.insert(id, code); },
                Node::Start("cellXfs", _) => inside = true,
                Node::End("cellXfs") => return xml::STOP,
                Node::Start("xf", e) if inside => kinds.push(xml::number(e, "numFmtId").and_then(|id| match custom.get(&id) {
                    Some(code) if !code.is_empty() => from_code(code),
                    _ => builtin(id),
                })),
                _ => {}
            }
            GO
        });
        Self { kinds, date1904 }
    }

    /// Les mêmes formats, rangés autrement par Excel 97 : un numéro par style, un code par numéro.
    pub fn from_styles(styles: &[usize], codes: &BTreeMap<usize, String>, date1904: bool) -> Self {
        let kinds = styles.iter().map(|id| match codes.get(id) { Some(code) if !code.is_empty() => from_code(code), _ => builtin(*id) }).collect();
        Self { kinds, date1904 }
    }

    /// `None` : rien à ajouter à la valeur brute (texte, pourcentage, fraction…).
    pub fn shown(&self, raw: &str, style: Option<usize>) -> Option<String> {
        let kind = (*self.kinds.get(style?)?)?;
        let value: f64 = raw.parse().ok().filter(|v: &f64| v.is_finite())?;
        match kind {
            Kind::Decimal { places, grouped } => Some(decimal(value, places, grouped)),
            Kind::DateTime { date, hours } => date_text(value, date, hours, self.date1904),
        }
    }
}

/// Formats prédéfinis (ECMA-376, § 18.8.30).
pub(crate) fn builtin(id: usize) -> Option<Kind> {
    Some(match id {
        14..=17 => Kind::DateTime { date: true, hours: false },
        18..=21 | 45..=47 => Kind::DateTime { date: false, hours: true },
        22 => Kind::DateTime { date: true, hours: true },
        1 => Kind::Decimal { places: 0, grouped: false },
        2 => Kind::Decimal { places: 2, grouped: false },
        3 | 37 | 38 => Kind::Decimal { places: 0, grouped: true },
        4 | 39 | 40 | 43 | 44 => Kind::Decimal { places: 2, grouped: true },
        _ => return None,
    })
}

pub(crate) fn from_code(code: &str) -> Option<Kind> {
    let pattern = without_literals(code).to_lowercase();
    let (date, hours) = (pattern.contains(['y', 'd', 'm']), pattern.contains('h'));
    if date || hours { return Some(Kind::DateTime { date, hours }); }
    if !pattern.contains(['0', '#']) || pattern.contains(['%', '/', '?']) || pattern.contains("e+") { return None; }
    let first = pattern.split(';').next().unwrap_or("");
    let places = first.split_once('.').map_or(0, |(_, r)| r.chars().take_while(|c| matches!(c, '0' | '#')).count());
    Some(Kind::Decimal { places: places.min(9), grouped: first.contains(',') })
}

/// Le « m » de `0.00" m"` n'est pas un mois, ni `[Red]` une date.
fn without_literals(code: &str) -> String {
    let (mut out, mut quoted, mut bracket) = (String::new(), false, false);
    let mut chars = code.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => { chars.next(); }
            '"' => quoted = !quoted,
            '[' if !quoted => bracket = true,
            ']' if !quoted => bracket = false,
            c if !quoted && !bracket => out.push(c),
            _ => {}
        }
    }
    out
}

fn date_text(serial: f64, date: bool, hours: bool, date1904: bool) -> Option<String> {
    if !(0.0..3_000_000.0).contains(&serial) { return None; }
    let whole = serial.floor() as i64;
    let mut parts = Vec::new();
    if date {
        // La convention 1900 compte un 29 février qui n'a pas existé (jour 60).
        let (y, m, d) = date::civil_from_days(whole - if date1904 { 24_107 } else if whole < 60 { 25_568 } else { 25_569 });
        parts.push(format!("{d:02}/{m:02}/{y:04}"));
    }
    if hours {
        let minutes = ((serial - whole as f64) * 1440.0).round() as i64;
        parts.push(format!("{:02}:{:02}", minutes / 60 % 24, minutes % 60));
    }
    Some(parts.join(" "))
}

/// Espace ordinaire entre les milliers : celle qu'on tape.
pub(crate) fn decimal(value: f64, places: usize, grouped: bool) -> String {
    let text = format!("{:.places$}", value.abs());
    let (whole, fraction) = text.split_once('.').unwrap_or((&text, ""));
    let mut out = String::from(if value < 0.0 { "-" } else { "" });
    for (i, c) in whole.chars().enumerate() {
        if grouped && i > 0 && (whole.len() - i).is_multiple_of(3) { out.push(' '); }
        out.push(c);
    }
    if !fraction.is_empty() { out.extend([",", fraction]); }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dates_et_montants() {
        let styles = br##"<styleSheet><numFmts><numFmt numFmtId="164" formatCode="#,##0.00\ &quot;m&quot;;[Red]-0"/><numFmt numFmtId="165" formatCode="[$-40C]d mmm yyyy hh:mm"/><numFmt numFmtId="166" formatCode="0.0%"/></numFmts>
            <cellStyleXfs><xf numFmtId="14"/></cellStyleXfs><cellXfs><xf numFmtId="0"/><xf numFmtId="14"/><xf numFmtId="164"/><xf numFmtId="165"/><xf numFmtId="166"/><xf numFmtId="20"/></cellXfs></styleSheet>"##;
        let f = Formats::parse(Some(styles), false);
        let shown = |raw, style| f.shown(raw, Some(style));
        assert_eq!(shown("46027", 0), None);
        assert_eq!(shown("46027", 1).as_deref(), Some("05/01/2026"));
        assert_eq!(shown("1512.5", 2).as_deref(), Some("1 512,50"));
        assert_eq!(shown("-1234567.891", 2).as_deref(), Some("-1 234 567,89"));
        assert_eq!(shown("46027.604166667", 3).as_deref(), Some("05/01/2026 14:30"));
        assert_eq!(shown("0.5", 4), None);
        assert_eq!(shown("0.5", 5).as_deref(), Some("12:00"));
        assert_eq!((shown("NaN", 2), shown("-1", 1), shown("1e300", 1), shown("1", 99)), (None, None, None, None));
        assert_eq!(Formats::parse(Some(styles), true).shown("0", Some(1)).as_deref(), Some("01/01/1904"));
    }
}
