//! Du texte aux pages : découpe, budget, recollage des mots coupés, écritures repliées.
use fouine_core::{DocMeta, ExtractLimits, Extraction, PageSource, PageText};

/// Découpe à `limit` caractères au plus, sur un paragraphe, sinon une ligne, sinon un mot.
pub fn split(text: &str, limit: usize) -> Vec<String> {
    if limit == 0 { return if text.is_empty() { vec![] } else { vec![text.into()] }; }
    let (mut pages, mut rest) = (Vec::new(), text);
    while !rest.is_empty() {
        let (mut paragraph, mut line, mut blank, mut hard) = (0, 0, 0, None);
        let mut after_newline = false;
        for (n, (i, c)) in rest.char_indices().enumerate() {
            if n == limit { hard = Some(i); break; }
            let next = i + c.len_utf8();
            if c == '\n' {
                if after_newline { paragraph = next; }
                line = next;
            }
            if c.is_whitespace() { blank = next; }
            after_newline = c == '\n';
        }
        let Some(hard) = hard else { pages.push(rest.into()); break };
        let cut = [paragraph, line, blank, hard].into_iter().find(|&c| c > 0).unwrap_or(hard);
        pages.push(rest[..cut].into());
        rest = &rest[cut..];
    }
    pages
}

/// Ce qui reste du plafond de texte d'un document.
pub struct Budget { left: usize, pub cut: bool }
impl Budget {
    pub fn new(limits: &ExtractLimits) -> Self { Self { left: limits.max_text_bytes, cut: false } }
    pub fn take(&mut self, mut text: String) -> String {
        if self.cut { return String::new(); }
        if text.len() > self.left {
            text.truncate(text.floor_char_boundary(self.left));
            self.cut = true;
        }
        self.left -= text.len();
        text
    }
}

pub fn add_note(meta: &mut DocMeta, note: &str) {
    match &mut meta.note {
        Some(n) => { n.push_str("; "); n.push_str(note); }
        None => meta.note = Some(note.into()),
    }
}

/// Une case par page, vides comprises : elles comptent dans le total sans donner de texte.
pub fn from_slots(slots: Vec<String>, meta: DocMeta, limits: &ExtractLimits) -> Extraction {
    let mut budget = Budget::new(limits);
    let mut out = Extraction { page_count: slots.len() as u32, meta, ..Default::default() };
    for (i, slot) in slots.into_iter().enumerate() {
        let text = budget.take(slot);
        if !text.trim().is_empty() { out.pages.push(PageText { page: i as u32 + 1, text, source: PageSource::Native }); }
    }
    if budget.cut { add_note(&mut out.meta, &format!("text beyond {} bytes dropped", limits.max_text_bytes)); }
    out
}

pub fn from_text(text: String, meta: DocMeta, limits: &ExtractLimits) -> Extraction {
    from_slots(split(&text, limits.page_split_chars), meta, limits)
}

pub fn cap_pages(out: &mut Extraction, max: usize) {
    let max = max as u32;
    if max == 0 || out.page_count <= max { return; }
    add_note(&mut out.meta, &format!("pages beyond {max} dropped ({} pages)", out.page_count));
    out.pages.retain(|p| p.page <= max);
    out.ocr_candidates.retain(|p| *p <= max);
    out.page_count = max;
}

/// Ajoute la forme entière d'un mot coupé en fin de ligne, APRÈS la forme coupée : rien à
/// trancher entre une césure et un mot composé. Minuscules exigées des deux côtés.
pub fn rejoin(text: &str) -> String {
    let lower = |c: Option<char>| c.is_some_and(|c| c.is_alphabetic() && c.is_lowercase());
    let mut out = String::with_capacity(text.len() + text.len() / 64);
    let mut done = 0;
    for (at, _) in text.match_indices("-\n") {
        if at < done { continue; }
        let (before, after) = (&text[done..at], &text[at + 2..]);
        if !lower(before.chars().next_back()) || !lower(after.chars().next()) { continue; }
        let head = &before[before.trim_end_matches(char::is_alphabetic).len()..];
        let tail = &after[..after.len() - after.trim_start_matches(char::is_alphabetic).len()];
        let end = at + 2 + tail.len();
        out.push_str(&text[done..end]);
        out.extend([" ", head, tail]);
        done = end;
    }
    out.push_str(&text[done..]);
    out
}

/// Ligatures en lettres simples, et indices en chiffres après une lettre, une parenthèse
/// fermante ou un autre indice (H₂SO₄ → H2SO4). L'analyse de requête replie pareil.
pub fn fold_typography(text: &mut String) {
    if !text.contains(|c| matches!(c, '\u{FB00}'..='\u{FB06}' | '₀'..='₉')) { return; }
    let mut out = String::with_capacity(text.len());
    let mut after = false;
    for c in text.chars() {
        let folded = match c {
            '\u{FB00}' => "ff", '\u{FB01}' => "fi", '\u{FB02}' => "fl", '\u{FB03}' => "ffi",
            '\u{FB04}' => "ffl", '\u{FB05}' | '\u{FB06}' => "st", _ => "",
        };
        let index = matches!(c, '₀'..='₉') && after;
        if index { out.push((b'0' + (c as u32 - '₀' as u32) as u8) as char); }
        else if folded.is_empty() { out.push(c); }
        else { out.push_str(folded); }
        after = index || c.is_alphabetic() || c == ')';
    }
    *text = out;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coupe_au_paragraphe_puis_a_la_ligne_puis_au_mot() {
        assert_eq!(split("aa\n\nbb cc\ndd ee", 12), ["aa\n\n", "bb cc\ndd ee"]);
        assert_eq!(split("aa bb\ncc dd", 8), ["aa bb\n", "cc dd"]);
        assert_eq!(split("aaa bbb ccc", 6), ["aaa ", "bbb ", "ccc"]);
        assert_eq!(split("éééééé", 4), ["éééé", "éé"]);
        assert!(split("", 4).is_empty());
    }
    #[test]
    fn recolle_les_cesures_sans_toucher_au_reste() {
        assert_eq!(rejoin("se dispen-\nser de"), "se dispen-\nser dispenser de");
        assert_eq!(rejoin("a-\nb-\nc"), "a-\nb ab-\nc");
        for same in ["1914-\n1918", "ONU-\nOMS", "fin.-\n-", "-\n", "Jean-\nPierre"] { assert_eq!(rejoin(same), same); }
    }
    #[test]
    fn replie_ligatures_et_indices() {
        let f = |s: &str| { let mut s = s.to_string(); fold_typography(&mut s); s };
        assert_eq!(f("ﬁn eﬀet eﬃcace ﬂux ﬆ"), "fin effet efficace flux st");
        assert_eq!(f("H₂SO₄ Ca(OH)₂ C₁₂H₂₂"), "H2SO4 Ca(OH)2 C12H22");
        assert_eq!(f("x² 10⁻³ ₂He ﬁ₂"), "x² 10⁻³ ₂He fi2");
    }
    #[test]
    fn le_budget_coupe_sur_un_caractere() {
        let limits = ExtractLimits { max_text_bytes: 3, ..Default::default() };
        let out = from_slots(vec!["aé".into(), "b".into()], DocMeta::default(), &limits);
        assert_eq!(out.pages.len(), 1);
        let out = from_slots(vec!["aaé".into(), "b".into()], DocMeta::default(), &limits);
        assert_eq!((out.pages[0].text.as_str(), out.pages.len(), out.page_count), ("aa", 1, 2));
        assert!(out.meta.note.is_some());
    }
}
