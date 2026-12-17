//! PDF, par PDFium.
use crate::{ExtractOptions, MAX_PAGE, date, paginate};
use fouine_core::{DocMeta, Extraction, FouineError, PageSource, PageText, Result};
use pdfium_render::prelude::*;
use std::{path::{Path, PathBuf}, sync::OnceLock};

/// `FOUINE_PDFIUM`, à côté de l'exécutable, puis le système.
fn library() -> std::result::Result<Pdfium, String> {
    let fail = |e: PdfiumError| format!("PDFium is missing or unusable (set FOUINE_PDFIUM): {e}");
    if let Some(forced) = std::env::var_os("FOUINE_PDFIUM") {
        return Pdfium::bind_to_library(forced).map(Pdfium::new).map_err(fail);
    }
    let exe = std::env::current_exe().and_then(std::fs::canonicalize).unwrap_or_default();
    let dir = exe.parent().map(PathBuf::from).unwrap_or_default();
    let near = ["../lib/fouine/libpdfium.so", "libpdfium.so"].map(|p| dir.join(p));
    match near.iter().find(|p| p.is_file()) {
        Some(path) => Pdfium::bind_to_library(path),
        None => Pdfium::bind_to_system_library(),
    }.map(Pdfium::new).map_err(fail)
}

/// Lève si la bibliothèque manque : c'est l'installation qui est en cause, pas le document.
fn pdfium() -> Result<&'static Pdfium> {
    static LIBRARY: OnceLock<std::result::Result<Pdfium, String>> = OnceLock::new();
    LIBRARY.get_or_init(library).as_ref().map_err(|e| FouineError::Extraction(e.clone()))
}

/// À vérifier une fois avant une passe : sans PDFium, chaque PDF échouerait un par un.
pub fn check_pdfium() -> Result<()> { pdfium().map(|_| ()) }

pub fn read(path: &Path, _ext: &str, o: &ExtractOptions) -> Result<Extraction> {
    let document = pdfium()?.load_pdf_from_file(path, None).map_err(|e| match e {
        PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::PasswordError) => FouineError::Skipped("password-protected PDF".into()),
        PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::SecurityError) => FouineError::Skipped("PDF with an unsupported protection".into()),
        e => FouineError::Extraction(format!("unreadable PDF: {e}")),
    })?;
    let count = document.pages().len() as u32;
    if count > MAX_PAGE { return Err(FouineError::Extraction(format!("document too long: {count} pages, limit {MAX_PAGE}"))); }
    let mut out = Extraction { page_count: count, meta: metadata(&document), ..Default::default() };
    let mut budget = paginate::Budget::new(&o.limits);
    for index in 0..count {
        let raw = document.pages().get(index as i32).and_then(|p| p.text().map(|t| page_text(&t))).unwrap_or_default();
        let number = index + 1;
        if raw.trim().chars().count() < o.limits.ocr_threshold_chars { out.ocr_candidates.push(number); continue; }
        let text = budget.take(paginate::rejoin(&raw));
        if !text.trim().is_empty() { out.pages.push(PageText { page: number, text, source: PageSource::Native }); }
        if budget.cut { paginate::add_note(&mut out.meta, &format!("text cut at page {number} of {count}")); break; }
    }
    Ok(out)
}

/// Caractère par caractère : `all()` perd des fins de ligne.
fn page_text(text: &PdfPageText) -> String {
    let mut out = String::new();
    for c in text.chars().iter().filter_map(|c| c.unicode_char()) {
        match c {
            // Le trait d'union d'une fin de ligne, que PDFium signale au lieu de l'écrire.
            '\u{2}' | '\u{FFFE}' => out.push_str("-\n"),
            '\r' => {}
            '\n' if out.ends_with("-\n") => {}
            '\n' | '\t' => out.push(c),
            c if c.is_control() || c == '\u{FFFF}' => {}
            c => out.push(c),
        }
    }
    out
}

fn metadata(document: &PdfDocument) -> DocMeta {
    let get = |tag| document.metadata().get(tag).map(|t| t.value().trim().to_string()).filter(|v| !v.is_empty());
    DocMeta {
        title: get(PdfDocumentMetadataTagType::Title),
        author: get(PdfDocumentMetadataTagType::Author),
        doc_date: get(PdfDocumentMetadataTagType::CreationDate).and_then(|d| date::parse(&d)),
        ..Default::default()
    }
}
