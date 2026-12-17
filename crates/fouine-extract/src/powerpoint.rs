//! ppt (97 à 2003) : un arbre d'enregistrements. Une diapositive, une page, ses notes comprises.
use crate::{ExtractOptions, decode, ole::{Ole, u16_at, u32_at, utf16}, paginate::{Heading, Pager}};
use encoding_rs::WINDOWS_1252;
use fouine_core::{Extraction, FouineError, Result};
use std::path::Path;

const DEPTH: usize = 32;

#[derive(Clone, Copy)]
struct Record<'a> { kind: u16, instance: u16, container: bool, body: &'a [u8] }
#[derive(Default)]
struct Slide { title: String, lines: Vec<String> }

pub fn read(path: &Path, _ext: &str, o: &ExtractOptions) -> Result<Extraction> {
    let ole = Ole::open(path)?;
    let password = || FouineError::Skipped("password-protected presentation".into());
    let stream = ole.stream("PowerPoint Document").ok_or_else(|| FouineError::Skipped("OLE container without a PowerPoint Document stream".into()))?;
    if ole.stream("Current User").is_some_and(|u| u32_at(&u, 8) == 0xF3D1_C4DF) { return Err(password()); }
    let top = records(&stream);
    let (mut slides, mut notes, mut loose, mut encrypted) = (vec![], vec![], vec![], false);
    for r in &top { collect(*r, 0, &mut slides, &mut notes, &mut loose, &mut encrypted); }
    if encrypted { return Err(password()); }
    // Des outils tiers n'écrivent que les diapositives, sans la table qui en reprend le texte.
    if slides.iter().all(|s| s.lines.is_empty()) && !loose.is_empty() { slides = loose; }
    for (slide, note) in slides.iter_mut().zip(notes) { slide.lines.extend(note.lines); }

    let mut pager = Pager::new(&o.limits, ole.properties());
    for slide in slides {
        let mut text = slide.lines.join("\n");
        if !decode::plausible(&text) { text.clear(); }
        pager.headed(text, &[Heading { offset: 0, level: 1, title: slide.title }], true);
        if pager.full() { break; }
    }
    Ok(pager.finish())
}

fn records(data: &[u8]) -> Vec<Record<'_>> {
    let (mut out, mut at) = (Vec::new(), 0);
    while at + 8 <= data.len() {
        let (head, kind, len) = (u16_at(data, at), u16_at(data, at + 2), u32_at(data, at + 4) as usize);
        let Some(body) = data[at + 8..].get(..len) else { break };
        out.push(Record { kind, instance: head >> 4, container: head & 15 == 15, body });
        at += 8 + len;
    }
    out
}

fn collect(r: Record, depth: usize, slides: &mut Vec<Slide>, notes: &mut Vec<Slide>, loose: &mut Vec<Slide>, encrypted: &mut bool) {
    match (r.kind, r.instance) {
        (0x2F14, _) => *encrypted = true,
        (0x0FF0, 0) => list(r.body, slides),
        (0x0FF0, 2) => list(r.body, notes),
        (0x0FF0, _) => {}
        _ if !r.container || depth >= DEPTH => {}
        (kind, _) => {
            if kind == 0x03EE { let mut s = Slide::default(); texts(r, 0, &mut false, &mut s); loose.push(s); }
            for child in records(r.body) { collect(child, depth + 1, slides, notes, loose, encrypted); }
        }
    }
}

/// La table du texte : un `SlidePersistAtom` ouvre chaque diapositive.
fn list(body: &[u8], out: &mut Vec<Slide>) {
    let (mut current, mut title) = (None::<Slide>, false);
    for r in records(body) {
        if r.kind == 0x03F3 { out.extend(current.replace(Slide::default())); } else if let Some(s) = &mut current { texts(r, 0, &mut title, s); }
    }
    out.extend(current);
}

fn texts(r: Record, depth: usize, title: &mut bool, out: &mut Slide) {
    let text = match r.kind {
        // Ce que sera le prochain texte : 0 et 6 sont des titres.
        0x0F9F => { *title = matches!(u32_at(r.body, 0), 0 | 6); return; }
        0x0FA0 | 0x0FBA => utf16(r.body),
        0x0FA8 => WINDOWS_1252.decode_without_bom_handling(r.body).0.into_owned(),
        _ => {
            if r.container && depth < DEPTH { for child in records(r.body) { texts(child, depth + 1, title, out); } }
            return;
        }
    };
    let text = text.replace(['\r', '\u{B}'], "\n");
    let text = text.trim();
    // `___PPT10` : une étiquette interne, pas du texte.
    if text.is_empty() || text.starts_with("___PPT") { return; }
    if std::mem::take(title) && out.title.is_empty() { out.title = text.into(); }
    out.lines.push(text.into());
}

#[cfg(test)]
mod tests {
    use crate::{ole::build::ole, tests::extract};
    fn record(head: u16, kind: u16, body: &[u8]) -> Vec<u8> { [&head.to_le_bytes()[..], &kind.to_le_bytes(), &(body.len() as u32).to_le_bytes(), body].concat() }
    #[test]
    fn diapositives_et_notes() {
        let wide = |s: &str| s.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>();
        let persist = record(0, 0x03F3, &[0; 20]);
        let slides = record(0x0F, 0x0FF0, &[persist.clone(), record(0, 0x0F9F, &[0; 4]), record(0, 0x0FA0, &wide("Titre")), record(0, 0x0F9F, &[1, 0, 0, 0]), record(0, 0x0FA8, b"caf\xE9\rdeux"), persist.clone(), record(0, 0x0FBA, &wide("___PPT10"))].concat());
        let notes = record(0x2F, 0x0FF0, &[persist.clone(), record(0, 0x0FA8, b"note")].concat());
        let data = record(0x0F, 0x03E8, &[slides, notes].concat());
        let out = extract("a.ppt", &ole(&[("PowerPoint Document", data.clone())])).unwrap();
        assert_eq!((out.page_count, out.pages[0].text.as_str(), out.meta.chapters[0].title.as_str()), (2, "Titre\ncafé\ndeux\nnote", "Titre"));
        let slide = record(0x0F, 0x03EE, &record(0x0F, 0xF00D, &record(0, 0x0FA8, b"seule")));
        assert_eq!(extract("a.ppt", &ole(&[("PowerPoint Document", slide)])).unwrap().pages[0].text, "seule");
        let deep = (0..5000).fold(record(0, 0x0FA8, b"x"), |inner, _| record(0x0F, 0x03E8, &inner));
        assert!(extract("a.ppt", &ole(&[("PowerPoint Document", deep)])).is_ok());
    }
}
