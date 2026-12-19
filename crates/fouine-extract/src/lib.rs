//! Lire un document : du fichier aux pages de texte.
//!
//! Chaque lecture tourne dans un processus à part ([`WorkerPool`]) : PDFium n'est pas
//! réentrant, et un fichier piégé ne doit emporter ni bloquer la passe.
mod archive;
mod cite;
mod date;
mod decode;
mod design;
mod djvu;
mod epub;
mod excel;
mod guard;
mod html;
mod images;
mod lang;
mod mail;
mod markup;
mod media;
mod ole;
mod ooxml;
mod paginate;
mod pdf;
mod plain;
mod powerpoint;
mod probe;
pub mod process;
mod render;
mod rtf;
mod sheet;
mod tool;
mod word;
mod worker;
mod xml;
#[cfg(test)]
mod parite;

pub use date::parse as parse_date;
pub use pdf::{Line, check_pdfium, column_order, pdfium};
pub use lang::detect_language;
pub use html::{to_text as html_to_text, unescape as html_unescape};
pub use plain::copied;
pub use media::{EXTENSIONS as MEDIA_EXTENSIONS, Media, WINDOW, timestamp, windows};
pub use paginate::{fold_typography, rejoin};
pub use render::{Raster, render};
pub use worker::{WORKER_ARG, WorkerPool, worker_main};

use fouine_core::{ExtractLimits, Extraction, FouineError, Result};
use std::{collections::BTreeSet, path::Path};

/// Ce que les réglages allument.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct ExtractOptions { pub images: bool, pub media: bool,
    /// Plus longue durée à transcrire, en minutes ; 0 : seulement les balises.
    #[serde(default)]
    pub transcribe_minutes: u32,
    pub limits: ExtractLimits }

/// Au-delà, le schéma ne sait plus numéroter (`doc * 100 000 + page`).
pub(crate) const MAX_PAGE: u32 = 99_999;

type Read = fn(&Path, &str, &ExtractOptions) -> Result<Extraction>;

#[derive(PartialEq)]
enum When { Always, Images, Media }

struct Format {
    exts: &'static [&'static str],
    read: Read,
    /// Pages fabriquées par Fouine : soumises à `max_split_pages`.
    split: bool,
    /// Livres et articles : le DOI ou l'ISBN des premières pages est le leur. Celui d'un courriel
    /// ou d'une note désigne un autre document.
    cited: bool,
    when: When,
}

const fn format(exts: &'static [&'static str], read: Read, split: bool) -> Format {
    Format { exts, read, split, cited: false, when: When::Always }
}
const fn cited(format: Format) -> Format { Format { cited: true, ..format } }

const FORMATS: &[Format] = &[
    format(plain::DOCUMENTS, plain::read_document, true),
    format(plain::SOURCES, plain::read_source, true),
    format(&["html", "htm"], html::read, true),
    cited(format(&["pdf"], pdf::read, false)),
    cited(format(&["docx", "odt", "ods", "odp", "xlsx", "pptx"], ooxml::read, true)),
    cited(format(&["doc", "rtf", "rtfd"], word::read, true)),
    format(&["xls"], excel::read, true),
    format(&["ppt"], powerpoint::read, true),
    cited(format(&["epub"], epub::read, true)),
    format(mail::MAILS, mail::read, true),
    format(&["mbox"], mail::read_mbox, true),
    format(&["msg"], mail::read_msg, true),
    format(&["webarchive"], markup::read_webarchive, true),
    format(&["xml", "xsd", "xsl", "xslt", "svg", "plist"], markup::read_xml, true),
    format(&["ipynb"], markup::read_notebook, true),
    format(&["srt", "vtt"], markup::read_subtitles, true),
    cited(format(&["djvu", "djv"], djvu::read, false)),
    format(&["cbz", "cbr", "cb7"], images::read_comic, false),
    format(&["pages", "numbers", "key"], design::read_iwork, false),
    format(&["ai"], design::read_illustrator, false),
    format(&["sketch"], design::read_sketch, true),
    format(&["fig", "indd"], design::read_preview, false),
    Format { when: When::Images, ..format(images::EXTENSIONS, images::read, false) },
    Format { when: When::Images, ..format(images::RAW, images::read, false) },
    Format { when: When::Media, ..format(media::EXTENSIONS, media::read, true) },
];

impl Format {
    fn enabled(&self, options: &ExtractOptions) -> bool {
        match self.when { When::Always => true, When::Images => options.images, When::Media => options.media }
    }
}

/// Extensions prises en charge avec ces options (minuscules, sans point).
pub fn supported_extensions(options: &ExtractOptions) -> BTreeSet<&'static str> {
    FORMATS.iter().filter(|f| f.enabled(options)).flat_map(|f| f.exts.iter().copied()).collect()
}

/// Lit `path` dans CE processus. `ext` vient de la base, pas du nom : minuscule, sans point.
pub fn extract(path: &Path, ext: &str, options: &ExtractOptions) -> Result<Extraction> {
    let format = FORMATS.iter().find(|f| f.enabled(options) && f.exts.contains(&ext))
        .ok_or_else(|| FouineError::Unsupported { ext: ext.into() })?;
    // D'un film on ne lit que les balises : son poids ne compte pas.
    guard::check(path, if format.when == When::Media { u64::MAX } else { options.limits.max_file_bytes })?;
    let mut out = (format.read)(path, ext, options).map_err(|e| match e {
        FouineError::Extraction(_) if guard::starts_empty(path) => FouineError::Skipped("the file starts with empty blocks: unfinished download or copy?".into()),
        // Comme le Swift : « mkv: ffmpeg is missing (missing-tool:ffmpeg) ».
        FouineError::Skipped(m) if fouine_core::tool::missing_in(&m).is_some() => FouineError::Skipped(format!("{ext}: {m}")),
        e => e,
    })?;
    if format.split { paginate::cap_pages(&mut out, options.limits.max_split_pages); }
    for page in &mut out.pages { paginate::fold_typography(&mut page.text); }
    out.meta.lang = Some(detect_language(&out.pages));
    if format.cited { cite::identify(&mut out.meta, &out.pages, out.page_count); }
    out.meta.fingerprint = cite::fingerprint(&out.pages);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn telechargement_inacheve_et_film_trop_gros() {
        for name in ["a.pdf", "a.docx", "a.txt"] {
            assert!(matches!(extract(name, &[0; 9000]), Err(FouineError::Skipped(m)) if m.contains("unfinished")), "{name}");
        }
        assert!(matches!(extract("a.docx", &[0; 12]), Err(FouineError::Extraction(_))));
        let mut options = ExtractOptions { media: true, ..Default::default() };
        options.limits.max_file_bytes = 10;
        assert!(matches!(extract_with("a.txt", &[b'a'; 11], &options), Err(FouineError::FileTooLarge { bytes: 11 })));
        assert!(!matches!(extract_with("a.mkv", &[b'a'; 11], &options), Err(FouineError::FileTooLarge { .. })));
    }

    /// Lit des octets comme s'ils étaient un fichier de ce nom.
    pub fn extract(name: &str, data: &[u8]) -> Result<Extraction> { extract_with(name, data, &ExtractOptions::default()) }
    pub fn extract_with(name: &str, data: &[u8], options: &ExtractOptions) -> Result<Extraction> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(name);
        std::fs::write(&path, data).unwrap();
        super::extract(&path, &archive::extension(name), options)
    }

    pub fn zipped(files: &[(&str, &str)]) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, text) in files {
            zip.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(text.as_bytes()).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }
}
