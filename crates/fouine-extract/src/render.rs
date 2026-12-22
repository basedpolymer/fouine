//! L'image d'une page, pour la reconnaissance : la même numérotation que la lecture.
use crate::{ExtractOptions, archive::Archive, design, djvu, guard, images, ooxml, pdf, tool};
use fouine_core::{FouineError, Result};
use image::{DynamicImage, ImageDecoder, ImageReader, RgbImage, imageops::FilterType};
use std::{ffi::OsStr, io::Cursor, path::Path};

/// Huit bits, rouge vert bleu, ligne à ligne depuis le haut.
#[derive(Debug, Clone, PartialEq)]
pub struct Raster { pub width: u32, pub height: u32, pub pixels: Vec<u8> }

impl Raster {
    /// Réduite pour que son grand côté tienne dans `side` pixels.
    pub fn within(self, side: u32) -> Result<Self> {
        if self.width.max(self.height) <= side { return Ok(self) }
        let image = RgbImage::from_raw(self.width, self.height, self.pixels).ok_or_else(|| bad("not an image"))?;
        Ok(raster(DynamicImage::ImageRgb8(image).resize(side, side, FilterType::CatmullRom), side))
    }

    /// Sans perte.
    pub fn webp(&self) -> Result<Vec<u8>> {
        let image = RgbImage::from_raw(self.width, self.height, self.pixels.clone()).ok_or_else(|| bad("not an image"))?;
        let mut out = Vec::new();
        image.write_with_encoder(image::codecs::webp::WebPEncoder::new_lossless(&mut out)).map_err(bad)?;
        Ok(out)
    }

    pub fn png(self) -> Result<Vec<u8>> {
        let image = RgbImage::from_raw(self.width, self.height, self.pixels).ok_or_else(|| bad("not an image"))?;
        let mut out = Cursor::new(Vec::new());
        image.write_to(&mut out, image::ImageFormat::Png).map_err(bad)?;
        Ok(out.into_inner())
    }
}

/// Une photo de page tient en 4096 pixels de côté ; au-delà, des pixels sans lettres de plus.
const MAX_SIDE: u32 = 4096;
const MAX_IMAGE: usize = 512 << 20;
/// Décompressée, une image ne doit pas manger la mémoire du lecteur.
const MAX_DECODED: u64 = 1 << 30;

fn bad(e: impl std::fmt::Display) -> FouineError { FouineError::Ocr(format!("unreadable image: {e}")) }
fn missing(page: u32) -> FouineError { FouineError::Ocr(format!("no image for page {page}")) }

/// Dessine `page` dans CE processus. `ext` vient de la base, comme pour la lecture.
pub fn render(path: &Path, ext: &str, page: u32, options: &ExtractOptions) -> Result<Raster> {
    guard::check(path, options.limits.max_file_bytes)?;
    let nth = page.checked_sub(1).ok_or_else(|| missing(page))? as usize;
    match ext {
        "pdf" => pdf::render(path, page),
        "ai" | "pages" | "numbers" | "key" => match design::inner_pdf(path, ext)? {
            Some(data) => pdf::render_bytes(data, page),
            None if path.is_dir() => pdf::render(&path.join(design::PREVIEW), page),
            None => pdf::render(path, page),
        },
        "djvu" | "djv" => djvu::render(path, page),
        "cbz" | "cbr" | "cb7" => {
            let mut a = Archive::open(path)?;
            let name = a.images(&[]).into_iter().nth(nth).ok_or_else(|| missing(page))?;
            decode(a.read(&name)?, 0, MAX_SIDE)
        }
        "docx" | "odt" | "ods" | "odp" | "xlsx" | "pptx" => {
            let (mut a, name) = ooxml::image_of_page(path, ext, page, options)?.ok_or_else(|| missing(page))?;
            decode(a.read(&name)?, 0, MAX_SIDE)
        }
        // Un seul aperçu pour tout le document.
        "sketch" | "fig" | "indd" => decode(design::preview(path, ext)?.ok_or_else(|| missing(page))?, 0, MAX_SIDE),
        _ if images::RAW.contains(&ext) || images::EXTENSIONS.contains(&ext) => picture(path, ext, nth, MAX_SIDE),
        _ => Err(FouineError::Unsupported { ext: ext.into() }),
    }
}

/// Une photo, son grand côté réduit à `side`. `nth` : le rang de l'image dans un TIFF, depuis 0.
pub fn picture(path: &Path, ext: &str, nth: usize, side: u32) -> Result<Raster> {
    let data = read(path)?;
    if !images::RAW.contains(&ext) { return decode(data, nth, side) }
    let turn = images::orientation(&data);
    let shot = largest_jpeg(&data).ok_or_else(|| bad("no preview in this camera file"))?;
    let mut image = load(shot)?;
    if let Some(turn) = turn { image.apply_orientation(turn); }
    Ok(raster(image, side))
}

pub fn read(path: &Path) -> Result<Vec<u8>> {
    let (data, more) = guard::read_up_to(path, MAX_IMAGE)?;
    if more { Err(bad("the file is too large")) } else { Ok(data) }
}

/// `nth` : le rang de l'image dans un TIFF, depuis 0.
pub fn decode(mut data: Vec<u8>, nth: usize, side: u32) -> Result<Raster> {
    if nth > 0 { images::start_tiff_at(&mut data, nth).ok_or_else(|| missing(nth as u32 + 1))?; }
    match load(&data) {
        Ok(image) => Ok(raster(image, side)),
        // HEIC, AVIF, PSD, et les variantes rares des autres.
        Err(why) => match through_ffmpeg(&data) {
            Err(FouineError::Skipped(m)) => Err(FouineError::Skipped(m)),
            other => other.map(|i| raster(i, side)).map_err(|_| why),
        },
    }
}

/// Une image déjà décodée par un outil (PPM).
pub fn decoded(data: &[u8]) -> Result<Raster> { load(data).map(|i| raster(i, MAX_SIDE)) }

/// Une image courante, son grand côté réduit à `side` : aucun outil n'est lancé pour elle.
pub fn shown(data: &[u8], side: u32) -> Result<Raster> { load(data).map(|i| raster(i, side)) }

/// Les dimensions d'une image telle qu'elle se montre, d'après son début.
pub fn size(data: &[u8]) -> Option<(u32, u32)> {
    let known = || {
        let mut decoder = ImageReader::new(Cursor::new(data)).with_guessed_format().ok()?.into_decoder().ok()?;
        let turned = decoder.orientation().is_ok_and(|o| o.to_exif() >= 5);
        Some((decoder.dimensions(), turned))
    };
    let ((w, h), turned) = known().or_else(|| imagesize::blob_size(data).ok().map(|s| ((s.width as u32, s.height as u32), false)))?;
    Some(if turned { (h, w) } else { (w, h) }).filter(|s| s.0 > 0 && s.1 > 0)
}

fn load(data: &[u8]) -> Result<DynamicImage> {
    let mut reader = ImageReader::new(Cursor::new(data)).with_guessed_format().map_err(bad)?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(MAX_DECODED);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(bad)?;
    let turn = decoder.orientation().ok();
    let mut image = DynamicImage::from_decoder(decoder).map_err(bad)?;
    if let Some(turn) = turn { image.apply_orientation(turn); }
    Ok(image)
}

fn through_ffmpeg(data: &[u8]) -> Result<DynamicImage> {
    let (_file, path) = guard::in_memory(data)?;
    let before = ["-v", "error", "-nostdin", "-threads", "1", "-protocol_whitelist", "file", "-i"];
    let after = ["-frames:v", "1", "-f", "image2pipe", "-c:v", "ppm", "-pix_fmt", "rgb24", "pipe:1"];
    let args = before.iter().map(OsStr::new).chain([path.as_os_str()]).chain(after.iter().map(OsStr::new));
    load(&tool::run("ffmpeg", &tool::name(&path), args, MAX_IMAGE)?)
}

fn raster(image: DynamicImage, side: u32) -> Raster {
    let image = if image.width().max(image.height()) > side { image.resize(side, side, FilterType::Triangle) } else { image };
    let image = if image.color().has_alpha() {
        // Du noir sur transparent deviendrait du noir sur noir.
        let mut rgba = image.into_rgba8();
        for p in rgba.pixels_mut() {
            let a = u32::from(p.0[3]);
            for c in &mut p.0[..3] { *c = ((u32::from(*c) * a + 255 * (255 - a)) / 255) as u8; }
        }
        DynamicImage::ImageRgba8(rgba).into_rgb8()
    } else { image.into_rgb8() };
    Raster { width: image.width(), height: image.height(), pixels: image.into_raw() }
}

/// Un négatif d'appareil photo contient la photo en JPEG, à côté de vignettes.
fn largest_jpeg(data: &[u8]) -> Option<&[u8]> {
    data.windows(3).enumerate().filter(|(_, w)| *w == [0xFF, 0xD8, 0xFF])
        .filter_map(|(at, _)| imagesize::blob_size(&data[at..]).ok().map(|s| (s.width * s.height, at)))
        .max_by_key(|(surface, at)| (*surface, std::cmp::Reverse(*at))).map(|(_, at)| &data[at..])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::zipped;

    fn png(width: u32, height: u32, at: impl Fn(u32, u32) -> [u8; 4]) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        image::RgbaImage::from_fn(width, height, |x, y| image::Rgba(at(x, y))).write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }
    fn drawn(name: &str, data: &[u8], page: u32) -> Result<Raster> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(name);
        std::fs::write(&path, data).unwrap();
        render(&path, &crate::archive::extension(name), page, &ExtractOptions::default())
    }

    #[test]
    fn le_transparent_devient_blanc_et_le_grand_rapetisse() {
        let r = drawn("a.png", &png(2, 1, |x, _| [0, 0, 0, if x == 0 { 0 } else { 255 }]), 1).unwrap();
        assert_eq!((r.width, r.height, r.pixels), (2, 1, vec![255, 255, 255, 0, 0, 0]));
        let r = drawn("a.png", &png(8192, 4, |_, _| [9, 9, 9, 255]), 1).unwrap();
        assert_eq!((r.width, r.height), (4096, 2));
    }
    #[test]
    fn une_page_par_image_dans_l_ordre_naturel() {
        let (one, two) = (png(3, 1, |_, _| [1, 1, 1, 255]), png(5, 1, |_, _| [1, 1, 1, 255]));
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, data) in [("p10.png", &one), ("p2.png", &two)] {
            zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            std::io::Write::write_all(&mut zip, data).unwrap();
        }
        let cbz = zip.finish().unwrap().into_inner();
        assert_eq!([1, 2].map(|p| drawn("a.cbz", &cbz, p).unwrap().width), [5, 3]);
        assert!(drawn("a.cbz", &cbz, 3).is_err() && drawn("a.cbz", &cbz, 0).is_err());
        assert!(drawn("a.docx", &zipped(&[("word/document.xml", "<w:document/>")]), 1).is_err());
    }
    #[test]
    fn chaque_page_d_un_tiff() {
        let mut out = Cursor::new(Vec::new());
        let mut tiff = tiff::encoder::TiffEncoder::new(&mut out).unwrap();
        for width in [4u32, 6] { tiff.write_image::<tiff::encoder::colortype::Gray8>(width, 2, &vec![7; width as usize * 2]).unwrap(); }
        let data = out.into_inner();
        assert_eq!([1, 2].map(|p| drawn("a.tif", &data, p).unwrap().width), [4, 6]);
        assert!(drawn("a.tif", &data, 3).is_err());
    }
    #[test]
    fn la_plus_grande_photo_d_un_negatif() {
        let jpeg = |side| {
            let mut out = Cursor::new(Vec::new());
            RgbImage::new(side, side).write_to(&mut out, image::ImageFormat::Jpeg).unwrap();
            out.into_inner()
        };
        let raw = [b"II*\0rien".to_vec(), jpeg(16), vec![0; 50], jpeg(64), vec![0; 9], jpeg(32)].concat();
        assert_eq!(drawn("a.nef", &raw, 1).unwrap().width, 64);
        assert!(drawn("a.nef", b"II*\0rien", 1).is_err());
    }
}
