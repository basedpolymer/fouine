//! Des octets au texte : encodage, et refus de ce qui n'en est pas.
use encoding_rs::{Encoding, MACINTOSH, UTF_8, UTF_16BE, UTF_16LE, WINDOWS_1252};
use fouine_core::{FouineError, Result};

/// Caractères examinés en tête : au-delà, le verdict ne bouge plus.
const SAMPLE: usize = 64_000;
const SNIFF: usize = 8 << 10;

fn readable(c: char) -> bool {
    match c {
        '\n' | '\r' | '\t' | ' '..='~' => true,
        // Ces lettres « modificatives » ne sortent en nombre que d'un mauvais décodage.
        '\u{02B0}'..='\u{02FF}' => false,
        '’' | '‘' | '“' | '”' | '«' | '»' | '–' | '—' | '…' | '€' => true,
        // Signes combinants : une lettre décomposée ne compte qu'une fois, et elle est lisible.
        '\u{0300}'..='\u{036F}' => true,
        _ => c.is_alphanumeric() || c.is_whitespace(),
    }
}

pub fn suspicious_ratio(text: &str) -> f64 {
    let (mut total, mut bad) = (0u32, 0u32);
    for c in text.chars().take(SAMPLE) { total += 1; bad += u32::from(!readable(c)); }
    f64::from(bad) / f64::from(total.max(1))
}
pub fn plausible(text: &str) -> bool { suspicious_ratio(text) <= 0.30 }

fn bom(data: &[u8]) -> Option<(&'static Encoding, usize)> { Encoding::for_bom(data) }

/// L'encodage d'un numéro de page de codes Windows ; l'occidental à défaut.
pub fn codepage(number: u32) -> &'static Encoding {
    let label = match number { 932 => "shift_jis", 936 => "gbk", 949 => "euc-kr", 950 => "big5", 10_000 => "macintosh", 65_001 => "utf-8", n => &format!("windows-{n}") };
    Encoding::for_label(label.as_bytes()).unwrap_or(WINDOWS_1252)
}

/// Un octet nul en tête, hors UTF-16, trahit un binaire.
fn looks_binary(data: &[u8]) -> bool { data[..data.len().min(SNIFF)].contains(&0) }

/// `declared` : l'encodage que le document annonce (`charset=`), cru après le BOM et l'UTF-8.
/// Les fins de ligne sortent en « \n ».
pub fn decode(data: &[u8], declared: Option<&str>) -> Option<String> {
    let text = match bom(data) {
        Some((encoding, skip)) => {
            if encoding == UTF_8 && looks_binary(&data[skip..]) { return None; }
            let text = encoding.decode_without_bom_handling(&data[skip..]).0;
            Some(text).filter(|t| encoding == UTF_8 || plausible(t))?.into_owned()
        }
        None if looks_binary(data) => utf16_without_bom(data)?,
        None => match std::str::from_utf8(data) {
            Ok(text) => text.into(),
            // Une coupe au milieu d'un caractère n'est pas un autre encodage… si d'autres lettres le disent.
            Err(e) if e.error_len().is_none() && !data[..e.valid_up_to()].is_ascii() => String::from_utf8_lossy(&data[..e.valid_up_to()]).into(),
            Err(_) => legacy(data, declared)?,
        },
    };
    Some(newlines(text))
}

pub fn decode_or_fail(data: &[u8], declared: Option<&str>) -> Result<String> {
    decode(data, declared).ok_or_else(|| FouineError::Extraction("non-text content: binary file?".into()))
}

fn legacy(data: &[u8], declared: Option<&str>) -> Option<String> {
    let strict = |e: &'static Encoding| {
        let (text, _, errors) = e.decode(data);
        (!errors && plausible(&text)).then(|| text.into_owned())
    };
    if let Some(text) = declared.and_then(|l| Encoding::for_label(l.trim().as_bytes())).filter(|e| *e != UTF_8).and_then(strict) {
        return Some(text);
    }
    // Des caractères de commande en nombre : du bruit, que l'alphabet cyrillique ou grec ferait
    // passer pour des lettres. Le Swift le refusait au même titre (CP1252 strict, puis Latin-1).
    let controls = data.iter().filter(|b| matches!(b, 0x01..=0x08 | 0x0B | 0x0E..=0x1F)).count();
    if controls * 50 > data.len() { return None; }
    if mac_roman(data) && let Some(text) = strict(MACINTOSH) { return Some(text); }
    let mut detector = chardetng::EncodingDetector::new(chardetng::Iso2022JpDetection::Deny);
    detector.feed(&data[..data.len().min(1 << 20)], true);
    // L'indice « fr » départage les encodages d'Europe sur un texte court.
    let mut guess = detector.guess(Some(b"fr"), chardetng::Utf8Detection::Deny);
    // Quelques octets hauts parmi des lettres ASCII : du texte latin, quoi qu'en dise le détecteur.
    if !latin(guess) && ascii_dominates(data) { guess = WINDOWS_1252; }
    // Pas une espace en quatre cents octets d'un alphabet : des données, pas des mots.
    if guess.is_single_byte() && data.len() > 400 && !data.iter().any(u8::is_ascii_whitespace) { return None; }
    strict(guess).or_else(|| strict(WINDOWS_1252)).or_else(|| {
        // Quelques octets hors table, ou un UTF-8 abîmé : le texte vaut mieux qu'un refus.
        let text = if mostly_utf8(data) { String::from_utf8_lossy(data) } else { guess.decode(data).0 };
        plausible(&text).then(|| text.into_owned())
    })
}

fn latin(e: &'static Encoding) -> bool {
    matches!(e.name(), "windows-1250" | "windows-1252" | "windows-1254" | "windows-1257" | "windows-1258"
        | "ISO-8859-2" | "ISO-8859-4" | "ISO-8859-13" | "ISO-8859-15" | "ISO-8859-16")
}

fn ascii_dominates(data: &[u8]) -> bool {
    let high = data.iter().filter(|b| **b >= 0x80).count();
    data.iter().filter(|b| b.is_ascii_alphabetic()).count() > high
}

fn mostly_utf8(data: &[u8]) -> bool {
    let (mut good, mut bad) = (0, 0);
    for chunk in data.utf8_chunks() {
        good += chunk.valid().chars().filter(|c| !c.is_ascii()).count();
        bad += chunk.invalid().len();
    }
    good > 4 * bad
}

/// Les minuscules accentuées du MacRoman (é = 0x8E…) tombent en Windows-1252 sur des signes
/// qui ne touchent jamais une lettre.
fn mac_roman(data: &[u8]) -> bool {
    let (mut mac, mut western) = (0, 0);
    for pair in data.windows(2) {
        if !pair[0].is_ascii_alphabetic() { continue; }
        match pair[1] { 0x87..=0x8A | 0x8D..=0x91 | 0x94 | 0x99 | 0x9D | 0x9E => mac += 1, 0xC0..=0xFF => western += 1, _ => {} }
    }
    // 0x91, 0x94 et 0x99 (guillemets, ™) suivent aussi une lettre en Windows-1252.
    mac > western && data.windows(2).any(|p| p[0].is_ascii_alphabetic() && matches!(p[1], 0x88 | 0x8D..=0x90 | 0x9D))
}

fn utf16_without_bom(data: &[u8]) -> Option<String> {
    let head = &data[..data.len().min(SNIFF) & !1];
    let zeros = |side: usize| head.iter().skip(side).step_by(2).filter(|b| **b == 0).count() * 2;
    let encoding = match (zeros(0), zeros(1)) {
        (0, odd) if odd * 2 > head.len() => UTF_16LE,
        (even, 0) if even * 2 > head.len() => UTF_16BE,
        _ => return None,
    };
    let text = encoding.decode_without_bom_handling(data).0;
    plausible(&text).then(|| text.into_owned())
}

pub fn newlines(text: String) -> String {
    if text.contains('\r') { text.replace("\r\n", "\n").replace('\r', "\n") } else { text }
}

/// La plus longue suite sans espace de l'échantillon ; les adresses `data:` ne comptent pas.
pub fn longest_run(text: &str) -> usize {
    let end = text.char_indices().nth(SAMPLE).map_or(text.len(), |(i, _)| i);
    text[..end].split(char::is_whitespace)
        .map(|w| crate::html::find_ci(w, "data:", 0).map_or(w, |at| &w[..at]).chars().count()).max().unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodages_anciens() {
        assert_eq!(decode(b"Prix : 12 \x80 \x97 l\x92\x9Cuvre", None).unwrap(), "Prix : 12 € — l’œuvre");
        assert_eq!(decode(b"Une phrase ordinaire \x93cit\xE9e\x94", None).unwrap(), "Une phrase ordinaire “citée”");
        assert_eq!(decode(b"Caf\x8E cr\x8Fme \xD1 na\x95vet\x8E, \xCFuvre", None).unwrap(), "Café crème — naïveté, œuvre");
        let russe = encoding_rs::WINDOWS_1251.encode("Съешь же ещё этих мягких французских булок, да выпей чаю").0;
        assert!(decode(&russe, None).unwrap().contains("французских"));
        assert!(decode(&encoding_rs::SHIFT_JIS.encode("日本語の文章です。これはテストです。").0, Some("shift_jis")).unwrap().contains("文章"));
    }
    #[test]
    fn coupe_ou_autre_encodage() {
        assert_eq!(decode(b"Ren\xE9", None).unwrap(), "René");
        assert_eq!(decode(b"\xC3\xA9t\xC3", None).unwrap(), "ét");
    }
    #[test]
    fn utf16_avec_et_sans_bom() {
        let le: Vec<u8> = "Été à la mer".encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert_eq!(decode(&[&[0xFF, 0xFE], &le[..]].concat(), None).unwrap(), "Été à la mer");
        assert_eq!(decode(&le, None).unwrap(), "Été à la mer");
    }
    #[test]
    fn le_binaire_est_refuse() {
        assert!(decode(b"\x7fELF\x02\x01\x01\x00\x00\x00\x00", None).is_none());
        assert!(decode(&(0u32..4000).map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8 | 0x80).collect::<Vec<_>>(), None).is_none());
    }
    #[test]
    fn suite_sans_espace() {
        assert_eq!(longest_run("ab cde\tf\ngh"), 3);
        assert_eq!(longest_run("x\u{A0}yy"), 2);
        assert_eq!(longest_run("avant ![c](data:image/png;base64,AAAAAAAAAAAAAA) après"), 5);
    }
}
