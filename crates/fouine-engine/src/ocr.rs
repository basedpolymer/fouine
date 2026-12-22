//! Lire une image : `fouine-ocr`, et ce qu'on garde de sa réponse.
use crate::{Answered, link::{Link, program}, models};
use fouine_core::{FouineError, OcrEngineId, OcrLine, OcrPage, Result};
use fouine_extract::{Line, Raster, column_order, fold_typography, rejoin};
use serde::{Deserialize, Serialize};
use std::time::Duration;

/// Les octets joints sont les pixels, rouge vert bleu.
#[derive(Debug, Serialize, Deserialize)]
pub struct PageRequest { pub width: u32, pub height: u32, /// Codes BCP 47, par préférence : Vision en a besoin, PP-OCRv6 les lit toutes.
    #[serde(default)] pub languages: Vec<String> }

/// Change quand ce que lit le moteur change : modèle, réglages de détection (côté 1 600).
#[cfg(not(target_os = "macos"))]
const ENGINE: (OcrEngineId, &str) = (OcrEngineId::PaddleOcr, "ppocrv6-small-2");
#[cfg(target_os = "macos")]
const ENGINE: (OcrEngineId, &str) = (OcrEngineId::Vision, "vision-rev3");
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
    /// Combien de lecteurs vont bien ensemble. Vision n'occupe qu'un cœur par page : deux lisent 1,7 fois plus
    /// vite qu'un, quatre à peine plus (mesuré sur un i5 à 4 cœurs), 270 Mo chacun. Une carte graphique n'en veut qu'un.
    pub const AT_ONCE: usize = if cfg!(target_os = "macos") { 2 } else { 1 };

    /// Ce qu'il faut installer pour lire les scans, si cette machine ne le peut pas encore. macOS a son
    /// lecteur. Ne lit que la taille des fichiers.
    pub fn missing() -> Option<FouineError> {
        (!cfg!(target_os = "macos") && !models::OCR.installed(&models::dir())).then(|| models::OCR.missing())
    }

    /// `threads` : sur le processeur seulement. Échoue, sans rien lancer, si le modèle manque.
    pub fn new(threads: usize) -> Result<Self> {
        // `FOUINE_OCR_TIMEOUT` (secondes) ; une valeur nulle ou illisible ne désarme pas la garde.
        let forced = std::env::var("FOUINE_OCR_TIMEOUT").ok().and_then(|v| v.parse().ok()).filter(|s| *s > 0);
        let limit = forced.map_or(PAGE, Duration::from_secs);
        if let Some([program, args @ ..]) = STAND_IN.get().map(Vec::as_slice) {
            return Ok(Self { link: Link::new(program.into(), None, args.to_vec()), limit })
        }
        // Vision choisit seul entre la carte et le processeur, et n'a pas de fichier à lui montrer.
        if cfg!(target_os = "macos") { return Ok(Self { link: Link::new(program("fouine-ocr")?, None, vec!["vision".into()]), limit }) }
        let dir = models::dir();
        models::OCR.verify(&dir)?;
        let args = |device: &str| vec![device.to_owned(), threads.max(1).to_string(), dir.to_string_lossy().into_owned()];
        Ok(Self { link: Link::new(program("fouine-ocr")?, Some(args("gpu")), args("cpu")), limit })
    }

    /// `languages` : le réglage `ocr.languages`.
    pub fn read(&mut self, image: &Raster, languages: &[String], stop: &(dyn Fn() -> bool + Sync)) -> Answered<OcrPage> {
        let request = PageRequest { width: image.width, height: image.height, languages: languages.to_vec() };
        let lines = self.link.ask(&request, &image.pixels, self.limit, stop)?;
        Ok(lines.map(assemble))
    }

    /// Charge le modèle maintenant plutôt qu'à la première page.
    pub fn load(&mut self, stop: &(dyn Fn() -> bool + Sync)) -> Result<()> { self.link.load(stop) }
    /// Sur quoi l'on lit : « graphics card », « processor (4 threads) », ou le nom du lecteur de macOS.
    pub fn device(&self) -> Option<&str> { self.link.name() }
    pub fn pid(&self) -> Option<u32> { self.link.pid() }
    pub fn notices(&mut self) -> Vec<String> { self.link.notices() }
}

/// Une ligne lue, une ligne de texte. Un mot coupé en fin de ligne s'y écrit aussi entier, comme
/// dans un PDF qui a son texte. Le moteur rend les lignes de haut en bas à travers toute la page :
/// celles d'une page en colonnes, ou de deux pages scannées côte à côte, se relisent colonne par
/// colonne.
pub fn assemble(lines: Vec<OcrLine>) -> OcrPage {
    let kept: Vec<_> = lines.iter().filter(|l| l.confidence >= MIN_CONFIDENCE && !l.text.trim().is_empty()).collect();
    // Une page de 612 points sur 792 : les seuils des colonnes sont en points. La hauteur des
    // lettres n'est pas dite : celle d'une ligne lue varie avec ses jambages, pas avec sa fonte.
    let boxes: Vec<Line> = kept.iter().map(|l| {
        let (x, y, w, h) = (l.x as f32 * 612.0, l.y as f32 * 792.0, l.w as f32 * 612.0, l.h as f32 * 792.0);
        Line { edges: [x, x + w, y, y + h], size: 1.0 }
    }).collect();
    // Peu de lignes pleines suffisent : une page de cours scannée a ses titres, ses listes et ses
    // légendes, et la lire en travers hache bien plus de phrases qu'elle ne sauve de tableaux.
    let order = column_order(&boxes, 0.15).unwrap_or_else(|| (0..kept.len()).map(|i| (i, false)).collect());
    let mut text = String::new();
    for (i, follows) in order {
        if !text.is_empty() { text.push(if follows { ' ' } else { '\n' }); }
        text.push_str(kept[i].text.trim());
    }
    let mut text = rejoin(&text);
    fold_typography(&mut text);
    let mean_confidence = kept.iter().map(|l| l.confidence).sum::<f64>() / kept.len().max(1) as f64;
    OcrPage { text, mean_confidence, engine: ENGINE.0, engine_rev: ENGINE.1.into(), lines }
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

    /// Deux pages d'un polycopié scannées côte à côte : le moteur rend les lignes de haut en bas, une
    /// de gauche, une de droite. La page de droite a peu de lignes pleines (une liste, un tableau).
    #[test]
    fn deux_pages_cote_a_cote_se_lisent_l_une_apres_l_autre() {
        let line = |text: String, x: f64, w: f64, row: usize, shift: f64| OcrLine { text, x, y: 0.9 - 0.04 * row as f64 - shift, w, h: 0.018, confidence: 0.95, words: vec![] };
        let mut lines = vec![];
        for row in 0..14 {
            let left = match row { 5 => "gauche5 il faut dispen-".into(), 6 => "ser gauche6 la solution".into(), _ => format!("gauche{row} la chromatographie sépare les solutés") };
            lines.push(line(left, 0.08, 0.38, row, 0.0));
            let width = if row < 3 { 0.37 } else { 0.03 + 0.01 * row as f64 };
            lines.push(line(format!("droite{row} item"), 0.56, width, row, 0.011));
        }
        let text = assemble(lines).text;
        let at = |w: &str| text.find(w).unwrap_or_else(|| panic!("{w} : {text}"));
        assert!((0..13).all(|r| at(&format!("gauche{r} ")) < at(&format!("gauche{} ", r + 1)) && at(&format!("droite{r} ")) < at(&format!("droite{} ", r + 1))), "{text}");
        assert!(at("gauche13") < at("droite0"), "{text}");
        assert!(text.contains("dispen-\nser dispenser gauche6"), "{text}");
    }

    /// Une seule colonne, ou un tableau de cellules courtes : l'ordre du moteur est gardé.
    #[test]
    fn sans_colonnes_l_ordre_du_moteur_reste() {
        let line = |text: String, x: f64, w: f64, row: usize| OcrLine { text, x, y: 0.9 - 0.04 * row as f64, w, h: 0.018, confidence: 0.95, words: vec![] };
        let table: Vec<_> = (0..12).flat_map(|row| [line(format!("terme{row}"), 0.08, 0.06 + 0.02 * (row % 3) as f64, row), line(format!("valeur{row}"), 0.56, 0.05, row)]).collect();
        let text = assemble(table).text;
        assert!(text.starts_with("terme0\nvaleur0\nterme1\nvaleur1"), "{text}");
    }
}
