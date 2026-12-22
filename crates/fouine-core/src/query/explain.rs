//! Pourquoi cette page est dans les résultats. Ne lit pas la base : l'appelant apporte le texte.
use super::{SearchQuery, Translation, fuzzy, morphology, parser::{self, Node, ParsedQuery}};
use crate::{schema, text};
use serde_json::{Value, json};
use std::collections::HashSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WordKind { Word, Phrase, Prefix }

/// Un mot demandé, cité tel qu'il a été tapé. `variants` : les formes cherchées avec lui.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueryWord { pub text: String, pub kind: WordKind, pub variants: Vec<String> }

/// Les mots positifs que la recherche exige : citer un mot exclu montrerait ce qu'on a demandé d'écarter,
/// et « de » ne manque à aucune page.
pub fn words(q: &ParsedQuery) -> Vec<QueryWord> {
    let bare: Vec<&String> = q.nodes.iter().filter_map(|n| match n { Node::Term(t) => Some(t), _ => None }).collect();
    let plain = q.nodes.iter().all(|n| matches!(n, Node::Term(_) | Node::Not(_)));
    let asked = if plain { parser::required(&bare.iter().map(|t| (*t).clone()).collect::<Vec<_>>()) } else { vec![] };
    q.nodes.iter().filter(|n| !plain || !matches!(n, Node::Term(t) if !asked.contains(t))).flat_map(|n| {
        let one = |t: &String, kind, variants| QueryWord { text: t.clone(), kind, variants };
        match n {
            Node::Term(t) => vec![one(t, WordKind::Word, morphology::variants_among(t, &bare))],
            Node::Phrase(p) => vec![one(p, WordKind::Phrase, vec![])],
            Node::Prefix(p) => vec![one(p, WordKind::Prefix, vec![])],
            // FTS5 ne décline pas l'intérieur d'un NEAR.
            Node::Near(ts, _) => ts.iter().map(|t| one(t, WordKind::Word, vec![])).collect(),
            Node::Not(_) => vec![],
        }
    }).collect()
}

/// Une requête refusée n'a pas de mots.
pub fn words_of(input: &str) -> Vec<QueryWord> { parser::parse(input).map(|q| words(&q)).unwrap_or_default() }

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Explanation {
    Exact { terms: Vec<String> },
    Partial { found: Vec<String>, missing: Vec<String> },
    /// Le mot tapé n'y est pas, un mot très proche y est.
    Fuzzy { typed: String, found: String, distance: usize },
    /// Des mots tapés y sont dans l'autre langue ; `missing` : ceux qui n'y sont dans aucune.
    Translated { terms: Vec<Translation>, missing: Vec<String> },
}

/// D'où vient le texte confronté. Sur un extrait, l'absence d'un mot ne prouve rien.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Evidence { WholePage, Snippet, /// Extrait d'une recherche élargie : la page peut ne pas porter tous les mots.
    QuorumSnippet }

/// Comme [`explain`], pour une page qu'a pu trouver la traduction : `q` est la requête faite
/// ([`super::SearchResults::widened`]). Ce que la page dit dans l'autre langue ne lui manque pas.
/// `translated` : la page vient de l'autre langue ([`super::Hit::translated`]) ; `None` si on ne le sait pas.
pub fn explain_in(q: &SearchQuery, words: &[QueryWord], page: &str, fuzzy_distance: u32, evidence: Evidence, translated: Option<bool>) -> Option<Explanation> {
    let plain = explain(words, page, fuzzy_distance, evidence);
    let Some(also) = q.also.as_ref().filter(|_| q.bilingual && translated != Some(false) && fuzzy_distance == 0) else { return plain };
    let tokens: Vec<String> = text::words(page).map(text::fold).collect();
    let absent: Vec<&QueryWord> = words.iter().filter(|w| !is_on(&tokens, w)).collect();
    if absent.is_empty() && translated.is_none() { return plain }
    let (mut terms, mut said) = (Vec::new(), Vec::new());
    for t in also.units.iter().filter(|u| u.forms.iter().any(|f| is_phrase_on(&tokens, f))).filter_map(|u| u.translation.as_ref()) {
        let covers = |w: &QueryWord| t.typed == w.text || t.typed.split(' ').any(|x| x == w.text);
        // Sur la page entière, la traduction d'un mot qui y est aussi n'explique rien.
        if evidence == Evidence::WholePage && !absent.iter().any(|w| covers(w)) { continue }
        said.extend(words.iter().filter(|w| covers(w)).map(|w| &w.text));
        // Celle des traductions que porte la page.
        let found = t.also.iter().filter(|a| also.written(a).iter().any(|f| is_phrase_on(&tokens, f))).cloned().collect();
        terms.push(Translation { typed: t.typed.clone(), also: found });
    }
    // Un extrait peut ne montrer que les mots qui n'ont pas de traduction.
    if terms.is_empty() && translated == Some(true) { terms = also.translations(); }
    if terms.is_empty() { return plain }
    let missing = match evidence {
        Evidence::WholePage => absent.iter().filter(|w| !said.contains(&&w.text) && !super::bilingual::is_small(&morphology::fold(&w.text))).map(|w| w.text.clone()).collect(),
        _ => vec![],
    };
    Some(Explanation::Translated { terms, missing })
}

/// `None` quand il n'y a rien d'honnête à dire.
pub fn explain(words: &[QueryWord], page: &str, fuzzy_distance: u32, evidence: Evidence) -> Option<Explanation> {
    let mut seen = HashSet::new();
    let words: Vec<_> = words.iter().filter(|w| !w.text.trim().is_empty() && seen.insert((w.kind, morphology::fold(&w.text)))).collect();
    if words.is_empty() { return None }
    let tokens: Vec<String> = text::words(page).map(text::fold).collect();
    let (found, missing): (Vec<_>, Vec<_>) = words.iter().partition(|w| is_on(&tokens, w));
    let texts = |v: &[&&QueryWord]| v.iter().map(|w| w.text.clone()).collect::<Vec<_>>();
    if fuzzy_distance > 0 && let Some(close) = closest(&missing, &tokens, fuzzy_distance as usize) { return Some(close) }
    match evidence {
        Evidence::WholePage if found.is_empty() => None,
        Evidence::WholePage if missing.is_empty() => Some(Explanation::Exact { terms: texts(&found) }),
        Evidence::WholePage => Some(Explanation::Partial { found: texts(&found), missing: texts(&missing) }),
        _ if fuzzy_distance > 0 => None,
        Evidence::QuorumSnippet => Some(Explanation::Partial { found: texts(&found), missing: vec![] }),
        Evidence::Snippet => Some(Explanation::Exact { terms: words.iter().map(|w| w.text.clone()).collect() }),
    }
}

fn is_on(tokens: &[String], w: &QueryWord) -> bool {
    let needle = text::fold(&w.text);
    match w.kind {
        WordKind::Word => {
            if tokens.iter().any(|t| *t == needle || w.variants.contains(t)) { return true }
            // « sous-titre », « 1 512,50 » : plusieurs jetons, cherchés comme une phrase.
            needle.contains(|c: char| !c.is_alphanumeric()) && is_phrase_on(tokens, &needle)
        }
        WordKind::Prefix => tokens.iter().any(|t| t.starts_with(&needle)),
        WordKind::Phrase => is_phrase_on(tokens, &needle),
    }
}

fn is_phrase_on(tokens: &[String], phrase: &str) -> bool {
    let members: Vec<&str> = text::words(phrase).collect();
    !members.is_empty() && tokens.windows(members.len()).any(|w| w.iter().eq(members.iter()))
}

fn closest(missing: &[&&QueryWord], tokens: &[String], max: usize) -> Option<Explanation> {
    let max = max.clamp(1, 2);
    let mut best: Option<(usize, &str, &str)> = None;
    for w in missing {
        let folded: Vec<char> = text::fold(&w.text).chars().collect();
        if folded.len() < fuzzy::MIN_LENGTH { continue }
        for t in tokens {
            let Some(d) = fuzzy::distance(&folded, &t.chars().collect::<Vec<_>>(), max).filter(|d| *d > 0) else { continue };
            if best.is_none_or(|b| d < b.0) { best = Some((d, &w.text, t)); }
            if d == 1 { break }
        }
    }
    best.map(|(distance, typed, found)| Explanation::Fuzzy { typed: typed.into(), found: found.into(), distance })
}

fn listed<'a>(v: impl Iterator<Item = &'a String>) -> String { v.map(String::as_str).collect::<Vec<_>>().join(", ") }

impl Explanation {
    /// Un mot que porte le nom du document ou de son dossier ne manque pas à la page : la recherche l'a
    /// compté pour présent (« Atkins enthalpie »).
    pub fn with_name(self, rel_path: &str) -> Self {
        let tokens: Vec<String> = text::words(&schema::document_index_name(rel_path)).map(text::fold).collect();
        let absent = |missing: Vec<String>| -> Vec<String> {
            missing.into_iter().filter(|w| !is_on(&tokens, &QueryWord { text: w.clone(), kind: WordKind::Word, variants: morphology::variants(w) })).collect()
        };
        match self {
            Self::Partial { found, missing } => match absent(missing) {
                missing if missing.is_empty() => Self::Exact { terms: found },
                missing => Self::Partial { found, missing },
            },
            Self::Translated { terms, missing } => Self::Translated { terms, missing: absent(missing) },
            other => other,
        }
    }

    /// Ce que la page porte à la place des mots tapés : « glass transition ».
    pub fn found_words(&self) -> String {
        match self {
            Self::Translated { terms, .. } => listed(terms.iter().flat_map(|t| &t.also)),
            Self::Fuzzy { found, .. } => found.clone(),
            _ => String::new(),
        }
    }

    /// L'objet `why`. Une clé sans objet est absente.
    pub fn json(&self, table_of_contents: bool) -> Value {
        let mut out = match self {
            Self::Exact { terms } if terms.is_empty() => json!({"kind": "exact"}),
            Self::Exact { terms } => json!({"kind": "exact", "terms_found": terms}),
            Self::Partial { found, missing } if missing.is_empty() => json!({"kind": "partial", "terms_found": found}),
            Self::Partial { found, missing } => json!({"kind": "partial", "terms_found": found, "terms_missing": missing}),
            Self::Fuzzy { typed, found, distance } => json!({"kind": "fuzzy", "typed": typed, "found": found, "distance": distance}),
            Self::Translated { terms, missing } => {
                let mut out = json!({"kind": "translated", "typed": listed(terms.iter().map(|t| &t.typed)), "found": self.found_words()});
                if !missing.is_empty() { out["terms_missing"] = json!(missing); }
                out
            }
        };
        if table_of_contents { out["table_of_contents"] = true.into(); }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn say(q: &str, page: &str, d: u32) -> Option<Explanation> { explain(&words_of(q), page, d, Evidence::WholePage) }
    fn exact(t: &[&str]) -> Option<Explanation> { Some(Explanation::Exact { terms: t.iter().map(|s| s.to_string()).collect() }) }

    #[test]
    fn page_entiere() {
        assert_eq!(say("Énergie", "Bilan d'energie", 0), exact(&["Énergie"]), "cité tel que tapé");
        assert_eq!(say("energie libre", "L'énergie d'activation", 0),
                   Some(Explanation::Partial { found: vec!["energie".into()], missing: vec!["libre".into()] }));
        assert_eq!(say("or", "Il sort du corps, d'abord.", 0), None);
        assert_eq!(say("\"gaz parfait\"", "Le gaz parfait monoatomique.", 0), exact(&["gaz parfait"]));
        assert_eq!(say("\"gaz parfait\"", "Ce gaz est un fluide parfait.", 0), None);
        assert_eq!(say("spectro*", "La spectroscopie", 0), exact(&["spectro"]));
        assert_eq!(say("azote -biologie", "L'azote et la biologie", 0), exact(&["azote"]));
        assert_eq!(say("polymere", "des polymères", 0), exact(&["polymere"]));
        assert_eq!(say("pres:5 azote azote", "L'azote", 0), exact(&["azote"]));
        assert_eq!(say("sous-titre", "Un sous-titre", 0), exact(&["sous-titre"]));
        assert_eq!(say("", "texte", 0), None);
    }
    #[test]
    fn orthographe_proche() {
        assert_eq!(say("catalyseur", "Le calalyseur et le cotolyseur", 2),
                   Some(Explanation::Fuzzy { typed: "catalyseur".into(), found: "calalyseur".into(), distance: 1 }));
        assert_eq!(say("catalyseur", "Le catalyseur et le calalyseur", 1), exact(&["catalyseur"]));
        assert_eq!(say("sord", "Il sort", 1), None);
    }
    #[test]
    fn extrait() {
        let w = words_of("cinetique reticulation");
        assert_eq!(explain(&w, "…de «reticulation»…", 0, Evidence::Snippet), exact(&["cinetique", "reticulation"]));
        assert_eq!(explain(&w, "…de «reticulation»…", 0, Evidence::QuorumSnippet).unwrap().json(true),
                   json!({"kind": "partial", "terms_found": ["reticulation"], "table_of_contents": true}));
        assert_eq!(explain(&w, "…suite…", 1, Evidence::Snippet), None);
    }
}
