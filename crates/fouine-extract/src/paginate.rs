//! Du texte aux pages : découpe, budget, recollage des mots coupés, écritures repliées.
use fouine_core::{Chapter, DocMeta, ExtractLimits, Extraction, PageSource, PageText};

/// Découpe une feuille entre deux rangées. Une rangée plus longue que `limit` reste entière, ses
/// colonnes ne se retrouveraient plus ; au-delà de dix fois, elle se coupe comme un texte.
fn split_rows(text: &str, limit: usize) -> Vec<String> {
    if limit == 0 { return split(text, limit); }
    let (mut pages, mut page, mut count) = (Vec::new(), String::new(), 0);
    for row in text.split_inclusive('\n') {
        let n = row.chars().count();
        if count > 0 && count + n > limit { pages.push(std::mem::take(&mut page)); count = 0; }
        if n > limit * 10 { pages.extend(split(row, limit)); continue; }
        page.push_str(row);
        count += n;
    }
    if !page.is_empty() { pages.push(page); }
    pages
}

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
pub struct Budget { pub(crate) left: usize, pub cut: bool }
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

/// Au-delà, une table des matières n'en est plus une.
const MAX_CHAPTERS: usize = 5_000;
const MAX_TITLE: usize = 300;

/// Ajoute un chapitre au titre remis sur une ligne ; une entrée vide ou de trop est oubliée.
pub fn add_chapter(meta: &mut DocMeta, page: u32, level: u8, title: &str) {
    let title: String = title.split(|c: char| c.is_whitespace() || c.is_control()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ");
    if title.is_empty() || meta.chapters.len() >= MAX_CHAPTERS { return; }
    let mut title: String = title.chars().take(MAX_TITLE).collect();
    fold_typography(&mut title);
    meta.chapters.push(Chapter { page: page.max(1), level: level.max(1), title });
}

/// Assemble un document section par section (diapositive, feuille, chapitre, message) : chacune
/// commence une page et se découpe si elle est longue.
pub struct Pager<'a> { limits: &'a ExtractLimits, budget: Budget, pub out: Extraction }

/// Où sont tombées les coupes d'une section.
pub struct Placed { first: u32, cuts: Vec<usize> }
impl Placed {
    pub fn page(&self, offset: usize) -> u32 { self.first + self.cuts.partition_point(|c| *c <= offset) as u32 }
}

impl<'a> Pager<'a> {
    pub fn new(limits: &'a ExtractLimits, meta: DocMeta) -> Self {
        Self { limits, budget: Budget::new(limits), out: Extraction { meta, ..Default::default() } }
    }
    /// Plus rien n'entrera.
    pub fn full(&self) -> bool { self.budget.cut }
    pub fn left(&self) -> usize { self.budget.left }
    /// `keep` : une section vide garde sa page (la numérotation en dépend).
    pub fn section(&mut self, text: String, keep: bool) -> Placed {
        let text = self.budget.take(text);
        self.place(split(&text, self.limits.page_split_chars), keep)
    }
    /// Une feuille de calcul : ses pages se coupent entre deux rangées, son nom fait un chapitre.
    pub fn sheet(&mut self, text: String, title: &str) {
        let text = self.budget.take(text);
        let first = self.place(split_rows(&text, self.limits.page_split_chars), true).first;
        self.chapter(first, 1, title);
    }
    fn place(&mut self, pages: Vec<String>, keep: bool) -> Placed {
        let mut placed = Placed { first: self.out.page_count + 1, cuts: vec![] };
        let mut offset = 0;
        for text in &pages {
            offset += text.len();
            placed.cuts.push(offset);
        }
        placed.cuts.pop(); // la dernière coupe est la fin du texte
        if pages.is_empty() && keep { self.out.page_count += 1; }
        for text in pages {
            self.out.page_count += 1;
            if !text.trim().is_empty() { self.out.pages.push(PageText { page: self.out.page_count, text, source: PageSource::Native }); }
        }
        placed
    }
    /// Une section dont on connaît les titres : ils tombent sur leurs pages.
    pub fn headed(&mut self, text: String, headings: &[Heading], keep: bool) {
        let placed = self.section(text, keep);
        for h in headings {
            let page = placed.page(h.offset);
            if page <= self.out.page_count { self.chapter(page, h.level, &h.title); }
        }
    }
    /// Une diapositive : une seule page quelle que soit sa longueur (notes de l'orateur comprises),
    /// pour que la page N reste la diapositive N.
    pub fn slide(&mut self, text: String, title: &str) {
        let text = self.budget.take(text);
        self.out.page_count += 1;
        let page = self.out.page_count;
        if !text.trim().is_empty() { self.out.pages.push(PageText { page, text, source: PageSource::Native }); }
        self.chapter(page, 1, title);
    }
    /// Une page déjà numérotée par un autre lecteur.
    pub fn page(&mut self, page: u32, text: String) {
        let text = self.budget.take(text);
        if !text.trim().is_empty() { self.out.pages.push(PageText { page, text, source: PageSource::Native }); }
    }
    pub fn chapter(&mut self, page: u32, level: u8, title: &str) { add_chapter(&mut self.out.meta, page, level, title); }
    pub fn finish(mut self) -> Extraction {
        if self.budget.cut { add_note(&mut self.out.meta, &format!("text beyond {} bytes dropped", self.limits.max_text_bytes)); }
        self.out
    }
}

/// Un titre repéré dans un texte pas encore découpé.
pub struct Heading { pub offset: usize, pub level: u8, pub title: String }

pub fn from_text(text: String, headings: &[Heading], meta: DocMeta, limits: &ExtractLimits) -> Extraction {
    let mut pager = Pager::new(limits, meta);
    pager.headed(text, headings, false);
    pager.finish()
}

pub fn cap_pages(out: &mut Extraction, max: usize) {
    let max = max as u32;
    if max == 0 || out.page_count <= max { return; }
    add_note(&mut out.meta, &format!("pages beyond {max} dropped ({} pages)", out.page_count));
    out.pages.retain(|p| p.page <= max);
    out.ocr_candidates.retain(|p| *p <= max);
    out.meta.chapters.retain(|c| c.page <= max);
    out.page_count = max;
}

/// Les coupures recollables : la position du tiret et la longueur du tiret et du saut (`\n` ou
/// `\r\n`). Minuscules exigées des deux côtés : ni « 1990-1995 », ni « A-B », ni un tiret de
/// dialogue. Le tiret peut être conditionnel, insécable, typographique, ou le signe moins qu'écrivent
/// les PDF venus de PostScript en Latin-1.
fn cuts(text: &str) -> impl Iterator<Item = (usize, usize)> + '_ {
    let lower = |c: Option<char>| c.is_some_and(|c| c.is_alphabetic() && c.is_lowercase());
    text.match_indices(['-', '\u{AD}', '\u{2010}', '\u{2011}', '\u{2212}']).filter_map(move |(at, dash)| {
        let rest = &text[at + dash.len()..];
        let jump = dash.len() + if rest.starts_with("\r\n") { 2 } else if rest.starts_with('\n') { 1 } else { return None };
        (lower(text[..at].chars().next_back()) && lower(text[at + jump..].chars().next())).then_some((at, jump))
    })
}

/// Le nombre de mots coupés en fin de ligne (`Dehyphenation.count`).
#[cfg(test)]
pub fn hyphenations(text: &str) -> usize { cuts(text).count() }

/// Ajoute la forme entière d'un mot coupé en fin de ligne, APRÈS la forme coupée : rien à
/// trancher entre une césure et un mot composé.
pub fn rejoin(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + text.len() / 64);
    let mut done = 0;
    for (at, jump) in cuts(text) {
        if at <= done && done > 0 { continue; }
        let (before, after) = (&text[done..at], &text[at + jump..]);
        let head = &before[before.trim_end_matches(char::is_alphabetic).len()..];
        let tail = &after[..after.len() - after.trim_start_matches(char::is_alphabetic).len()];
        let end = at + jump + tail.len();
        out.push_str(&text[done..end]);
        out.extend([" ", head, tail]);
        done = end;
    }
    out.push_str(&text[done..]);
    out
}

/// Ligatures en lettres simples, et indices en chiffres après une lettre, une parenthèse
/// fermante ou un autre indice (H₂SO₄ → H2SO4). L'analyse de requête replie pareil. Les lettres et
/// chiffres de formule (𝛼, 𝑘, 𝟐 : l'italique mathématique de Word) redeviennent α, k, 2.
pub fn fold_typography(text: &mut String) {
    if !text.contains(|c| matches!(c, '\u{FB00}'..='\u{FB06}' | '₀'..='₉' | '\u{1D400}'..='\u{1D7FF}')) { return; }
    let mut out = String::with_capacity(text.len());
    let mut after = false;
    for c in text.chars() {
        let folded = match c {
            '\u{FB00}' => "ff", '\u{FB01}' => "fi", '\u{FB02}' => "fl", '\u{FB03}' => "ffi",
            '\u{FB04}' => "ffl", '\u{FB05}' | '\u{FB06}' => "st", _ => "",
        };
        let index = matches!(c, '₀'..='₉') && after;
        if index { out.push((b'0' + (c as u32 - '₀' as u32) as u8) as char); }
        else if matches!(c, '\u{1D400}'..='\u{1D7FF}') { unicode_normalization::char::decompose_compatible(c, |plain| out.push(plain)); }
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
        for dash in ['\u{AD}', '\u{2010}', '\u{2011}', '\u{2212}'] { assert_eq!(rejoin(&format!("par{dash}\r\nam\u{E8}tres")), format!("par{dash}\r\nam\u{E8}tres param\u{E8}tres")); }
        assert_eq!(rejoin("x \u{2212}\ny"), "x \u{2212}\ny");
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
        let read = |max, parts: [&str; 2]| {
            let limits = ExtractLimits { max_text_bytes: max, ..Default::default() };
            let mut pager = Pager::new(&limits, DocMeta::default());
            for p in parts { pager.section(p.into(), true); }
            pager.finish()
        };
        let out = read(3, ["aaé", "b"]);
        assert_eq!((out.pages[0].text.as_str(), out.pages.len(), out.page_count), ("aa", 1, 2));
        assert!(out.meta.note.is_some());
        assert!(read(4, ["aaé", ""]).meta.note.is_none());
    }
    #[test]
    fn un_titre_tombe_sur_sa_page() {
        let limits = ExtractLimits { page_split_chars: 10, ..Default::default() };
        let text = "# Un\naaaa\n# Deux\nbb\n";
        let marks = [Heading { offset: 0, level: 1, title: "Un".into() }, Heading { offset: text.find("# Deux").unwrap(), level: 1, title: " Deux\n".into() }];
        let out = from_text(text.into(), &marks, DocMeta::default(), &limits);
        let found: Vec<_> = out.meta.chapters.iter().map(|c| (c.page, c.title.as_str())).collect();
        assert_eq!(found, [(1, "Un"), (2, "Deux")]);
        assert!(out.pages[1].text.starts_with("# Deux"));
    }
}
