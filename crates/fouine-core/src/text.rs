//! Ce que Swift faisait sans le dire : compter en graphèmes, replier casse et accents.
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;
use unicode_segmentation::UnicodeSegmentation;

/// Longueur perçue : « é » compte pour un, quelle que soit son écriture.
pub fn char_count(s: &str) -> usize {
    if s.is_ascii() && !s.contains('\r') { return s.len(); }
    s.graphemes(true).count()
}

/// Les `n` premiers graphèmes.
pub fn prefix(s: &str, n: usize) -> &str {
    s.grapheme_indices(true).nth(n).map_or(s, |(i, _)| &s[..i])
}

/// Repli de casse et d'accents, identique à `folding(.caseInsensitive, .diacriticInsensitive)`.
/// Les signes ne tombent que derrière une lettre latine, grecque ou cyrillique : ailleurs
/// (dévanagari, hébreu…) ils portent le sens. « ø », « ł », « œ » ne sont pas des accents.
pub fn fold(s: &str) -> String {
    if s.is_ascii() { return s.to_ascii_lowercase(); }
    let mut out = String::with_capacity(s.len());
    let mut strip = false;
    for c in s.nfd() {
        if is_combining_mark(c) {
            if !strip { out.push(c); }
            continue;
        }
        strip = (c as u32) < 0x0510;
        match c {
            c if c.is_ascii() => out.push(c.to_ascii_lowercase()),
            // Sa majuscule est « I » : l'aller-retour en ferait un « i ».
            'ı' => out.push(c),
            // Majuscule puis minuscule : repli complet (ß → ss, ς → σ).
            c => out.extend(c.to_uppercase().flat_map(char::to_lowercase)),
        }
    }
    out.nfc().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn repli() {
        assert_eq!(fold("Polymères"), "polymeres");
        assert_eq!(fold("POLYME\u{300}RES"), "polymeres");
        assert_eq!(fold("Straße ΣΊΣΥΦΟΣ Łódź Œuvre Йод"), "strasse σισυφοσ łodz œuvre иод");
        assert_eq!(fold("हिन्दी"), "हिन्दी");
    }
    #[test]
    fn graphemes() {
        assert_eq!(char_count("e\u{301}te\u{301}"), 3);
        assert_eq!(char_count("a\r\nb"), 3);
        assert_eq!(prefix("e\u{301}te\u{301}", 2), "e\u{301}t");
    }
}
