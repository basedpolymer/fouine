//! La même question dans l'autre langue, français ou anglais, d'après un lexique local tiré de
//! Wikidata (`Tools/lexique`). Le terme le plus long l'emporte ; un mot sans traduction reste exigé
//! tel quel ; un mot courant ou à double sens n'est pas dans le lexique, et la recherche s'en passe.
//!
//! Des guillemets, un préfixe ou `pres:` disent « ces lettres-là » : la requête ne se traduit pas.
use super::parser::{self, quote};
use super::{SearchQuery, Translation, morphology, stem};
use crate::text;
use std::borrow::Cow;

const LEXICON: &str = include_str!("../../lexique/fr-en.tsv");
/// Huit octets par ligne : l'empreinte de la clé, la place de la ligne (voir `build.rs`).
static BY_FRENCH: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/fr.bin"));
static BY_ENGLISH: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/en.bin"));
/// Mots d'un terme, articles compris.
const LONGEST: usize = 8;
/// Synonymes cherchés pour un même terme.
const SYNONYMS: usize = 3;

/// Les mots-outils sous quatre lettres ; les plus longs sont ceux du quorum. Aucun n'est exigé dans
/// l'autre langue.
const SMALL_WORDS: &[&str] = &[
    "le", "la", "les", "l", "un", "une", "des", "du", "de", "d", "au", "aux", "a", "et", "ou", "en", "par", "sur", "ce", "ces",
    "cet", "se", "sa", "son", "ses", "est", "il", "ils", "on", "qui", "que", "ne", "pas", "si", "y", "s", "c", "j", "m", "t", "n", "qu",
    "the", "an", "of", "in", "to", "for", "by", "at", "as", "and", "or", "is", "are", "be", "it", "its", "how", "why", "who", "can",
    "do", "not", "no", "was", "has",
];

pub(crate) fn is_small(folded: &str) -> bool { SMALL_WORDS.contains(&folded) || parser::is_stopword(folded) }

/// Une question posée dans l'autre langue.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct OtherLanguage {
    /// Expression FTS5 ; relâchée quand la recherche l'est.
    pub fts: String,
    /// Un groupe par terme : ses formes, repliées, dont une suffit.
    pub units: Vec<Unit>,
    /// L'autre langue est l'anglais.
    pub english: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Unit { pub forms: Vec<String>, /// `None` : le mot reste tel que tapé.
    pub translation: Option<Translation> }

impl OtherLanguage {
    pub fn translations(&self) -> Vec<Translation> { self.units.iter().filter_map(|u| u.translation.clone()).collect() }
    /// Les écritures cherchées pour une de ses traductions.
    pub(crate) fn written(&self, also: &str) -> Vec<String> { forms_of(also, self.english) }
    pub(crate) fn forms(&self) -> Vec<Vec<String>> { self.units.iter().map(|u| u.forms.clone()).collect() }

    /// Six termes sur dix, comme dans la langue tapée.
    pub(crate) fn relaxed(&self) -> Option<String> {
        parser::most_of(self.units.iter().filter(|u| u.translation.is_some() || parser::carries_meaning(&u.forms[0]))
            .map(|u| (u.forms[0].chars().count(), any_of(&u.forms))).collect())
    }
}

fn any_of(forms: &[String]) -> String { format!("({})", forms.iter().map(|f| quote(f)).collect::<Vec<_>>().join(" OR ")) }

/// L'expression qui exige une écriture de chaque groupe.
pub(crate) fn all_of(groups: &[Vec<String>]) -> String { groups.iter().map(|g| any_of(g)).collect::<Vec<_>>().join(" AND ") }

impl SearchQuery {
    /// La requête telle qu'elle se cherche : sans exiger les mots qui ne font que relier les autres, et
    /// accompagnée de sa traduction si elle en demande une et que le lexique en a.
    pub(crate) fn prepared(&self) -> Cow<'_, Self> {
        if self.also.is_some() || !parser::is_only(&self.terms, &self.fts) { return Cow::Borrowed(self) }
        let also = if self.bilingual { translate(&self.terms, self.morphology) } else { None };
        let terms = parser::required(&self.terms);
        if also.is_none() && terms.len() == self.terms.len() { return Cow::Borrowed(self) }
        Cow::Owned(Self { fts: parser::all_of(&terms), terms, also: also.map(Box::new), ..self.clone() })
    }

    /// La moitié traduite, en requête ordinaire : mêmes filtres, mêmes exclusions.
    pub(crate) fn other_half(&self) -> Option<Self> {
        let also = self.also.as_ref().filter(|_| self.bilingual)?;
        Some(Self {
            fts: also.fts.clone(), terms: vec![], groups: also.forms(), also: None, bilingual: false,
            // Déclinée ici : sans termes, plus rien ne le ferait.
            negative: self.negative.as_ref().map(|n| morphology::effective(n, self.morphology && !self.terms.is_empty())),
            ..self.clone()
        })
    }
    /// La moitié tapée, seule.
    pub(crate) fn typed_half(&self) -> Self { Self { also: None, bilingual: false, ..self.clone() } }
}

/// Un mot de la requête, et le terme tapé dont il vient (« sous-titre » en donne deux). `accented` :
/// comme il est tapé, s'il porte un accent.
struct Token { word: String, term: usize, accented: Option<String> }

fn tokens_of(term: usize, typed: &str) -> impl Iterator<Item = Token> {
    let (lower, folded) = (typed.to_lowercase(), stem::words(typed));
    let raw: Vec<String> = text::words(&lower).map(str::to_owned).collect();
    let aligned = raw.len() == folded.len();
    folded.into_iter().enumerate().map(move |(i, word)| {
        let accented = raw.get(i).filter(|r| aligned && **r != word).cloned();
        Token { word, term, accented }
    })
}

/// Ce qui est tapé, dans l'autre langue ; `None` si le lexique n'en connaît rien.
pub fn translate(terms: &[String], morphology: bool) -> Option<OtherLanguage> {
    let tokens: Vec<Token> = terms.iter().enumerate().flat_map(|(term, t)| tokens_of(term, t)).collect();
    // Une requête est dans une langue : celle où le lexique reconnaît le plus de mots, puis les
    // termes les plus longs ; à égalité, le français.
    let (from_french, from_english) = (matches(&tokens, false), matches(&tokens, true));
    let weight = |m: &[Match]| (m.iter().map(|x| x.to - x.from).sum::<usize>(), std::cmp::Reverse(m.len()));
    let (found, english) = if weight(&from_english) > weight(&from_french) { (from_english, true) } else { (from_french, false) };
    if found.is_empty() { return None }
    let (mut units, mut next) = (Vec::new(), found.iter().peekable());
    let mut i = 0;
    while i < tokens.len() {
        let term = tokens[i].term;
        if let Some(m) = next.next_if(|m| m.from == i) {
            let typed = terms[term..=tokens[m.to - 1].term].join(" ");
            let mut forms: Vec<String> = Vec::new();
            for f in m.also.iter().flat_map(|a| forms_of(a, !english)) { if !forms.contains(&f) { forms.push(f); } }
            units.push(Unit { forms, translation: Some(Translation { typed, also: m.also.iter().map(|s| s.to_string()).collect() }) });
            i = m.to;
            continue;
        }
        while i < tokens.len() && tokens[i].term == term { i += 1; }
        let t = &terms[term];
        if is_small(&morphology::fold(t)) { continue }
        let forms = match parser::amount_forms(t) {
            Some(both) => both.to_vec(),
            None if morphology => morphology::forms_among(t, terms),
            None => vec![morphology::fold(t)],
        };
        units.push(Unit { forms, translation: None });
    }
    let fts = all_of(&units.iter().map(|u| u.forms.clone()).collect::<Vec<_>>());
    Some(OtherLanguage { fts, units, english: !english })
}

/// Les mots `from..to`, et ce que le lexique en dit.
struct Match { from: usize, to: usize, also: Vec<&'static str> }

fn matches(tokens: &[Token], english: bool) -> Vec<Match> {
    let (mut out, mut i) = (Vec::new(), 0);
    // Un terme tapé n'est jamais coupé en deux.
    let edge = |k: usize| k == 0 || k == tokens.len() || tokens[k - 1].term != tokens[k].term;
    while i < tokens.len() {
        let longest = (i + 1..=tokens.len().min(i + LONGEST)).rev()
            .filter(|&to| edge(i) && edge(to) && !stem::is_article(&tokens[i].word))
            // « vitamine D » finit par une lettre, « rayon de » par rien.
            .filter(|&to| !stem::is_article(&tokens[to - 1].word) || (to - i > 1 && tokens[to - 1].word.len() == 1))
            .find_map(|to| {
                let words: Vec<String> = tokens[i..to].iter().map(|t| t.word.clone()).collect();
                let mut also = lookup(&stem::key_of(&words, english), english, &tokens[i..to]);
                // « hydrogel » se dit pareil, et « electrolysis » n'est pas du français mal écrit.
                let typed = words.join(" ");
                also.retain(|a| { let a = stem::words(a).join(" "); a != typed && !morphology::variants(&a).contains(&typed) });
                (!also.is_empty()).then_some(Match { from: i, to, also })
            });
        i = longest.as_ref().map_or(i + 1, |m| m.to);
        out.extend(longest);
    }
    out
}

/// Un accent tapé est du français, sauf s'il est aussi dans l'anglais : « adhésion » n'est pas
/// « adhesion », « Poincaré conjecture » se lit.
fn lookup(key: &str, english: bool, typed: &[Token]) -> Vec<&'static str> {
    let index = if english { BY_ENGLISH } else { BY_FRENCH }.as_chunks::<8>().0;
    let half = |e: &[u8; 8], at: usize| u32::from_le_bytes([e[at], e[at + 1], e[at + 2], e[at + 3]]);
    let wanted = stem::hash(key);
    let mut out: Vec<&'static str> = Vec::new();
    for e in index[index.partition_point(|e| half(e, 0) < wanted)..].iter().take_while(|e| half(e, 0) == wanted) {
        let Some((fr, en)) = LEXICON[half(e, 4) as usize..].lines().next().and_then(|l| { let mut f = l.split('\t'); Some((f.next()?, f.next()?)) }) else { continue };
        let (from, to) = if english { (en, fr) } else { (fr, en) };
        let foreign = || english && typed.iter().filter_map(|t| t.accented.as_deref()).any(|a| !text::words(&from.to_lowercase()).any(|w| w == a));
        if stem::key(from, english) == key && !foreign() && !out.contains(&to) { out.push(to); }
        if out.len() == SYNONYMS { break }
    }
    out
}

/// L'anglais des deux rives, mot pour mot.
const SPELLINGS: [(&str, &str); 14] = [
    ("fiber", "fibre"), ("fibers", "fibres"), ("color", "colour"), ("vapor", "vapour"), ("tumor", "tumour"), ("odor", "odour"), ("behavior", "behaviour"),
    ("flavor", "flavour"), ("aluminum", "aluminium"), ("center", "centre"), ("liter", "litre"), ("mold", "mould"), ("gray", "grey"), ("modeling", "modelling"),
];

/// Les écritures d'un terme cherchées pour lui : son pluriel, et l'autre orthographe anglaise.
fn forms_of(term: &str, english: bool) -> Vec<String> {
    let words: Vec<String> = morphology::fold(term).split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_owned).collect();
    let mut written = vec![words.clone()];
    if english {
        let other: Vec<String> = words.iter().map(|w| {
            if let Some(p) = SPELLINGS.iter().find(|p| p.0 == w || p.1 == w) { return if p.0 == w { p.1 } else { p.0 }.to_owned() }
            if w.contains("ization") { w.replace("ization", "isation") } else if w.contains("isation") { w.replace("isation", "ization") }
            else if w.contains("sulf") { w.replace("sulf", "sulph") } else { w.clone() }
        }).collect();
        if other != words { written.push(other); }
    }
    let mut out: Vec<String> = Vec::new();
    for w in written {
        let mut plural = w.clone();
        // L'anglais n'accorde que le dernier mot ; le français, tout jusqu'à la préposition.
        let agree = if english { w.len() - 1..w.len() } else { 0..w.iter().position(|x| is_small(x)).filter(|p| *p > 0).unwrap_or(w.len()) };
        for i in agree {
            let other = match w[i].strip_suffix("sis") { Some(head) => Some(format!("{head}ses")), None => morphology::variants(&w[i]).into_iter().next() };
            if let Some(v) = other { plural[i] = v; }
        }
        for f in [w.join(" "), plural.join(" ")] { if !out.contains(&f) { out.push(f); } }
    }
    out
}

#[cfg(test)]
#[path = "bilingual/tests.rs"]
mod tests;
