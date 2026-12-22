//! Les réglages : leur nom, leur borne, leur défaut. Une variable d'environnement l'emporte sur
//! la base, qui l'emporte sur le défaut. Une valeur illisible est ignorée, et dite.
use crate::{FouineError, Result, Store};
use std::collections::{BTreeSet, HashMap};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind { Bool, Int { min: i64, max: i64 }, /// Mots séparés par des virgules.
    List, /// Identifiants de racines.
    Ids }

#[derive(Debug, PartialEq, Eq)]
pub struct Spec { pub key: &'static str, pub kind: Kind, pub default: &'static str, pub env: &'static str, pub summary: &'static str }

macro_rules! specs {
    ($($name:ident = $key:literal, $kind:expr, $default:literal, $env:literal, $summary:literal;)+) => {
        $(pub static $name: Spec = Spec { key: $key, kind: $kind, default: $default, env: $env, summary: $summary };)+
        pub static ALL: &[&Spec] = &[$(&$name),+];
    };
}
const fn int(min: i64, max: i64) -> Kind { Kind::Int { min, max } }

specs! {
    OCR_LANGUAGES = "ocr.languages", Kind::List, "fr-FR,en-US", "FOUINE_OCR_LANGUAGES",
        "Languages spoken in recordings, in order of preference (BCP-47 codes, separated by commas): those of the speech \
         model, ar, de, el, en, es, fr, it, ja, ko, nl, pl, pt, vi, zh.";
    OCR_JOBS = "ocr.jobs", int(1, 4), "4", "FOUINE_OCR_JOBS", "OCR recognition threads (1 to 4).";
    // Quatre, comme le Swift : la lecture est bornée par la mémoire (un lecteur peut prendre 2 Go).
    EXTRACT_JOBS = "extract.jobs", int(1, 8), "4", "FOUINE_EXTRACT_JOBS",
        "Reader processes for the command line and the application (1 to 8; up to 2 GB of peaks each). Beyond 4, only folders full of audio and video files go faster.";
    EXTRACT_IMAGES = "extract.images", Kind::Bool, "true", "FOUINE_EXTRACT_IMAGES",
        "Index standalone images (photos, scans, Photoshop and camera RAW files) and queue them for OCR (enabled by default).";
    EXTRACT_MEDIA = "extract.media", Kind::Bool, "true", "FOUINE_EXTRACT_MEDIA",
        "Index audio and video files: titles, artists, albums, descriptions, lyrics and chapters (enabled by default).";
    EXTRACT_TRANSCRIBE = "extract.transcribe", Kind::Bool, "true", "FOUINE_EXTRACT_TRANSCRIBE",
        "Transcribe the speech of audio and video files on this computer (enabled by default, except music: the Music folder, tracks that name an album or an artist; needs `extract.media`; nothing is ever sent out).";
    TRANSCRIBE_MAX_MINUTES = "transcribe.max_minutes", int(1, 600), "120", "FOUINE_TRANSCRIBE_MAX_MINUTES",
        "Longest recording that will be transcribed, in minutes. Beyond it, only the metadata is indexed.";
    AGENT_EXTRACT_JOBS = "agent.extractJobs", int(1, 4), "2", "FOUINE_AGENT_JOBS",
        "Reader processes of the background agent (2 by default, not 4: it shares the machine with you).";
    AGENT_OCR_BUDGET_MINUTES = "agent.ocrBudgetMinutes", int(1, 120), "10", "FOUINE_AGENT_OCR_BUDGET_MINUTES",
        "Length of one OCR batch of the agent, in minutes. Its conditions are checked again before every batch.";
    AGENT_POLL_SECONDS = "agent.pollSeconds", int(5, 3600), "60", "FOUINE_AGENT_POLL_SECONDS",
        "How often the conditions, the readability of the roots and the settings are checked again, in seconds.";
    AGENT_REQUIRE_AC = "agent.requireAC", Kind::Bool, "true", "FOUINE_AGENT_REQUIRE_AC",
        "Only run OCR on AC power. Turned off, the agent also runs OCR on battery — and drains it.";
    AGENT_PAUSE_LOW_POWER = "agent.pauseOnLowPower", Kind::Bool, "true", "FOUINE_AGENT_PAUSE_LOW_POWER",
        "Suspend OCR while the power saver profile is on.";
    AGENT_PAUSE_THERMAL = "agent.pauseOnThermal", Kind::Bool, "true", "FOUINE_AGENT_PAUSE_ON_THERMAL",
        "Suspend OCR while the machine is hot.";
    AGENT_PAUSE_IN_USE = "agent.pauseWhileInUse", Kind::Bool, "true", "FOUINE_AGENT_PAUSE_IN_USE",
        "Suspend OCR while you are using the computer (keyboard or mouse in the last two minutes, a video playing) or while it is busy.";
    AGENT_TRANSCRIBE = "agent.transcribe", Kind::Bool, "true", "FOUINE_AGENT_TRANSCRIBE",
        "Let the background agent also write down the speech of recordings when the computer is idle (on by default; music never is).";
    PINNED_ROOTS = "roots.pinned", Kind::Ids, "", "FOUINE_PINNED_ROOTS",
        "Identifiers of the roots that come first for OCR (their pages go ahead of every other page).";
    NOTIFY_QUEUE_DRAINED = "notifications.onQueueDrained", Kind::Bool, "false", "FOUINE_NOTIFY_QUEUE_DRAINED",
        "Send a notification when the OCR queue runs empty.";
    SOURCES_NOTES = "sources.notes", Kind::Bool, "false", "FOUINE_SOURCE_NOTES",
        "Index the notes of Apple Notes: their text is copied into Fouine's own folder (macOS only; disabled by default).";
    SOURCES_BEAR = "sources.bear", Kind::Bool, "false", "FOUINE_SOURCE_BEAR",
        "Index the notes of Bear: their text is copied into Fouine's own folder (macOS only; disabled by default).";
    SOURCES_ANKI = "sources.anki", Kind::Bool, "false", "FOUINE_SOURCE_ANKI",
        "Index the flashcards of Anki: the text of each card is copied into Fouine's own folder, one file per deck (disabled by default).";
}

pub fn parse_bool(s: &str) -> Option<bool> {
    match s.to_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Some(true),
        "0" | "false" | "no" | "off" => Some(false),
        _ => None,
    }
}

fn tokens(s: &str) -> impl Iterator<Item = &str> { s.split(',').map(str::trim).filter(|t| !t.is_empty()) }

impl Spec {
    /// La valeur telle qu'elle s'écrit en base. Un nombre hors bornes y est ramené.
    pub fn normalize(&self, raw: &str) -> Result<String> {
        let (v, key) = (raw.trim(), self.key);
        Ok(match self.kind {
            Kind::Bool => parse_bool(v).ok_or_else(|| FouineError::Usage(format!(
                "“{raw}” is not a boolean for {key}: expected true/false (or 1/0, yes/no)")))?.to_string(),
            Kind::Int { min, max } => v.parse::<i64>().map_err(|_| FouineError::Usage(format!(
                "“{raw}” is not an integer for {key}: expected a number between {min} and {max}")))?.clamp(min, max).to_string(),
            Kind::List => tokens(v).collect::<Vec<_>>().join(","),
            Kind::Ids => tokens(v).map(|t| t.parse::<i64>().ok().filter(|n| *n > 0).ok_or_else(|| FouineError::Usage(format!(
                "“{t}” is not a root identifier for {key}: expected integers separated by commas (see `fouine root list`)"))))
                .collect::<Result<BTreeSet<_>>>()?.iter().map(i64::to_string).collect::<Vec<_>>().join(","),
        })
    }
}

/// Les langues de Cohere Transcribe 2, grand et petit modèle (`stt.cohere_v2.prompt.languages` de
/// leurs fichiers) : une autre ne serait entendue par rien. PP-OCRv6 lit les scans sans qu'on lui en dise une.
pub const SPEECH_LANGUAGES: [&str; 14] = ["ar", "de", "el", "en", "es", "fr", "it", "ja", "ko", "nl", "pl", "pt", "vi", "zh"];

/// Celles que `ocr.languages` accepte. Vision demande la langue d'un scan, et en lit que la parole ne connaît pas.
#[cfg(not(target_os = "macos"))]
pub const LANGUAGES: &[&str] = &SPEECH_LANGUAGES;
#[cfg(target_os = "macos")]
pub const LANGUAGES: &[&str] = &["ar", "cs", "da", "de", "el", "en", "es", "fr", "id", "it", "ja", "ko", "ms", "nb", "nl", "pl", "pt", "ro",
                                 "ru", "sv", "th", "tr", "uk", "vi", "zh"];

/// `ocr.languages` sous sa forme canonique (`fr-fr` → `fr-FR`), ou les codes que rien ne
/// connaît ici. Vérifié à l'écriture, pas des jours plus tard à la passe suivante.
pub fn canonical_languages(value: &str) -> std::result::Result<String, Vec<String>> {
    let (mut kept, mut unknown) = (Vec::new(), Vec::new());
    for token in tokens(value) {
        let parts: Vec<&str> = token.split(['-', '_']).collect();
        let lang = parts[0].to_lowercase();
        let rest: Option<Vec<String>> = parts[1..].iter().map(|p| match p.len() {
            2 if p.chars().all(|c| c.is_ascii_alphabetic()) => Some(p.to_uppercase()),
            3 if p.chars().all(|c| c.is_ascii_digit()) => Some(p.to_string()),
            4 if p.chars().all(|c| c.is_ascii_alphabetic()) => Some(p[..1].to_uppercase() + &p[1..].to_lowercase()),
            _ => None,
        }).collect();
        match rest.filter(|r| r.len() <= 2 && LANGUAGES.contains(&lang.as_str())) {
            Some(r) => kept.push(std::iter::once(lang).chain(r).collect::<Vec<_>>().join("-")),
            None => unknown.push(token.to_owned()),
        }
    }
    if unknown.is_empty() { Ok(kept.join(",")) } else { Err(unknown) }
}

pub fn spec(key: &str) -> Result<&'static Spec> {
    ALL.iter().copied().find(|s| s.key == key).ok_or_else(|| FouineError::Usage(format!(
        "unknown setting: “{key}”. Valid keys: {}", ALL.iter().map(|s| s.key).collect::<Vec<_>>().join(", "))))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin { Default, Database, Environment }
impl Origin {
    pub fn english(self) -> &'static str {
        match self { Self::Default => "default", Self::Database => "settings", Self::Environment => "environment" }
    }
}

/// Les réglages à un instant. Les relire quand ils ont pu changer.
#[derive(Debug, Clone, Default)]
pub struct Settings { rows: HashMap<String, String>, env: HashMap<&'static str, String>, pub warnings: Vec<String> }

impl Settings {
    /// Sans index, ou si la base est illisible : l'environnement et les défauts suffisent.
    pub fn load(store: Option<&Store>) -> Self {
        let env = ALL.iter().filter_map(|s| Some((s.env, std::env::var(s.env).ok()?))).collect();
        match store.map(Store::settings_rows) {
            None => Self::new(HashMap::new(), env),
            Some(Ok(rows)) => Self::new(rows, env),
            Some(Err(e)) => {
                let mut s = Self::new(HashMap::new(), env);
                s.warnings.push(format!("cannot read settings from the database: {e} — default settings applied"));
                s
            }
        }
    }

    /// Une variable vide ne compte pas : `FOUINE_AGENT_JOBS=` ne doit pas masquer la base.
    pub(crate) fn new(rows: HashMap<String, String>, mut env: HashMap<&'static str, String>) -> Self {
        env.retain(|_, v| !v.is_empty());
        let mut warnings = Vec::new();
        for s in ALL {
            if let Some(raw) = rows.get(s.key).filter(|r| s.normalize(r).is_err()) {
                warnings.push(format!("setting “{}” is unreadable in the database (“{raw}”): default value applied", s.key));
            }
            if let Some(raw) = env.get(s.env).filter(|r| s.normalize(r).is_err()) {
                warnings.push(format!("variable {} is unreadable (“{raw}”): it is ignored", s.env));
            }
        }
        Self { rows, env, warnings }
    }

    pub fn get(&self, s: &Spec) -> (String, Origin) {
        let read = |raw: Option<&String>| raw.and_then(|r| s.normalize(r).ok());
        if let Some(v) = read(self.env.get(s.env)) { return (v, Origin::Environment) }
        if let Some(v) = read(self.rows.get(s.key)) { return (v, Origin::Database) }
        (s.default.to_owned(), Origin::Default)
    }
    pub fn bool(&self, s: &Spec) -> bool { self.get(s).0 == "true" }
    pub fn int(&self, s: &Spec) -> i64 { self.get(s).0.parse().unwrap_or(0) }
    pub fn list(&self, s: &Spec) -> Vec<String> { tokens(&self.get(s).0).map(str::to_owned).collect() }
    pub fn ids(&self, s: &Spec) -> BTreeSet<i64> { tokens(&self.get(s).0).filter_map(|t| t.parse().ok()).collect() }
    /// Transcrire suppose de lire les enregistrements.
    pub fn transcribes(&self) -> bool { self.bool(&EXTRACT_MEDIA) && self.bool(&EXTRACT_TRANSCRIBE) }
    /// La musique, elle, n'arrive jamais dans la file des pages à écouter.
    pub fn agent_transcribes(&self) -> bool { self.transcribes() && self.bool(&AGENT_TRANSCRIBE) }
}

impl Store {
    /// Vérifie, range, et rend la valeur retenue.
    pub fn set_setting(&self, key: &str, raw: &str) -> Result<String> {
        let v = spec(key)?.normalize(raw)?;
        self.write_setting(key, &v)?;
        Ok(v)
    }
    pub fn reset_setting(&self, key: &str) -> Result<()> { self.remove_setting(spec(key)?.key) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn les_defauts_sont_normaux() {
        for s in ALL { assert_eq!(s.normalize(s.default).unwrap(), s.default, "{}", s.key); }
    }
    #[test]
    fn valeurs() {
        assert_eq!(OCR_JOBS.normalize(" 9 ").unwrap(), "4");
        assert_eq!(EXTRACT_MEDIA.normalize("No").unwrap(), "false");
        assert_eq!(OCR_LANGUAGES.normalize(" fr-FR ,, de-DE").unwrap(), "fr-FR,de-DE");
        assert_eq!(PINNED_ROOTS.normalize("3, 1,3").unwrap(), "1,3");
        for (s, v) in [(&OCR_JOBS, "x"), (&EXTRACT_MEDIA, "peut-être"), (&PINNED_ROOTS, "0")] { assert_eq!(s.normalize(v).unwrap_err().exit_code(), 64); }
        assert!(spec("rien").unwrap_err().to_string().contains("ocr.languages"));
    }
    #[test]
    fn langues() {
        assert_eq!(canonical_languages(" fr-fr, EN_us ,zh-hant-tw,de").unwrap(), "fr-FR,en-US,zh-Hant-TW,de");
        assert_eq!(canonical_languages("zz-ZZ,fr,en-USA,x").unwrap_err(), ["zz-ZZ", "en-USA", "x"]);
        // Une vraie langue qu'aucun modèle ne connaît : refusée aussi.
        assert_eq!(canonical_languages("hu-HU,fr,fi").unwrap_err(), ["hu-HU", "fi"]);
        assert_eq!(canonical_languages("ru-RU").is_ok(), cfg!(target_os = "macos"));
        assert_eq!(canonical_languages(&SPEECH_LANGUAGES.join(",")).unwrap(), SPEECH_LANGUAGES.join(","));
        assert_eq!(canonical_languages(OCR_LANGUAGES.default).unwrap(), OCR_LANGUAGES.default);
    }
    #[test]
    fn environnement_puis_base_puis_defaut() {
        let s = Settings::new([("ocr.jobs".into(), "2".into()), ("extract.jobs".into(), "x".into())].into(), [("FOUINE_AGENT_JOBS", "3".into())].into());
        assert_eq!((s.get(&OCR_JOBS), s.get(&AGENT_EXTRACT_JOBS)), (("2".into(), Origin::Database), ("3".into(), Origin::Environment)));
        assert_eq!((s.int(&EXTRACT_JOBS), s.warnings.len()), (4, 1));
    }
}
