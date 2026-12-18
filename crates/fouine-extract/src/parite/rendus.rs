//! `RendererTests.swift` et `ImageFormatRenderTests.swift` : l'image d'une page pour la reconnaissance.
//!
//! Écarts voulus : l'image sort en rouge vert bleu (ce que lit PP-OCR), pas en gris ; une image
//! seule se plafonne à 4096 pixels de côté, une page de PDF à quatre mégapixels.
use super::*;
use crate::{Raster, render};
use fouine_core::FouineError;

fn drawn(path: &Path, page: u32) -> Result<Raster> { render(path, &crate::archive::extension(&path.to_string_lossy()), page, &options()) }

/// Une page de `w` × `h` points, un rectangle noir aux coordonnées données, une rotation.
fn page_pdf(w: u32, h: u32, black: Option<[u32; 4]>, rotate: u32) -> Vec<u8> {
    let content = black.map_or(String::new(), |[x, y, bw, bh]| format!("0 g {x} {y} {bw} {bh} re f"));
    let objects = ["<</Type/Catalog/Pages 2 0 R>>".to_string(), "<</Type/Pages/Kids[3 0 R]/Count 1>>".into(),
                   format!("<</Type/Page/Parent 2 0 R/MediaBox[0 0 {w} {h}]/Rotate {rotate}/Contents 4 0 R>>"),
                   format!("<</Length {}>>stream\n{content}\nendstream", content.len())];
    let (mut out, mut offsets) = (String::from("%PDF-1.4\n"), Vec::new());
    for (i, o) in objects.iter().enumerate() { offsets.push(out.len()); out += &format!("{} 0 obj{o}endobj\n", i + 1); }
    let start = out.len();
    out += &format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1);
    for o in offsets { out += &format!("{o:010} 00000 n \n"); }
    out += &format!("trailer<</Size {}/Root 1 0 R>>\nstartxref\n{start}\n%%EOF\n", objects.len() + 1);
    out.into_bytes()
}

/// La part de l'encre dans la première moitié des colonnes, et dans celle des rangées.
fn ink(r: &Raster) -> (f64, f64) {
    let (mut total, mut left, mut top) = (0.0, 0.0, 0.0);
    for y in 0..r.height {
        for x in 0..r.width {
            let at = ((y * r.width + x) * 3) as usize;
            let dark = 1.0 - f64::from(r.pixels[at]) / 255.0;
            total += dark;
            if x < r.width / 2 { left += dark; }
            if y < r.height / 2 { top += dark; }
        }
    }
    (left / total, top / total)
}

fn png(width: u32, height: u32, shade: u8) -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    image::GrayImage::from_pixel(width, height, image::Luma([shade])).write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

#[test]
fn une_page_a4_a_150_points_par_pouce() {
    let d = tmp();
    let r = drawn(&write(d.path(), "a4.pdf", &page_pdf(595, 842, Some([60, 700, 100, 12]), 0)), 1).unwrap();
    assert_eq!((r.width, r.height), (1240, 1754));
    // Huit bits par couleur, sans alpha.
    assert_eq!(r.pixels.len(), 1240 * 1754 * 3);
}

#[test]
fn une_grande_page_se_plafonne_a_quatre_megapixels_sans_se_deformer() {
    let d = tmp();
    let r = drawn(&write(d.path(), "grand.pdf", &page_pdf(964, 1361, Some([100, 100, 300, 300]), 0)), 1).unwrap();
    let pixels = f64::from(r.width) * f64::from(r.height);
    assert!(pixels <= 4e6 && pixels > 4e6 * 0.95, "{pixels}");
    assert!((f64::from(r.width) / f64::from(r.height) - 964.0 / 1361.0).abs() < 0.01);
}

#[test]
fn la_rotation_de_la_page_est_appliquee() {
    let d = tmp();
    let straight = drawn(&write(d.path(), "plat.pdf", &page_pdf(400, 200, Some([0, 0, 200, 200]), 0)), 1).unwrap();
    assert!(straight.width > straight.height);
    let (left, top) = ink(&straight);
    assert!((left - (1.0 - left)).abs() > 0.8 && (top - (1.0 - top)).abs() < 0.2, "{left} {top}");
    for (rotate, name) in [(90, "tourne.pdf"), (450, "tourne-450.pdf")] {
        let turned = drawn(&write(d.path(), name, &page_pdf(400, 200, Some([0, 0, 200, 200]), rotate)), 1).unwrap();
        assert_eq!((turned.width, turned.height), (straight.height, straight.width), "{rotate}");
        let (left, top) = ink(&turned);
        assert!((left - (1.0 - left)).abs() < 0.2 && (top - (1.0 - top)).abs() > 0.8, "{rotate} : {left} {top}");
    }
}

#[test]
fn erreurs_pdf_abime_page_absente_format_inconnu() {
    let d = tmp();
    assert!(drawn(&write(d.path(), "casse.pdf", b"%PDF-1.4 ceci n'est pas un PDF"), 1).is_err());
    let one = write(d.path(), "une-page.pdf", &page_pdf(200, 200, None, 0));
    assert!(matches!(drawn(&one, 7), Err(FouineError::Ocr(_))));
    assert!(drawn(&one, 0).is_err());
    assert_eq!(drawn(&write(d.path(), "note.txt", b"bonjour"), 1), Err(FouineError::Unsupported { ext: "txt".into() }));
}

#[test]
fn une_image_d_archive_se_decode_et_le_charabia_est_refuse() {
    let d = tmp();
    let cbz = zip(d.path(), "a.cbz", &[("grande.png", &png(3000, 1200, 0))]);
    let r = drawn(&cbz, 1).unwrap();
    assert_eq!((r.width, r.height, r.pixels.len()), (3000, 1200, 3000 * 1200 * 3));
    let bad = zip(d.path(), "b.cbz", &[("page.png", b"pas une image")]);
    assert!(matches!(drawn(&bad, 1), Err(FouineError::Ocr(m)) if m.starts_with("unreadable image")));
}

#[test]
fn un_document_iwork_se_dessine_depuis_son_apercu() {
    let d = tmp();
    write(d.path(), "Rapport.pages/QuickLook/Preview.pdf", &page_pdf(595, 842, Some([60, 700, 100, 12]), 0));
    let r = drawn(&d.path().join("Rapport.pages"), 1).unwrap();
    assert_eq!((r.width, r.height), (1240, 1754));
    let zipped = zip(d.path(), "Classeur.numbers", &[("QuickLook/Preview.pdf", &page_pdf(595, 842, None, 0))]);
    assert_eq!(drawn(&zipped, 1).unwrap().width, 1240);
}

#[test]
fn une_image_geante_se_ramene_a_4096() {
    let d = tmp();
    // (Une bande plutôt qu'un carré de 9000 : le même plafond, sans une demi-minute de décodage.)
    let r = drawn(&write(d.path(), "giant_9000.png", &png(9000, 900, 0)), 1).unwrap();
    assert_eq!((r.width, r.height), (4096, 410));
}

#[test]
fn chaque_extension_d_image_a_son_rendu() {
    let d = tmp();
    for ext in crate::images::EXTENSIONS.iter().chain(crate::images::RAW) {
        let got = drawn(&d.path().join(format!("absent.{ext}")), 1);
        assert!(got.is_err() && !matches!(got, Err(FouineError::Unsupported { .. })), "{ext} : {got:?}");
    }
}

/// `losslessWebP` du Swift : un VP8L d'une seule couleur, écrit à la main.
fn lossless_webp(width: u32, height: u32) -> Vec<u8> {
    let (mut bytes, mut current, mut used) = (Vec::new(), 0u8, 0);
    let mut put = |value: u32, count: u32| for i in 0..count {
        current |= (((value >> i) & 1) as u8) << used;
        used += 1;
        if used == 8 { bytes.push(current); (current, used) = (0, 0); }
    };
    put(width - 1, 14);
    put(height - 1, 14);
    put(0, 7); // ni alpha, version 0 (trois bits), ni transformation, ni cache, ni méta-Huffman
    for symbol in [200, 200, 200, 255, 0] { put(1, 1); put(0, 1); put(1, 1); put(symbol, 8); }
    if used > 0 { bytes.push(current); }
    let mut chunk = vec![0x2F];
    chunk.extend(bytes);
    if chunk.len() % 2 == 1 { chunk.push(0); }
    let mut out = b"RIFF".to_vec();
    out.extend((4 + 8 + chunk.len() as u32).to_le_bytes());
    out.extend(b"WEBPVP8L");
    out.extend((chunk.len() as u32).to_le_bytes());
    out.extend(chunk);
    out
}

#[test]
fn un_webp_se_dessine() {
    let d = tmp();
    let r = drawn(&write(d.path(), "photo.webp", &lossless_webp(600, 400)), 1).unwrap();
    assert_eq!((r.width, r.height), (600, 400));
}

#[test]
fn un_psd_se_dessine_par_ffmpeg() {
    if crate::tool::find("ffmpeg").is_none() { return }
    // Un Photoshop en niveaux de gris, données brutes.
    let (w, h) = (520u32, 380u32);
    let mut psd = b"8BPS\0\x01\0\0\0\0\0\0\0\x01".to_vec();
    psd.extend(h.to_be_bytes());
    psd.extend(w.to_be_bytes());
    psd.extend([0, 8, 0, 1]);
    psd.extend([0u8; 12]); // ni palette, ni ressources, ni calques
    psd.extend([0, 0]);
    psd.extend(std::iter::repeat_n(153u8, (w * h) as usize));
    let d = tmp();
    let r = drawn(&write(d.path(), "calque.psd", &psd), 1).unwrap();
    assert_eq!((r.width, r.height), (520, 380));
}

#[test]
fn un_gif_anime_se_dessine_sur_sa_premiere_image() {
    let mut out = Vec::new();
    {
        let mut gif = image::codecs::gif::GifEncoder::new(&mut out);
        for shade in [150, 20] { gif.encode_frame(image::Frame::new(image::RgbaImage::from_pixel(420, 320, image::Rgba([shade, shade, shade, 255])))).unwrap(); }
    }
    let d = tmp();
    let path = write(d.path(), "anime.gif", &out);
    let r = drawn(&path, 1).unwrap();
    assert_eq!((r.width, r.pixels[0]), (420, 150));
    assert!(drawn(&path, 2).is_err());
}

#[test]
fn la_vignette_d_une_maquette_est_ce_qui_se_dessine() {
    let d = tmp();
    let fig = zip(d.path(), "maquette.fig", &[("thumbnail.png", &png(640, 480, 153)), ("canvas.fig", &[0; 64])]);
    assert_eq!(drawn(&fig, 1).map(|r| (r.width, r.height)), Ok((640, 480)));
    let sketch = zip(d.path(), "maquette.sketch", &[("previews/preview.png", &png(320, 240, 153)), ("document.json", b"{}")]);
    assert_eq!(drawn(&sketch, 1).map(|r| (r.width, r.height)), Ok((320, 240)));
}
