//! Lire une image : `fouine-ocr`, et ce qu'on garde de sa réponse.
use crate::{link::{Link, program}, models};
use fouine_core::{OcrEngineId, OcrLine, OcrPage, Result};
use fouine_extract::{Raster, fold_typography, rejoin};
use serde::{Deserialize, Serialize};
use std::time::Duration;

/// Les octets joints sont les pixels, rouge vert bleu.
#[derive(Debug, Serialize, Deserialize)]
pub struct PageRequest { pub width: u32, pub height: u32 }

/// `row` : des lignes du même rang se suivent sur une seule ligne de la page.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReadLine { pub line: OcrLine, pub row: usize }

const REVISION: &str = "ppocrv6-small-1";
/// En dessous, une ligne reste dans `ocr_layout` mais n'entre pas dans l'index.
pub const MIN_CONFIDENCE: f64 = 0.30;
const PAGE: Duration = Duration::from_secs(120);

/// Un processus, chargé à la première page, qui en lit une à la fois.
pub struct Ocr { link: Link, limit: Duration }

impl Ocr {
    /// `threads` : sur le processeur seulement. Échoue, sans rien lancer, si le modèle manque.
    pub fn new(threads: usize) -> Result<Self> {
        let dir = models::dir();
        models::OCR.verify(&dir)?;
        let args = |device: &str| vec![device.to_owned(), threads.max(1).to_string(), dir.to_string_lossy().into_owned()];
        // `FOUINE_OCR_TIMEOUT` (secondes) ; une valeur nulle ou illisible ne désarme pas la garde.
        let forced = std::env::var("FOUINE_OCR_TIMEOUT").ok().and_then(|v| v.parse().ok()).filter(|s| *s > 0);
        Ok(Self { link: Link::new(program("fouine-ocr")?, Some(args("gpu")), args("cpu")), limit: forced.map_or(PAGE, Duration::from_secs) })
    }

    pub fn read(&mut self, image: &Raster, stop: &(dyn Fn() -> bool + Sync)) -> Result<OcrPage> {
        let lines = self.link.ask(&PageRequest { width: image.width, height: image.height }, &image.pixels, self.limit, stop)?;
        Ok(assemble(lines))
    }

    /// Charge le modèle maintenant plutôt qu'à la première page.
    pub fn load(&mut self, stop: &(dyn Fn() -> bool + Sync)) -> Result<()> { self.link.load(stop) }
    /// Sur quoi l'on lit : « graphics card » ou « processor (4 threads) ».
    pub fn device(&self) -> Option<&str> { self.link.name() }
    pub fn pid(&self) -> Option<u32> { self.link.pid() }
    pub fn notices(&mut self) -> Vec<String> { self.link.notices() }
}

pub fn assemble(read: Vec<ReadLine>) -> OcrPage {
    let (mut text, mut last, mut sum, mut kept) = (String::new(), None, 0.0, 0);
    for ReadLine { line, row } in read.iter().filter(|r| r.line.confidence >= MIN_CONFIDENCE && !r.line.text.trim().is_empty()) {
        if let Some(last) = last { text.push(if last == *row { ' ' } else { '\n' }); }
        text.push_str(line.text.trim());
        last = Some(*row);
        sum += line.confidence;
        kept += 1;
    }
    let mut text = rejoin(&text);
    fold_typography(&mut text);
    OcrPage { text, lines: read.into_iter().map(|r| r.line).collect(), engine: OcrEngineId::PaddleOcr, engine_rev: REVISION.into(),
              mean_confidence: if kept > 0 { sum / f64::from(kept) } else { 0.0 } }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rangs_cesures_et_lignes_ecartees() {
        let line = |text: &str, row, confidence| ReadLine { row, line: OcrLine { text: text.into(), x: 0.0, y: 0.0, w: 1.0, h: 0.1, confidence, words: vec![] } };
        let p = assemble(vec![line("La dispen-", 0, 0.9), line("ser du H₂O", 1, 0.8), line("12", 1, 0.7), line("@#", 2, 0.1), line(" ", 3, 0.9)]);
        assert_eq!((p.text.as_str(), p.lines.len()), ("La dispen-\nser dispenser du H2O 12", 5));
        assert!((p.mean_confidence - 0.8).abs() < 1e-9);
        assert_eq!((assemble(vec![]).text.as_str(), assemble(vec![]).mean_confidence), ("", 0.0));
    }
}
