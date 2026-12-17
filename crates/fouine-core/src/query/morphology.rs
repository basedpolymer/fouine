//! Singulier et pluriel, français et anglais, sans dictionnaire.
use super::parser::quote;
use crate::text;
use std::collections::HashMap;
use unicode_normalization::char::is_combining_mark;

/// Finissent par « s » au singulier : en ôter une lettre donnerait un autre mot.
const SINGULARS_IN_S: [&str; 4] = ["temps", "corps", "cours", "fonds"];

pub fn fold(s: &str) -> String { text::fold(s).trim().to_owned() }

/// Les autres formes d'un mot, repliées. Vide pour un mot court ou qui n'est pas en lettres.
pub fn variants(word: &str) -> Vec<String> {
    let w = fold(word);
    if w.is_empty() || !w.chars().all(char::is_alphabetic) { return vec![] }
    let n = w.chars().count();
    let ends = |list: &[&str]| list.iter().any(|s| w.ends_with(s));
    let cut = |k: usize| &w[..w.char_indices().nth(n - k).unwrap().0];
    let mut out: Vec<String> = Vec::new();
    let mut add = |f: String| if f != w && !f.is_empty() && !out.contains(&f) { out.push(f) };
    if n >= 4 {
        if ends(&["al"]) {
            add(cut(2).to_owned() + "aux"); // métal → métaux
            add(format!("{w}s")); // festival → festivals
        } else if ends(&["eau", "au", "eu"]) {
            add(format!("{w}x")); // réseau → réseaux
            add(format!("{w}s")); // pneu → pneus
        } else if ends(&["y"]) && !cut(1).ends_with(['a', 'e', 'i', 'o', 'u']) {
            add(cut(1).to_owned() + "ies"); // energy → energies
            add(format!("{w}s"));
        } else if ends(&["aux", "eux", "oux", "ix"]) {
            // Déjà un pluriel français.
        } else if ends(&["ss", "x", "z", "ch", "sh"]) {
            add(format!("{w}es")); // process → processes
        } else if !ends(&["s"]) {
            add(format!("{w}s"));
        }
    }
    if n >= 5 && !SINGULARS_IN_S.contains(&w.as_str()) {
        if ends(&["aux"]) {
            add(cut(3).to_owned() + "al"); // métaux → métal
            add(cut(1).to_owned()); // noyaux → noyau
        } else if ends(&["ies"]) {
            add(cut(3).to_owned() + "y"); // energies → energy
            add(cut(1).to_owned()); // énergies → énergie
        } else if ends(&["s"]) && !ends(&["ss"]) {
            add(cut(1).to_owned());
            let stem = cut(2);
            if ends(&["es"]) && ["ss", "x", "z", "ch", "sh"].iter().any(|s| stem.ends_with(s)) { add(stem.to_owned()); }
        } else if ends(&["eux", "oux"]) {
            add(cut(1).to_owned()); // cheveux → cheveu
        }
    }
    out
}

/// Les formes propres à ce mot : « entropy entropie » partagent « entropies », qui
/// satisferait les deux à lui seul. Une forme partagée n'est donnée à aucun.
pub fn variants_among<S: AsRef<str>>(word: &str, words: &[S]) -> Vec<String> {
    let w = fold(word);
    let mut taken: Vec<String> = words.iter().map(|x| fold(x.as_ref())).filter(|x| *x != w).collect();
    taken.extend(taken.clone().iter().flat_map(|o| variants(o)));
    variants(word).into_iter().filter(|v| !taken.contains(v)).collect()
}

/// Le mot tapé, replié, puis ses autres formes.
pub fn forms_among<S: AsRef<str>>(word: &str, words: &[S]) -> Vec<String> {
    let w = fold(word);
    if w.is_empty() { return vec![] }
    let mut out = vec![w];
    out.extend(variants_among(word, words));
    out
}

/// Un morceau d'expression FTS5 : `true` pour un mot nu, qu'on peut remplacer par un
/// groupe — ni entre guillemets, ni dans un `NEAR()`, ni suivi de `*`.
fn pieces(fts: &str) -> Vec<(&str, bool)> {
    let mut out = Vec::new();
    let (mut quoted, mut near, mut parens) = (false, 0, Vec::new());
    let mut i = 0;
    while let Some(c) = fts[i..].chars().next() {
        let is_word = |c: char| c.is_alphanumeric() || c == '_' || is_combining_mark(c);
        if !quoted && is_word(c) {
            let end = fts[i..].find(|c| !is_word(c)).map_or(fts.len(), |n| i + n);
            let (word, next) = (&fts[i..end], fts[end..].chars().next());
            out.push((word, near == 0 && !matches!(next, Some('*' | '('))));
            if next == Some('(') && word.eq_ignore_ascii_case("near") {
                parens.push(true);
                near += 1;
                out.push(("(", false));
                i = end + 1;
            } else { i = end; }
            continue;
        }
        match c {
            '"' => quoted = !quoted,
            '(' if !quoted => parens.push(false),
            ')' if !quoted => if parens.pop() == Some(true) { near -= 1 },
            _ => {}
        }
        out.push((&fts[i..i + c.len_utf8()], false));
        i += c.len_utf8();
    }
    out
}

pub fn bare_words(fts: &str) -> Vec<&str> {
    let mut out = Vec::new();
    for (w, bare) in pieces(fts) {
        let operator = ["and", "or", "not", "near"].iter().any(|o| w.eq_ignore_ascii_case(o));
        if bare && !operator && !out.contains(&w) { out.push(w); }
    }
    out
}

/// Remplacements par mot en minuscules.
pub type Expansions = HashMap<String, Vec<String>>;

pub fn expansions(fts: &str) -> Expansions {
    let words = bare_words(fts);
    words.iter().map(|w| (w.to_lowercase(), variants_among(w, &words))).filter(|e| !e.1.is_empty()).collect()
}

/// Écrit `(mot OR variante …)` à la place de chaque mot nu de la table.
pub fn substitute(fts: &str, table: &Expansions) -> String {
    let mut out = String::new();
    for (w, bare) in pieces(fts) {
        let Some(variants) = bare.then(|| table.get(&w.to_lowercase())).flatten() else { out.push_str(w); continue };
        let mut seen = Vec::new();
        for v in std::iter::once(w).chain(variants.iter().map(String::as_str)) {
            if !seen.iter().any(|s: &&str| s.to_lowercase() == v.to_lowercase()) { seen.push(v); }
        }
        let group = seen.iter().map(|v| quote(v)).collect::<Vec<_>>().join(" OR ");
        out.push_str(&if seen.len() == 1 { group } else { format!("({group})") });
    }
    out
}

/// Ce terme apparaît-il comme mot nu ?
pub fn is_substitutable(term: &str, fts: &str) -> bool {
    let t = term.to_lowercase();
    pieces(fts).iter().any(|(w, bare)| *bare && w.to_lowercase() == t)
}

/// L'expression avec les déclinaisons de ses mots nus.
pub fn effective(fts: &str, morphology: bool) -> String {
    if morphology { substitute(fts, &expansions(fts)) } else { fts.to_owned() }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn formes() {
        for (w, v) in [
            ("polymere", &["polymeres"][..]), ("metal", &["metaux", "metals"]), ("reseau", &["reseaux", "reseaus"]),
            ("energy", &["energies", "energys"]), ("process", &["processes"]), ("phases", &["phase"]),
            ("acides", &["acide"]), ("energies", &["energy", "energie"]), ("processes", &["processe", "process"]),
            ("bases", &["base"]), ("atoms", &["atom"]), ("lois", &[]), ("ions", &[]), ("metaux", &["metal", "metau"]),
            ("flux", &["fluxes"]), ("cheveux", &["cheveu"]), ("index", &["indexes"]), ("Œuvre", &["œuvres"]),
            ("temps", &[]), ("corps", &[]), ("cours", &[]), ("fonds", &[]), ("mois", &[]), ("pays", &[]), ("deux", &[]),
            ("prix", &[]), ("taux", &[]), ("gaz", &[]), ("h2o", &[]), ("", &[]), ("  ", &[]),
        ] { assert_eq!(variants(w), v, "{w}"); }
        assert_eq!(forms_among("Énergie", &[""; 0]), ["energie", "energies"]);
    }
    #[test]
    fn une_forme_partagee_ne_va_a_personne() {
        assert_eq!(variants_among("entropy", &["entropy", "entropie"]), ["entropys"]);
        assert!(variants_among("entropie", &["entropy", "entropie"]).is_empty());
        assert!(variants_among("polymere", &["polymere", "polymeres"]).is_empty());
        assert_eq!(variants_among("acide", &["acide", "Acide"]), ["acides"]);
    }
    #[test]
    fn seuls_les_mots_nus_sont_reecrits() {
        let fts = "polymere AND \"gaz parfait\" AND spectro* AND NEAR(azote reduction, 5) AND Acide";
        assert_eq!(bare_words(fts), ["polymere", "Acide"]);
        assert_eq!(effective(fts, true), "(\"polymere\" OR \"polymeres\") AND \"gaz parfait\" AND spectro* \
            AND NEAR(azote reduction, 5) AND (\"Acide\" OR \"acides\")");
        assert_eq!(effective(fts, false), fts);
        assert_eq!(effective("polymere AND polymeres", true), "polymere AND polymeres");
        assert!(is_substitutable("ACIDE", fts) && !is_substitutable("azote", fts) && !is_substitutable("gaz", fts));
    }
}
