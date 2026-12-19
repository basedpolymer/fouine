//! iWork, Illustrator, Sketch, Figma, InDesign : ce qu'ils laissent lire, et un refus qui dit le geste sinon.
use crate::{ExtractOptions, archive::{Archive, natural}, guard, iwa, paginate::{Heading, Pager}, pdf};
use fouine_core::{DocMeta, Extraction, FouineError, Result};
use serde_json::Value;
use std::path::Path;

const MAX_PDF: usize = 512 << 20;
pub const PREVIEW: &str = "QuickLook/Preview.pdf";
pub const NO_TEXT: &str = "iWork document without readable text (the cells of Numbers are not read)";
pub const UNREADABLE: &str = "iWork document without a QuickLook preview, and its Index/*.iwa do not decode";
const SKETCH_PREVIEW: &str = "previews/preview.png";

fn skipped(why: &str) -> FouineError { FouineError::Skipped(why.into()) }

/// Un document iWork d'avant 2013 porte son aperçu en PDF, aux vraies pages ; depuis, le texte se
/// lit dans ses `.iwa`.
pub fn read_iwork(path: &Path, ext: &str, o: &ExtractOptions) -> Result<Extraction> {
    let from_index = |mut a: Archive| match iwa::read(&mut a, ext, o) {
        iwa::Read::Text(out) => Ok(*out),
        iwa::Read::NoText => Err(skipped(NO_TEXT)),
        iwa::Read::Undecodable => Err(FouineError::Extraction(UNREADABLE.into())),
    };
    if path.is_dir() {
        let preview = path.join(PREVIEW);
        if preview.is_file() { return pdf::read(&preview, "pdf", o) }
        // Un paquet (dossier) range ses `.iwa` dans `Index.zip`.
        let index = path.join("Index.zip");
        if !index.is_file() { return Err(FouineError::Extraction(UNREADABLE.into())) }
        return from_index(Archive::open(&index)?);
    }
    // Un « .key » est souvent une clé de chiffrement.
    if guard::read_up_to(path, 4)?.0 != b"PK\x03\x04" { return Err(skipped("not an iWork document")); }
    let mut a = Archive::open(path)?;
    if a.has(PREVIEW) { return pdf::read_bytes(a.read(PREVIEW)?, o) }
    from_index(a)
}

/// Un « .ai » compatible EST un PDF, parfois derrière un en-tête PostScript.
pub fn read_illustrator(path: &Path, ext: &str, o: &ExtractOptions) -> Result<Extraction> {
    let (head, _) = guard::read_up_to(path, 1024)?;
    match head.windows(5).position(|w| w == b"%PDF-") {
        None => Err(skipped("ai: no PDF layer — save with “Create PDF Compatible File”")),
        Some(0) => pdf::read(path, ext, o),
        Some(at) => pdf::read_bytes(guard::read_up_to(path, MAX_PDF)?.0.split_off(at), o),
    }
}

/// Une page de Sketch, une page : son nom, ceux de ses planches, puis ses textes.
pub fn read_sketch(path: &Path, _ext: &str, o: &ExtractOptions) -> Result<Extraction> {
    let none = || skipped("sketch: no document.json — not a Sketch file");
    if !guard::read_up_to(path, 2)?.0.starts_with(b"PK") { return Err(none()); }
    let mut a = Archive::open(path)?;
    let document: Value = serde_json::from_slice(&a.optional("document.json").ok_or_else(none)?).unwrap_or_default();
    let mut files: Vec<String> = document["pages"].as_array().into_iter().flatten().filter_map(|p| p["_ref"].as_str())
        .map(|r| if r.ends_with(".json") { r.into() } else { format!("{r}.json") }).filter(|f| a.has(f)).collect();
    if files.is_empty() {
        files = a.names().iter().filter(|n| n.starts_with("pages/") && n.ends_with(".json")).cloned().collect();
        files.sort_by(|a, b| natural(a, b));
    }
    if files.is_empty() { return Err(none()); }
    let title = ["name", "documentName"].iter().find_map(|k| document[k].as_str()).filter(|t| !t.is_empty()).map(Into::into);
    let mut pager = Pager::new(&o.limits, DocMeta { title, ..Default::default() });
    for file in files {
        let page: Value = a.read(&file).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default();
        let name = page["name"].as_str().unwrap_or("").to_string();
        let (mut boards, mut texts) = (Vec::new(), Vec::new());
        walk(&page, 0, &mut boards, &mut texts);
        let lines: Vec<&str> = std::iter::once(name.as_str()).chain(boards).chain(texts).filter(|t| !t.trim().is_empty()).collect();
        pager.headed(lines.join("\n"), &[Heading { offset: 0, level: 1, title: name.clone() }], true);
        if pager.full() { break; }
    }
    let mut out = pager.finish();
    if o.images && a.has(SKETCH_PREVIEW) { out.page_count += 1; out.ocr_candidates.push(out.page_count); }
    Ok(out)
}

fn walk<'a>(node: &'a Value, depth: usize, boards: &mut Vec<&'a str>, texts: &mut Vec<&'a str>) {
    if depth > 64 { return; }
    let name = node["name"].as_str();
    match node["_class"].as_str() {
        Some("artboard" | "symbolMaster") => boards.extend(name),
        Some("text") => texts.extend(node["attributedString"]["string"].as_str().filter(|t| !t.trim().is_empty()).or(name)),
        _ => {}
    }
    for layer in node["layers"].as_array().into_iter().flatten() { walk(layer, depth + 1, boards, texts); }
}

/// L'image qu'une maquette laisse voir d'elle-même.
pub fn preview(path: &Path, ext: &str) -> Result<Option<Vec<u8>>> {
    let data = match ext {
        "indd" => {
            let (mut head, _) = guard::read_up_to(path, 2 << 20)?;
            let at = head.windows(3).position(|w| w == [0xFF, 0xD8, 0xFF]).into_iter().chain(head.windows(8).position(|w| w == b"\x89PNG\r\n\x1a\n")).min();
            at.map(|at| head.split_off(at))
        }
        _ if guard::read_up_to(path, 2)?.0 != b"PK" => None,
        _ => Archive::open(path)?.optional(if ext == "fig" { "thumbnail.png" } else { SKETCH_PREVIEW }),
    };
    Ok(data.filter(|d| imagesize::blob_size(d).is_ok()))
}

/// Le PDF rangé dans un document iWork ou derrière un en-tête PostScript ; `None` quand un fichier
/// PDF se lit directement.
pub fn inner_pdf(path: &Path, ext: &str) -> Result<Option<Vec<u8>>> {
    if path.is_dir() { return Ok(None) }
    if ext != "ai" { return Archive::open(path)?.read(PREVIEW).map(Some) }
    match guard::read_up_to(path, 1024)?.0.windows(5).position(|w| w == b"%PDF-") {
        Some(at) if at > 0 => Ok(Some(guard::read_up_to(path, MAX_PDF)?.0.split_off(at))),
        _ => Ok(None),
    }
}

/// Figma et InDesign : seul l'aperçu se lit, par reconnaissance, si les images sont allumées.
pub fn read_preview(path: &Path, ext: &str, o: &ExtractOptions) -> Result<Extraction> {
    let found = o.images && preview(path, ext)?.is_some();
    if !found { return Err(skipped(if ext == "fig" { "fig: no text layer readable — export the frames as PDF or SVG" } else { "indd: no readable text — export as PDF or IDML" })); }
    Ok(Extraction { page_count: 1, ocr_candidates: vec![1], ..Default::default() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{extract, zipped};
    #[test]
    fn refus_nommes() {
        assert_eq!(extract("a.key", b"-----BEGIN PRIVATE KEY-----"), Err(skipped("not an iWork document")));
        assert_eq!(extract("a.pages", &zipped(&[("Index/Document.iwa", "x")])), Err(FouineError::Extraction(UNREADABLE.into())));
        assert_eq!(extract("a.numbers", &zipped(&[("Index/Document.iwa", "")])), Err(skipped(NO_TEXT)));
        assert!(matches!(extract("a.ai", b"%!PS-Adobe-3.0"), Err(FouineError::Skipped(_))));
        assert!(matches!(extract("a.sketch", b"x"), Err(FouineError::Skipped(_))));
    }
}
