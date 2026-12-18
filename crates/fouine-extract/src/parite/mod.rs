//! Les essais du Swift (`Tests/FouineExtractTests`), portés un fichier pour un fichier, avec les
//! mêmes données et les mêmes attentes. Les aides reprennent celles de `Fixtures.swift`.
#![allow(dead_code)] // toutes ne servent pas encore
use fouine_core::{Extraction, Result};
use std::{io::Write, path::{Path, PathBuf}};

#[path = "../../tests/aide/pdf.rs"]
mod pdf;
#[allow(unused_imports)]
pub use pdf::{drawn, escaped, filler, pdf, placed};

mod ancien_office;
mod archives;
mod cellules;
mod cesures;
mod corpus;
mod courriels;
mod dates;
mod dessin;
mod echeances;
mod encodages;
mod gardes;
mod images;
mod lecteurs;
mod medias;
mod pdfs;
mod recopies;
mod rendus;
mod silence;
mod sous_titres;
mod techniques;
mod textes;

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


/// Le texte de toutes les pages, bout à bout.
pub fn joined(e: &Extraction) -> String { e.pages.iter().map(|p| p.text.as_str()).collect() }
