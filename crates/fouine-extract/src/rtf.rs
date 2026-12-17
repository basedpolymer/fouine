//! RTF → texte. Les images, objets et en-têtes de page sont laissés ; rien n'est jamais suivi hors du fichier.
use crate::{decode::{self, codepage}, paginate::Heading};
use encoding_rs::{Encoding, WINDOWS_1252};
use std::collections::HashMap;

#[derive(Default)]
pub struct Rtf { pub text: String, pub headings: Vec<Heading>, pub title: String, pub author: String, pub created: String }

#[derive(Clone, Copy, PartialEq)]
enum Dest { Body, Skip, Fonts, Styles, Title, Author, Created }

#[derive(Clone)]
struct State { dest: Dest, uc: usize, encoding: &'static Encoding }

/// Destinations sans texte du document. Celles que précède `\*` sont sautées de toute façon.
const SKIPPED: &[&str] = &[
    "colortbl", "info", "pict", "nonshppict", "objdata", "objclass", "fldinst", "header", "headerl", "headerr", "headerf",
    "footer", "footerl", "footerr", "footerf", "ftnsep", "ftnsepc", "ftncn", "bkmkstart", "bkmkend", "xe", "tc", "datafield",
];

struct Parser { out: Rtf, stack: Vec<State>, now: State, bytes: Vec<u8>, units: Vec<u16>, fonts: HashMap<i32, &'static Encoding>, styles: HashMap<i32, u8>, paragraph: usize, level: Option<u8> }

impl Parser {
    fn emit(&mut self, s: &str) {
        match self.now.dest {
            Dest::Body => self.out.text.push_str(s),
            Dest::Title => self.out.title.push_str(s),
            Dest::Author => self.out.author.push_str(s),
            _ => {}
        }
    }
    /// Les octets et les unités UTF-16 se décodent par suites : un caractère peut en prendre deux.
    fn flush(&mut self) {
        if !self.bytes.is_empty() {
            let bytes = std::mem::take(&mut self.bytes);
            let text = self.now.encoding.decode_without_bom_handling(&bytes).0;
            self.emit(&text);
        }
        if !self.units.is_empty() {
            let text = String::from_utf16_lossy(&std::mem::take(&mut self.units));
            self.emit(&text);
        }
    }
    fn put(&mut self, s: &str) { self.flush(); self.emit(s); }
    fn end_paragraph(&mut self) {
        self.put("\n");
        if self.now.dest != Dest::Body { return; }
        if let Some(level) = self.level { self.out.headings.push(Heading { offset: self.paragraph, level, title: self.out.text[self.paragraph..].into() }); }
        self.paragraph = self.out.text.len();
    }
}

pub fn parse(data: &[u8], max: usize) -> Rtf {
    let start = State { dest: Dest::Body, uc: 1, encoding: WINDOWS_1252 };
    let mut p = Parser { out: Rtf::default(), stack: vec![], now: start, bytes: vec![], units: vec![], fonts: HashMap::new(), styles: HashMap::new(), paragraph: 0, level: None };
    let (mut i, mut skip, mut starred, mut base, mut font, mut style) = (0, 0usize, false, WINDOWS_1252, 0, 0);
    while i < data.len() && p.out.text.len() <= max {
        let c = data[i];
        i += 1;
        match c {
            b'{' => { p.flush(); p.stack.push(p.now.clone()); (starred, skip) = (false, 0); }
            b'}' => { p.flush(); if let Some(s) = p.stack.pop() { p.now = s; } (starred, skip) = (false, 0); }
            b'\r' | b'\n' => {}
            b'\\' => {
                let Some(&c) = data.get(i) else { break };
                if !c.is_ascii_alphabetic() {
                    i += 1;
                    if c == b'*' { starred = true; continue; }
                    let hex = || { let s = std::str::from_utf8(data.get(i..i + 2)?).ok()?; u8::from_str_radix(s, 16).ok() };
                    let byte = if c == b'\'' { let b = hex(); if b.is_some() { i += 2; } b } else { matches!(c, b'{' | b'}' | b'\\').then_some(c) };
                    if skip > 0 { skip -= 1; continue; }
                    match (c, byte) {
                        (_, Some(b)) => { if !p.units.is_empty() { p.flush(); } p.bytes.push(b); }
                        (b'~', _) => p.put("\u{A0}"),
                        (b'_', _) => p.put("-"),
                        (b'\n' | b'\r', _) => p.end_paragraph(),
                        _ => {}
                    }
                    continue;
                }
                let from = i;
                while data.get(i).is_some_and(u8::is_ascii_alphabetic) { i += 1; }
                let word = std::str::from_utf8(&data[from..i]).unwrap_or("");
                let from = i;
                if data.get(i) == Some(&b'-') { i += 1; }
                while data.get(i).is_some_and(u8::is_ascii_digit) { i += 1; }
                let number: Option<i32> = std::str::from_utf8(&data[from..i]).ok().and_then(|s| s.parse().ok());
                if data.get(i) == Some(&b' ') { i += 1; }
                let n = number.unwrap_or(1);
                if word == "bin" { i = i.saturating_add(number.unwrap_or(0).max(0) as usize); continue; }
                if word == "u" {
                    if !p.bytes.is_empty() { p.flush(); }
                    p.units.push(n as u16);
                    skip = p.now.uc;
                    continue;
                }
                p.flush();
                let unknown = std::mem::take(&mut starred);
                if p.now.dest == Dest::Skip {
                    match word { "title" => p.now.dest = Dest::Title, "author" => p.now.dest = Dest::Author, "creatim" => p.now.dest = Dest::Created, _ => {} }
                    continue;
                }
                match word {
                    _ if unknown => p.now.dest = Dest::Skip,
                    "fonttbl" => p.now.dest = Dest::Fonts,
                    "stylesheet" => p.now.dest = Dest::Styles,
                    w if SKIPPED.contains(&w) => p.now.dest = Dest::Skip,
                    "uc" => p.now.uc = n.clamp(0, 16) as usize,
                    "mac" => { base = codepage(10_000); p.now.encoding = base; }
                    "ansicpg" => { base = codepage(n as u32); p.now.encoding = base; }
                    "f" if p.now.dest == Dest::Fonts => font = n,
                    "fcharset" => if let Some(e) = charset(n) { p.fonts.insert(font, e); },
                    "f" => p.now.encoding = p.fonts.get(&n).copied().unwrap_or(base),
                    "s" if p.now.dest == Dest::Styles => style = n,
                    "outlinelevel" if p.now.dest == Dest::Styles => { if (0..9).contains(&n) { p.styles.insert(style, n as u8 + 1); } }
                    "s" => p.level = p.styles.get(&n).copied(),
                    "outlinelevel" => p.level = (0..9).contains(&n).then(|| n as u8 + 1),
                    "pard" => p.level = None,
                    "yr" | "mo" | "dy" if p.now.dest == Dest::Created => p.out.created.push_str(&if word == "yr" { format!("{n:04}") } else { format!("-{n:02}") }),
                    "par" | "sect" | "page" | "row" | "nestrow" => p.end_paragraph(),
                    "line" => p.put("\n"),
                    "tab" | "cell" | "nestcell" => p.put("\t"),
                    "footnote" => p.put(" "),
                    "emdash" => p.put("—"), "endash" => p.put("–"), "bullet" => p.put("•"),
                    "lquote" => p.put("‘"), "rquote" => p.put("’"), "ldblquote" => p.put("“"), "rdblquote" => p.put("”"),
                    "emspace" | "enspace" | "qmspace" => p.put(" "),
                    _ => {}
                }
            }
            c if skip > 0 => { let _ = c; skip -= 1; }
            c => { if !p.units.is_empty() { p.flush(); } p.bytes.push(c); }
        }
    }
    p.flush();
    p.out.text = decode::newlines(p.out.text);
    p.out
}

fn charset(n: i32) -> Option<&'static Encoding> {
    Some(codepage(match n {
        0 => 1252, 77 => 10_000, 128 => 932, 129 => 949, 134 => 936, 136 => 950, 161 => 1253, 162 => 1254, 163 => 1258,
        177 => 1255, 178 => 1256, 186 => 1257, 204 => 1251, 222 => 874, 238 => 1250, _ => return None,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn t(s: &str) -> String { parse(s.as_bytes(), 1 << 20).text }
    #[test]
    fn texte_accents_et_destinations() {
        let doc = r"{\rtf1\ansi\ansicpg1252{\fonttbl{\f0\fcharset0 Arial;}{\f1\fcharset204 Arial Cyr;}}{\stylesheet{\s1\outlinelevel0 Titre 1;}}
{\info{\title Un \'e9t\'e9}{\author M.}{\creatim\yr2024\mo3\dy5\hr8}}{\header en-t\'eate}\pard\s1 Chapitre\par\pard\f0 caf\'e9 \u8364 ?\u-10179?\u-8704? \{x\}\tab y\line
{\field{\*\fldinst{HYPERLINK http://a}}{\fldrslt lien}}{\pict\wmetafile8 0102ab}{\*\inconnu non}\emdash{\f1 \'cf\'f0}\par{\*\bin4 }}}}fin}";
        let r = parse(doc.as_bytes(), 1 << 20);
        assert_eq!(r.text, "Chapitre\ncafé €😀 {x}\ty\nlien—Пр\nfin");
        assert_eq!((r.title.as_str(), r.author.as_str(), r.created.as_str()), ("Un été", "M.", "2024-03-05"));
        assert_eq!((r.headings.len(), r.headings[0].level, r.headings[0].title.trim()), (1, 1, "Chapitre"));
    }
    #[test]
    fn abime() {
        for s in ["{\\rtf1", "{\\rtf1\\", "{\\rtf1\\'", "{\\rtf1\\'e", "{\\rtf1\\bin99999999999 x", "{\\rtf1\\bin2000000000 x", "}}}}{\\rtf1 a", "{\\rtf1\\u", "{\\rtf1\\uc0\\u233 a}"] { t(s); }
        assert_eq!(t("{\\rtf1\\uc0\\u233 a}"), "éa");
        assert_eq!(t(&format!("{}a", "{".repeat(200_000))), "a");
    }
}
