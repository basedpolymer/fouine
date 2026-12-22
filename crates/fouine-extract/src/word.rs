//! doc, rtf, rtfd. Les octets de tête décident, pas le nom : un « .doc » est souvent autre chose, et ce
//! qui n'est ni OLE, ni RTF, ni OOXML (du HTML, par exemple) est refusé.
use crate::{ExtractOptions, date, decode, guard, ole::{self, Ole, u16_at, u32_at}, ooxml, paginate, rtf, symbols};
use encoding_rs::WINDOWS_1252;
use fouine_core::{DocMeta, Extraction, FouineError, Result};
use std::path::Path;

/// Images comprises : un RTF les écrit en hexadécimal.
const MAX_RTF: usize = 512 << 20;

/// Ce qu'un `.doc` est vraiment, d'après ses premiers octets : le nom ment souvent.
#[derive(Debug, PartialEq, Eq)]
pub enum Shape { Word97, Ooxml, Rtf, Rtfd }

pub fn shape(path: &Path, ext: &str) -> Option<Shape> {
    if ext == "rtfd" { return Some(Shape::Rtfd) }
    let (head, _) = guard::read_up_to(path, 8).ok()?;
    if head.starts_with(&ole::SIGNATURE[..4]) { Some(Shape::Word97) }
    else if head.starts_with(b"PK\x03\x04") { Some(Shape::Ooxml) }
    else if head.starts_with(b"{\\rtf") { Some(Shape::Rtf) }
    else { None }
}

pub fn read(path: &Path, ext: &str, o: &ExtractOptions) -> Result<Extraction> {
    let inner = path.join("TXT.rtf");
    let path = if ext == "rtfd" && path.is_dir() { &inner } else { path };
    // Une erreur de lecture se dit telle quelle, pas en « format inconnu ».
    guard::read_up_to(path, 8)?;
    match shape(path, if ext == "rtfd" { "rtf" } else { ext }) {
        Some(Shape::Word97) => return word97(&Ole::open(path)?, o),
        Some(Shape::Ooxml) => return ooxml::read(path, "doc", o),
        Some(Shape::Rtf | Shape::Rtfd) => {}
        None => return Err(unrecognised(path)),
    }
    let rtf = rtf::parse(&guard::read_up_to(path, MAX_RTF)?.0, o.limits.max_text_bytes);
    let some = |s: String| Some(s.trim().to_string()).filter(|s| !s.is_empty());
    let meta = DocMeta { title: some(rtf.title), author: some(rtf.author), doc_date: date::parse(&rtf.created), ..Default::default() };
    plausible(&rtf.text)?;
    Ok(paginate::from_text(rtf.text, &rtf.headings, meta, &o.limits))
}

pub fn unrecognised(path: &Path) -> FouineError {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    FouineError::Extraction(format!("unrecognised format ({name}): neither OLE, RTF nor OOXML"))
}

pub(crate) fn plausible(text: &str) -> Result<()> {
    if decode::plausible(text) { Ok(()) } else { Err(FouineError::Extraction("implausible content (mojibake)".into())) }
}

fn word97(ole: &Ole, o: &ExtractOptions) -> Result<Extraction> {
    let body = ole.stream("WordDocument").ok_or_else(|| FouineError::Extraction("OLE container without a WordDocument stream".into()))?;
    let flags = u16_at(&body, 10);
    if flags & 0x0100 != 0 { return Err(FouineError::Skipped("password-protected document".into())); }
    let table = if flags & 0x0200 != 0 { "1Table" } else { "0Table" };
    let raw = match ole.stream(table) {
        Some(table) if u16_at(&body, 2) >= 0x00C1 => pieces(&body, &table),
        // Word 6 et 95 : un seul bloc, un octet par caractère.
        _ => {
            let (from, to) = (u32_at(&body, 24) as usize, u32_at(&body, 28) as usize);
            WINDOWS_1252.decode_without_bom_handling(body.get(from..to.min(body.len())).unwrap_or_default()).0.into_owned()
        }
    };
    let text = symbols::readable(clean(&raw));
    plausible(&text)?;
    Ok(paginate::from_text(text, &[], ole.properties(), &o.limits))
}

/// Le texte, morceau par morceau : le corps, puis les notes de bas de page et de fin. Les en-têtes et les
/// commentaires, rangés entre les deux, sont laissés.
fn pieces(body: &[u8], table: &[u8]) -> String {
    let count = |at| u32_at(body, at) as usize;
    let (main, foot, headers, macros, comments, end) = (count(0x4C), count(0x50), count(0x54), count(0x58), count(0x5C), count(0x60));
    let notes_end = main.saturating_add(foot);
    let end_from = notes_end.saturating_add(headers).saturating_add(macros).saturating_add(comments);
    let wanted = |cp: usize| cp < notes_end || (cp >= end_from && cp < end_from.saturating_add(end));

    let mut clx = table.get(count(0x01A2)..).unwrap_or_default();
    clx = &clx[..clx.len().min(count(0x01A6))];
    while clx.first() == Some(&1) { clx = clx.get(3 + usize::from(u16_at(clx, 1))..).unwrap_or_default(); }
    if clx.first() != Some(&2) { return String::new(); }
    let plc = &clx[5.min(clx.len())..];
    let plc = &plc[..plc.len().min(u32_at(clx, 1) as usize)];
    let n = plc.len().saturating_sub(4) / 12;
    let mut units: Vec<u16> = Vec::new();
    for i in 0..n {
        let (from, to) = (u32_at(plc, i * 4) as usize, u32_at(plc, i * 4 + 4) as usize);
        let fc = u32_at(plc, (n + 1) * 4 + i * 8 + 2);
        let (compressed, at) = (fc & 0x4000_0000 != 0, (fc & 0x3FFF_FFFF) as usize);
        for cp in from..to {
            let k = cp - from;
            let unit = if compressed { body.get(at / 2 + k).map(|b| cp1252(*b)) } else { body.get(at + 2 * k..at + 2 * k + 2).map(|b| u16::from_le_bytes([b[0], b[1]])) };
            let Some(unit) = unit else { break };
            if wanted(cp) { units.push(unit); }
        }
        // Des morceaux qui se recouvrent ne font pas plus de texte que le fichier n'a d'octets.
        if units.len() > body.len() { break; }
    }
    String::from_utf16_lossy(&units)
}

pub fn cp1252(byte: u8) -> u16 {
    if byte < 0x80 { return byte.into(); }
    let (text, _) = WINDOWS_1252.decode_without_bom_handling(std::slice::from_ref(&byte));
    text.chars().next().map_or(0xFFFD, |c| c as u16)
}

/// Les marques de Word : fins de paragraphe et de cellule, champs (dont on garde le résultat).
fn clean(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut fields: Vec<bool> = vec![]; // vrai = dans l'instruction
    for c in raw.chars() {
        match c {
            '\u{13}' => fields.push(true),
            '\u{14}' => if let Some(f) = fields.last_mut() { *f = false; },
            '\u{15}' => { fields.pop(); }
            _ if fields.contains(&true) => {}
            '\r' | '\u{B}' | '\u{C}' | '\u{E}' => out.push('\n'),
            '\u{7}' | '\t' => out.push('\t'),
            '\u{1E}' => out.push('-'),
            c if c < ' ' && c != '\n' || c == '\u{1F}' => {}
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use crate::tests::extract;
    use crate::ole::build::ole;

    /// Un Word 97 minimal : un morceau compressé, un morceau UTF-16, une note.
    pub fn doc(flags: u16) -> Vec<u8> {
        let (a, b) = (b"Caf\xE9 \x13 PAGE \x14" as &[u8], "3\u{15} dé\u{7}œuvre\rnote\r".encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>());
        let mut body = vec![0u8; 1024];
        body[2] = 0xC1;
        body[10..12].copy_from_slice(&flags.to_le_bytes());
        let mut put = |at: usize, n: usize| body[at..at + 4].copy_from_slice(&(n as u32).to_le_bytes());
        let total = a.len() + b.len() / 2;
        put(0x4C, total - 5);
        put(0x50, 5);
        put(0x1A6, 5 + 12 + 16);
        let (at_a, at_b) = (body.len(), body.len() + a.len());
        body.extend(a);
        body.extend(b);
        let mut clx = vec![2u8];
        clx.extend(28u32.to_le_bytes());
        for n in [0, a.len(), total] { clx.extend((n as u32).to_le_bytes()); }
        for fc in [(at_a * 2) as u32 | 0x4000_0000, at_b as u32] { clx.extend([0, 0]); clx.extend(fc.to_le_bytes()); clx.extend([0, 0]); }
        ole(&[("WordDocument", body), ("1Table", clx)])
    }
    #[test]
    fn word97_champs_et_notes() {
        assert_eq!(extract("a.doc", &doc(0x0200)).unwrap().pages[0].text, "Café 3 dé\tœuvre\nnote\n");
        assert!(matches!(extract("a.doc", &doc(0x0300)), Err(fouine_core::FouineError::Skipped(_))));
    }
    #[test]
    fn mal_nommes() {
        assert_eq!(extract("a.doc", b"{\\rtf1 bonjour}").unwrap().pages[0].text, "bonjour");
        assert!(matches!(extract("a.doc", b"<html><img src=http://exemple.fr></html>"),
                         Err(fouine_core::FouineError::Extraction(m)) if m.starts_with("unrecognised format")));
        assert!(extract("a.rtf", b"").is_err());
    }
}
