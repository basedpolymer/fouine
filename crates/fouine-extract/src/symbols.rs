//! Les polices Symbol et Wingdings : Office range leurs signes en zone privée (U+F020 à U+F0FF), où
//! aucune autre police n'a rien à dessiner. « Δ » s'y écrit U+F044, et se cherchait donc sous un carré.

/// De 0x20 à 0x7F puis de 0xA0 à 0xFF ; `\0` : pas d'équivalent.
const SYMBOL: [&str; 12] = [
    " !∀#∃%&∋()∗+,−./", "0123456789:;<=>?", "≅ΑΒΧΔΕΦΓΗΙϑΚΛΜΝΟ", "ΠΘΡΣΤΥςΩΞΨΖ[∴]⊥_", "‾αβχδεφγηιϕκλμνο", "πθρστυϖωξψζ{|}∼\0",
    "€ϒ′≤⁄∞ƒ♣♦♥♠↔←↑→↓", "°±″≥×∝∂•÷≠≡≈…|―↵", "ℵℑℜ℘⊗⊕∅∩∪⊃⊇⊄⊂⊆∈∉", "∠∇®©™∏√⋅¬∧∨⇔⇐⇑⇒⇓", "◊〈®©™∑⎛⎜⎝⎡⎢⎣⎧⎨⎩⎪", "\0〉∫⌠⎮⌡⎞⎟⎠⎤⎥⎦⎫⎬⎭\0",
];
const WINGDINGS: [&str; 12] = [
    " \0✂✁\0\0\0\0☎✆✉\0\0\0\0\0", "\0\0\0\0\0\0⌛\0\0\0\0\0\0\0✇✍", "✍✌\0\0\0☜☞☝☟\0☺\0☹\0☠\0", "\0✈☼\0❄\0✞\0✠✡☪☯ॐ☸♈♉", "♊♋♌♍♎♏♐♑♒♓\0&●○■□", "□❑❒◆◆◆❖◆⌧\0⌘\0\0“”\0",
    "▪○○○◉◎○▪□\0✦★✶✴✹✵", "\0\0\0\0\0✪✰\0\0\0\0\0\0\0\0\0", "\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0", "\0\0\0\0\0⌫⌦\0➢\0\0\0➲\0\0←", "→↑↓↖↗↙↘⬅➔⬆⬇\0\0\0\0⇦", "⇨⇧⇩⇔\0\0\0\0\0▭▫✗✓☒☑\0",
];
/// 0x80 à 0x9F de Wingdings : les nombres dans un rond ; Symbol n'y a rien.
const ROUNDS: [&str; 2] = ["⓪①②③④⑤⑥⑦⑧⑨⑩⓿❶❷❸❹", "❺❻❼❽❾❿\0\0\0\0\0\0\0\0·•"];

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Font { Symbol, Wingdings, /// Wingdings 2, Webdings… : leurs signes n'ont pas de table ici.
    Other }

impl Font {
    pub fn named(name: &str) -> Option<Self> {
        match name.to_ascii_lowercase().as_str() {
            "symbol" | "symbol mt" => Some(Self::Symbol),
            "wingdings" => Some(Self::Wingdings),
            "wingdings 2" | "wingdings 3" | "webdings" | "mt extra" | "monotype sorts" | "marlett" => Some(Self::Other),
            _ => None,
        }
    }
    fn glyph(self, code: u8) -> Option<char> {
        let at = |rows: &[&str], n: u8| rows.get(usize::from(n / 16)).and_then(|r| r.chars().nth(usize::from(n % 16))).filter(|c| *c != '\0');
        let table = match self { Self::Symbol => &SYMBOL, Self::Wingdings => &WINGDINGS, Self::Other => return None };
        match code {
            0x20..=0x7F => at(table, code - 0x20),
            0x80..=0x9F if self == Self::Wingdings => at(&ROUNDS, code - 0x80),
            0xA0..=0xFF => at(table, code - 0xA0 + 0x60),
            _ => None,
        }
    }
}

/// Le signe numéro `code` d'une police, comme `w:sym` le demande (avec ou sans la zone privée).
pub fn glyph(font: &str, code: u32) -> Option<char> {
    match Font::named(font) {
        Some(f) => f.glyph(u8::try_from(code).ok().or_else(|| private(char::from_u32(code)?))?),
        // Une police ordinaire : le caractère est lui-même.
        None => char::from_u32(code).filter(|c| !is_private(*c)),
    }
}

fn is_private(c: char) -> bool { matches!(c, '\u{E000}'..='\u{F8FF}') }
fn private(c: char) -> Option<u8> { matches!(c, '\u{F020}'..='\u{F0FF}').then_some(c as u32 as u8) }

/// Ajoute le texte d'une séquence. `whole` : la police des lettres elles-mêmes (« D » en Symbol se voit
/// « Δ ») ; `signs` : celle des signes en zone privée. Un signe sans équivalent n'est pas écrit.
pub fn push(out: &mut String, text: &str, whole: Option<Font>, signs: Option<Font>) {
    if whole.is_none() && !text.contains(is_private) { return out.push_str(text); }
    for c in text.chars() {
        if is_private(c) { out.extend(private(c).and_then(|code| signs.or(whole).map_or_else(|| guess(code), |f| f.glyph(code)))); }
        else if let Some(f) = whole && c.is_ascii_graphic() { out.extend(f.glyph(c as u8)); }
        else { out.push(c); }
    }
}

/// Sans la police (les formats anciens la rangent loin du texte) : les lettres grecques et les
/// opérateurs de Symbol, sauf les flèches que Word et PowerPoint tirent de Wingdings en corrigeant
/// « --> » et « ==> », et sa coche.
fn guess(code: u8) -> Option<char> {
    if matches!(code, 0xE0 | 0xE7 | 0xE8 | 0xFC) { Font::Wingdings } else { Font::Symbol }.glyph(code)
}

/// Le même texte, ses signes en zone privée traduits au mieux.
pub fn plain(text: String) -> String {
    if !text.contains(is_private) { return text; }
    let mut out = String::with_capacity(text.len());
    push(&mut out, &text, None, None);
    out
}

/// [`plain`], et une lettre grecque détachée du mot qu'elle touche : l'indice d'une formule s'y colle
/// (« σrepliements », « sinθ »), et le mot ne se chercherait plus. « ΔG » et « μmol » restent entiers.
pub fn readable(text: String) -> String {
    let text = plain(text);
    let greek = |c: char| matches!(c, 'Α'..='ω' | 'ϑ' | 'ϕ' | 'ϖ' | 'ϒ') && c != 'μ';
    let word = |c: &char| c.is_lowercase() && !matches!(c, 'Α'..='ϖ');
    if !text.contains(greek) { return text; }
    let mut out = String::with_capacity(text.len() + 16);
    for (i, c) in text.char_indices() {
        if greek(c) && text[..i].chars().rev().take_while(word).take(3).count() == 3 { out.push(' '); }
        out.push(c);
        if greek(c) && text[i + c.len_utf8()..].chars().take_while(word).take(3).count() == 3 { out.push(' '); }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn les_tables_ont_leurs_rangees() {
        for (rows, font) in [(&SYMBOL[..], "Symbol"), (&WINGDINGS[..], "Wingdings"), (&ROUNDS[..], "ronds")] {
            for r in rows { assert_eq!(r.chars().count(), 16, "{font} {r:?}"); }
        }
        let symbol = |c: u32| glyph("Symbol", c).unwrap();
        assert_eq!([0xF044, 0xF061, 0x68, 0xF0AE, 0xF0B7, 0xF0DE, 0xF0E5, 0xF0F2, 0xF0D7].map(symbol), ['Δ', 'α', 'η', '→', '•', '⇒', '∑', '∫', '⋅']);
        let wing = |c: u32| glyph("Wingdings", c).unwrap();
        assert_eq!([0xF0E0, 0xF0E8, 0xF0FC, 0xF06F, 0xF0FD, 0xF0D8, 0xF04A, 0xF08C, 0xF081, 0xF0DF].map(wing), ['→', '➔', '✓', '□', '☒', '➢', '☺', '❶', '①', '←']);
        assert_eq!((glyph("Webdings", 0xF061), glyph("Arial", 0x2192), glyph("Arial", 0xF061)), (None, Some('→'), None));
    }
    #[test]
    fn la_police_decide_et_l_inconnu_disparait() {
        let run = |t: &str, whole, signs| { let mut s = String::new(); push(&mut s, t, whole, signs); s };
        assert_eq!(run("D\u{F044} é", Some(Font::Symbol), None), "ΔΔ é");
        assert_eq!(run("D\u{F0E0}", None, Some(Font::Wingdings)), "D→");
        assert_eq!(run("D\u{F0E0}", None, Some(Font::Symbol)), "D◊");
        assert_eq!(run("a\u{F061}b", None, Some(Font::Other)), "ab");
        assert_eq!(plain("\u{F067}\u{F0E0}\u{E123}\u{F8FF}x".into()), "γ→x");
    }
    #[test]
    fn un_mot_colle_a_une_lettre_grecque_se_cherche() {
        let r = |t: &str| readable(t.into());
        assert_eq!(r("2xy\u{F073}repliements, sin\u{F071}/cosθ"), "2xyσ repliements, sin θ/cos θ");
        for t in ["ΔG = ΔHfus", "5 μmol", "l'α-hélice", "αβγ", "ε = σ/E"] { assert_eq!(r(t), t); }
    }
}
