//! La clé d'un terme du lexique : ses mots sans casse, accent, pluriel ni article. Partagé avec
//! `build.rs`, qui range le lexique par ces clés : ce qui change ici change des deux côtés.
use crate::text;

/// Ce qui relie les mots d'un terme sans le distinguer : « transition de phase », « transition phase ».
const ARTICLES: [&str; 19] = ["de", "d", "du", "des", "le", "la", "les", "l", "un", "une", "a", "au", "aux", "en", "et", "of", "the", "an", "and"];

pub fn is_article(word: &str) -> bool { ARTICLES.contains(&word) }

/// Les mots repliés, « œ » ouvert.
pub fn words(term: &str) -> Vec<String> {
    let folded = text::fold(term).replace('œ', "oe").replace('æ', "ae");
    text::words(&folded).map(str::to_owned).collect()
}

/// Le dernier mot n'est jamais un article : « vitamine D », « hépatite A ».
pub fn key(term: &str, english: bool) -> String { key_of(&words(term), english) }

pub fn key_of(words: &[String], english: bool) -> String {
    let kept = words.iter().enumerate().filter(|(i, w)| i + 1 == words.len() || !is_article(w));
    kept.map(|(_, w)| singular(w, english)).collect::<Vec<_>>().join(" ")
}

/// Une forme commune au singulier et au pluriel, et aux deux orthographes de l'anglais. Pas
/// forcément un mot : seule compte l'égalité.
pub fn singular(w: &str, english: bool) -> String {
    let n = w.chars().count();
    let mut s = w.to_owned();
    let swap = |s: &str, end: &str, by: &str| s.strip_suffix(end).map(|head| format!("{head}{by}"));
    if n >= 4 && !["temps", "corps", "cours", "fonds"].contains(&w) {
        if s.ends_with("sis") { s.truncate(s.len() - 2); return spelled(s, english) } // analysis, analyses
        if s.ends_with("eux") || s.ends_with("oux") || s.ends_with("eaux") { s.pop(); }
        else if let Some(t) = swap(&s, "aux", "al").filter(|_| n >= 5) { s = t; } // métaux, matériaux
        else if s.ends_with('s') && !s.ends_with("ss") { s.pop(); }
        if n >= 5 && !s.ends_with("eau") && let Some(t) = swap(&s, "au", "al") { s = t; } // matériau comme matériaux
        if let Some(t) = swap(&s, "ie", "y") { s = t; } // energies, énergie
        if ["sse", "xe", "che", "she", "ase", "yse", "ese", "ose"].iter().any(|e| s.ends_with(e)) { s.pop(); } // masses, boxes, analyses
    }
    spelled(s, english)
}

fn spelled(s: String, english: bool) -> String {
    if !english || s.len() < 5 { return s }
    let s = s.replace("isation", "ization").replace("sulph", "sulf").replace("alumini", "alumin");
    match s.as_str() {
        _ if s.ends_with("our") => format!("{}or", &s[..s.len() - 3]),
        _ if s.ends_with("tre") || s.ends_with("bre") => format!("{}er", &s[..s.len() - 2]),
        _ => s,
    }
}

/// FNV-1a : deux clés de même empreinte se départagent en relisant la ligne.
pub fn hash(key: &str) -> u32 { key.bytes().fold(0x811c_9dc5, |h, b| (h ^ u32::from(b)).wrapping_mul(0x0100_0193)) }
