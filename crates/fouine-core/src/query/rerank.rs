//! La relecture : les meilleures pages selon bm25 sont relues, et reclassées d'après leur texte.
//!
//! bm25 compte des mots. Il ne voit ni qu'ils se suivent, ni qu'ils font le titre du paragraphe ou
//! du chapitre, ni que la page est une bibliographie, un sommaire ou une liste d'exercices, ni
//! qu'elle répète celle du dessus. Une page se juge ici sur tout cela, avec les mots de chaque
//! langue ; son score est une part du score parfait, donc comparable d'une langue à l'autre.
//!
//! Réglé sur 2 300 jugements de pertinence (85 questions, `Tools/ranking`) : nDCG@10 de 0,48 à 0,75.
//! Chaque indice gardé fait perdre à la mesure quand on l'ôte ; ne pas y toucher sans la refaire.
use super::{bilingual, morphology, parser};
use crate::store::chapter_path;
use crate::{Chapter, Result, Store, schema, text};
use rusqlite::Connection;
use std::collections::{BinaryHeap, HashMap, HashSet};
use std::sync::LazyLock;

/// Pages relues, par langue.
pub(super) const DEPTH: usize = 200;
/// Au-delà de ce rang, une page en double ne se cherche plus : personne ne la voit.
const ARRANGED: usize = 100;
/// Lecteurs en parallèle, et pages qui en valent un de plus.
const READERS: usize = 6;
const PAGES_PER_READER: usize = 40;

const K1: f64 = 0.9;
const B: f64 = 0.4;
/// Un mot présent partout compte encore un peu.
const LEAST_IDF: f64 = 0.3;
/// Exigence : la part des mots présents, à cette puissance.
const COVERAGE: f64 = 0.7;
/// Un mot que porte le nom du fichier vaut presque une occurrence : « Atkins » n'est pas écrit à chaque page.
const NAMED: f64 = 0.8;
const PROXIMITY: f64 = 0.35;
/// Une ligne courte faite des mots cherchés : un titre, une légende, une définition.
const HEADING: f64 = 0.6;
/// Le chapitre qui contient la page, et celui qui s'y ouvre.
const CHAPTER: f64 = 0.3;
const PARENT_CHAPTER: f64 = 0.6;
const CHAPTER_START: f64 = 0.25;
/// Le sujet vient tôt dans la page.
const EARLY: f64 = 0.3;
const NAME: f64 = 0.25;
/// Un document dont beaucoup de pages répondent en traite.
const DENSITY: f64 = 0.1;
/// Quatre mots de suite en commun, pour six sur dix de la plus courte des deux pages : la même page.
const SAME_PAGE: f64 = 0.6;
const COPY: f64 = 0.5;
const HEADING_CHARS: std::ops::Range<usize> = 3..90;

/// Une écriture cherchée, en mots repliés ; `prefix` : le dernier n'en est que le début.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Form { words: Vec<String>, prefix: bool }

impl Form {
    fn new(s: &str, prefix: bool) -> Self { Self { words: text::words(&text::fold(s)).map(str::to_owned).collect(), prefix } }
}

/// Ce qui est cherché, un groupe d'écritures par terme.
pub(super) type Terms = Vec<Vec<Form>>;

pub(super) fn terms_of(groups: &[Vec<String>]) -> Terms {
    groups.iter().map(|g| g.iter().map(|f| Form::new(f, false)).filter(|f| !f.words.is_empty()).collect::<Vec<_>>())
        .filter(|g| !g.is_empty()).collect()
}

/// Les termes d'une expression écrite par le parseur ; `None` pour une expression FTS5 libre, dont on
/// ne sait pas ce qu'elle exige.
pub(super) fn terms_of_expression(fts: &str, morphology: bool) -> Option<Terms> {
    let bare = morphology::bare_words(fts);
    let (mut out, mut rest) = (Terms::new(), fts.trim());
    while !rest.is_empty() {
        let after = if let Some(body) = rest.strip_prefix('"') {
            let end = body.find('"')?;
            let tail = &body[end + 1..];
            let prefix = tail.starts_with('*');
            out.push(vec![Form::new(&body[..end], prefix)]);
            tail.strip_prefix('*').unwrap_or(tail)
        } else if let Some(body) = rest.strip_prefix("NEAR(") {
            let end = body.find(')')?;
            let words = body[..end].rsplit_once(',').map_or(&body[..end], |(w, _)| w);
            out.extend(words.split_whitespace().map(|w| vec![Form::new(w.trim_matches('"'), false)]));
            &body[end + 1..]
        } else {
            let end = rest.find(' ').unwrap_or(rest.len());
            let word = &rest[..end];
            let stem = word.strip_suffix('*').unwrap_or(word);
            if stem.is_empty() || !stem.chars().all(|c| c.is_alphanumeric() || c == '_' || unicode_normalization::char::is_combining_mark(c)) { return None }
            out.push(if stem.len() < word.len() { vec![Form::new(stem, true)] }
                     else if morphology { morphology::forms_among(stem, &bare).iter().map(|f| Form::new(f, false)).collect() }
                     else { vec![Form::new(stem, false)] });
            &rest[end..]
        };
        rest = match after.trim_start() { "" => "", tail => tail.strip_prefix("AND ")?.trim_start() };
    }
    out.retain(|forms| forms.iter().all(|f| !f.words.is_empty()));
    (!out.is_empty()).then_some(out)
}

/// La question dans une langue. `loose` : les mêmes termes avec leurs orthographes proches, pour les
/// pages que la tolérance a trouvées. `per_doc` : pages trouvées par document.
pub(super) struct Side { pub terms: Terms, pub loose: Option<Terms>, pub idf: Vec<f64>, pub per_doc: HashMap<i64, usize> }

/// Une page à relire. `fz` : sa distance aux mots tapés.
#[derive(Clone, Copy)]
pub(super) struct Candidate { pub rowid: i64, pub fz: u32 }

/// Repère les termes dans une suite de mots repliés.
struct Matcher<'a> { /// Les premiers octets possibles : la plupart des mots d'une page s'écartent là.
    starts: [bool; 256], exact: HashMap<&'a str, Vec<(usize, &'a Form)>>, prefixes: Vec<(usize, &'a Form)>, idf: &'a [f64], weight: f64 }

/// Une occurrence : le terme, son premier mot, le mot qui suit le dernier.
#[derive(Clone, Copy)]
struct Occurrence { term: usize, from: usize, to: usize }

impl<'a> Matcher<'a> {
    fn new(terms: &'a Terms, idf: &'a [f64]) -> Self {
        let (mut exact, mut prefixes) = (HashMap::<&str, Vec<_>>::new(), Vec::new());
        for (i, forms) in terms.iter().enumerate() {
            for f in forms {
                if f.prefix && f.words.len() == 1 { prefixes.push((i, f)); } else { exact.entry(&f.words[0]).or_default().push((i, f)); }
            }
        }
        let mut starts = [false; 256];
        for f in terms.iter().flatten() { if let Some(b) = f.words[0].bytes().next() { starts[usize::from(b)] = true; } }
        Self { starts, exact, prefixes, idf, weight: idf.iter().sum() }
    }

    fn occurrences(&self, tokens: &[&str]) -> Vec<Occurrence> {
        let mut out: Vec<Occurrence> = Vec::new();
        for (i, t) in tokens.iter().enumerate() {
            if !self.starts[usize::from(t.as_bytes()[0])] { continue }
            let first = out.len();
            let listed = self.exact.get(t).into_iter().flatten().filter(|(_, f)| {
                let (last, head) = f.words.split_last().unwrap();
                tokens.get(i..i + f.words.len()).is_some_and(|w| w[..head.len()].iter().eq(head)
                    && if f.prefix { w[head.len()].starts_with(&**last) } else { w[head.len()] == last })
            });
            for &(term, f) in listed.chain(self.prefixes.iter().filter(|(_, f)| t.starts_with(&*f.words[0]))) {
                let o = Occurrence { term, from: i, to: i + f.words.len() };
                if !out[first..].iter().any(|x| (x.term, x.to) == (o.term, o.to)) { out.push(o); }
            }
        }
        out
    }

    /// (part des termes que portent ces mots, part de ces mots que font les termes).
    fn carried(&self, tokens: &[&str], first: usize, found: &[Occurrence]) -> Carried {
        if found.is_empty() { return Carried::default() }
        let (mut seen, mut covered) = (vec![false; self.idf.len()], vec![false; tokens.len()]);
        for o in found {
            seen[o.term] = true;
            covered[o.from - first..o.to - first].fill(true);
        }
        let share = seen.iter().zip(self.idf).filter(|(s, _)| **s).map(|(_, i)| i).sum::<f64>() / self.weight;
        let ours = covered.iter().filter(|c| **c).count();
        let others = tokens.iter().zip(&covered).filter(|(t, c)| !**c && !bilingual::is_small(t) && !t.chars().all(|c| c.is_ascii_digit())).count();
        Carried { share, purity: ours as f64 / (ours + others) as f64 }
    }

    fn title(&self, title: &str) -> Carried {
        let folded = text::fold(title);
        let tokens: Vec<&str> = text::words(&folded).collect();
        self.carried(&tokens, 0, &self.occurrences(&tokens))
    }
}

#[derive(Clone, Copy, Default)]
struct Carried { share: f64, purity: f64 }
/// « Régulateur PID » vaut plus que « Régulateur », et que « Choix d'un régulateur PID pour un four ».
impl Carried { fn worth(self) -> f64 { self.share * self.share * self.purity } }

/// Ce que dit un document de lui-même, pour une langue.
struct Named { carries: Vec<bool>, worth: f64 }

struct Doc { name: String, title: String, chapters: Vec<Chapter> }

/// Le nom du fichier, sans dossier ni extension.
fn file_name(rel_path: &str) -> &str { schema::strip_extension(rel_path.rsplit('/').next().unwrap_or(rel_path)) }

fn read_doc(c: &Connection, id: i64) -> Result<Doc> {
    let (path, title): (String, Option<String>) = c.prepare_cached("SELECT d.rel_path, i.title FROM docs d LEFT JOIN doc_info i ON i.doc_id = d.id WHERE d.id = ?")?
        .query_row([id], |r| Ok((r.get(0)?, r.get(1)?)))?;
    let chapters = c.prepare_cached("SELECT page, level, title FROM chapters WHERE doc_id = ? ORDER BY seq")?
        .query_map([id], |r| Ok(Chapter { page: r.get(0)?, level: r.get(1)?, title: r.get(2)? }))?.collect::<Result<_, _>>()?;
    Ok(Doc { name: file_name(&path).to_owned(), title: title.unwrap_or_default(), chapters })
}

/// Une page relue : son score, et de quoi reconnaître sa copie.
struct Read { rowid: i64, score: f64, shingles: Vec<u64> }

/// Les pages relues, la meilleure d'abord, avec leur score (plus grand, meilleur). `diversify` :
/// les pages d'un document au-delà de la troisième reculent.
pub(super) fn rerank(db: &Store, c: &Connection, sides: &[Side], mut pages: Vec<Candidate>, diversify: bool) -> Result<Vec<(i64, f64)>> {
    if pages.is_empty() { return Ok(vec![]) }
    let average = crate::store::bm25::averages(c)?.1;
    pages.sort_unstable_by_key(|p| p.rowid);
    let share = pages.len().div_ceil(pages.len().div_ceil(PAGES_PER_READER).min(READERS));
    let mut parts = pages.chunks(share);
    let first = parts.next().unwrap_or_default();
    let read = std::thread::scope(|s| {
        let others: Vec<_> = parts.map(|part| s.spawn(move || db.read(|c| read_pages(c, sides, part, average)))).collect();
        let mut out = read_pages(c, sides, first, average)?;
        for h in others { out.extend(h.join().unwrap_or_else(|e| std::panic::resume_unwind(e))?); }
        Ok::<_, crate::FouineError>(out)
    })?;
    Ok(arrange(&read, diversify))
}

/// `pages` : par rowid croissant, donc document par document.
fn read_pages(c: &Connection, sides: &[Side], pages: &[Candidate], average: f64) -> Result<Vec<Read>> {
    let ids = pages.iter().map(|p| p.rowid.to_string()).collect::<Vec<_>>().join(",");
    let mut st = c.prepare(&format!("SELECT rowid, body FROM page_fts WHERE rowid IN ({ids})"))?;
    let bodies: HashMap<i64, String> = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
    let strict: Vec<Matcher> = sides.iter().map(|s| Matcher::new(&s.terms, &s.idf)).collect();
    let loose: Vec<Matcher> = sides.iter().map(|s| Matcher::new(s.loose.as_ref().unwrap_or(&s.terms), &s.idf)).collect();
    let mut out = Vec::with_capacity(pages.len());
    for pages in pages.chunk_by(|a, b| a.rowid / schema::PAGES_PER_DOC == b.rowid / schema::PAGES_PER_DOC) {
        let id = pages[0].rowid / schema::PAGES_PER_DOC;
        let doc = read_doc(c, id)?;
        let named: Vec<Named> = strict.iter().map(|m| {
            let folded = text::fold(&doc.name);
            let tokens: Vec<&str> = text::words(&folded).collect();
            let found = m.occurrences(&tokens);
            let mut carries = vec![false; m.idf.len()];
            for o in &found { carries[o.term] = true; }
            Named { carries, worth: m.carried(&tokens, 0, &found).share.max(m.title(&doc.title).share) }
        }).collect();
        // Un titre de chapitre sert à toutes ses pages.
        let mut titles: Vec<HashMap<*const Chapter, f64>> = vec![HashMap::new(); sides.len()];
        for p in pages {
            let Some(body) = bodies.get(&p.rowid) else { continue };
            let folded = text::fold(body);
            let page = Page::cut(&folded);
            let number = (p.rowid % schema::PAGES_PER_DOC) as u32;
            let path = chapter_path(&doc.chapters, number);
            let mut best = 0f64;
            for (i, m) in if p.fz > 0 { &loose } else { &strict }.iter().enumerate() {
                let mut worth = |ch: &Chapter| *titles[i].entry(std::ptr::from_ref(ch)).or_insert_with(|| strict[i].title(&ch.title).worth());
                let above = path.iter().rev().take(4).enumerate().map(|(k, ch)| worth(ch) * if k == 0 { 1.0 } else { PARENT_CHAPTER }).fold(0.0, f64::max);
                let opens = doc.chapters.iter().filter(|ch| ch.page == number).map(&mut worth).fold(0.0, f64::max);
                let dense = (sides[i].per_doc.get(&id).copied().unwrap_or(0) as f64).ln_1p() / 200f64.ln();
                best = best.max(page.score(m, &named[i], average, above, opens) * (1.0 + DENSITY * dense));
            }
            out.push(Read { rowid: p.rowid, score: best * quality(body, &page.tokens) / f64::from(1 + p.fz), shingles: page.shingles() });
        }
    }
    Ok(out)
}

/// Les mots repliés d'une page, et où commencent ses lignes.
struct Page<'a> { tokens: Vec<&'a str>, headings: Vec<std::ops::Range<usize>> }

impl<'a> Page<'a> {
    fn cut(folded: &'a str) -> Self {
        let (mut tokens, mut headings) = (Vec::with_capacity(folded.len() / 6), Vec::new());
        for line in folded.split('\n') {
            let from = tokens.len();
            tokens.extend(text::words(line));
            // Quatre octets par caractère au plus : une ligne trop longue ne se compte pas.
            let line = line.trim();
            if tokens.len() > from && line.len() < 4 * HEADING_CHARS.end && HEADING_CHARS.contains(&line.chars().count()) { headings.push(from..tokens.len()); }
        }
        Self { tokens, headings }
    }

    /// `above` : ce que valent les titres des chapitres où est la page ; `opens`, ceux qui s'y ouvrent.
    fn score(&self, m: &Matcher, named: &Named, average: f64, above: f64, opens: f64) -> f64 {
        let found = m.occurrences(&self.tokens);
        let n = m.idf.len();
        let mut counts = vec![0u32; n];
        for o in &found { counts[o.term] += 1; }
        let length = K1 * (1.0 - B + B * self.tokens.len() as f64 / average);
        // Un document nommé d'après toute la question ne dit pas laquelle de ses pages y répond.
        let by_name = n >= 2 && !named.carries.iter().all(|c| *c);
        let (mut score, mut covered) = (0.0, 0.0);
        for (i, idf) in m.idf.iter().enumerate() {
            let tf = f64::from(counts[i]).max(if by_name && named.carries[i] { NAMED } else { 0.0 });
            score += idf * tf / (tf + length);
            covered += idf * tf.min(1.0);
        }
        score = score / m.weight * (covered / m.weight).powf(COVERAGE);
        let present = counts.iter().filter(|c| **c > 0).count();
        let mut bonus = 1.0;
        if n >= 2 && present >= 2 {
            let span = narrowest(&found, n, present) as f64;
            bonus += PROXIMITY * (present as f64 / span).min(1.0).sqrt() * present as f64 / n as f64;
        }
        bonus += HEADING * self.best_heading(m, &found) + CHAPTER * above + CHAPTER_START * opens;
        let first = found.first().map_or(self.tokens.len(), |o| o.from) as f64;
        bonus += EARLY * (1.0 - (first / self.tokens.len().max(40) as f64).min(1.0));
        if n >= 2 { bonus += NAME * named.worth; }
        score * bonus
    }

    fn best_heading(&self, m: &Matcher, found: &[Occurrence]) -> f64 {
        let (mut best, mut at) = (0f64, 0);
        for line in &self.headings {
            while found.get(at).is_some_and(|o| o.from < line.start) { at += 1; }
            let to = at + found[at..].iter().take_while(|o| o.from < line.end).count();
            // « transition » en fin de ligne, « vitreuse » au début de la suivante : pas un titre.
            let within: Vec<Occurrence> = found[at..to].iter().filter(|o| o.to <= line.end).copied().collect();
            best = best.max(m.carried(&self.tokens[line.clone()], line.start, &within).worth());
            at = to;
        }
        best
    }

    /// Chaque suite de quatre mots, en empreinte, sans doublon.
    fn shingles(&self) -> Vec<u64> {
        let hash = |w: &[&str]| w.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, t| t.bytes().chain(*b" ").fold(h, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)));
        let mut out: Vec<u64> = if self.tokens.len() < 4 { vec![hash(&self.tokens)] } else { self.tokens.windows(4).map(hash).collect() };
        out.sort_unstable();
        out.dedup();
        out
    }
}

/// Le plus court passage, en mots, où se trouvent les `present` termes de la page.
fn narrowest(found: &[Occurrence], terms: usize, present: usize) -> usize {
    let (mut counts, mut have, mut left, mut best) = (vec![0u32; terms], 0, 0, usize::MAX);
    for (right, o) in found.iter().enumerate() {
        counts[o.term] += 1;
        have += usize::from(counts[o.term] == 1);
        while have == present {
            let end = found[left..=right].iter().map(|x| x.to).max().unwrap_or(o.to);
            best = best.min(end - found[left].from);
            let gone = &mut counts[found[left].term];
            *gone -= 1;
            have -= usize::from(*gone == 0);
            left += 1;
        }
    }
    best
}

/// Les petits mots les plus courants de quelques langues : une page suivie en est pleine, une liste,
/// un tableau ou un index n'en a guère.
const GLUE: &[&str] = &[
    "the", "of", "is", "are", "and", "to", "in", "that", "by", "with", "as", "for", "be", "this", "from", "on", "it", "which", "was", "we",
    "at", "can", "if", "an", "not", "or", "have", "has",
    "le", "la", "les", "des", "du", "de", "est", "sont", "et", "un", "une", "dans", "que", "qui", "pour", "par", "sur", "au", "se", "il",
    "ce", "avec", "plus", "ne", "pas", "cette", "ou",
    "der", "die", "und", "das", "von", "mit", "den", "ist", "el", "los", "las", "del", "por", "con", "una", "es", "di", "che", "della",
];
const EXERCISE: &[&str] = &[
    "exercice", "exercices", "exercise", "exercises", "problem", "problems", "probleme", "problemes", "calculate", "calculer", "calculez",
    "determiner", "determine", "testez", "qcm", "question", "questions", "corrige", "estimate", "sketch", "draw",
];

/// Ce que vaut une page quelle que soit la question, de 0 à 1 : pleine valeur pour un texte suivi,
/// moins pour une bibliographie, un sommaire, un index ou des énoncés d'exercices. `tokens` : ses mots
/// repliés.
fn quality(body: &str, tokens: &[&str]) -> f64 {
    let (mut lines, mut numbered) = (0f64, 0f64);
    for l in body.split('\n').map(str::trim).filter(|l| !l.is_empty()) {
        lines += 1.0;
        numbered += f64::from(u8::from(super::toc::ends_with_number(l)));
    }
    if lines == 0.0 || tokens.is_empty() { return 0.35 }
    static GLUED: LazyLock<Vec<u64>> = LazyLock::new(|| { let mut v: Vec<u64> = GLUE.iter().map(|w| packed(w)).collect(); v.sort_unstable(); v });
    let glued = &**GLUED;
    let (mut words, mut glue, mut exercises, mut references) = (0f64, 0f64, 0f64, initials(body) * 0.5);
    for w in body.split_ascii_whitespace() {
        words += 1.0;
        if w.len() <= 5 && glued.binary_search(&packed(w)).is_ok() { glue += 1.0; }
    }
    for t in tokens {
        if t.len() >= 3 && EXERCISE.contains(t) { exercises += 1.0; }
        if is_year(t) { references += 1.0; }
    }
    let prose = ((glue / words - 0.04) / 0.24).clamp(0.0, 1.0);
    let cited = ((references / words - 0.03) * 7.0).clamp(0.0, 0.6);
    let leaders = (body.matches("....").count() + body.matches(". . . ").count()) as f64 / lines;
    let listed = ((numbered / lines - 0.15) * 1.6).max(leaders * 1.2).max((page_numbers(body) / words - 0.08) * 4.0).clamp(0.0, 0.65);
    let asked = (exercises / words * 12.0 + body.matches('?').count() as f64 / lines * 0.8 - 0.1).clamp(0.0, 0.6);
    (0.35 + 0.65 * prose) * (1.0 - cited) * (1.0 - listed) * (1.0 - asked)
}

/// Un mot de huit octets au plus, sans casse, en un nombre.
fn packed(w: &str) -> u64 { w.bytes().fold(0, |n, b| n << 8 | u64::from(b.to_ascii_lowercase())) }

/// 1987, 2003a.
fn is_year(w: &str) -> bool {
    let b = w.as_bytes();
    (b.len() == 4 || (b.len() == 5 && b[4].is_ascii_lowercase())) && b[..4].iter().all(u8::is_ascii_digit) && matches!(&b[..2], b"18" | b"19" | b"20")
}

/// Les initiales d'un auteur : « J.-P. », « A.K. ».
fn initials(body: &str) -> f64 {
    let b = body.as_bytes();
    let n = (1..b.len()).filter(|&i| b[i] == b'.' && b[i - 1].is_ascii_uppercase() && (i == 1 || !b[i - 2].is_ascii_alphanumeric())).count();
    n as f64
}

/// Les nombres d'un index : « polymère, 12, 45–47 ».
fn page_numbers(body: &str) -> f64 {
    let b = body.as_bytes();
    let (mut n, mut i) = (0, 0);
    while i < b.len() {
        if !b[i].is_ascii_digit() { i += 1; continue }
        let from = i;
        while i < b.len() && b[i].is_ascii_digit() { i += 1; }
        let short = i - from <= 4;
        let mut end = i;
        let dash = if b[i..].starts_with("–".as_bytes()) { 3 } else { usize::from(b.get(i) == Some(&b'-')) };
        if dash > 0 {
            let to = i + dash + b[i + dash..].iter().take_while(|c| c.is_ascii_digit()).count();
            if to > i + dash { end = to; }
        }
        let opened = from > 0 && (b[from - 1] == b',' || b[from - 1].is_ascii_whitespace());
        if short && opened && b.get(end).is_none_or(|c| matches!(c, b',' | b';' | b'\n')) { n += 1; }
        i = end;
    }
    f64::from(n)
}

/// Une clé qui est déjà une empreinte.
#[derive(Default)]
struct Hashed(u64);
impl std::hash::Hasher for Hashed {
    fn finish(&self) -> u64 { self.0 }
    fn write(&mut self, bytes: &[u8]) { for b in bytes { self.0 = self.0.rotate_left(8) ^ u64::from(*b); } }
    fn write_u64(&mut self, n: u64) { self.0 = n; }
}

/// L'ordre final : la meilleure d'abord, une copie d'une page déjà placée et les pages d'un document
/// au-delà de la troisième perdant chacune la moitié de leur score.
fn arrange(read: &[Read], diversify: bool) -> Vec<(i64, f64)> {
    #[derive(PartialEq)]
    struct Next { score: f64, rowid: i64, at: usize, copy: bool }
    impl Eq for Next {}
    impl Ord for Next {
        fn cmp(&self, o: &Self) -> std::cmp::Ordering { self.score.total_cmp(&o.score).then(o.rowid.cmp(&self.rowid)) }
    }
    impl PartialOrd for Next { fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> { Some(self.cmp(o)) } }
    let mut queue: BinaryHeap<Next> = read.iter().enumerate().map(|(at, r)| Next { score: r.score, rowid: r.rowid, at, copy: false }).collect();
    let (mut out, mut placed) = (Vec::with_capacity(read.len()), HashMap::<i64, usize>::new());
    // Où est chaque suite de mots déjà placée.
    let (mut seen, mut sizes) = (HashMap::<u64, Vec<u32>, std::hash::BuildHasherDefault<Hashed>>::default(), Vec::new());
    while let Some(mut n) = queue.pop() {
        let r = &read[n.at];
        let doc = r.rowid / schema::PAGES_PER_DOC;
        if out.len() < ARRANGED && !n.copy && n.score > 0.0 {
            let mut common = vec![0u32; sizes.len()];
            for h in &r.shingles { for &p in seen.get(h).into_iter().flatten() { common[p as usize] += 1; } }
            n.copy = common.iter().zip(&sizes).any(|(&k, &size)| f64::from(k) > SAME_PAGE * r.shingles.len().min(size) as f64);
        }
        let crowded = diversify && placed.get(&doc).is_some_and(|n| *n >= schema::DIVERSITY_FULL_STRENGTH_PAGES);
        let score = r.score * if n.copy { COPY } else { 1.0 } * if crowded { schema::DIVERSITY_DEMOTION } else { 1.0 };
        // Elle a reculé : peut-être derrière la suivante.
        if score < n.score && queue.peek().is_some_and(|next| *next > Next { score, ..n }) { queue.push(Next { score, ..n }); continue }
        *placed.entry(doc).or_default() += 1;
        if out.len() < ARRANGED {
            for h in &r.shingles { seen.entry(*h).or_default().push(sizes.len() as u32); }
            sizes.push(r.shingles.len());
        }
        out.push((r.rowid, score));
    }
    out
}

/// L'IDF de chaque terme, d'après celui de chacune de ses écritures (dans l'ordre de `terms`).
/// `rows` : pages de l'index. Une page qui porte deux écritures compte deux fois : à peine plus.
pub(super) fn idf_of_terms(terms: &Terms, phrases: &[f64], rows: f64) -> Vec<f64> {
    let mut each = phrases.iter();
    terms.iter().map(|forms| {
        let holding: f64 = forms.iter().filter_map(|_| each.next()).map(|w| { let e = w.exp(); ((rows + 0.5 - 0.5 * e) / (1.0 + e)).max(0.0) }).sum();
        let n = holding.min(rows);
        ((rows - n + 0.5) / (n + 0.5)).ln().max(LEAST_IDF)
    }).collect()
}

/// `a OR b OR c` : toutes les écritures, pour en demander l'IDF d'un coup.
pub(super) fn any_form(terms: &Terms) -> String {
    terms.iter().flatten().map(|f| format!("{}{}", parser::quote(&f.words.join(" ")), if f.prefix { "*" } else { "" })).collect::<Vec<_>>().join(" OR ")
}

/// Les documents dont le nom porte ce mot, sauf s'il y en a trop pour que cela dise quelque chose.
pub(super) const NAMED_DOCS: i64 = 400;

pub(super) fn distinct(rows: impl Iterator<Item = Candidate>) -> Vec<Candidate> {
    let mut seen = HashSet::new();
    rows.filter(|c| seen.insert(c.rowid)).collect()
}
