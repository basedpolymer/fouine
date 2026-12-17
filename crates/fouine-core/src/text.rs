//! Ce que Swift faisait sans le dire : compter en graphèmes, replier casse et accents.
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;
use unicode_segmentation::UnicodeSegmentation;

/// Découpe en graphèmes, sans payer l'analyse Unicode là où deux voisins sont sous U+0300 :
/// rien ne s'y combine, sauf `\r\n`.
pub fn clusters(s: &str) -> impl Iterator<Item = &str> {
    let mut rest = s;
    std::iter::from_fn(move || {
        let mut it = rest.chars();
        let c = it.next()?;
        let simple = it.next().is_none_or(|d| (c as u32) < 0x300 && (d as u32) < 0x300 && !(c == '\r' && d == '\n'));
        let n = if simple { c.len_utf8() } else { rest.graphemes(true).next().map_or(c.len_utf8(), str::len) };
        let (head, tail) = rest.split_at(n);
        rest = tail;
        Some(head)
    })
}

/// Longueur perçue : « é » compte pour un, quelle que soit son écriture.
pub fn char_count(s: &str) -> usize { clusters(s).count() }

/// Les `n` premiers graphèmes.
pub fn prefix(s: &str, n: usize) -> &str { &s[..clusters(s).take(n).map(str::len).sum()] }

/// Suites de lettres et de chiffres. Un signe combinant reste avec sa lettre.
pub fn words(s: &str) -> impl Iterator<Item = &str> {
    s.split(|c: char| !c.is_alphanumeric() && !is_combining_mark(c))
        .map(|w| w.trim_start_matches(is_combining_mark)).filter(|w| !w.is_empty())
}

/// Les mêmes lettres simples que celles écrites dans l'index : ligatures ouvertes (ﬁ → fi) et
/// chiffres en indice redressés quand ils suivent une lettre ou une parenthèse (H₂SO₄ → H2SO4).
pub fn plain_letters(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut attached = false;
    for c in s.chars() {
        match c {
            'ﬀ' => out.push_str("ff"), 'ﬁ' => out.push_str("fi"), 'ﬂ' => out.push_str("fl"),
            'ﬃ' => out.push_str("ffi"), 'ﬄ' => out.push_str("ffl"), 'ﬅ' | 'ﬆ' => out.push_str("st"),
            '₀'..='₉' if attached => { out.push((b'0' + (c as u32 - '₀' as u32) as u8) as char); continue }
            c => out.push(c),
        }
        attached = c.is_alphabetic() || matches!(c, '(' | ')' | '[' | ']') || (attached && is_combining_mark(c));
    }
    out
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
        for s in ["", "a", "naïve e\u{301}\r\n🇫🇷👩\u{200d}🔬x", "\r\r\n\n"] {
            assert!(clusters(s).eq(s.graphemes(true)), "{s:?}");
        }
    }
    #[test]
    fn lettres_simples() {
        assert_eq!(plain_letters("ﬁltration ﬂux oﬃce eﬄuent eﬀet ﬆ"), "filtration flux office effluent effet st");
        assert_eq!(plain_letters("H₂SO₄ Fe₂(SO₄)₃ C₁₂H₂₂"), "H2SO4 Fe2(SO4)3 C12H22");
        assert_eq!(plain_letters("₂ 5₂"), "₂ 5₂", "un indice isolé reste tel quel");
    }
}
