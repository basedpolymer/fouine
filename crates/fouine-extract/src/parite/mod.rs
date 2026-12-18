//! Les essais du Swift (`Tests/FouineExtractTests`), portés un fichier pour un fichier, avec les
//! mêmes données et les mêmes attentes. Les aides reprennent celles de `Fixtures.swift`.
#![allow(dead_code)] // toutes ne servent pas encore
use fouine_core::{Extraction, Result};
use std::{io::Write, path::{Path, PathBuf}};

mod archives;
mod corpus;

pub fn tmp() -> tempfile::TempDir { tempfile::tempdir().unwrap() }

/// Les options de l'application : images et médias lus.
pub fn options() -> crate::ExtractOptions { crate::ExtractOptions { images: true, media: true, ..Default::default() } }

/// Lit un fichier par son extension, dans ce processus.
pub fn read(path: &Path) -> Result<Extraction> { read_with(path, &options()) }
pub fn read_with(path: &Path, o: &crate::ExtractOptions) -> Result<Extraction> {
    crate::extract(path, &crate::archive::extension(&path.to_string_lossy()), o)
}

/// Écrit `data` dans `dir/name` et le lit.
pub fn read_bytes(dir: &Path, name: &str, data: &[u8]) -> Result<Extraction> { read(&write(dir, name, data)) }

pub fn write(dir: &Path, name: &str, data: &[u8]) -> PathBuf {
    let path = dir.join(name);
    if let Some(parent) = path.parent() { std::fs::create_dir_all(parent).unwrap(); }
    std::fs::write(&path, data).unwrap();
    path
}

/// `Fixtures.makeArchive` : un ZIP, entrées dans l'ordre donné.
pub fn zip(dir: &Path, name: &str, entries: &[(&str, &[u8])]) -> PathBuf {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (entry, data) in entries {
        zip.start_file(*entry, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(data).unwrap();
    }
    write(dir, name, &zip.finish().unwrap().into_inner())
}

/// La même archive par `bsdtar`, au format donné (`7zip`, `ustar`…) ; `None` sans l'outil.
pub fn bsdtar(dir: &Path, name: &str, format: &str, entries: &[(&str, &[u8])]) -> Option<PathBuf> {
    let tool = crate::tool::find("bsdtar")?;
    let staging = tempfile::tempdir().unwrap();
    for (entry, data) in entries { write(staging.path(), entry, data); }
    let out = dir.join(name);
    let names: Vec<&str> = entries.iter().map(|e| e.0).collect();
    let ok = std::process::Command::new(tool).args(["--format", format, "-cf"]).arg(&out).arg("-C").arg(staging.path())
        .arg("--").args(names).status().unwrap().success();
    assert!(ok, "bsdtar n'a pas écrit {name}");
    Some(out)
}

pub fn xml(body: &str) -> String { format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n{body}") }

/// `Fixtures.pngBytes` : la signature PNG et un octet témoin.
pub fn png(marker: u8) -> Vec<u8> { vec![0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, marker] }

/// `Fixtures.filler`.
pub fn filler(marker: &str, lines: usize) -> Vec<String> {
    (0..lines).map(|i| format!("{marker} ligne {i} chromatographie enthalpie polymere azote")).collect()
}

/// `Fixtures.makePDF` : Helvetica 12, une ligne tous les 16 points depuis le haut.
pub fn pdf(pages: &[Vec<String>]) -> Vec<u8> {
    let font = 3 + 2 * pages.len();
    let mut objects = vec!["<</Type/Catalog/Pages 2 0 R>>".to_string(),
                           format!("<</Type/Pages/Kids[{}]/Count {}>>", (0..pages.len()).map(|i| format!("{} 0 R", 3 + 2 * i)).collect::<Vec<_>>().join(" "), pages.len())];
    for (i, lines) in pages.iter().enumerate() {
        let mut show = String::from("BT /F1 12 Tf");
        let mut y = 740;
        for line in lines {
            // WinAnsi : les lettres accentuées en octal.
            let text: String = line.chars().map(|c| match c {
                '(' | ')' | '\\' => format!("\\{c}"),
                c if c.is_ascii() => c.to_string(),
                c => format!("\\{:03o}", u32::from(c).min(255)),
            }).collect();
            show.push_str(&format!(" 1 0 0 1 40 {y} Tm ({text}) Tj"));
            y -= 16;
            if y < 40 { break }
        }
        show.push_str(" ET");
        objects.push(format!("<</Type/Page/Parent 2 0 R/MediaBox[0 0 612 792]/Contents {} 0 R/Resources<</Font<</F1 {font} 0 R>>>>>>", 4 + 2 * i));
        objects.push(format!("<</Length {}>>stream\n{show}\nendstream", show.len()));
    }
    objects.push("<</Type/Font/Subtype/Type1/BaseFont/Helvetica/Encoding/WinAnsiEncoding>>".into());
    let (mut out, mut offsets) = (String::from("%PDF-1.4\n"), Vec::new());
    for (i, o) in objects.iter().enumerate() { offsets.push(out.len()); out.push_str(&format!("{} 0 obj{o}endobj\n", i + 1)); }
    let start = out.len();
    out.push_str(&format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1));
    for o in offsets { out.push_str(&format!("{o:010} 00000 n \n")); }
    out.push_str(&format!("trailer<</Size {}/Root 1 0 R>>\nstartxref\n{start}\n%%EOF\n", objects.len() + 1));
    out.into_bytes()
}

/// Le texte de toutes les pages, bout à bout.
pub fn joined(e: &Extraction) -> String { e.pages.iter().map(|p| p.text.as_str()).collect() }
