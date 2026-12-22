//! Écouter un enregistrement : `fouine-speech`, et la mise en paragraphes horodatés.
use crate::{Answered, link::{Link, no_gpu, program}, models::{self, Model}};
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

pub struct Speech { link: Link, /// Sur la carte, et sur le processeur.
    models: [&'static Model; 2] }

/// Le modèle à proposer quand il n'y en a aucun.
fn wanted() -> &'static Model { if no_gpu() { &models::SPEECH_SMALL } else { &models::SPEECH } }

impl Speech {
    /// Ce qu'il faut installer pour écouter, si aucun modèle n'est là. Ne lit que la taille des fichiers.
    pub fn missing() -> Option<fouine_core::FouineError> { models::speech(&models::dir(), true).is_none().then(|| wanted().missing()) }

    /// `threads` : sur le processeur seulement. `Err` : aucun modèle installé, ou abîmé.
    pub fn new(threads: usize) -> Result<Self> {
        let dir = models::dir();
        let (fast, light) = (models::speech(&dir, true), models::speech(&dir, false));
        let (Some(fast), Some(light)) = (fast, light) else { return Err(wanted().missing()) };
        // Sans carte, le grand modèle ne servirait pas : ne pas relire son gigaoctet.
        let gpu = !no_gpu();
        light.verify(&dir)?;
        if gpu && fast != light { fast.verify(&dir)?; }
        let args = |device: &str, m: &Model| vec![device.to_owned(), threads.max(1).to_string(), dir.join(m.pieces[0].name).to_string_lossy().into_owned()];
        Ok(Self { link: Link::new(program("fouine-speech")?, gpu.then(|| args("gpu", fast)), args("cpu", light)), models: [fast, light] })
    }

    /// Ce qui s'écrit dans `page_src.engine_rev` : le modèle qui sert en ce moment.
    pub fn revision(&self) -> &'static str { self.models[usize::from(!self.link.on_gpu())].pieces[0].name.trim_end_matches(".gguf") }

    pub fn hear(&mut self, pcm: &[u8], languages: &[String], stop: &(dyn Fn() -> bool + Sync)) -> Answered<Heard> {
        let seconds = (pcm.len() / 64_000) as u64;
        // Le pire mesuré, sur le processeur, suit à peu près la durée de l'enregistrement.
        let forced = std::env::var("FOUINE_SPEECH_TIMEOUT").ok().and_then(|v| v.parse().ok()).filter(|s| *s > 0);
        let limit = Duration::from_secs(forced.unwrap_or(120 + 4 * seconds));
        self.link.ask(&SpeechRequest { languages: languages.to_vec() }, pcm, limit, stop)
    }

    /// Charge le modèle maintenant plutôt qu'au premier morceau.
    pub fn load(&mut self, stop: &(dyn Fn() -> bool + Sync)) -> Result<()> { self.link.load(stop) }
    pub fn device(&self) -> Option<&str> { self.link.name() }
    pub fn pid(&self) -> Option<u32> { self.link.pid() }
    pub fn notices(&mut self) -> Vec<String> { self.link.notices() }
}

/// Les langues ISO 639-1 : celles qu'un modèle de parole peut connaître.
const ISO_639_1: &str = "aa ab ae af ak am an ar as av ay az ba be bg bh bi bm bn bo br bs ca ce ch co cr cs cu cv cy da de dv dz ee el en eo \
    es et eu fa ff fi fj fo fr fy ga gd gl gn gu gv ha he hi ho hr ht hu hy hz ia id ie ig ii ik io is it iu ja jv ka kg ki kj kk kl km kn ko kr \
    ks ku kv kw ky la lb lg li ln lo lt lu lv mg mh mi mk ml mn mr ms mt my na nb nd ne ng nl nn no nr nv ny oc oj om or os pa pi pl ps pt qu rm \
    rn ro ru rw sa sc sd se sg si sk sl sm sn so sq sr ss st su sv sw ta te tg th ti tk tl tn to tr ts tt tw ty ug uk ur uz ve vi vo wa wo xh yi \
    yo za zh zu";

/// `fr-fr` → `fr-FR`, `zh_hant_tw` → `zh-Hant-TW`. `None` : pas une langue.
pub fn canonical_language(tag: &str) -> Option<String> {
    let mut parts = tag.trim().split(['-', '_']);
    let language = parts.next()?.to_ascii_lowercase();
    if !ISO_639_1.split_whitespace().any(|l| l == language) { return None }
    let mut out = language;
    for p in parts {
        let shaped = match p.len() {
            4 if p.chars().all(|c| c.is_ascii_alphabetic()) => p[..1].to_ascii_uppercase() + &p[1..].to_ascii_lowercase(),
            2 if p.chars().all(|c| c.is_ascii_alphabetic()) => p.to_ascii_uppercase(),
            3 if p.chars().all(|c| c.is_ascii_digit()) => p.to_owned(),
            _ => return None,
        };
        out = out + "-" + &shaped;
    }
    Some(out)
}

/// Assez pour se lire, assez court pour que l'instant qui précède reste utile.
const PARAGRAPH: f64 = 40.0;
const LONGEST: f64 = 60.0;

/// `[MM:SS] …` toutes les quarante secondes environ, à la fin d'une phrase. `offset` : l'instant du
/// morceau dans l'enregistrement. Rend aussi l'instant de chaque mot du texte, repères exclus.
pub fn paragraphs(words: &[Word], offset: f64) -> (String, Vec<f64>) {
    let (mut out, mut times, mut open, mut ended) = (String::new(), vec![], None::<f64>, false);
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
        times.extend(text.split_whitespace().map(|_| offset + w.start));
        ended = text.ends_with(['.', '!', '?', '…']);
    }
    (out, times)
}

const RATE: usize = 16_000;
/// On compare des dixièmes de seconde, et l'on coupe au milieu d'un demi-silence de cinq.
const FRAME: usize = RATE / 10;
const PAUSE: usize = 5;

/// Où couper `pcm` (f32 petit-boutistes) sans couper un mot : l'endroit le plus calme, le plus près du
/// milieu à calme égal. En octets. Deux morceaux voisins, qui regardent le même passage, trouvent le
/// même endroit ; compter en décibels entiers les y aide si le décodage diffère d'un rien.
pub fn quietest(pcm: &[u8]) -> usize {
    let frames: Vec<f64> = pcm.as_chunks::<4>().0.as_chunks::<FRAME>().0.iter()
        .map(|f| f.iter().map(|b| f64::from(f32::from_le_bytes(*b)).powi(2)).sum()).collect();
    let middle = frames.len().saturating_sub(PAUSE) / 2;
    let level = |w: &[f64]| (10.0 * (w.iter().sum::<f64>() + 1e-3).log10()).round() as i64;
    let at = frames.windows(PAUSE).enumerate().min_by_key(|(i, w)| (level(w), i.abs_diff(middle))).map_or(middle, |(i, _)| i);
    ((at * FRAME + PAUSE * FRAME / 2) * 4).min(pcm.len() / 4 * 4)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn un_paragraphe_finit_avec_sa_phrase() {
        let w = |start, text: &str| Word { start, text: text.into() };
        let words = [w(1.0, "Un"), w(39.0, "deux."), w(42.0, "Trois"), w(80.0, "quatre"), w(90.0, " "), w(101.0, "cinq"), w(103.0, "six")];
        let (text, times) = paragraphs(&words, 3590.0);
        assert_eq!(text, "[59:51] Un deux.\n\n[1:00:32] Trois quatre cinq\n\n[1:01:33] six");
        assert_eq!(times, [3591.0, 3629.0, 3632.0, 3670.0, 3691.0, 3693.0]);
        assert_eq!(paragraphs(&[], 0.0), (String::new(), vec![]));
    }
    #[test]
    fn langues_reconnues_et_ecrites_comme_il_faut() {
        assert_eq!(canonical_language(" fr-fr ").as_deref(), Some("fr-FR"));
        assert_eq!(canonical_language("EN_us").as_deref(), Some("en-US"));
        assert_eq!(canonical_language("zh-hant-tw").as_deref(), Some("zh-Hant-TW"));
        assert_eq!(canonical_language("es-419").as_deref(), Some("es-419"));
        assert_eq!(canonical_language("de").as_deref(), Some("de"));
        for bad in ["zz-ZZ", "", "fr-", "français", "fr-FRANCE"] { assert_eq!(canonical_language(bad), None, "{bad}"); }
    }

    #[test]
    fn couper_dans_un_silence() {
        // Dix secondes de bruit, une pause de 2 à 3 s, une autre, moins calme, au milieu.
        let pcm: Vec<u8> = (0..10 * RATE).flat_map(|i| {
            let loud = match i * 10 / RATE { 20..30 => 0.0, 45..55 => 0.01, _ => 0.5 };
            (loud * if i % 2 == 0 { 1f32 } else { -1.0 }).to_le_bytes()
        }).collect();
        let second = quietest(&pcm) as f64 / (4 * RATE) as f64;
        assert!((2.0..3.0).contains(&second), "{second}");
        assert_eq!(quietest(&vec![0; 4 * 10 * RATE]) as f64 / (4 * RATE) as f64, 4.95);
        assert_eq!(quietest(&[]), 0);
    }
}
