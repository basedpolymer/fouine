//! Lire une image : `fouine-ocr`, et ce qu'on garde de sa réponse.
use crate::{Answered, link::{Link, program}, models};
use fouine_core::{OcrEngineId, OcrLine, OcrPage, Result};
use fouine_extract::{Raster, fold_typography, rejoin};
use serde::{Deserialize, Serialize};
use std::time::Duration;

/// Les octets joints sont les pixels, rouge vert bleu.
#[derive(Debug, Serialize, Deserialize)]
pub struct PageRequest { pub width: u32, pub height: u32 }

const REVISION: &str = "ppocrv6-small-1";
/// En dessous, une ligne reste dans `ocr_layout` mais n'entre pas dans l'index.
pub const MIN_CONFIDENCE: f64 = 0.30;
const PAGE: Duration = Duration::from_secs(120);

/// Un processus, chargé à la première page, qui en lit une à la fois.
pub struct Ocr { link: Link, limit: Duration }

/// Pour les essais de la passe : une commande qui répond comme `fouine-ocr`, sans modèle.
static STAND_IN: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();

/// Pour les essais : chaque [`Ocr`] de ce processus lancera `command` (programme puis arguments) sur
/// le processeur.
#[doc(hidden)]
pub fn ocr_stand_in(command: Vec<String>) { let _ = STAND_IN.set(command); }

impl Ocr {
    /// `threads` : sur le processeur seulement. Échoue, sans rien lancer, si le modèle manque.
    pub fn new(threads: usize) -> Result<Self> {
        // `FOUINE_OCR_TIMEOUT` (secondes) ; une valeur nulle ou illisible ne désarme pas la garde.
        let forced = std::env::var("FOUINE_OCR_TIMEOUT").ok().and_then(|v| v.parse().ok()).filter(|s| *s > 0);
        let limit = forced.map_or(PAGE, Duration::from_secs);
        if let Some([program, args @ ..]) = STAND_IN.get().map(Vec::as_slice) {
            return Ok(Self { link: Link::new(program.into(), None, args.to_vec()), limit })
        }
        let dir = models::dir();
        models::OCR.verify(&dir)?;
        let args = |device: &str| vec![device.to_owned(), threads.max(1).to_string(), dir.to_string_lossy().into_owned()];
        Ok(Self { link: Link::new(program("fouine-ocr")?, Some(args("gpu")), args("cpu")), limit })
    }

    pub fn read(&mut self, image: &Raster, stop: &(dyn Fn() -> bool + Sync)) -> Answered<OcrPage> {
        let lines = self.link.ask(&PageRequest { width: image.width, height: image.height }, &image.pixels, self.limit, stop)?;
        Ok(lines.map(assemble))
    }

    /// Charge le modèle maintenant plutôt qu'à la première page.
    pub fn load(&mut self, stop: &(dyn Fn() -> bool + Sync)) -> Result<()> { self.link.load(stop) }
    /// Sur quoi l'on lit : « graphics card » ou « processor (4 threads) ».
    pub fn device(&self) -> Option<&str> { self.link.name() }
    pub fn pid(&self) -> Option<u32> { self.link.pid() }
    pub fn notices(&mut self) -> Vec<String> { self.link.notices() }
}

/// Une ligne lue, une ligne de texte. Un mot coupé en fin de ligne s'y écrit aussi entier, comme
/// dans un PDF qui a son texte.
pub fn assemble(lines: Vec<OcrLine>) -> OcrPage {
    let kept: Vec<_> = lines.iter().filter(|l| l.confidence >= MIN_CONFIDENCE && !l.text.trim().is_empty()).collect();
    let mut text = rejoin(&kept.iter().map(|l| l.text.trim()).collect::<Vec<_>>().join("\n"));
    fold_typography(&mut text);
    let mean_confidence = kept.iter().map(|l| l.confidence).sum::<f64>() / kept.len().max(1) as f64;
    OcrPage { text, mean_confidence, engine: OcrEngineId::PaddleOcr, engine_rev: REVISION.into(), lines }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cesures_et_lignes_ecartees() {
        let line = |text: &str, confidence| OcrLine { text: text.into(), x: 0.0, y: 0.0, w: 1.0, h: 0.1, confidence, words: vec![] };
        let p = assemble(vec![line("La dispen-", 0.9), line("ser du H₂O", 0.7), line("@#", 0.1), line(" ", 0.9)]);
        assert_eq!((p.text.as_str(), p.lines.len()), ("La dispen-\nser dispenser du H2O", 4));
        assert!((p.mean_confidence - 0.8).abs() < 1e-9);
        assert_eq!((assemble(vec![]).text.as_str(), assemble(vec![]).mean_confidence), ("", 0.0));
    }
}
