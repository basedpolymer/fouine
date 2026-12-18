//! `ImageExtractorTests.swift` : une image est une page à reconnaître, sous ses planchers.
use super::*;
use fouine_core::FouineError;
use image::{GrayImage, ImageFormat, Luma};

/// `makePNG` : du bruit ou du blanc, avec un bandeau blanc et des traits noirs à la place du texte.
pub(super) fn gray(width: u32, height: u32, noise: bool, text: bool) -> GrayImage {
    let mut seed = 0x2545_F491_4F6C_DD1Du64 ^ u64::from(width * 31 + height);
    let mut img = GrayImage::from_fn(width, height, |_, _| {
        if !noise { return Luma([255]) }
        seed ^= seed << 13; seed ^= seed >> 7; seed ^= seed << 17;
        Luma([seed as u8])
    });
    if text {
        let band = (height / 2).saturating_sub(40)..(height / 2 + 40).min(height);
        for y in band.clone() { for x in 30..width.saturating_sub(30) { img.put_pixel(x, y, Luma([255])); } }
        // Des « lettres » : des barres noires régulières.
        for y in band.start + 25..band.end - 25 { for x in (40..width.saturating_sub(40)).filter(|x| x % 24 < 12) { img.put_pixel(x, y, Luma([0])); } }
    }
    img
}

pub(super) fn encode(img: &GrayImage, format: ImageFormat) -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageLuma8(img.clone()).to_rgb8().write_to(&mut out, format).unwrap();
    out.into_inner()
}

fn images() -> crate::ExtractOptions { options() }

#[test]
fn les_extensions_d_images() {
    let expected: std::collections::BTreeSet<&str> = ["png", "jpg", "jpeg", "heic", "heif", "tif", "tiff", "avif", "webp", "gif", "bmp", "psd",
                                                      "cr2", "nef", "raf", "dng", "arw", "rw2", "orf"].into();
    let ours: std::collections::BTreeSet<&str> = crate::images::EXTENSIONS.iter().chain(crate::images::RAW).copied().collect();
    assert_eq!(ours, expected);
    assert!(crate::supported_extensions(&crate::ExtractOptions::default()).is_disjoint(&expected));
}

#[test]
fn les_types_declares_se_decodent_ici() {
    // Le Swift demandait aussi le HEIC à ImageIO ; ici il passe par ffmpeg, qui ne l'écrit pas.
    let d = tmp();
    let img = gray(320, 320, true, false);
    for (ext, format) in [("png", ImageFormat::Png), ("jpg", ImageFormat::Jpeg), ("jpeg", ImageFormat::Jpeg), ("tif", ImageFormat::Tiff),
                          ("tiff", ImageFormat::Tiff), ("webp", ImageFormat::WebP), ("gif", ImageFormat::Gif), ("bmp", ImageFormat::Bmp)] {
        let path = write(d.path(), &format!("a.{ext}"), &encode(&img, format));
        let raster = crate::render(&path, ext, 1, &images()).unwrap_or_else(|e| panic!("{ext}: {e:?}"));
        assert_eq!((raster.width, raster.height), (320, 320), "{ext}");
    }
}

#[test]
fn les_images_seulement_avec_le_reglage() {
    let d = tmp();
    for ext in ["webp", "avif", "gif", "bmp", "psd", "dng", "cr2", "heif"] {
        let path = write(d.path(), &format!("a.{ext}"), &[0x41; 100]);
        assert_eq!(read_with(&path, &crate::ExtractOptions::default()), Err(FouineError::Unsupported { ext: ext.into() }));
        assert!(!matches!(read_with(&path, &images()), Err(FouineError::Unsupported { .. })), "{ext}");
        assert_eq!(crate::archive::extension(&format!("a.{}", ext.to_uppercase())), ext);
    }
}

#[test]
fn chaque_format_encodable_fait_une_page() {
    // HEIC et PSD ne s'écrivent pas ici (le Swift les sautait de même faute d'encodeur).
    let d = tmp();
    let img = gray(500, 400, true, false);
    let mut covered = Vec::new();
    for (ext, format) in [("gif", ImageFormat::Gif), ("bmp", ImageFormat::Bmp), ("tiff", ImageFormat::Tiff), ("webp", ImageFormat::WebP)] {
        let data = encode(&img, format);
        assert!(data.len() >= 64 << 10, "{ext} : {} o, sous le plancher", data.len());
        let r = read(&write(d.path(), &format!("image.{ext}"), &data)).unwrap();
        assert!(r.pages.is_empty(), "{ext}");
        assert_eq!((r.page_count, r.ocr_candidates), (1, vec![1]), "{ext}");
        covered.push(ext);
    }
    assert!(covered.contains(&"webp") && covered.len() >= 4);
}

fn animated(d: &Path) -> PathBuf {
    let mut out = Vec::new();
    {
        let mut gif = image::codecs::gif::GifEncoder::new(&mut out);
        for noise in [true, false] {
            let frame = image::DynamicImage::ImageLuma8(gray(500, 400, noise, true)).to_rgba8();
            gif.encode_frame(image::Frame::new(frame)).unwrap();
        }
    }
    write(d, "anime.gif", &out)
}

#[test]
fn un_gif_anime_fait_une_page() {
    let d = tmp();
    let path = animated(d.path());
    use image::AnimationDecoder;
    let frames = image::codecs::gif::GifDecoder::new(std::io::BufReader::new(std::fs::File::open(&path).unwrap())).unwrap().into_frames().count();
    assert_eq!(frames, 2, "la fixture doit bien porter deux images");
    let r = read(&path).unwrap();
    assert_eq!((r.page_count, r.ocr_candidates), (1, vec![1]));
    // Et rien n'est rendu au-delà de la première.
    assert!(crate::render(&path, "gif", 2, &images()).is_err());
}

#[test]
fn une_image_indechiffrable_refusee_par_son_nom() {
    let d = tmp();
    match read(&write(d.path(), "faux.avif", &vec![0x41; 80 << 10])) {
        Err(FouineError::Extraction(m)) => assert!(m.starts_with("unreadable image"), "{m}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn un_png_valide_part_a_la_reconnaissance() {
    let d = tmp();
    let data = encode(&gray(500, 500, true, true), ImageFormat::Png);
    assert!(data.len() >= 64 << 10);
    let r = read(&write(d.path(), "valide.png", &data)).unwrap();
    assert!(r.pages.is_empty());
    assert_eq!((r.page_count, r.ocr_candidates), (1, vec![1]));
}

#[test]
fn une_page_bien_compressee_se_lit() {
    let d = tmp();
    let mut data = encode(&gray(1_000, 1_400, false, true), ImageFormat::Png);
    if data.len() < 20_000 { data.resize(20_000, 0x20); }
    assert!(data.len() < 64 << 10 && data.len() >= 8 << 10, "{} o", data.len());
    let r = read(&write(d.path(), "page-a4.png", &data)).unwrap();
    assert_eq!((r.page_count, r.ocr_candidates), (1, vec![1]));
}

#[test]
fn sous_le_plancher_de_poids() {
    let d = tmp();
    assert_eq!(read(&write(d.path(), "vignette.png", &[0x89; 2 << 10])), Err(FouineError::Skipped("image file below the OCR weight floor: 2048 bytes".into())));
}

#[test]
fn sous_le_plancher_de_dimensions_le_motif_les_dit() {
    let d = tmp();
    let data = encode(&gray(100, 100, true, false), ImageFormat::Png);
    assert!(data.len() >= 8 << 10, "la fixture doit passer le plancher de poids");
    assert_eq!(read(&write(d.path(), "petites-dimensions.png", &data)), Err(FouineError::Skipped("image below the OCR size floor: 100x100 px".into())));
}

#[test]
fn un_tiff_de_plusieurs_pages_vaut_ses_pages() {
    let d = tmp();
    let mut out = std::io::Cursor::new(Vec::new());
    {
        let mut tiff = tiff::encoder::TiffEncoder::new(&mut out).unwrap();
        // Trois pages différentes, comme les trois mots du Swift.
        for i in 0..3u8 {
            let pixels: Vec<u8> = gray(600, 800, true, true).as_raw().iter().map(|p| p ^ (i * 85)).collect();
            tiff.write_image::<tiff::encoder::colortype::Gray8>(600, 800, &pixels).unwrap();
        }
    }
    let path = write(d.path(), "scan-3-pages.tiff", &out.into_inner());
    let r = read(&path).unwrap();
    assert_eq!((r.page_count, r.ocr_candidates.clone()), (3, vec![1, 2, 3]));
    assert!(r.pages.is_empty());
    let draw = |page| crate::render(&path, "tiff", page, &images());
    assert_ne!(draw(1).unwrap().pixels, draw(3).unwrap().pixels, "la page 3 rendue est encore la première image");
    assert!(draw(4).is_err());
}
