//! Montrer un document : l'image de chaque page à la largeur voulue, et la place de ses mots. Pour
//! les DjVu, les bandes dessinées et les photos ; PDFium dessine les PDF. À lancer dans un processus
//! à part : un fichier piégé ne doit pas emporter une fenêtre.
use crate::{ExtractOptions, Raster, archive::Archive, djvu, guard, images, render};
use fouine_core::{FouineError, OcrLine, Result};
use image::{ImageBuffer, Rgb, imageops};
use std::path::{Path, PathBuf};

/// Le grand côté d'une image, comme pour un PDF : une carte graphique n'en prend pas plus.
const MAX_SIDE: u32 = 16_000;
/// La page dont on ne sait rien a la forme d'une page.
const UNKNOWN: (u32, u32) = (2, 3);

pub struct Viewer { kind: Kind, sizes: Vec<(u32, u32)>,
    /// La dernière page décodée : agrandir ne la relit pas.
    last: Option<(u32, Raster)> }

enum Kind { Djvu(PathBuf, Vec<u8>), Comic(Archive, Vec<String>), Picture(PathBuf, String) }

impl Viewer {
    pub fn handles(ext: &str) -> bool {
        matches!(ext, "djvu" | "djv" | "cbz" | "cbr" | "cb7") || images::EXTENSIONS.contains(&ext) || images::RAW.contains(&ext)
    }

    /// `ext` vient de la base, comme pour la lecture.
    pub fn open(path: &Path, ext: &str) -> Result<Self> {
        guard::check(path, ExtractOptions::default().limits.max_file_bytes)?;
        let (mut last, kind, sizes) = match ext {
            "djvu" | "djv" => {
                djvu::can_draw()?;
                let data = djvu::load(path)?;
                let sizes = djvu::sizes(&data)?;
                (None, Kind::Djvu(path.into(), data), sizes)
            }
            "cbz" | "cbr" | "cb7" => {
                let mut archive = Archive::open(path)?;
                let names = archive.images(&[]);
                let sizes = archive.measure(&names, &render::size)?;
                (None, Kind::Comic(archive, names), sizes)
            }
            _ if Self::handles(ext) => {
                let first = render::picture(path, ext, 0, MAX_SIDE)?;
                let mut sizes = images::sizes(path, ext)?;
                // Ce qui se montre fait foi : une photo tournée, un format que seul ffmpeg connaît.
                sizes[0] = Some((first.width, first.height));
                (Some((1, first)), Kind::Picture(path.into(), ext.into()), sizes)
            }
            _ => return Err(FouineError::Unsupported { ext: ext.into() }),
        };
        if sizes.is_empty() { return Err(FouineError::Extraction("no page".into())) }
        let usual = sizes.iter().flatten().next().copied().unwrap_or(UNKNOWN);
        last = last.filter(|_| sizes.len() == 1);
        Ok(Self { kind, sizes: sizes.into_iter().map(|s| s.unwrap_or(usual)).collect(), last })
    }

    /// Largeur et hauteur de chaque page, en pixels du fichier.
    pub fn sizes(&self) -> &[(u32, u32)] { &self.sizes }

    /// L'image d'une page, large de `width` pixels, ou moins si le fichier n'en a pas tant.
    pub fn draw(&mut self, page: u32, width: u32) -> Result<Raster> {
        let missing = || FouineError::Ocr(format!("no image for page {page}"));
        let at = page.checked_sub(1).ok_or_else(missing)? as usize;
        let size = *self.sizes.get(at).ok_or_else(missing)?;
        if let Kind::Djvu(path, _) = &self.kind { return djvu::draw(path, page, fitted(size, width, djvu::MAX_SIDE)) }
        if self.last.as_ref().is_none_or(|l| l.0 != page) {
            self.last = None;
            let whole = match &mut self.kind {
                Kind::Comic(archive, names) => { archive.renew(); render::decode(archive.read(&names[at])?, 0, MAX_SIDE)? }
                Kind::Picture(path, ext) => render::picture(path, ext, at, MAX_SIDE)?,
                Kind::Djvu(..) => return Err(missing()),
            };
            self.last = Some((page, whole));
        }
        let (_, whole) = self.last.as_ref().ok_or_else(missing)?;
        let (w, h) = fitted((whole.width, whole.height), width, MAX_SIDE);
        if (w, h) == (whole.width, whole.height) { return Ok(whole.clone()) }
        let view: ImageBuffer<Rgb<u8>, &[u8]> = ImageBuffer::from_raw(whole.width, whole.height, &whole.pixels[..]).ok_or_else(missing)?;
        Ok(Raster { width: w, height: h, pixels: imageops::resize(&view, w, h, imageops::FilterType::Triangle).into_raw() })
    }

    /// Les lignes de la page et la place de leurs mots, si le fichier la donne : un DjVu. Celles des
    /// images viennent de la reconnaissance, donc de l'index.
    pub fn lines(&self, page: u32) -> Vec<OcrLine> { if let Kind::Djvu(_, data) = &self.kind { djvu::lines(data, page) } else { vec![] } }
}

/// Large de `width` au plus, sans agrandir, aucun côté au-delà de `side`.
fn fitted((w, h): (u32, u32), width: u32, side: u32) -> (u32, u32) {
    let k = (f64::from(width) / f64::from(w.max(1))).min(f64::from(side) / f64::from(w.max(h).max(1))).min(1.);
    ((f64::from(w) * k).round().max(1.) as u32, (f64::from(h) * k).round().max(1.) as u32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Write};

    fn png(w: u32, h: u32, rouge: u8) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        image::RgbImage::from_pixel(w, h, Rgb([rouge, 0, 0])).write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }
    fn ouvre(name: &str, data: &[u8]) -> Result<Viewer> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(name);
        std::fs::write(&path, data).unwrap();
        Viewer::open(&path, &crate::archive::extension(name))
    }

    #[test]
    fn la_page_tient_dans_la_largeur_sans_grandir() {
        assert_eq!(fitted((2000, 3000), 500, 16_000), (500, 750));
        assert_eq!(fitted((200, 300), 500, 16_000), (200, 300));
        assert_eq!(fitted((800, 40_000), 800, 16_000), (320, 16_000));
        assert_eq!(fitted((0, 0), 500, 16_000), (1, 1));
    }
    #[test]
    fn une_bande_dessinee_page_a_page() {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, data) in [("p10.png", png(40, 80, 10)), ("p2.png", png(60, 30, 2)), ("p3.jpg", b"rien".to_vec())] {
            zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(&data).unwrap();
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.cbz");
        std::fs::write(&path, zip.finish().unwrap().into_inner()).unwrap();
        let mut v = Viewer::open(&path, "cbz").unwrap();
        // La page illisible prend la forme des autres.
        assert_eq!(v.sizes(), [(60, 30), (60, 30), (40, 80)]);
        let r = v.draw(3, 20).unwrap();
        assert_eq!((r.width, r.height, r.pixels[0]), (20, 40, 10));
        assert_eq!(v.draw(1, 999).unwrap().width, 60);
        assert!(v.draw(2, 20).is_err() && v.draw(0, 20).is_err() && v.draw(4, 20).is_err());
        assert!(v.draw(3, 40).is_ok(), "une page abîmée n'empêche pas les autres");
        assert!(v.lines(1).is_empty());
    }
    #[test]
    fn une_photo_et_ce_qui_n_en_est_pas_une() {
        let v = ouvre("a.png", &png(50, 20, 1)).unwrap();
        assert_eq!(v.sizes(), [(50, 20)]);
        assert!(ouvre("a.png", b"rien").is_err() && ouvre("a.cbz", b"PK\x03\x04rien").is_err() && ouvre("a.txt", b"rien").is_err());
        assert!(Viewer::handles("heic") && Viewer::handles("nef") && Viewer::handles("djvu") && !Viewer::handles("pdf") && !Viewer::handles("svg"));
    }
    #[test]
    fn chaque_page_d_un_tiff_a_sa_taille() {
        let mut out = Cursor::new(Vec::new());
        let mut tiff = tiff::encoder::TiffEncoder::new(&mut out).unwrap();
        for w in [4u32, 6] { tiff.write_image::<tiff::encoder::colortype::Gray8>(w, 2, &vec![7; w as usize * 2]).unwrap(); }
        assert_eq!(ouvre("a.tif", &out.into_inner()).unwrap().sizes(), [(4, 2), (6, 2)]);
    }
}
