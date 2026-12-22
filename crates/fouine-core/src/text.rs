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
///
/// La passe la calcule pour chaque page, sur le fil qui écrit l'index : les morceaux sous U+0300
/// (premier octet sous 0xCC) se comptent octet par octet, un caractère par graphème sauf `\r\n`.
/// Seul ce qui entoure un caractère plus haut passe par l'analyse Unicode, entre deux limites
/// sûres : deux caractères simples voisins, qui ne sont pas `\r\n`, ne se lient jamais.
pub fn char_count(s: &str) -> usize {
    let b = s.as_bytes();
    let simple = |r: &[u8]| {
        let pairs = if r.contains(&b'\r') { r.windows(2).filter(|w| *w == b"\r\n").count() } else { 0 };
        r.len() - r.iter().filter(|&&x| (x as i8) < -64).count() - pairs
    };
    let (mut n, mut at) = (0, 0);
    while let Some(high) = b[at..].iter().position(|&x| x >= 0xCC).map(|i| at + i) {
        // Le caractère d'avant peut porter celui-ci : la limite sûre est avant lui (avant `\r\n`).
        let mut from = high;
        if from > at {
            from -= 1;
            while from > at && b[from] & 0xC0 == 0x80 { from -= 1; }
            if b[from] == b'\n' && from > at && b[from - 1] == b'\r' { from -= 1; }
        }
        n += simple(&b[at..from]);
        let mut to = b.len();
        let mut before: Option<char> = None;
        for (i, c) in s[high..].char_indices() {
            let low = |c: char| (c as u32) < 0x300;
            if before.is_some_and(|p| low(p) && low(c) && !(p == '\r' && c == '\n')) { to = high + i; break }
            before = Some(c);
        }
        n += s[from..to].graphemes(true).count();
        at = to;
    }
    n + simple(&b[at..])
}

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
    fold_apart(s).unwrap_or_else(|| fold_together(s))
}

/// Caractère par caractère, dix fois plus vite sur une page. `None` si deux caractères du texte
/// peuvent se lier : un signe écrit à part, des jamos.
fn fold_apart(s: &str) -> Option<String> {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if c.is_ascii() { out.push(c.to_ascii_lowercase()); continue }
        if is_combining_mark(c) || ('\u{1100}'..'\u{1200}').contains(&c) { return None }
        let mut parts = std::iter::once(c).nfd();
        match (parts.next(), parts.next()) {
            // Ni accent ni casse : guillemets, tirets, idéogrammes.
            (Some(only), None) if only == c && !c.is_alphabetic() => out.push(c),
            (Some(base), Some(_)) if base.is_ascii() && base.is_alphabetic() => out.push(base.to_ascii_lowercase()),
            _ => out.push_str(&fold_together(c.encode_utf8(&mut [0; 4]))),
        }
    }
    Some(out)
}

fn fold_together(s: &str) -> String {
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
    /// Le repli caractère par caractère rend ce que rend le repli d'ensemble.
    #[test]
    fn le_repli_rapide_suit_le_repli_complet() {
        let palette = ['a', 'É', 'œ', 'Œ', 'ß', 'ς', 'Σ', 'ϊ', 'Й', 'ı', 'İ', '’', '«', '…', '≠', 'Ω', 'K', '한', 'ᄀ', 'ᅡ', 'क', '\u{93c}', '\u{301}', '語', 'ﬁ', '²', 'Ǆ', ' '];
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        for _ in 0..20_000 {
            let s: String = (0..seed % 9).map(|_| { seed ^= seed << 13; seed ^= seed >> 7; seed ^= seed << 17; palette[(seed % palette.len() as u64) as usize] }).collect();
            seed = seed.wrapping_add(1);
            if let Some(fast) = fold_apart(&s) { assert_eq!(fast, fold_together(&s), "{s:?}"); }
        }
        for c in ('\u{80}'..'\u{3100}').filter(|c| !is_combining_mark(*c)) {
            let s = c.to_string();
            if let Some(fast) = fold_apart(&s) { assert_eq!(fast, fold_together(&s), "{c:?}"); }
        }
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
    /// Le compte rapide tombe juste sur des mélanges tirés au hasard : retours de ligne, marques
    /// combinantes, préfixe arabe, jointure d'emoji, drapeaux, hangul, © (pictogramme).
    #[test]
    fn le_compte_rapide_suit_l_analyse_unicode() {
        let palette = ['a', 'é', '\r', '\n', ' ', '\u{301}', '\u{600}', '\u{200d}', '👩', '🔬', '🇫', '🇷', 'ᄀ', 'ᅡ', '©', '’', 'ж', '\u{94d}', 'क'];
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        for _ in 0..20_000 {
            let len = (seed % 12) as usize;
            let s: String = (0..len).map(|_| {
                seed ^= seed << 13; seed ^= seed >> 7; seed ^= seed << 17;
                palette[(seed % palette.len() as u64) as usize]
            }).collect();
            assert_eq!(char_count(&s), s.graphemes(true).count(), "{s:?}");
        }
    }
    #[test]
    fn lettres_simples() {
        assert_eq!(plain_letters("ﬁltration ﬂux oﬃce eﬄuent eﬀet ﬆ"), "filtration flux office effluent effet st");
        assert_eq!(plain_letters("H₂SO₄ Fe₂(SO₄)₃ C₁₂H₂₂"), "H2SO4 Fe2(SO4)3 C12H22");
        assert_eq!(plain_letters("₂ 5₂"), "₂ 5₂", "un indice isolé reste tel quel");
    }
}
