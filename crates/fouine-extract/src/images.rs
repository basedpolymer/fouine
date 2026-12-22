//! Images et archives d'images : aucune lettre à lire ici, mais des pages à reconnaître.
use crate::{ExtractOptions, MAX_PAGE, archive::Archive, date, guard, render};
use fouine_core::{DocMeta, Extraction, FouineError, Result};
use std::{fs::File, io::{BufReader, Cursor, Read, Seek, SeekFrom}, path::Path};

pub const EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "heic", "heif", "tif", "tiff", "avif", "webp", "gif", "bmp", "psd"];
/// Négatifs d'appareil photo : leur première image est une vignette, ses dimensions ne disent rien.
pub const RAW: &[&str] = &["cr2", "nef", "raf", "dng", "arw", "rw2", "orf"];
/// Sous ces planchers, une vignette ou une icône : rien de lisible.
const MIN_BYTES: u64 = 8 << 10;
const MIN_SIDE: usize = 300;

fn scanned(pages: u32, meta: DocMeta) -> Extraction { Extraction { page_count: pages, ocr_candidates: (1..=pages).collect(), meta, ..Default::default() } }

/// cbz, cbr, cb7 : une image, une page.
pub fn read_comic(path: &Path, _ext: &str, _o: &ExtractOptions) -> Result<Extraction> {
    let count = Archive::open(path)?.images(&[]).len() as u32;
    if count == 0 { return Err(FouineError::Extraction("comic archive with no image".into())); }
    if count > MAX_PAGE { return Err(FouineError::Extraction(format!("document too long: {count} pages, limit {MAX_PAGE}"))); }
    Ok(scanned(count, DocMeta::default()))
}

pub fn read(path: &Path, ext: &str, _o: &ExtractOptions) -> Result<Extraction> {
    let bytes = std::fs::metadata(path).map_err(guard::io_error)?.len();
    if bytes < MIN_BYTES { return Err(FouineError::Skipped(format!("image file below the OCR weight floor: {bytes} bytes"))); }
    if !RAW.contains(&ext) {
        let size = imagesize::size(path).map_err(|e| FouineError::Extraction(format!("unreadable image: {e}")))?;
        if size.width < MIN_SIDE || size.height < MIN_SIDE { return Err(FouineError::Skipped(format!("image below the OCR size floor: {}x{} px", size.width, size.height))); }
    }
    // Un scanner de bureau rend un TIFF de plusieurs pages.
    let pages = if matches!(ext, "tif" | "tiff") { tiff_pages(path).unwrap_or(1).max(1) } else { 1 };
    if pages > MAX_PAGE { return Err(FouineError::Extraction(format!("document too long: more than {MAX_PAGE} pages"))); }
    Ok(scanned(pages, DocMeta { doc_date: if bytes < 512 << 20 { taken(path) } else { None }, ..Default::default() }))
}

/// La prise de vue : la seule date d'une photo qui dise quelque chose.
fn taken(path: &Path) -> Option<f64> {
    // Un champ illisible n'efface pas les autres.
    let exif = exif::Reader::new().continue_on_error(true).read_from_container(&mut BufReader::new(File::open(path).ok()?))
        .or_else(|e| e.distill_partial_result(|_| {})).ok()?;
    [exif::Tag::DateTimeOriginal, exif::Tag::DateTimeDigitized].iter().find_map(|tag| match &exif.get_field(*tag, exif::In::PRIMARY)?.value {
        exif::Value::Ascii(lines) => date::parse(&String::from_utf8_lossy(lines.first()?)),
        _ => None,
    })
}

/// Comment l'appareil était tenu, quand la photo elle-même ne le dit pas.
pub fn orientation(data: &[u8]) -> Option<image::metadata::Orientation> {
    let exif = exif::Reader::new().continue_on_error(true).read_from_container(&mut Cursor::new(data))
        .or_else(|e| e.distill_partial_result(|_| {})).ok()?;
    let turn = exif.get_field(exif::Tag::Orientation, exif::In::PRIMARY)?.value.get_uint(0)?;
    image::metadata::Orientation::from_exif(turn as u8)
}

/// Fait de la n-ième image d'un TIFF la première : les décodeurs ne lisent que celle-là.
pub fn start_tiff_at(data: &mut [u8], nth: usize) -> Option<()> {
    let little = data.starts_with(b"II*\0");
    if !little && !data.starts_with(b"MM\0*") { return None }
    let bytes = |at: usize, n: usize| data.get(at..at.checked_add(n)?);
    let next = |at: usize| { let b = bytes(at, 4)?.try_into().ok()?; Some(if little { u32::from_le_bytes(b) } else { u32::from_be_bytes(b) } as usize) };
    let mut at = next(4)?;
    for _ in 0..nth {
        let b = bytes(at, 2)?.try_into().ok()?;
        at = next(at + 2 + 12 * usize::from(if little { u16::from_le_bytes(b) } else { u16::from_be_bytes(b) }))?;
        if at == 0 { return None }
    }
    let at = at as u32;
    data[4..8].copy_from_slice(&if little { at.to_le_bytes() } else { at.to_be_bytes() });
    Some(())
}

/// Les dimensions de chaque page d'une photo : plusieurs pour un TIFF. `None` : illisibles d'ici.
pub fn sizes(path: &Path, ext: &str) -> Result<Vec<Option<(u32, u32)>>> {
    let pages = if matches!(ext, "tif" | "tiff") { tiff_pages(path).unwrap_or(1).clamp(1, MAX_PAGE) } else { 1 };
    if pages == 1 { return Ok(vec![None]) }
    let mut data = render::read(path)?;
    let Some(first) = data.get(4..8).map(<[u8]>::to_vec) else { return Ok(vec![None]) };
    Ok((0..pages as usize).map(|nth| {
        data[4..8].copy_from_slice(&first);
        start_tiff_at(&mut data, nth)?;
        render::size(&data)
    }).collect())
}

/// La chaîne des répertoires d'un TIFF. Elle peut tourner en rond : au-delà du plafond, on refuse.
fn tiff_pages(path: &Path) -> Option<u32> {
    let mut f = File::open(path).ok()?;
    let mut head = [0; 8];
    f.read_exact(&mut head).ok()?;
    let little = &head[..2] == b"II";
    let u32_of = |b: [u8; 4]| if little { u32::from_le_bytes(b) } else { u32::from_be_bytes(b) };
    let mut at = u32_of([head[4], head[5], head[6], head[7]]);
    let (mut pages, mut seen) = (0, std::collections::HashSet::new());
    while at != 0 && pages <= MAX_PAGE && seen.insert(at) {
        let (mut count, mut next) = ([0; 2], [0; 4]);
        f.seek(SeekFrom::Start(at.into())).ok()?;
        if f.read_exact(&mut count).is_err() { break; }
        let entries = if little { u16::from_le_bytes(count) } else { u16::from_be_bytes(count) };
        pages += 1;
        f.seek(SeekFrom::Current(i64::from(entries) * 12)).ok()?;
        if f.read_exact(&mut next).is_err() { break; }
        at = u32_of(next);
    }
    Some(pages)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{extract, extract_with};
    /// Deux pages de 400 × 500, une date, et de quoi passer le plancher de poids.
    fn tiff(looping: bool) -> Vec<u8> {
        let field = |tag: u16, kind: u16, count: u32, value: u32| [&tag.to_le_bytes()[..], &kind.to_le_bytes(), &count.to_le_bytes(), &value.to_le_bytes()].concat();
        let directory = |next: u32| [&3u16.to_le_bytes()[..], &field(0x100, 4, 1, 400), &field(0x101, 4, 1, 500), &field(0x8769, 4, 1, 92), &next.to_le_bytes()].concat();
        let exif = [&1u16.to_le_bytes()[..], &field(0x9003, 2, 20, 110), &[0; 4]].concat();
        let mut out = [&b"II*\0\x08\0\0\0"[..], &directory(50), &directory(if looping { 8 } else { 0 }), &exif, b"2024:03:05 10:00:00\0"].concat();
        out.resize(9000, 0);
        out
    }
    #[test]
    fn tiff_de_deux_pages() {
        let on = ExtractOptions { images: true, ..Default::default() };
        for looping in [false, true] {
            let out = extract_with("a.tiff", &tiff(looping), &on).unwrap();
            assert_eq!((out.page_count, &out.ocr_candidates[..], out.meta.doc_date), (2, &[1, 2][..], Some(1_709_640_000.0)));
        }
        assert_eq!(extract("a.tiff", &tiff(false)), Err(FouineError::Unsupported { ext: "tiff".into() }));
        assert!(matches!(extract_with("a.png", b"petit", &on), Err(FouineError::Skipped(m)) if m.ends_with(": 5 bytes")));
        assert!(matches!(extract_with("a.png", &[1; 9000], &on), Err(FouineError::Extraction(_))));
    }
}
