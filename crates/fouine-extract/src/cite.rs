//! Ce qui identifie un document : DOI, ISBN, empreinte de son texte.
use fouine_core::{DocMeta, PageText};
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

/// Un article porte son DOI sur ses premières pages ; plus loin, ce sont ceux qu'il cite.
const DOI_PAGES: u32 = 3;
/// Le feuillet de titre d'un livre, ou sa quatrième de couverture.
const ISBN_HEAD: u32 = 12;
const ISBN_TAIL: u32 = 2;
/// En deçà, deux textes égaux ne disent pas le même document.
const MIN_LETTERS: usize = 400;

pub fn identify(meta: &mut DocMeta, pages: &[PageText], page_count: u32) {
    if meta.doi.is_none() { meta.doi = pages.iter().take_while(|p| p.page <= DOI_PAGES).find_map(|p| doi(&p.text)); }
    if meta.isbn.is_none() {
        meta.isbn = pages.iter().filter(|p| p.page <= ISBN_HEAD || p.page + ISBN_TAIL > page_count).find_map(|p| isbn_in(&p.text));
    }
}

/// Le premier DOI d'un texte, en minuscules et sans la ponctuation de la phrase.
pub fn doi(text: &str) -> Option<String> {
    text.match_indices("10.").find_map(|(at, _)| {
        if text[..at].chars().next_back().is_some_and(|c| c.is_alphanumeric() || c == '.') { return None; }
        let rest = &text[at..];
        let (prefix, suffix) = rest.split_once('/')?;
        if !(4..=9).contains(&(prefix.len() - 3)) || !prefix[3..].bytes().all(|b| b.is_ascii_digit()) { return None; }
        let end = suffix.find(|c: char| !(c.is_ascii_alphanumeric() || "-._;()/:<>[]".contains(c))).unwrap_or(suffix.len());
        let mut suffix = suffix[..end].trim_end_matches(['.', ',', ';', ':', '/', '-', '<', '[']);
        for (open, close) in [('(', ')'), ('[', ']'), ('<', '>')] {
            while suffix.ends_with(close) && suffix.matches(close).count() > suffix.matches(open).count() {
                suffix = suffix[..suffix.len() - 1].trim_end_matches(['.', ',', ';']);
            }
        }
        (suffix.len() >= 2 && suffix.len() < 200).then(|| format!("{prefix}/{suffix}").to_lowercase())
    })
}

/// Le premier ISBN ANNONCÉ : dix ou treize chiffres nus sont trop souvent autre chose.
fn isbn_in(text: &str) -> Option<String> {
    text.match_indices("ISBN").find_map(|(at, _)| {
        let mut rest = text[at + 4..].trim_start_matches(|c: char| c.is_whitespace() || "-:.°n".contains(c));
        // « ISBN-13: », « ISBN 10 : », « ISBN (papier) : ».
        for label in ["13", "10"] {
            if let Some(after) = rest.strip_prefix(label) && after.trim_start().starts_with([':', ')']) { rest = after; }
        }
        let start = rest.char_indices().take(30).find(|(_, c)| c.is_ascii_digit())?.0;
        let end = rest[start..].find(|c: char| !(c.is_ascii_digit() || matches!(c, '-' | ' ' | '\u{A0}' | '‐' | '‑' | '–' | 'X' | 'x'))).map_or(rest.len(), |n| start + n);
        isbn(&rest[start..end])
    })
}

/// Treize chiffres à la clé juste, depuis l'une ou l'autre écriture ; ce qui suit le numéro est ignoré.
pub fn isbn(raw: &str) -> Option<String> {
    let digits: Vec<u32> = raw.chars().filter_map(|c| if matches!(c, 'X' | 'x') { Some(10) } else { c.to_digit(10) }).collect();
    let key13 = |d: &[u32]| (10 - d.iter().enumerate().map(|(i, n)| n * (1 + 2 * (i as u32 % 2))).sum::<u32>() % 10) % 10;
    let text = |d: &[u32]| d.iter().map(|n| char::from_digit(*n, 10)).collect::<Option<String>>();
    if let Some(d) = digits.get(..13) && matches!(d[..3], [9, 7, 8 | 9]) && key13(&d[..12]) == d[12] { return text(d); }
    let d = digits.get(..10)?;
    if d[..9].contains(&10) || !d.iter().enumerate().map(|(i, n)| n * (10 - i as u32)).sum::<u32>().is_multiple_of(11) || d.iter().all(|n| n == &d[0]) { return None; }
    let mut out = vec![9, 7, 8];
    out.extend(&d[..9]);
    out.push(key13(&out));
    text(&out)
}

/// FNV-1a sur 128 bits des lettres et des chiffres, sans casse, accents ni blancs : stable d'une version à
/// l'autre, ce que les tables de hachage de Rust ne promettent pas.
pub fn fingerprint(pages: &[PageText]) -> Option<String> {
    let (mut hash, mut count) = (0x6c62_272e_07bb_0142_62b8_2175_6295_c58d_u128, 0usize);
    let mut add = |c: char| {
        let mut bytes = [0; 4];
        for b in c.encode_utf8(&mut bytes).bytes() { hash = (hash ^ u128::from(b)).wrapping_mul(0x0100_0000_0000_0000_0000_013b); }
        count += 1;
    };
    for page in pages {
        for word in page.text.split(|c: char| !c.is_alphanumeric() && !is_combining_mark(c)) {
            if word.is_ascii() { word.chars().for_each(|c| add(c.to_ascii_lowercase())); }
            else { word.nfd().filter(|c| !is_combining_mark(*c)).flat_map(char::to_lowercase).for_each(&mut add); }
        }
    }
    (count >= MIN_LETTERS).then(|| format!("{hash:032x}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn doi_dans_une_phrase() {
        for (text, want) in [
            ("https://doi.org/10.1021/JA00001A001.", Some("10.1021/ja00001a001")),
            ("(doi:10.1016/S0040-4039(00)71234-5), 1998", Some("10.1016/s0040-4039(00)71234-5")),
            ("voir 10.1000/182) ensuite", Some("10.1000/182")),
            ("version 10.2/3, 110.1000/182, 10.12345678901/x", None), ("10.1000/", None), ("10.", None),
        ] { assert_eq!(doi(text).as_deref(), want, "{text}"); }
    }
    #[test]
    fn isbn_a_la_cle_juste() {
        let found = |t: &str| isbn_in(t);
        for text in ["ISBN 978-0-306-40615-7", "ISBN-13: 9780306406157 (papier)", "ISBN 0-306-40615-2", "ISBN-10: 0306406152", "ISBN : 978 0 306 40615 7 2005", "ISBN (eBook) 978‑0‑306‑40615‑7"] {
            assert_eq!(found(text).as_deref(), Some("9780306406157"), "{text}");
        }
        assert_eq!(isbn("2-7654-1005-4").as_deref(), Some("9782765410058"));
        assert_eq!(isbn("0-8044-2957-X").as_deref(), Some("9780804429573"));
        for text in ["ISBN 978-0-306-40615-8", "ISBN 0000000000", "9780306406157", "ISBN", "ISBN é"] { assert_eq!(found(text), None, "{text}"); }
    }
    #[test]
    fn empreinte_du_texte_seul() {
        let page = |s: String| PageText { page: 1, text: s, source: fouine_core::PageSource::Native };
        let a = fingerprint(&[page("L'Été à la mer, 1998. ".repeat(40))]);
        let b = fingerprint(&[page("l ete\na LA mer 1998 ".repeat(20)), page("L’E\u{301}te\u{301} a la MER 1998 ".repeat(20))]);
        assert!(a.is_some());
        assert_eq!(a, b);
        assert_ne!(a, fingerprint(&[page("L'Été à la mer, 1999. ".repeat(40))]));
        assert_eq!(fingerprint(&[page("Merci.".into())]), None);
    }
}
