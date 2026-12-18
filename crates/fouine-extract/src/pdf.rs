//! PDF, par PDFium.
use crate::{ExtractOptions, MAX_PAGE, Raster, date, paginate};
use fouine_core::{DocMeta, Extraction, FouineError, PageSource, PageText, Result};
use pdfium_render::prelude::*;
use std::{collections::HashSet, path::{Path, PathBuf}, sync::OnceLock};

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
pub fn pdfium() -> Result<&'static Pdfium> {
    static LIBRARY: OnceLock<std::result::Result<Pdfium, String>> = OnceLock::new();
    LIBRARY.get_or_init(library).as_ref().map_err(|e| FouineError::Extraction(e.clone()))
}

/// À vérifier une fois avant une passe : sans PDFium, chaque PDF échouerait un par un.
pub fn check_pdfium() -> Result<()> { pdfium().map(|_| ()) }

pub fn read(path: &Path, _ext: &str, o: &ExtractOptions) -> Result<Extraction> {
    extract(pdfium()?.load_pdf_from_file(path, None), o)
}

/// Un PDF rangé dans un autre document.
pub fn read_bytes(data: Vec<u8>, o: &ExtractOptions) -> Result<Extraction> {
    extract(pdfium()?.load_pdf_from_byte_vec(data, None), o)
}

fn opened(document: std::result::Result<PdfDocument, PdfiumError>) -> Result<PdfDocument> {
    document.map_err(|e| match e {
        PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::PasswordError) => FouineError::Skipped("password-protected PDF".into()),
        PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::SecurityError) => FouineError::Skipped("PDF with an unsupported protection".into()),
        PdfiumError::PdfiumLibraryInternalError(e) => FouineError::Extraction(format!("unreadable PDF: {e:?}")),
        e => FouineError::Extraction(format!("unreadable PDF: {e}")),
    })
}

/// L'image d'une page telle qu'un lecteur la montre, rotation comprise.
pub fn render(path: &Path, page: u32) -> Result<Raster> { draw(opened(pdfium()?.load_pdf_from_file(path, None))?, page) }
pub fn render_bytes(data: Vec<u8>, page: u32) -> Result<Raster> { draw(opened(pdfium()?.load_pdf_from_byte_vec(data, None))?, page) }

fn draw(document: PdfDocument, number: u32) -> Result<Raster> {
    let fail = |e: PdfiumError| FouineError::Ocr(format!("cannot draw page {number}: {e}"));
    let page = document.pages().get(number as i32 - 1).map_err(fail)?;
    let (width, height) = page_pixels(page.width().value, page.height().value)
        .ok_or_else(|| FouineError::Ocr(format!("page {number} has no surface")))?;
    let config = PdfRenderConfig::new().set_fixed_size(width as i32, height as i32).set_clear_color(PdfColor::WHITE);
    let bitmap = page.render_with_config(&config).map_err(fail)?;
    let rgba = bitmap.as_rgba_bytes();
    let (width, height) = (bitmap.width() as u32, bitmap.height() as u32);
    Ok(Raster { width, height, pixels: rgba.as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2]]).collect() })
}

/// La définition d'une page dont on connaît la taille en points.
fn page_pixels(width: f32, height: f32) -> Option<(u32, u32)> {
    let (w, h) = (f64::from(width), f64::from(height));
    if !(w > 0.0 && h > 0.0 && w.is_finite() && h.is_finite()) { return None }
    let scale = (DPI / 72.0).min((MAX_PIXELS / (w * h)).sqrt());
    Some((((w * scale).round() as u32).max(1), ((h * scale).round() as u32).max(1)))
}
const DPI: f64 = 150.0;
const MAX_PIXELS: f64 = 4e6;

fn extract(document: std::result::Result<PdfDocument, PdfiumError>, o: &ExtractOptions) -> Result<Extraction> {
    let document = opened(document)?;
    let count = document.pages().len() as u32;
    if count > MAX_PAGE { return Err(FouineError::Extraction(format!("document too long: {count} pages, limit {MAX_PAGE}"))); }
    let mut out = Extraction { page_count: count, meta: metadata(&document), ..Default::default() };
    chapters(&document, &mut out.meta);
    let (mut budget, mut labels) = (paginate::Budget::new(&o.limits), Vec::new());
    for index in 0..count {
        let number = index + 1;
        let page = document.pages().get(index as i32);
        if let Some(label) = page.as_ref().ok().and_then(|p| printed(p, number)) { labels.push((number, label)); }
        let raw = page.and_then(|p| p.text().map(|t| page_text(&t))).unwrap_or_default();
        if raw.trim().chars().count() < o.limits.ocr_threshold_chars { out.ocr_candidates.push(number); continue; }
        let text = budget.take(paginate::rejoin(&raw));
        if !text.trim().is_empty() { out.pages.push(PageText { page: number, text, source: PageSource::Native }); }
        if budget.cut { paginate::add_note(&mut out.meta, &format!("text cut at page {number} of {count}")); break; }
    }
    out.meta.page_labels = labels;
    Ok(out)
}

const MAX_LABEL: usize = 20;

/// Le numéro imprimé, quand il dit autre chose que le rang.
fn printed(page: &PdfPage, number: u32) -> Option<String> {
    let label = page.label()?.trim().chars().take(MAX_LABEL).collect::<String>();
    (!label.is_empty() && label != number.to_string()).then_some(label)
}

/// Les numéros imprimés de quelques pages, sans lire le texte : pour un index qui ne les a pas
/// rangés (venu du Mac). Une page hors du document n'en a pas.
pub fn labels(path: &Path, pages: &[u32]) -> Result<Vec<(u32, String)>> {
    let document = opened(pdfium()?.load_pdf_from_file(path, None))?;
    let count = document.pages().len() as u32;
    Ok(pages.iter().filter(|n| (1..=count).contains(*n))
        .filter_map(|&n| Some((n, printed(&document.pages().get(n as i32 - 1).ok()?, n)?))).collect())
}
/// Des signets qui se suivent en rond ne doivent pas tourner sans fin.
const MAX_BOOKMARKS: usize = 5_000;

/// Les signets, dans l'ordre où le lecteur les verrait.
fn chapters(document: &PdfDocument, meta: &mut DocMeta) {
    let mut todo: Vec<(PdfBookmark, u8)> = document.bookmarks().root().map(|b| (b, 1)).into_iter().collect();
    let mut seen = HashSet::new();
    for _ in 0..MAX_BOOKMARKS {
        let Some((mark, level)) = todo.pop() else { return };
        // (PDFium suit aussi l'action du signet quand il n'a pas de destination.)
        if let (Some(title), Some(page)) = (mark.title(), mark.destination().and_then(|d| d.page_index().ok())) && seen.insert((level, page, title.clone())) {
            paginate::add_chapter(meta, page as u32 + 1, level, &title);
        }
        todo.extend(mark.next_sibling().map(|b| (b, level)));
        if level < 16 { todo.extend(mark.first_child().map(|b| (b, level + 1))); }
    }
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

/// Des outils écrivent de l'UTF-8 là où le format attend un octet par lettre : « FrÃ©dÃ©ric ».
fn mended(value: &str) -> String {
    let bytes: Option<Vec<u8>> = value.chars().map(|c| u8::try_from(u32::from(c)).ok()).collect();
    bytes.filter(|b| !b.is_ascii()).and_then(|b| String::from_utf8(b).ok()).unwrap_or_else(|| value.into())
}

fn metadata(document: &PdfDocument) -> DocMeta {
    let get = |tag| document.metadata().get(tag).map(|t| mended(t.value().trim())).filter(|v| !v.is_empty());
    DocMeta {
        title: get(PdfDocumentMetadataTagType::Title),
        author: get(PdfDocumentMetadataTagType::Author),
        doc_date: get(PdfDocumentMetadataTagType::CreationDate).and_then(|d| date::parse(&d)),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn titres_mal_encodes() {
        for (raw, want) in [("FrÃ©dÃ©ric", "Frédéric"), ("Frédéric", "Frédéric"), ("œuvre Ã©", "œuvre Ã©"), ("plain", "plain")] { assert_eq!(super::mended(raw), want); }
    }
}
