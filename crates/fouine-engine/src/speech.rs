//! Écouter un enregistrement : `fouine-speech`, et la mise en paragraphes horodatés.
use crate::{Answered, link::{Link, program}, models::{self, Model}};
use fouine_core::Result;
use serde::{Deserialize, Serialize};
use std::time::Duration;

/// Les octets joints sont le son : mono, 16 kHz, f32 petit-boutistes.
#[derive(Debug, Serialize, Deserialize)]
pub struct SpeechRequest { /// Codes ISO 639-1, par préférence : servent quand le modèle ne devine pas la langue.
    pub languages: Vec<String> }

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Heard { pub words: Vec<Word>, /// Code ISO 639-1, si le modèle l'a dit.
    pub language: Option<String> }

/// `start` : secondes depuis le début du morceau.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Word { pub start: f64, pub text: String }

pub struct Speech { link: Link, model: &'static Model }

impl Speech {
    /// `threads` : sur le processeur seulement. `Err` : aucun modèle installé, ou abîmé.
    pub fn new(threads: usize) -> Result<Self> {
        let dir = models::dir();
        let (fast, light) = (models::speech(&dir, true), models::speech(&dir, false));
        let (Some(fast), Some(light)) = (fast, light) else { return Err(models::SPEECH.missing()) };
        for m in if fast == light { vec![fast] } else { vec![fast, light] } { m.verify(&dir)?; }
        let args = |device: &str, m: &Model| vec![device.to_owned(), threads.max(1).to_string(), dir.join(m.pieces[0].name).to_string_lossy().into_owned()];
        Ok(Self { link: Link::new(program("fouine-speech")?, Some(args("gpu", fast)), args("cpu", light)), model: fast })
    }

    /// Ce qui s'écrit dans `page_src.engine_rev` : le modèle préféré, pas forcément celui d'un repli.
    pub fn revision(&self) -> &'static str { self.model.pieces[0].name.trim_end_matches(".gguf") }

    pub fn hear(&mut self, pcm: &[u8], languages: &[String], stop: &(dyn Fn() -> bool + Sync)) -> Answered<Heard> {
        let seconds = (pcm.len() / 64_000) as u64;
        // Le pire mesuré, sur le processeur, suit à peu près la durée de l'enregistrement.
        let forced = std::env::var("FOUINE_SPEECH_TIMEOUT").ok().and_then(|v| v.parse().ok()).filter(|s| *s > 0);
        let limit = Duration::from_secs(forced.unwrap_or(120 + 4 * seconds));
        self.link.ask(&SpeechRequest { languages: languages.to_vec() }, pcm, limit, stop)
    }

    pub fn device(&self) -> Option<&str> { self.link.name() }
    pub fn pid(&self) -> Option<u32> { self.link.pid() }
    pub fn notices(&mut self) -> Vec<String> { self.link.notices() }
}

/// Assez pour se lire, assez court pour que l'instant qui précède reste utile.
const PARAGRAPH: f64 = 40.0;
const LONGEST: f64 = 60.0;

/// `[MM:SS] …` toutes les quarante secondes environ, à la fin d'une phrase. `offset` : l'instant du
/// morceau dans l'enregistrement.
pub fn paragraphs(words: &[Word], offset: f64) -> String {
    let (mut out, mut open, mut ended) = (String::new(), None::<f64>, false);
    for w in words.iter().filter(|w| !w.text.trim().is_empty()) {
        let text = w.text.trim();
        match open {
            Some(start) if w.start - start < if ended { PARAGRAPH } else { LONGEST } => { out.push(' '); }
            _ => {
                if !out.is_empty() { out.push_str("\n\n"); }
                out.push_str(&format!("[{}] ", fouine_extract::timestamp(offset + w.start)));
                open = Some(w.start);
            }
        }
        out.push_str(text);
        ended = text.ends_with(['.', '!', '?', '…']);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn un_paragraphe_finit_avec_sa_phrase() {
        let w = |start, text: &str| Word { start, text: text.into() };
        let words = [w(1.0, "Un"), w(39.0, "deux."), w(42.0, "Trois"), w(80.0, "quatre"), w(90.0, " "), w(101.0, "cinq"), w(103.0, "six")];
        assert_eq!(paragraphs(&words, 3590.0), "[59:51] Un deux.\n\n[1:00:32] Trois quatre cinq\n\n[1:01:33] six");
        assert_eq!(paragraphs(&[], 0.0), "");
    }
}
