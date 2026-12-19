//! Orthographes proches : deux sondes dans le vocabulaire, puis une distance d'édition.
use super::{FuzzyScope, parser::quote};
use crate::{Result, schema, text};
use rusqlite::Connection;

const CANDIDATE_CAP: i64 = 4_000;
/// En dessous, deux mots courts à une lettre près sont deux mots différents.
pub(crate) const MIN_LENGTH: usize = 6;

/// Distance tolérée : large sur les pages reconnues, serrée sur du texte propre.
pub(crate) fn max_distance(term: &str, scope: FuzzyScope) -> usize {
    if scope == FuzzyScope::OcrOnly || text::char_count(&text::fold(term)) >= 9 { 2 } else { 1 }
}

/// Voisins de `term` dans l'index, du plus proche au plus lointain, lui-même en tête.
pub(crate) fn expand(c: &Connection, term: &str, cap: usize, max: usize) -> Result<Vec<(usize, String)>> {
    let term = text::fold(term);
    // Un nombre, une référence ou une formule à une lettre près en est une autre.
    if text::char_count(&term) < MIN_LENGTH || term.contains(|c: char| c.is_ascii_digit()) { return Ok(if term.is_empty() { vec![] } else { vec![(0, term)] }) }
    let source: Vec<char> = term.chars().collect();
    let (head, tail) = halves(&term);
    let (lo, hi) = (source.len().saturating_sub(max) as i64, (source.len() + max) as i64);
    let mut found: Vec<String> = Vec::new();
    if let Some(upper) = after(head) {
        let mut st = c.prepare_cached("SELECT term FROM vocab_seen
            WHERE term >= ? AND term < ? AND length(term) BETWEEN ? AND ? LIMIT ?")?;
        for r in st.query_map((head, upper, lo, hi, CANDIDATE_CAP), |r| r.get(0))? { found.push(r?); }
    }
    // La table de contenu, jointe à la main : lire `term` par vocab_tri relirait l'index. Une
    // jointure, pas `IN (…)` : les lignes viennent dans l'ordre des rowid et la limite arrête
    // la lecture, là où la sous-requête rangeait d'abord toutes les correspondances (une queue
    // de trois lettres en a des centaines de milliers). La longueur, lue dans le rowid, écarte
    // un mot sans aller chercher son texte ; au-delà de 63 lettres, le texte tranche.
    let slot = |n: i64| n.min(schema::VOCAB_LENGTH_SLOTS - 1);
    let mut st = c.prepare_cached(&format!("SELECT c.c0 FROM vocab_tri v JOIN vocab_tri_content c ON c.id = v.rowid
        WHERE vocab_tri MATCH ?1 AND v.rowid % {0} BETWEEN ?2 AND ?3 AND length(c.c0) BETWEEN ?4 AND ?5 LIMIT ?6",
        schema::VOCAB_LENGTH_SLOTS))?;
    for r in st.query_map((quote(tail), slot(lo), slot(hi), lo, hi, CANDIDATE_CAP), |r| r.get(0))? { found.push(r?); }
    let mut scored: Vec<(usize, String)> = found.into_iter().filter(|t| *t != term)
        .filter_map(|t| Some((distance(&source, &t.chars().collect::<Vec<_>>(), max)?, t))).collect();
    scored.sort();
    scored.dedup();
    scored.truncate(cap.saturating_sub(1));
    scored.insert(0, (0, term));
    Ok(scored)
}

/// À deux fautes près, l'une des deux moitiés est presque toujours intacte : la tête, coupée à
/// ⌈n/2⌉, se cherche par ordre alphabétique, la queue par trigrammes (donc trois lettres au moins).
pub(crate) fn halves(term: &str) -> (&str, &str) {
    let cut = term.char_indices().nth(text::char_count(term).div_ceil(2)).map_or(term.len(), |c| c.0);
    term.split_at(cut)
}

/// Le premier préfixe qui suit tous les mots commençant par `head`.
pub(crate) fn after(head: &str) -> Option<String> {
    let mut chars: Vec<char> = head.chars().collect();
    while let Some(last) = chars.pop() {
        if let Some(next) = (last..=char::MAX).nth(1) { chars.push(next); return Some(chars.into_iter().collect()) }
    }
    None
}

/// Distance de Levenshtein, ou `None` au-delà de `max` (bande diagonale, abandon dès que possible).
pub(crate) fn distance(a: &[char], b: &[char], max: usize) -> Option<usize> {
    if a.len().abs_diff(b.len()) > max { return None }
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![max + 1; b.len() + 1];
    for (i, x) in a.iter().enumerate() {
        let (lo, hi) = ((i + 1).saturating_sub(max).max(1), (i + 1 + max).min(b.len()));
        cur[0] = i + 1;
        if lo > 1 { cur[lo - 1] = max + 1; }
        let mut best = cur[0];
        for j in lo..=hi {
            cur[j] = (prev[j - 1] + usize::from(*x != b[j - 1])).min(prev[j] + 1).min(cur[j - 1] + 1);
            best = best.min(cur[j]);
        }
        if hi < b.len() { cur[hi + 1] = max + 1; }
        if best > max { return None }
        std::mem::swap(&mut prev, &mut cur);
    }
    Some(prev[b.len()]).filter(|d| *d <= max)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn levenshtein_borne() {
        let d = |a: &str, b: &str| distance(&a.chars().collect::<Vec<_>>(), &b.chars().collect::<Vec<_>>(), 2);
        for (a, b, n) in [("conversion", "conversion", Some(0)), ("conversion", "converslon", Some(1)),
            ("equilibre", "lequilibre", Some(1)), ("volume", "volue", Some(1)), ("enthalpie", "estholpie", Some(2)),
            ("application", "applicabian", Some(2)), ("relation", "retorion", None), ("joule", "jarla", None),
            ("", "ab", Some(2)), ("", "abc", None), ("", "", Some(0))] { assert_eq!(d(a, b), n, "{a} {b}"); }
    }
    #[test]
    fn borne_haute() {
        assert_eq!(after("poly").as_deref(), Some("polz"));
        assert_eq!(after("a\u{D7FF}").as_deref(), Some("a\u{E000}"));
        assert_eq!(after("a\u{10FFFF}").as_deref(), Some("b"));
    }
    #[test]
    fn distance_selon_la_portee() {
        assert_eq!(max_distance("Kenvue", FuzzyScope::OcrOnly), 2);
        assert_eq!(max_distance("polymere", FuzzyScope::All), 1);
        assert_eq!(max_distance("enthalpie", FuzzyScope::All), 2);
    }
}
