//! `fouine-ocr <gpu|cpu> <fils> <dossier des modèles>` : reçoit des images, rend leurs lignes.
//! Se parle par `fouine_engine::Ocr`, jamais à la main.
use fouine_core::{OcrLine, WordBox};
use fouine_engine::{PageRequest, models};
use fouine_extract::process::{background, serve};
use image::RgbImage;
use oar_ocr::core::config::{OrtExecutionProvider as Provider, OrtSessionConfig};
use oar_ocr::domain::tasks::TextDetectionConfig;
use oar_ocr::prelude::*;
use oar_ocr::processors::{BoundingBox, LimitType};
use std::path::Path;

/// Grand côté d'une page pour y chercher les lignes ; plus grande, elle est réduite, jamais
/// agrandie. Le défaut, 960, perd des bulles entières sur une double page de BD (1 700 px) et des
/// lignes en petit corps. Mesuré le 19/12/2026, 1 600 contre 960 : 32 pages de livres nées
/// numériques rendues à 150 ppp, mots retrouvés 94,95 → 95,38 % ; 24 pages scannées, autant de
/// mots ; 12 pages de BD, +12 % de mots (+40 % sur une double page) ; 6 à 13 % de temps en plus.
const SIDE: u32 = 1_600;

/// Lignes lues ensemble. Mesuré : 16 ne va pas plus vite ; à 32 et plus, une page aux lignes longues
/// dépasse un tampon de WebGPU et sa lecture échoue.
const TOGETHER: usize = 8;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [device, threads, dir] = &args[..] else { eprintln!("fouine-ocr is started by fouine"); std::process::exit(64) };
    background();
    let mut engine = None;
    let end = serve(None, |request: Option<PageRequest>, pixels| {
        let answer = match request {
            None => build(device == "gpu", threads.parse().unwrap_or(4), Path::new(dir)).map(|(e, name)| { engine = Some(e); Answer::Ready(name) }),
            Some(page) => engine.as_ref().ok_or_else(|| "not loaded".to_owned()).and_then(|e| read(e, page, pixels)).map(Answer::Lines),
        };
        (answer, vec![])
    });
    if let Err(e) = end { eprintln!("fouine-ocr: {e}"); }
    std::process::exit(1)
}

/// Le chargement rend un nom, une page ses lignes.
#[derive(serde::Serialize)]
#[serde(untagged)]
enum Answer { Ready(String), Lines(Vec<OcrLine>) }

fn build(gpu: bool, threads: usize, dir: &Path) -> Result<(OAROCR, String), String> {
    let [detect, recognize, letters] = models::OCR.pieces else { unreachable!() };
    let path = |p: &models::Piece| dir.join(p.name);
    let session = OrtSessionConfig::new();
    let session = if gpu { session.with_execution_providers(vec![Provider::WebGPU]) } else {
        session.with_execution_providers(vec![Provider::CPU]).with_intra_threads(threads)
    };
    // Les réglages publiés avec PP-OCRv6 : sans eux, ce sont ceux des modèles précédents.
    let detection = TextDetectionConfig { score_threshold: 0.2, box_threshold: 0.45, unclip_ratio: 1.4, max_candidates: 3000,
        limit_side_len: Some(SIDE), limit_type: Some(LimitType::Max), ..Default::default() };
    let engine = OAROCRBuilder::new(path(detect), path(recognize), path(letters))
        .ort_session(session).region_batch_size(TOGETHER).image_batch_size(1)
        .text_detection_config(detection).return_word_box(true)
        .build().map_err(|e| e.to_string())?;
    Ok((engine, if gpu { "graphics card".into() } else { format!("processor ({threads} threads)") }))
}

fn read(engine: &OAROCR, page: PageRequest, pixels: Vec<u8>) -> Result<Vec<OcrLine>, String> {
    // Moins qu'une lettre : le détecteur refuserait.
    if page.width < 16 || page.height < 16 { return Ok(vec![]) }
    let (width, height) = (f64::from(page.width), f64::from(page.height));
    let image = RgbImage::from_raw(page.width, page.height, pixels).ok_or("pixels missing")?;
    let read = engine.predict(vec![image]).map_err(|e| e.to_string())?.pop().ok_or("no answer")?;
    let place = |b: &BoundingBox| {
        let (x0, x1) = (f64::from(b.x_min()).clamp(0.0, width), f64::from(b.x_max()).clamp(0.0, width));
        let (y0, y1) = (f64::from(b.y_min()).clamp(0.0, height), f64::from(b.y_max()).clamp(0.0, height));
        // L'image compte depuis le haut, l'index depuis le bas.
        WordBox { x: x0 / width, y: 1.0 - y1 / height, w: (x1 - x0) / width, h: (y1 - y0) / height }
    };
    Ok(read.text_regions.iter().filter_map(|region| {
        let text = region.text.as_ref().filter(|t| !t.trim().is_empty())?.to_string();
        let b = place(&region.bounding_box);
        // Les lettres se placent de gauche à droite : dans une ligne debout, elles seraient fausses.
        let upright = b.h * height > 1.5 * b.w * width && text.chars().count() > 1;
        let letters: Vec<WordBox> = if upright { vec![] } else { region.word_boxes.iter().flatten().map(place).collect() };
        Some(OcrLine { words: words(&text, &letters), text, x: b.x, y: b.y, w: b.w, h: b.h, confidence: f64::from(region.confidence.unwrap_or(0.0)) })
    }).collect())
}

/// Les boîtes des lettres réunies mot par mot ; rien si elles ne tombent pas une pour une.
fn words(text: &str, letters: &[WordBox]) -> Vec<WordBox> {
    if text.chars().count() != letters.len() { return vec![] }
    let (mut out, mut open) = (Vec::new(), None::<WordBox>);
    for (c, b) in text.chars().zip(letters) {
        if c.is_whitespace() { out.extend(open.take()); continue }
        open = Some(match open {
            None => *b,
            Some(o) => {
                let (x, y) = (o.x.min(b.x), o.y.min(b.y));
                WordBox { x, y, w: (o.x + o.w).max(b.x + b.w) - x, h: (o.y + o.h).max(b.y + b.h) - y }
            }
        });
    }
    out.extend(open);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn une_boite_par_mot() {
        let letter = |n: usize| WordBox { x: n as f64, y: 0.0, w: 1.0, h: 1.0 };
        let boxes: Vec<_> = (0..6).map(letter).collect();
        let found: Vec<_> = words(" ab cd", &boxes).iter().map(|b| (b.x, b.w)).collect();
        assert_eq!(found, [(1.0, 2.0), (4.0, 2.0)]);
        assert!(words("abc", &boxes).is_empty());
    }
}
