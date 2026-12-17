//! La langue dominante d'un document.
use fouine_core::PageText;
use whatlang::Lang;

const SAMPLE: usize = 4_000;
const MIN_CHARS: usize = 40;
const MIN_CONFIDENCE: f64 = 0.5;
const COMMON: [Lang; 7] = [Lang::Fra, Lang::Eng, Lang::Deu, Lang::Spa, Lang::Ita, Lang::Por, Lang::Nld];
/// Lignes de tête où l'on cherche des en-têtes de courriel.
const HEADER_LINES: usize = 40;

/// Code ISO 639-1, ou `und` quand rien ne tranche.
///
/// Trois tranches (10 %, 50 %, 90 %) votent : le début d'un document est souvent une licence,
/// une page de garde ou un en-tête, dans une autre langue que le texte. Une égalité ne
/// tranche rien.
pub fn detect_language(pages: &[PageText]) -> String {
    let mut pages: Vec<&PageText> = pages.iter().collect();
    pages.sort_by_key(|p| p.page);
    let Some(first) = pages.first() else { return "und".into() };
    let head = without_mail_headers(&first.text);
    let texts: Vec<&str> = std::iter::once(head.as_str()).chain(pages[1..].iter().map(|p| p.text.as_str())).collect();
    let lengths: Vec<usize> = texts.iter().map(|t| t.chars().count() + 1).collect();
    let total: usize = lengths.iter().sum();
    let (starts, want) = if total <= SAMPLE { (vec![0], total) }
        else if total <= 3 * SAMPLE { (vec![(total - SAMPLE) / 2], SAMPLE) }
        else { ([1, 5, 9].map(|t| (total * t / 10).min(total - SAMPLE / 3)).to_vec(), SAMPLE / 3) };
    let mut votes: Vec<(&'static str, usize)> = Vec::new();
    for lang in starts.into_iter().filter_map(|s| hypothesis(&window(&texts, &lengths, s, want, total))) {
        match votes.iter_mut().find(|v| v.0 == lang) { Some(v) => v.1 += 1, None => votes.push((lang, 1)) }
    }
    let best = votes.iter().map(|v| v.1).max().unwrap_or(0);
    let mut winners = votes.iter().filter(|v| v.1 == best);
    match (winners.next(), winners.next()) { (Some(v), None) => v.0.into(), _ => "und".into() }
}

/// `want` caractères à partir de `start`, sans les mots coupés aux bords.
fn window(texts: &[&str], lengths: &[usize], start: usize, want: usize, total: usize) -> String {
    let (mut out, mut cursor, end) = (String::new(), 0, start + want);
    for (text, len) in texts.iter().zip(lengths) {
        if cursor >= end { break; }
        if cursor + len > start {
            out.extend(text.chars().skip(start.saturating_sub(cursor)).take(end - cursor.max(start)));
            out.push('\n');
        }
        cursor += len;
    }
    let mut slice = out.as_str();
    if start > 0 { slice = slice.split_once(char::is_whitespace).map_or(slice, |(_, r)| r); }
    if end < total { slice = slice.trim_end().rsplit_once(char::is_whitespace).map_or(slice, |(l, _)| l); }
    slice.trim().into()
}

fn hypothesis(sample: &str) -> Option<&'static str> {
    if sample.chars().filter(|c| c.is_alphabetic()).count() < MIN_CHARS { return None; }
    let info = whatlang::detect(sample)?;
    // Un texte court hésite entre des langues voisines ; il suffit souvent d'écarter les plus rares.
    if info.confidence() < MIN_CONFIDENCE {
        let again = whatlang::Detector::with_allowlist(COMMON.to_vec()).detect(sample)?;
        if again.lang() != info.lang() || again.confidence() < MIN_CONFIDENCE { return None; }
    }
    iso639_1(info.lang())
}

/// `From:`, `Subject:`, `Message-ID:` ne sont la langue de personne.
fn without_mail_headers(text: &str) -> String {
    let header = |line: &str| line.split_once(": ").is_some_and(|(name, _)| {
        (2..=31).contains(&name.len()) && name.starts_with(|c: char| c.is_ascii_alphabetic())
            && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    });
    let kept: Vec<&str> = text.split('\n').enumerate().filter(|(i, l)| *i >= HEADER_LINES || !header(l)).map(|(_, l)| l).collect();
    if kept.is_empty() { text.into() } else { kept.join("\n") }
}

fn iso639_1(lang: whatlang::Lang) -> Option<&'static str> {
    const CODES: &str = "epo:eo eng:en rus:ru cmn:zh spa:es por:pt ita:it ben:bn fra:fr deu:de ukr:uk kat:ka ara:ar hin:hi jpn:ja heb:he \
        yid:yi pol:pl amh:am jav:jv kor:ko nob:nb dan:da swe:sv fin:fi tur:tr nld:nl hun:hu ces:cs ell:el bul:bg bel:be mar:mr kan:kn ron:ro \
        slv:sl hrv:hr srp:sr mkd:mk lit:lt lav:lv est:et tam:ta vie:vi urd:ur tha:th guj:gu uzb:uz pan:pa aze:az ind:id tel:te pes:fa mal:ml \
        ori:or mya:my nep:ne sin:si khm:km tuk:tk aka:ak zul:zu sna:sn afr:af lat:la slk:sk cat:ca tgl:tl hye:hy cym:cy";
    let code = lang.code();
    CODES.split_whitespace().find_map(|pair| pair.strip_prefix(code)?.strip_prefix(':'))
}

#[cfg(test)]
mod tests {
    use super::*;
    use fouine_core::PageSource;
    const FR: &str = "La cinétique chimique étudie la vitesse des réactions et les facteurs qui la modifient, comme la température ou la présence d'un catalyseur. ";
    const EN: &str = "This licence applies to the whole work and to every copy that you may distribute, whether or not it has been modified by someone else. ";
    fn pages(texts: &[String]) -> Vec<PageText> {
        texts.iter().enumerate().map(|(i, t)| PageText { page: i as u32 + 1, text: t.clone(), source: PageSource::Native }).collect()
    }
    #[test]
    fn la_licence_de_tete_ne_decide_pas() {
        assert_eq!(detect_language(&pages(&[EN.repeat(20), FR.repeat(60), FR.repeat(60)])), "fr");
        assert_eq!(detect_language(&pages(&[EN.into()])), "en");
    }
    #[test]
    fn rien_ne_tranche() {
        assert_eq!(detect_language(&[]), "und");
        assert_eq!(detect_language(&pages(&["Merci.".into()])), "und");
        assert_eq!(detect_language(&pages(&["12 34 56 78 ".repeat(40)])), "und");
    }
    #[test]
    fn les_en_tetes_ne_votent_pas() {
        let mail = format!("From: John Smith\nSubject: Weekly meeting about the house\nMessage-ID: abc\n\n{FR}");
        assert_eq!(detect_language(&pages(&[mail])), "fr");
    }
    #[test]
    fn chaque_langue_a_son_code() { for l in whatlang::Lang::all() { assert!(iso639_1(*l).is_some(), "{l:?}"); } }
}
