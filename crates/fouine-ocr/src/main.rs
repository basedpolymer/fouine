//! `fouine-ocr` : reçoit des images, rend leurs lignes. Se parle par `fouine_engine::Ocr`, jamais à la main.
//! Sous Linux, PP-OCRv6 ; sous macOS, le cadre Vision du système.
use fouine_core::OcrLine;
use fouine_engine::PageRequest;
use fouine_extract::process::{background, serve};

#[cfg(target_os = "macos")]
#[path = "vision.rs"]
mod reader;
#[cfg(not(target_os = "macos"))]
#[path = "paddle.rs"]
mod reader;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() { eprintln!("fouine-ocr is started by fouine"); std::process::exit(64) }
    background();
    let mut engine = None;
    let end = serve(None, |request: Option<PageRequest>, pixels| {
        let answer = match request {
            None => reader::build(&args).map(|(e, name)| { engine = Some(e); Answer::Ready(name) }),
            Some(page) => engine.as_ref().ok_or_else(|| "not loaded".to_owned()).and_then(|e| reader::read(e, page, pixels)).map(Answer::Lines),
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
