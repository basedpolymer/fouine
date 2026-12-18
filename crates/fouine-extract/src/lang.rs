//! La langue dominante d'un document : cld2 (Compact Language Detector 2), et whatlang quand cld2 ne
//! dit rien. Choisis par une mesure (`docs/rust.md`) : lingua n'était qu'un peu plus juste, pour
//! deux cents fois plus de temps et dix fois plus de mémoire.
use fouine_core::PageText;
use whatlang::Lang;

const SAMPLE: usize = 4_000;
const SLICES: usize = 3;
/// En dessous, même cld2 se trompe plus d'une fois sur trois.
const MIN_CHARS: usize = 20;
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
    let mut votes: Vec<(&'static str, usize)> = Vec::new();
    for lang in sample(pages).iter().filter_map(|s| hypothesis(s)) {
        match votes.iter_mut().find(|v| v.0 == lang) { Some(v) => v.1 += 1, None => votes.push((lang, 1)) }
    }
    let best = votes.iter().map(|v| v.1).max().unwrap_or(0);
    let mut winners = votes.iter().filter(|v| v.1 == best);
    match (winners.next(), winners.next()) { (Some(v), None) => v.0.into(), _ => "und".into() }
}

/// Les tranches qui votent. Des pages en deux ou trois groupes séparés (le rattrapage n'en lit
/// que trois régions) : une tranche au milieu de chaque groupe. Sinon, sur le texte entier : tout
/// s'il est court, son milieu s'il est moyen, trois tranches s'il est long.
fn sample(pages: &[PageText]) -> Vec<String> {
    let mut pages: Vec<&PageText> = pages.iter().collect();
    pages.sort_by_key(|p| p.page);
    let mut groups: Vec<Vec<&str>> = Vec::new();
    for (i, p) in pages.iter().enumerate() {
        match groups.last_mut() { Some(g) if pages[i - 1].page + 1 == p.page => g.push(&p.text), _ => groups.push(vec![&p.text]) }
    }
    let mut texts: Vec<String> = groups.iter().map(|g| g.join("\n")).collect();
    let Some(first) = texts.first_mut() else { return vec![] };
    *first = without_mail_headers(first);
    let lengths: Vec<usize> = texts.iter().map(|t| t.chars().count()).collect();
    if (2..=SLICES).contains(&texts.len()) {
        return texts.iter().zip(&lengths).map(|(t, n)| {
            let want = (*n).min(SAMPLE / SLICES);
            window(std::slice::from_ref(t), &[*n], (n - want) / 2, want, *n)
        }).filter(|s| !s.is_empty()).collect();
    }
    // Le « \n » entre deux groupes compte dans les décalages.
    let total = lengths.iter().sum::<usize>() + lengths.len().saturating_sub(1);
    if total <= SAMPLE { return Some(window(&texts, &lengths, 0, total, total)).filter(|s| !s.is_empty()).into_iter().collect() }
    if total <= SLICES * SAMPLE { return vec![window(&texts, &lengths, (total - SAMPLE) / 2, SAMPLE, total)] }
    let want = SAMPLE / SLICES;
    [0.10, 0.50, 0.90].iter().map(|r| window(&texts, &lengths, ((total as f64 * r) as usize).min(total - want), want, total))
        .filter(|s| !s.is_empty()).collect()
}

/// `want` caractères à partir du décalage `start`, sans traverser d'autres pages que celles
/// concernées, et sans les mots coupés aux bords.
fn window(texts: &[String], lengths: &[usize], start: usize, want: usize, total: usize) -> String {
    if want == 0 { return String::new() }
    let end = total.min(start + want);
    let (mut out, mut cursor) = (String::new(), 0);
    for (text, count) in texts.iter().zip(lengths) {
        let page = cursor;
        cursor += count + 1;
        if page + count <= start { continue }
        if page >= end { break }
        let (from, to) = (start.saturating_sub(page), (*count).min(end - page));
        if from >= to { continue }
        if !out.is_empty() { out.push('\n'); }
        out.extend(text.chars().skip(from).take(to - from));
    }
    let mut slice = out.as_str();
    if start > 0 && let Some(n) = slice.find(char::is_whitespace) { slice = &slice[n..]; }
    if end < total && let Some(n) = slice.rfind(char::is_whitespace) { slice = &slice[..n]; }
    slice.trim().into()
}

fn hypothesis(sample: &str) -> Option<&'static str> {
    let sample: String = sample.chars().take(SAMPLE).collect();
    let sample = sample.trim();
    if sample.chars().count() < MIN_CHARS { return None; }
    detected(sample).or_else(|| guessed(sample))
}

/// cld2 se tait plutôt que de deviner ; ses vieux codes sont ramenés à ISO 639-1.
fn detected(sample: &str) -> Option<&'static str> {
    let code = cld2::detect_language(sample, cld2::Format::Text).0?.0;
    match code { "iw" => Some("he"), "jw" => Some("jv"), "no" => Some("nb"), "zh-Hant" => Some("zh"), c if c.len() == 2 => Some(c), _ => None }
}

fn guessed(sample: &str) -> Option<&'static str> {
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
    fn les_textes_courts_ont_une_langue() {
        // Une note de quelques mots : whatlang, sous 40 caractères, ne disait rien.
        assert_eq!(detect_language(&pages(&["Rendez-vous chez le dentiste jeudi.".into()])), "fr");
        assert_eq!(detect_language(&pages(&["Pick up the parcel at the post office.".into()])), "en");
        assert_eq!(detect_language(&pages(&["Der Zug fährt um acht Uhr ab.".into()])), "de");
        // Les codes anciens de cld2 : hébreu, chinois traditionnel.
        assert_eq!(detect_language(&pages(&["השמש זורחת היום מעל העיר הגדולה והים הכחול".into()])), "he");
        assert_eq!(detect_language(&pages(&["這是一個關於圖書館歷史的長篇文章，講述了古代學者如何保存書籍。".into()])), "zh");
    }
    #[test]
    fn les_en_tetes_ne_votent_pas() {
        let mail = format!("From: John Smith\nSubject: Weekly meeting about the house\nMessage-ID: abc\n\n{FR}");
        assert_eq!(detect_language(&pages(&[mail])), "fr");
    }
    #[test]
    fn trois_groupes_trois_tranches() {
        let at = |page, t: &str| PageText { page, text: t.repeat(30), source: PageSource::Native };
        assert_eq!(detect_language(&[at(9, FR), at(10, FR), at(50, EN), at(90, FR)]), "fr");
        // Deux groupes qui se contredisent : ni l'un ni l'autre, et jamais une troisième langue.
        assert_eq!(detect_language(&[at(9, FR), at(50, EN)]), "und");
        assert_eq!(sample(&[at(1, FR), at(7, EN)]).iter().map(|s| s.chars().count() <= SAMPLE / SLICES).collect::<Vec<_>>(), [true, true]);
    }
    #[test]
    fn chaque_langue_a_son_code() { for l in whatlang::Lang::all() { assert!(iso639_1(*l).is_some(), "{l:?}"); } }
}
