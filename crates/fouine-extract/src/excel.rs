//! xls (BIFF5 à BIFF8) : un flux d'enregistrements. Une feuille, une page.
use crate::{ExtractOptions, decode, ole::{Ole, u16_at, u32_at, u64_at}, paginate::{Heading, Pager}, sheet::Formats, word::cp1252};
use encoding_rs::WINDOWS_1252;
use fouine_core::{Extraction, FouineError, Result};
use std::{collections::BTreeMap, path::Path};

struct Sheet { offset: usize, name: String, cells: BTreeMap<(u16, u16), String> }

pub fn read(path: &Path, _ext: &str, o: &ExtractOptions) -> Result<Extraction> {
    let ole = Ole::open(path)?;
    let none = || FouineError::Skipped("OLE container without a workbook stream".into());
    let stream = ole.stream("Workbook").or_else(|| ole.stream("Book")).ok_or_else(none)?;
    let sheets = sheets(&stream, o.limits.max_text_bytes)?;
    if sheets.is_empty() { return Err(none()); }
    let mut pager = Pager::new(&o.limits, ole.properties());
    for sheet in sheets {
        let (mut text, mut row) = (String::new(), None);
        for ((r, _), cell) in &sheet.cells {
            if let Some(last) = row { text.push(if last == *r { '\t' } else { '\n' }); }
            text.push_str(cell);
            row = Some(*r);
        }
        // Une feuille illisible n'emporte pas les autres.
        if !decode::plausible(&text) { text.clear(); }
        pager.headed(text, &[Heading { offset: 0, level: 1, title: sheet.name }], true);
        if pager.full() { break; }
    }
    Ok(pager.finish())
}

/// (type, position de l'en-tête, données)
fn records(stream: &[u8]) -> Vec<(u16, usize, &[u8])> {
    let (mut out, mut at) = (Vec::new(), 0);
    while at + 4 <= stream.len() {
        let (kind, len) = (u16_at(stream, at), usize::from(u16_at(stream, at + 2)));
        if kind == 0 && len == 0 { break; }
        let Some(body) = stream.get(at + 4..at + 4 + len) else { break };
        out.push((kind, at, body));
        at += 4 + len;
    }
    out
}

fn sheets(stream: &[u8], max: usize) -> Result<Vec<Sheet>> {
    let records = records(stream);
    if records.iter().any(|r| r.0 == 0x2F) { return Err(FouineError::Skipped("password-protected workbook".into())); }
    let wide = records.iter().find(|r| r.0 == 0x0809).is_none_or(|r| u16_at(r.2, 0) >= 0x0600);

    let (mut sheets, mut shared, mut codes, mut styles, mut date1904) = (Vec::<Sheet>::new(), Vec::new(), BTreeMap::new(), Vec::new(), false);
    for (i, (kind, _, body)) in records.iter().enumerate() {
        match kind {
            0x85 => sheets.push(Sheet { offset: u32_at(body, 0) as usize, name: short_name(body, wide), cells: BTreeMap::new() }),
            // La table des chaînes déborde dans les enregistrements CONTINUE qui la suivent.
            0xFC if shared.is_empty() => {
                let blocks = std::iter::once(*body).chain(records[i + 1..].iter().take_while(|r| r.0 == 0x3C).map(|r| r.2));
                shared = shared_strings(blocks.collect(), max);
            }
            0x22 => date1904 = u16_at(body, 0) == 1,
            0x041E => { codes.insert(usize::from(u16_at(body, 0)), if wide { Cursor::new(vec![body.get(2..).unwrap_or_default()]).string().unwrap_or_default() } else { String::new() }); }
            0xE0 => styles.push(usize::from(u16_at(body, 2))),
            _ => {}
        }
    }
    let formats = Formats::from_styles(&styles, &codes, date1904);
    if sheets.is_empty() { sheets.push(Sheet { offset: usize::MAX, name: String::new(), cells: BTreeMap::new() }); }
    // Des producteurs n'alignent pas leurs positions : l'ordre du flux fait alors foi.
    let aligned = records.iter().any(|r| r.0 == 0x0809 && sheets.iter().any(|s| s.offset == r.1));

    let (mut current, mut ordinal, mut depth, mut formula, mut total) = (None::<usize>, 0usize, 0usize, None, 0);
    for (kind, offset, body) in &records {
        let cell = (u16_at(body, 0), u16_at(body, 2));
        let number = |v: f64, style: u16| if !v.is_finite() { String::new() } else {
            let raw = v.to_string();
            match formats.shown(&raw, Some(style.into())) { Some(shown) if shown != raw => format!("{shown} {raw}"), _ => raw }
        };
        let mut put = |(row, column): (u16, u16), text: String| if let Some(sheet) = current.and_then(|i| sheets.get_mut(i)) && !text.is_empty() {
            total += text.len();
            sheet.cells.insert((row, column), text);
        };
        match kind {
            0x0809 => {
                // (Un graphique ouvre un sous-flux à l'intérieur de sa feuille.)
                let known = sheets.iter().position(|s| s.offset == *offset);
                if known.is_some() { (current, depth) = (known, 0); }
                else if !aligned && depth == 0 { current = ordinal.checked_sub(1); ordinal += 1; }
                depth += 1;
            }
            0x0A => depth = depth.saturating_sub(1),
            0xFD => if let Some(text) = shared.get(u32_at(body, 6) as usize) { put(cell, text.clone()); },
            0x0204 => put(cell, if wide { Cursor::new(vec![body.get(6..).unwrap_or_default()]).string().unwrap_or_default() } else { byte_string(body, 6) }),
            0x0203 => put(cell, number(f64::from_bits(u64_at(body, 6)), u16_at(body, 4))),
            0x027E => put(cell, number(rk(u32_at(body, 6)), u16_at(body, 4))),
            0xBD => for (i, item) in body.get(4..body.len().saturating_sub(2)).unwrap_or_default().as_chunks::<6>().0.iter().enumerate() {
                put((cell.0, cell.1.saturating_add(i as u16)), number(rk(u32_at(item, 2)), u16_at(item, 0)));
            },
            0x06 if body.len() >= 14 => if body[12..14] == [0xFF, 0xFF] { formula = (body[6] == 0).then_some(cell); }
                else { put(cell, number(f64::from_bits(u64_at(body, 6)), u16_at(body, 4))); },
            0x0207 => if let Some(cell) = formula.take() {
                put(cell, if wide { Cursor::new(vec![body]).string().unwrap_or_default() } else { byte_string(body, 0) });
            },
            _ => {}
        }
        if total > max { break; }
    }
    Ok(sheets)
}

fn short_name(body: &[u8], wide: bool) -> String {
    let count = usize::from(body.get(6).copied().unwrap_or(0));
    let text = body.get(7 + usize::from(wide)..).unwrap_or_default();
    if wide && body.get(7).is_some_and(|f| f & 1 == 1) { return crate::ole::utf16(&text[..text.len().min(count * 2)]); }
    WINDOWS_1252.decode_without_bom_handling(&text[..text.len().min(count)]).0.into_owned()
}

fn byte_string(body: &[u8], at: usize) -> String {
    let text = body.get(at + 2..).unwrap_or_default();
    WINDOWS_1252.decode_without_bom_handling(&text[..text.len().min(u16_at(body, at).into())]).0.into_owned()
}

/// Un flottant amputé de sa moitié basse, ou un entier de trente bits, parfois divisé par cent.
pub(crate) fn rk(raw: u32) -> f64 {
    let value = if raw & 2 != 0 { f64::from(raw as i32 >> 2) } else { f64::from_bits(u64::from(raw & !3) << 32) };
    if raw & 1 != 0 { value / 100.0 } else { value }
}

pub(crate) fn shared_strings(blocks: Vec<&[u8]>, max: usize) -> Vec<String> {
    let mut cursor = Cursor::new(blocks);
    let (_, unique) = (cursor.u32(), cursor.u32().unwrap_or(0));
    let (mut out, mut total) = (Vec::new(), 0);
    for _ in 0..unique {
        let Some(text) = cursor.string() else { break };
        total += text.len();
        out.push(text);
        if total > max { break; }
    }
    out
}

/// Un curseur à cheval sur plusieurs enregistrements.
struct Cursor<'a> { blocks: Vec<&'a [u8]>, block: usize, at: usize }
impl<'a> Cursor<'a> {
    fn new(mut blocks: Vec<&'a [u8]>) -> Self { blocks.retain(|b| !b.is_empty()); Self { blocks, block: 0, at: 0 } }
    fn byte(&mut self) -> Option<u8> {
        if self.at >= self.blocks.get(self.block)?.len() { self.block += 1; self.at = 0; }
        let b = self.blocks.get(self.block)?[self.at];
        self.at += 1;
        Some(b)
    }
    fn u16(&mut self) -> Option<u16> { Some(u16::from_le_bytes([self.byte()?, self.byte()?])) }
    fn u32(&mut self) -> Option<u32> { Some(u32::from(self.u16()?) | u32::from(self.u16()?) << 16) }
    fn string(&mut self) -> Option<String> {
        let (count, flags) = (self.u16()?, self.byte()?);
        let mut narrow = flags & 1 == 0;
        let runs = if flags & 8 != 0 { u32::from(self.u16()?) * 4 } else { 0 };
        let extra = if flags & 4 != 0 { self.u32()? } else { 0 };
        let mut units = Vec::with_capacity(count.into());
        for _ in 0..count {
            // Au passage d'un enregistrement à l'autre, la largeur des caractères est redite.
            if self.blocks.get(self.block).is_some_and(|b| self.at >= b.len()) { let Some(flag) = self.byte() else { break }; narrow = flag & 1 == 0; }
            let Some(unit) = (if narrow { self.byte().map(cp1252) } else { self.u16() }) else { break };
            units.push(unit);
        }
        // Mise en forme et phonétique : rien à chercher dedans.
        for _ in 0..runs.saturating_add(extra) { if self.byte().is_none() { break; } }
        Some(String::from_utf16_lossy(&units))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ole::build::ole, tests::extract};
    fn record(kind: u16, body: &[u8]) -> Vec<u8> { [&kind.to_le_bytes()[..], &(body.len() as u16).to_le_bytes(), body].concat() }
    fn cell(kind: u16, row: u16, column: u16, style: u16, rest: &[u8]) -> Vec<u8> { record(kind, &[&row.to_le_bytes()[..], &column.to_le_bytes(), &style.to_le_bytes(), rest].concat()) }

    #[test]
    fn feuilles_chaines_coupees_et_dates() {
        let bof = record(0x0809, &[0, 6, 5, 0]);
        // « étage » coupé après deux caractères : la suite passe en UTF-16.
        let sst = [record(0xFC, &[1, 0, 0, 0, 1, 0, 0, 0, 5, 0, 0, 0xE9, b't']), record(0x3C, &[1, b'a', 0, b'g', 0, b'e', 0])].concat();
        let xf = [record(0xE0, &[0, 0, 0, 0]), record(0xE0, &[0, 0, 14, 0])].concat();
        let sheet = [bof.clone(), cell(0xFD, 0, 0, 0, &[0, 0, 0, 0]), cell(0x0203, 0, 1, 1, &46027f64.to_le_bytes()), cell(0x027E, 1, 0, 0, &(1234u32 << 2 | 3).to_le_bytes()),
            bof.clone(), record(0x0A, &[]), cell(0x06, 2, 0, 0, &[0, 0, 0, 0, 0, 0, 0xFF, 0xFF, 0, 0]), record(0x0207, &[2, 0, 0, b'o', b'k']), record(0x0A, &[])].concat();
        let bound = |offset: usize, name: &[u8]| record(0x85, &[&(offset as u32).to_le_bytes()[..], &[0, 0, name.len() as u8, 0], name].concat());
        let globals = |a, b| [bof.clone(), xf.clone(), bound(a, b"Un"), bound(b, b"Deux"), sst.clone(), record(0x0A, &[])].concat();
        let len = globals(0, 0).len();
        let book = [globals(len, len + sheet.len()), sheet.clone(), sheet.clone()].concat();
        for data in [&book, &[globals(1, 2), sheet.clone(), sheet].concat()] {
            let out = extract("a.xls", &ole(&[("Workbook", data.clone())])).unwrap();
            assert_eq!(out.pages.iter().map(|p| p.text.as_str()).collect::<Vec<_>>(), ["étage\t05/01/2026 46027\n12.34\nok"; 2]);
            assert_eq!(out.meta.chapters[1].title, "Deux");
        }
        for n in 0..book.len() { let _ = sheets(&book[..n], 1 << 20); }
        assert!(matches!(extract("a.xls", &ole(&[("Autre", vec![1])])), Err(FouineError::Skipped(_))));
    }
}
