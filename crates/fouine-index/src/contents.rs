//! La table des matières d'un livre qui n'en déclare pas, retrouvée dans son texte.
//!
//! Le sommaire imprimé donne les titres et les numéros imprimés ; les pages du livre disent où ces
//! titres sont vraiment. Rien n'est cru sur parole : un titre compte s'il se retrouve seul sur sa
//! ligne à une page que le décalage de ses voisins confirme, et un sommaire dont trop peu de titres
//! se retrouvent ainsi ne donne rien. Pas de chapitres plutôt que des faux.
use fouine_core::store::Untitled;
use fouine_core::{Chapter, Result, Store, text};
use regex::Regex;
use std::cell::OnceCell;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::sync_channel;
use std::sync::LazyLock;

/// À augmenter quand la méthode change assez pour revoir les livres déjà cherchés.
const VERSION: u32 = 2;
/// Un document plus court se parcourt sans table des matières.
const LEAST_PAGES: u32 = 40;
/// Livres rangés en une transaction : rien ne s'écrit pendant qu'on cherche.
const BATCH: usize = 16;

/// Cherche la table des matières des documents qui n'en ont pas, dans le texte déjà rangé. `file` écrit
/// un lot : l'appelant y prend le verrou s'il ne le tient pas. Ce que l'arrêt laisse reste à faire.
/// Rend les documents vus et ceux qui ont gagné une table.
pub fn catch_up(store: &Store, threads: usize, stop: &(dyn Fn() -> bool + Sync), mut file: impl FnMut(&[(Untitled, Vec<Chapter>)]) -> Result<()>)
    -> Result<(usize, usize)> {
    let todo = store.without_contents(VERSION, LEAST_PAGES)?;
    if todo.is_empty() { return Ok((0, 0)) }
    let next = AtomicUsize::new(0);
    std::thread::scope(|s| {
        let (send, receive) = sync_channel(BATCH);
        for _ in 0..threads.clamp(1, todo.len()) {
            let (send, next, todo) = (send.clone(), &next, &todo);
            s.spawn(move || while !stop() && let Some(doc) = todo.get(next.fetch_add(1, Ordering::Relaxed)) {
                if send.send(search(store, doc).map(|c| (doc.clone(), c))).is_err() { return }
            });
        }
        drop(send);
        let (mut seen, mut won, mut batch) = (0, 0, vec![]);
        for found in receive {
            let found = found?;
            seen += 1;
            won += usize::from(!found.1.is_empty());
            batch.push(found);
            if batch.len() == BATCH { file(&std::mem::take(&mut batch))?; }
        }
        file(&batch)?;
        Ok((seen, won))
    })
}

fn search(store: &Store, doc: &Untitled) -> Result<Vec<Chapter>> {
    let pages = store.page_texts(doc.id, 1, usize::MAX >> 1)?;
    let labels = store.all_page_labels(doc.id)?.into_iter().map(|(page, label)| (label, page)).collect();
    // Un texte tordu ne doit coûter que sa table des matières.
    let found = std::panic::catch_unwind(|| rebuild(&pages, doc.pages, &labels)).ok().flatten();
    Ok(found.map(|c| c.chapters).unwrap_or_default())
}

/// Lettres communes au début d'un titre et d'une ligne, pour ne comparer que ce qui peut l'être.
const HEAD: usize = 5;
/// Lignes qu'un titre peut occuper.
const WRAP: usize = 4;
/// Pages d'un sommaire : au-delà, c'est un index ou un livre de tableaux.
const RUN: usize = 60;
const MAX_ENTRIES: usize = 5_000;
const MAX_TITLE: usize = 200;

macro_rules! pattern { ($name:ident, $re:expr) => { static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($re).expect("motif")); } }
pattern!(LEADERS, r"(?:[.·•…_‥\u{FFFD}]\s*|ï¿½){3,}[.,;:\s]*|…\s*|\t+");
// Le numéro de page : entier, romain, ou le début d'une plage.
pattern!(LAST_NUMBER, r"(?:^|[\s.,;:·…])\(?(?:pp?\.\s*)?([0-9]{1,4}|[ivxlc]{1,7})(?:\s*[-–]\s*[0-9]{1,4})?[).,;:'·•*\s]*$");
pattern!(NUMBERING, r"^(?i:(chapter|chapitre|chap\.|part|partie|section|sect\.|appendix|annexe|appendice|lecture|lesson|leçon|unit|topic|kapitel|teil|cap[ií]tulo|§)\s*)?(?:([0-9]{1,3}(?:[.-][0-9]{1,3})*|[A-Z][.-]?[0-9]{1,3}(?:[.-][0-9]{1,3})*)[.):]?|([IVXLC]{1,6}|[A-Za-z])[.):])(?:\s+|$|[–—:]\s*)");
pattern!(WORDED, r"^(?i:chapter|chapitre|part|partie|appendix|annexe|lecture|kapitel|teil)\s+([0-9]{1,3}|[IVXLC]{1,6}|[A-Z]|(?i:one|two|three|four|five|six|seven|eight|nine|ten|eleven|twelve|un|deux|trois|quatre|cinq|six|sept|huit|neuf|dix))\b[.:)\s–—-]*");
pattern!(TWO_COLUMNS, r"\s([0-9]{1,4}|[ivxl]{1,6})\s+([0-9]{1,2}(?:[.-][0-9]{1,2})+\.?\s+\p{L})");
// « 1 Le premier 1 2 Le deuxième 17 3 … » : tout le sommaire sur une ligne.
pattern!(INLINE, r"\s([0-9]{1,4})\s+([0-9]{1,2}\s+\p{Lu}\p{L}+)");
// Des noms : « J. H. Bourdel », « By Paul Vernois », « Elie MacTavel, D. Perrin, and Doukas B. KC ».
pattern!(PEOPLE, r"^(?:(?i:by|von|par|with|and|et)\s+)?(?:(?:\p{Lu}[\p{L}’'-]*\.?|de|van|von|der|la|den|and|et|und|&|\*|†|[0-9])[\s,;.*]*)+$");
// Deux colonnes lues ensemble : « 1.2 Un titre 13 4.3 Un autre ».
pattern!(MIXED, r"\p{L}\W*\s[0-9]{1,4}\s+(?:(?i:box|chapter|table)\s)?(?:[0-9]{1,2}[.-][0-9]{1,2}|\p{Lu}\p{L}*)\s");
pattern!(INITIAL, r"(?:^|[\s.-])\p{Lu}\.");
// « A. GARMENDIA, J. LLORET / Monte Carlo… »
pattern!(BEFORE_SLASH, r"^([^/]{4,80})\s/\s+(\p{Lu}.*)$");

// « (With 34 Figures) », « With contributions by… » n'a jamais été un titre.
pattern!(WITH_FIGURES, r"\s*[(\[]?\s*(?i:with)\s+(?:[0-9]{1,4}|[Oo]ne)\s+(?i:figures?|tables?|plates?|fig)\b.*$");
pattern!(RUNNING, r"^(?:[ivxlIVXL0-9]{1,6}\s+)?(?:TABLE OF CONTENTS|CONTENTS|TABLE DES MATI[EÈ]RES)\s+");
// « (232). 21. Method… » : plusieurs titres sur une ligne.
pattern!(CROWDED, r"\([0-9]{1,4}\)\.?\s+[0-9]{1,3}\.\s");

/// Lettres et chiffres seuls, sans casse ni accents : une reconnaissance coupe « Spine l » et les
/// ligatures « fi » n'importe où.
fn squash(s: &str) -> String {
    let mut s = text::fold(&text::plain_letters(s));
    s.retain(char::is_alphanumeric);
    s
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Mark { None, Part, Chapter, Appendix, /// « 3 », « 3.1 » : le nombre de rangs.
    Digits(u8), /// « 1. », quand « 1 » nu numérote autre chose.
    Point, Roman, Letter }

/// Le premier mot peut-il numéroter ? Trie sans expression régulière les lignes de prose.
fn may_number(line: &str) -> bool {
    let first = line.split_whitespace().next().unwrap_or("");
    first.starts_with('§') || first.bytes().any(|b| b.is_ascii_digit()) || first.ends_with(['.', ')', ':']) || first.bytes().all(|b| b"IVXL".contains(&b))
        || ["cha", "par", "sec", "app", "ann", "lec", "les", "leç", "uni", "top", "kap", "tei", "cap"].iter().any(|w| first.get(..3.max(w.len())).is_some_and(|f| f.eq_ignore_ascii_case(w)))
}

/// Ce qui numérote un titre, et le titre.
fn numbering(line: &str) -> (Mark, String, &str) {
    let word = |w: &str| {
        let w = w.to_lowercase();
        if w.starts_with("part") || w == "teil" { Some(Mark::Part) }
        else if w.starts_with("app") || w.starts_with("ann") { Some(Mark::Appendix) }
        else if w.starts_with("sect") || w == "§" { None } else { Some(Mark::Chapter) }
    };
    if let Some(m) = WORDED.captures(line) {
        let whole = m.get(0).unwrap();
        let mark = word(whole.as_str().split_whitespace().next().unwrap_or("")).unwrap_or(Mark::Chapter);
        return (mark, m[1].to_uppercase(), &line[whole.end()..]);
    }
    let Some(m) = NUMBERING.captures(line) else {
        // « II KERNELS » : sans point, deux lettres au moins et une majuscule à la suite.
        return match line.split_once(char::is_whitespace) {
            Some((n, rest)) if n.len() >= 2 && n.chars().all(|c| "IVXL".contains(c)) && rest.trim_start().starts_with(char::is_uppercase) =>
                (Mark::Roman, n.to_owned(), rest.trim_start()),
            _ => (Mark::None, String::new(), line),
        }
    };
    let rest = &line[m.get(0).unwrap().end()..];
    let (mark, n) = match (m.get(2), m.get(3)) {
        (Some(n), _) if n.as_str().bytes().all(|b| b.is_ascii_digit()) && line[n.end()..].starts_with(['.', ')']) => (Mark::Point, n.as_str().to_owned()),
        (Some(n), _) => (Mark::Digits(n.as_str().split(['.', '-']).count() as u8), n.as_str().to_owned()),
        (_, Some(n)) => (if n.as_str().chars().all(|c| "IVXLC".contains(c)) { Mark::Roman } else { Mark::Letter }, n.as_str().to_uppercase()),
        _ => return (Mark::None, String::new(), line),
    };
    (m.get(1).and_then(|w| word(w.as_str())).unwrap_or(mark), n, rest)
}

struct Row<'a> { /// La ligne sans sa numérotation.
    rest: &'a str, squashed: OnceCell<String>, number: String, mark: Mark }

impl Row<'_> {
    /// Calculée à la demande : la plupart des lignes d'un livre ne se comparent à rien.
    fn key(&self) -> &str { self.squashed.get_or_init(|| squash(self.rest)) }
}

struct Leaf<'a> { page: u32, lines: Vec<&'a str>, rows: Vec<Row<'a>> }

/// `heads` : les lignes qui peuvent ouvrir un titre, par leurs premières lettres.
struct Book<'a> { leaves: Vec<Leaf<'a>>, heads: HashMap<u64, Vec<(u32, u32)>>, count: u32, /// Les mots écrits en minuscules quelque part.
    common: OnceCell<HashSet<&'a str>> }

fn hash(letters: impl Iterator<Item = char>) -> u64 {
    letters.fold(0xcbf2_9ce4_8422_2325, |h, c| (h ^ u64::from(c)).wrapping_mul(0x100_0000_01b3))
}

/// L'empreinte des premières lettres d'une ligne, sans la plier en entier.
fn head(rest: &str) -> Option<u64> {
    let start = rest.char_indices().nth(6 * HEAD).map_or(rest, |(i, _)| &rest[..i]);
    let mut key = squash(start);
    if start.len() < rest.len() && key.chars().count() < HEAD { key = squash(rest); }
    (!key.is_empty()).then(|| hash(key.chars().take(HEAD)))
}

impl<'a> Book<'a> {
    fn new(pages: &'a [(u32, String)], count: u32) -> Self {
        let mut heads: HashMap<u64, Vec<(u32, u32)>> = HashMap::new();
        let leaves: Vec<Leaf> = pages.iter().enumerate().map(|(at, (page, body))| {
            let lines: Vec<&str> = body.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
            let rows: Vec<Row> = lines.iter().enumerate().map(|(n, l)| {
                // Une ligne de prose n'est jamais un titre : la plier ne servirait à rien.
                if l.len() > 2 * MAX_TITLE { return Row { rest: "", squashed: OnceCell::new(), number: String::new(), mark: Mark::None } }
                let (mark, number, rest) = if may_number(l) { numbering(l) } else { (Mark::None, String::new(), *l) };
                // Une minuscule continue une phrase.
                if (mark != Mark::None || !rest.chars().find(|c| c.is_alphanumeric()).is_some_and(char::is_lowercase)) && let Some(h) = head(rest) {
                    heads.entry(h).or_default().push((at as u32, n as u32));
                }
                Row { rest, squashed: OnceCell::new(), number, mark }
            }).collect();
            Leaf { page: *page, lines, rows }
        }).collect();
        Self { leaves, heads, count, common: OnceCell::new() }
    }

    /// Ce mot s'écrit-il en minuscules dans le livre ? Un nom de personne, jamais.
    fn common(&self, word: &str) -> bool {
        let words = self.common.get_or_init(|| self.leaves.iter().flat_map(|l| &l.lines).flat_map(|l| l.split_whitespace())
            // Une adresse écrit les noms en minuscules.
            .filter(|w| !w.contains('@') && !w.contains("www.") && !w.contains("://")).flat_map(|w| w.split(|c: char| !c.is_alphabetic()))
            .filter(|w| w.starts_with(char::is_lowercase)).collect());
        words.contains(word.to_lowercase().as_str())
    }

    /// Le nombre de mots de tête qui sont des noms (« J. Dane and H.-G. Bosse »), et s'ils portent une
    /// initiale. Zéro s'il n'y a pas là un nom entier. `told` : annoncés par « By », « J. Marsh » en est un
    /// même si « marsh » est un mot.
    fn names(&self, words: &[&str], told: bool) -> (usize, bool) {
        let (mut full, mut initial, mut end, mut parts, mut mixed, mut after, mut people) = (0, false, 0, 0, false, 0, 0);
        for (n, w) in words.iter().enumerate() {
            let bare = w.trim_matches(|c: char| !c.is_alphabetic());
            let link = matches!(bare.to_lowercase().as_str(), "" | "and" | "et" | "und" | "y") && w.chars().count() <= 3;
            if link { if parts == 1 { break } parts = 0; continue }
            if matches!(bare, "de" | "van" | "von" | "der" | "den" | "la" | "di" | "du" | "ten" | "Jr") { continue }
            // « J. », « H.-G. », « J.H. »
            let short = w.contains('.') && w.split(['.', '-', ',']).all(|p| p.chars().count() <= 1 && p.chars().all(char::is_uppercase));
            let lower = bare.chars().skip(1).any(char::is_lowercase);
            let glued = !short && w.split_once('.').is_some_and(|(a, b)| a.chars().count() == 1 && b.chars().count() > 2);
            if short { initial = true; }
            else if !bare.starts_with(char::is_uppercase) || bare.chars().count() < 2 || !((told || full > 0) && (glued || after > 0) || after > 1 && words[n - 2..n] != ["U.", "S."]) && bare.split(['.', '-', '\'', '’']).any(|p| p.chars().count() > 2 && self.common(p))
                // Des noms en capitales ont une initiale, et ne suivent pas « Andrieu » : « AB INITIO ».
                || !lower && (!initial && !glued || mixed) { break }
            mixed |= !short && bare.chars().filter(|c| c.is_lowercase()).count() * 2 > bare.chars().count();
            after = if short { after + 1 } else { 0 };
            initial |= glued;
            full += usize::from(!short);
            parts += if glued { 2 } else { 1 };
            if !short && parts >= 2 { end = n + 1; people += 1; }
            // Une liste coupée après un prénom : « Lin Wei, Hana Yoshi, and Jun ».
            if people > 1 && parts == 1 && n + 1 == words.len() { end = n + 1; }
            if w.ends_with([',', ';']) { parts = 0; }
        }
        if full == 0 { (0, false) } else { (end, initial) }
    }

    /// La suite d'un titre qui s'arrête sur « of », lue sous lui dans la page.
    fn whole(&self, page: u32, title: String) -> String {
        let cut = |t: &str| t.split_whitespace().next_back().is_some_and(|w| JOINING.contains(&w.to_lowercase().as_str()));
        if !cut(&title) { return title }
        let key = squash(numbering(&title).2);
        let Some(at) = self.at(page) else { return title };
        let leaf = &self.leaves[at];
        let Some(mut next) = (0..leaf.rows.len()).find_map(|r| self.title_at(at, r, &key).map(|n| r + n)) else { return title };
        let capitals = !numbering(&title).2.chars().any(char::is_lowercase);
        let mut whole = title.clone();
        while cut(&whole) && let Some(l) = leaf.lines.get(next) && l.len() < if capitals { 100 } else { 45 } && l.chars().any(char::is_lowercase) != capitals && numbering(l).0 == Mark::None && !self.only_names(l, true) {
            whole = format!("{whole} {l}");
            next += 1;
        }
        if cut(&whole) || whole.len() > MAX_TITLE { title } else { whole }
    }

    /// Une ligne faite de noms seuls. Sans initiale, « Monte Carlo » en serait une aussi : elle doit
    /// alors compter deux personnes, ou suivre un titre (`under`).
    fn only_names(&self, line: &str, under: bool) -> bool {
        let words: Vec<&str> = line.split_whitespace().skip_while(|w| matches!(w.to_lowercase().as_str(), "by" | "by:" | "par" | "von" | "and" | "&") || ROMANS.contains(w)).collect();
        let by = line.get(..3).is_some_and(|b| b.eq_ignore_ascii_case("by "));
        let (n, initial) = self.names(&words, by);
        n > 0 && n == words.len() && (initial || under || by || words.contains(&"and"))
    }

    /// `key` occupe-t-elle des lignes entières de cette page à partir de `row` ? Un numéro de page à la
    /// suite est permis (titre courant). Rend le nombre de lignes.
    fn title_at(&self, at: usize, row: usize, key: &str) -> Option<usize> {
        let mut rest = key;
        for (n, r) in self.leaves[at].rows[row..].iter().take(WRAP).enumerate() {
            if r.key().is_empty() && n > 0 { return None }
            if let Some(more) = rest.strip_prefix(r.key()) {
                if more.is_empty() { return Some(n + 1) }
                rest = more;
            } else {
                let tail = r.key().strip_prefix(rest)?;
                return (tail.len() <= 4 && tail.bytes().all(|b| b.is_ascii_digit())).then_some(n + 1);
            }
        }
        None
    }

    /// Toutes les lignes qui portent ce titre et lui seul, hors des feuilles `skip`.
    fn find(&self, key: &str, skip: &std::ops::Range<usize>) -> Vec<(usize, usize)> {
        if key.chars().count() < 3 { return vec![] }
        let mut out: Vec<(usize, usize)> = vec![];
        for n in 2..=key.chars().count().min(HEAD) {
            let Some(v) = self.heads.get(&hash(key.chars().take(n))) else { continue };
            for &(at, row) in v {
                let (at, row) = (at as usize, row as usize);
                if !skip.contains(&at) && self.title_at(at, row, key).is_some() { out.push((at, row)); }
            }
        }
        out.sort_unstable();
        out
    }

    /// La page porte-t-elle ce numéro, en haut ou en bas ?
    fn printed(&self, at: usize, number: u32) -> bool {
        let lines = &self.leaves[at].lines;
        let n = number.to_string();
        lines.iter().take(2).chain(lines.iter().skip(2.max(lines.len().saturating_sub(2))))
            .any(|l| l.split_whitespace().next() == Some(&n) || l.split_whitespace().next_back() == Some(&n))
    }

    /// Un numéro seul sur la ligne d'avant numérote aussi : « CHAPTER 3 », puis le titre.
    fn number_of(&self, at: usize, row: usize) -> (Mark, &str) {
        let rows = &self.leaves[at].rows;
        if rows[row].mark != Mark::None { return (rows[row].mark, &rows[row].number) }
        match row.checked_sub(1).map(|r| &rows[r]) { Some(r) if r.key().is_empty() => (r.mark, &r.number), _ => (Mark::None, "") }
    }

    fn at(&self, page: u32) -> Option<usize> { self.leaves.binary_search_by_key(&page, |l| l.page).ok() }

    /// Le titre est-il à peu près sur cette page ? Pour une reconnaissance qui a mal lu une lettre.
    fn resembles(&self, page: u32, key: &str) -> bool {
        let Some(at) = self.at(page) else { return false };
        let rows = &self.leaves[at].rows;
        let wanted = trigrams(key);
        let size = key.chars().count();
        if wanted.len() < 4 { return false }
        (0..rows.len()).any(|i| {
            let mut joined = String::new();
            rows[i..].iter().take(WRAP).any(|r| {
                joined += r.key();
                let n = joined.chars().count();
                if n * 10 < size * 7 || n > 2 * size { return false }
                let found = trigrams(&joined);
                let common = wanted.intersection(&found).count();
                2 * common * 100 >= 65 * (wanted.len() + found.len())
            })
        })
    }
}

fn trigrams(key: &str) -> HashSet<[char; 3]> {
    let c: Vec<char> = key.chars().collect();
    c.windows(3).map(|w| [w[0], w[1], w[2]]).collect()
}

const HEADINGS: &[&str] = &["contents", "tableofcontents", "content", "contentsinbrief", "briefcontents", "detailedcontents", "sommaire", "tabledesmatieres",
    "tabledesmatires", "inhaltsverzeichnis", "inhalt", "indice", "contenido", "indicegeneral", "contentsvii", "contentsix"];

fn is_heading(line: &str) -> bool {
    if line.len() > 60 { return false }
    let k = squash(line);
    let k = k.trim_matches(|c: char| c.is_ascii_digit());
    HEADINGS.contains(&k) || ["contents", "tabledesmatieres", "sommaire"].iter().any(|h| {
        k.strip_suffix(h).or_else(|| k.strip_prefix(h)).is_some_and(|r| r.len() <= 6 && r.chars().all(|c| "ivxl".contains(c)))
    })
}

fn split_number(line: &str) -> (String, Option<Printed>) {
    let line = LEADERS.replace_all(line, "\t");
    let Some(m) = LAST_NUMBER.captures(&line) else { return (line.replace('\t', " ").trim().to_owned(), None) };
    let n = m.get(1).unwrap();
    let printed = match n.as_str().parse() { Ok(n) => Printed::Arabic(n), Err(_) => roman(n.as_str()).map_or(Printed::Arabic(0), Printed::Roman) };
    if printed == Printed::Arabic(0) { return (line.replace('\t', " ").trim().to_owned(), None) }
    let title = line[..m.get(0).unwrap().start()].replace('\t', " ");
    (title.trim().to_owned(), Some(printed))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Printed { Arabic(u32), Roman(u32) }

/// Une ligne d'auteurs, qu'un titre ne doit pas absorber.
fn people(line: &str) -> bool {
    let named = |l: &str| l.split_whitespace().next().is_some_and(|w| matches!(w.to_lowercase().as_str(), "by" | "par"));
    // « Werner Dorfal, Irma Krucek, and Dora Rentz » : trois noms ne font pas un titre.
    let several = || {
        let line = line.replace(" and ", ", ").replace(" et ", ", ").replace(" & ", ", ");
        let names: Vec<&str> = line.split(',').map(str::trim).filter(|n| !n.is_empty()).collect();
        names.len() >= 3 && names.iter().all(|n| (2..=3).contains(&n.split_whitespace().count()))
    };
    let line = &WITH_FIGURES.replace(line, "");
    // « Mixed Oxides. By W. L. Warden » : le titre est devant.
    if line.get(3..).is_some_and(|l| l.contains(" By ") || l.contains(" by ")) { return false }
    PEOPLE.is_match(line) && (INITIAL.is_match(line) || named(line) || several()) && numbering(line).2.split([' ', '.']).filter(|w| !w.is_empty()).count() >= 2
}

/// Peut-être un nom sans initiale : « Joël Stavin ». Seul, rien ne le distingue d'un titre court.
fn maybe_name(line: &str) -> bool {
    let w: Vec<&str> = line.split_whitespace().collect();
    (2..=4).contains(&w.len()) && w.iter().all(|w| w.chars().all(char::is_alphabetic) && w.starts_with(char::is_uppercase) && w.chars().skip(1).any(char::is_lowercase))
}

fn roman(s: &str) -> Option<u32> {
    let value = |c| Some(match c { 'i' => 1, 'v' => 5, 'x' => 10, 'l' => 50, 'c' => 100, _ => return None });
    let v: Vec<u32> = s.chars().map(value).collect::<Option<_>>()?;
    Some(v.iter().enumerate().fold(0i64, |n, (i, x)| if v.get(i + 1).is_some_and(|y| y > x) { n - i64::from(*x) } else { n + i64::from(*x) }))
        .and_then(|n| u32::try_from(n).ok()).filter(|n| *n > 0)
}

/// Une ligne du sommaire : ce qu'elle dit, et le numéro qui la ferme.
struct Item { text: String, printed: Option<Printed> }

fn items(book: &Book, run: &std::ops::Range<usize>) -> Vec<Item> {
    let mut out = vec![];
    // Un en-tête ou un pied de tout le document se retrouve partout, et n'annonce rien.
    let everywhere = |key: &str| book.leaves.len() >= 20 && key.chars().count() >= 3 && {
        let mut at: Vec<usize> = book.find(key, run).into_iter().map(|h| h.0).collect();
        at.dedup();
        at.len() * 5 > book.leaves.len() * 2
    };
    for leaf in &book.leaves[run.clone()] {
        let last = leaf.lines.len().saturating_sub(1);
        for (n, l) in leaf.lines.iter().enumerate() {
            if everywhere(leaf.rows[n].key()) { continue }
            // L'en-tête et le pied : « viii Contents », « xi ».
            let alone = !l.contains(char::is_whitespace) && split_number(l).1.is_some();
            // Le dernier numéro peut fermer le dernier titre.
            let closes = n > 0 && split_number(leaf.lines[n - 1]).1.is_none();
            if is_heading(l) || alone && (n == 0 || n == last && !closes) { continue }
            let mut rest = (*l).to_owned();
            if let Some(m) = BEFORE_SLASH.captures(l) && people(m[1].trim()) { rest = m[2].to_owned(); }
            let pattern: &Regex = if INLINE.find_iter(l).count() >= 3 { &INLINE } else { &TWO_COLUMNS };
            while let Some(m) = pattern.captures(&rest) {
                let cut = m.get(1).unwrap().end();
                let (text, printed) = split_number(&rest[..cut]);
                if printed.is_none() { break }
                out.push(Item { text, printed });
                rest = rest[m.get(2).unwrap().start()..].to_owned();
            }
            let (text, printed) = split_number(&rest);
            if text.is_empty() && printed.is_none() { continue }
            out.push(Item { text, printed });
        }
        if out.len() > MAX_ENTRIES { break }
    }
    out
}

/// Un titre possible à une place possible.
#[derive(Debug, Clone, Copy)]
struct Hit { item: usize, /// Lignes du sommaire dont il est fait : `from..=to`.
    from: usize, to: usize, at: usize, row: usize, page: u32, offset: Option<i64>, weight: f64 }

/// Un titre retenu.
#[derive(Debug, Clone)]
struct Entry { from: usize, to: usize, title: String, mark: Mark, page: u32, /// Retrouvé sur sa page, et pas seulement calculé.
    seen: bool }

/// Ce qui s'est retrouvé, pour juger et pour mesurer.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Contents {
    pub chapters: Vec<Chapter>,
    /// Titres retrouvés sur leur page, titres du sommaire entre le premier et le dernier.
    pub seen: usize, pub listed: usize,
    /// La page du sommaire, et s'il donnait des numéros.
    pub page: u32, pub numbered: bool,
    /// Pour chaque chapitre : retrouvé, ou calculé entre deux retrouvés.
    pub proven: Vec<bool>,
}

/// `pages` : le texte rangé dans l'index, dans l'ordre. `labels` : les numéros imprimés connus.
pub fn rebuild(pages: &[(u32, String)], count: u32, labels: &HashMap<String, u32>) -> Option<Contents> {
    let book = Book::new(pages, count);
    let mut best: Option<Contents> = None;
    for run in runs(&book) {
        let mut found = read_run(&book, &run, labels);
        if found.is_none() && run.len() > 1 && run.start * 4 < book.leaves.len() {
            // Le sommaire du livre, puis celui de son premier article.
            found = read_run(&book, &(run.start..run.start + 1), labels);
        }
        let Some(c) = found else { continue };
        if best.as_ref().is_none_or(|b| c.seen > b.seen) { best = Some(c); }
    }
    best
}

fn numbered_share(leaf: &Leaf) -> f64 {
    if leaf.lines.len() < 4 { return 0.0 }
    let n = leaf.lines.iter().filter(|l| { let (t, p) = split_number(l); p.is_some() && (t.is_empty() || t.chars().filter(|c| c.is_alphabetic()).count() >= 3) }).count();
    n as f64 / leaf.lines.len() as f64
}

/// Les suites de feuilles qui ont l'allure d'un sommaire.
fn runs(book: &Book) -> Vec<std::ops::Range<usize>> {
    let n = book.leaves.len();
    let front = (n / 12).clamp(24, 60);
    let back = n.saturating_sub((n / 20).clamp(8, 30));
    let mut out: Vec<std::ops::Range<usize>> = vec![];
    let mut at = 0;
    while at < n {
        let leaf = &book.leaves[at];
        let near = at < front || at >= back;
        let titled = near && leaf.lines.iter().take(8).chain(leaf.lines.iter().rev().take(2)).any(|l| is_heading(l));
        // À la fin, sans titre, des lignes numérotées sont un index.
        if !(titled || at < front && numbered_share(leaf) >= 0.4) { at += 1; continue }
        let mut end = at + 1;
        while end < n && end - at < RUN {
            let l = &book.leaves[end];
            if numbered_share(l) < 0.25 && !l.lines.iter().take(3).any(|l| is_heading(l)) && listed_share(book, end) < 0.5 { break }
            end += 1;
        }
        out.push(at..end);
        at = end;
    }
    out.truncate(12);
    out
}

/// Part des lignes de cette feuille qui sont des titres ailleurs : un sommaire sans numéros.
fn listed_share(book: &Book, at: usize) -> f64 {
    let rows = &book.leaves[at].rows;
    if rows.len() < 6 { return 0.0 }
    let found = rows.iter().filter(|r| r.key().chars().count() >= 5 && !book.find(r.key(), &(at..at + 1)).is_empty()).count();
    found as f64 / rows.len() as f64
}

fn join(items: &[Item]) -> String {
    let mut out = String::new();
    for i in items {
        if i.text.is_empty() { continue }
        if out.ends_with('-') && i.text.starts_with(char::is_lowercase) { out.pop(); } else if !out.is_empty() { out.push(' '); }
        out += &i.text;
    }
    out
}

fn read_run(book: &Book, run: &std::ops::Range<usize>, labels: &HashMap<String, u32>) -> Option<Contents> {
    let items = items(book, run);
    let arabic = items.iter().filter(|i| matches!(i.printed, Some(Printed::Arabic(_)))).count();
    let mut out = None;
    if arabic >= 4 { out = numbered(book, run, &items, labels); }
    if out.is_none() && items.len() >= 6 { out = unnumbered(book, run, &items); }
    out
}

/// Les hits d'un titre fait des lignes `from..=to`.
fn hits(book: &Book, run: &std::ops::Range<usize>, items: &[Item], item: usize, from: usize, to: usize, out: &mut Vec<Hit>) {
    let title = join(&items[from..=to]);
    let (_, number, rest) = numbering(&title);
    let key = squash(rest);
    let long = key.chars().count();
    // Un auteur ne continue pas un titre, un autre titre numéroté non plus.
    let other = |i: usize| people(&items[i].text) || i > from + 1 && numbering(&items[i].text).0 != Mark::None
        || i == from + 1 && numbering(&items[i].text).0 != Mark::None && !squash(numbering(&items[from].text).2).is_empty();
    if long < 3 || (from + 1..=to).any(other) || people(&title) { return }
    let mut before: Option<u32> = None;
    let mut found = book.find(&key, run);
    if found.is_empty() {
        let once = undouble(rest);
        if once.len() < rest.len() { found = book.find(&squash(&once), run); }
    }
    for (at, row) in found {
        let page = book.leaves[at].page;
        // Un titre courant revient toutes les pages ou toutes les deux : seule la première ouvre.
        let opens = before.is_none_or(|b| b == page || page > b + 8);
        if opens || before != Some(page) { before = Some(page); }
        let there = book.number_of(at, row).1;
        let same = !number.is_empty() && number == there;
        let clash = !number.is_empty() && !there.is_empty() && !same;
        let offset = match items[item].printed { Some(Printed::Arabic(p)) => Some(i64::from(page) - i64::from(p)), _ => None };
        // Sous une ligne sans numéro qui se retrouve aussi, un nom est celui de l'auteur.
        let author = from == item && item > 0 && items[item - 1].printed.is_none() && maybe_name(&title);
        let weight = if author { -0.2 } else { 0.0 } + if clash { 0.4 } else if same { 1.3 } else { 1.0 } + (to - from) as f64 * 0.05 - if long < 6 { 0.3 } else { 0.0 }
            - if opens { 0.0 } else { 0.5 }
            + if let Some(Printed::Arabic(p)) = items[item].printed && book.printed(at, p) { 0.4 } else { 0.0 };
        out.push(Hit { item, from, to, at, row, page, offset, weight });
    }
}

fn numbered(book: &Book, run: &std::ops::Range<usize>, items: &[Item], labels: &HashMap<String, u32>) -> Option<Contents> {
    // Les lignes sans numéro qui précèdent : le début du titre, ou un auteur, ou un chapitre.
    let mut all: Vec<Hit> = vec![];
    let mut open = 0;
    for (n, i) in items.iter().enumerate() {
        let Some(printed) = i.printed else { continue };
        if matches!(printed, Printed::Arabic(_)) {
            for from in open.max(n.saturating_sub(WRAP - 1))..=n {
                if from == n && i.text.is_empty() { continue }
                hits(book, run, items, n, from, n, &mut all);
                // « Titre », puis « auteurs … 12 ».
                if from < n && !i.text.is_empty() { hits(book, run, items, n, from, n - 1, &mut all); }
            }
        }
        open = n + 1;
    }
    let mut votes: HashMap<i64, HashSet<usize>> = HashMap::new();
    for h in &all { votes.entry(h.offset.unwrap_or(0)).or_default().insert(h.item); }
    let top = votes.values().map(HashSet::len).max()?;
    let wanted = |o: i64| votes[&o].len() >= 2.max(top / 12);
    all.retain(|h| h.offset.is_some_and(|o| wanted(o) && o.abs() <= 400));
    let chain = chain(&all, |a, b| if a.offset == b.offset { 0.0 } else { 0.7 });
    if chain.len() < 3 { return None }

    let title = |from: usize, to: usize| join(&items[from..=to]);
    let mut entries: Vec<Entry> = vec![];
    let anchors: HashMap<usize, Hit> = chain.iter().map(|h| (h.item, *h)).collect();
    let (first, last) = (chain[0].item, chain[chain.len() - 1].item);
    let mut open = 0;
    let mut previous: Option<Hit> = None;
    for (n, i) in items.iter().enumerate() {
        let Some(printed) = i.printed else { continue };
        let start = std::mem::replace(&mut open, n + 1);
        if let Some(h) = anchors.get(&n) {
            entries.push(entry(book, h, title(h.from, h.to)));
            previous = Some(*h);
            continue;
        }
        let next = chain.iter().find(|h| h.item > n);
        let (from, to) = whole_title(items, start, n);
        let t = title(from, to);
        let (mark, _, rest) = numbering(&t);
        let key = squash(rest);
        if key.chars().count() < 3 || people(&t) { continue }
        match printed {
            Printed::Arabic(p) => {
                let offsets: Vec<i64> = [previous, next.copied()].iter().flatten().filter_map(|h| h.offset).collect();
                let low = previous.map_or(1, |h| h.page);
                let high = next.map_or(book.count, |h| h.page);
                let place = |o: i64| u32::try_from(i64::from(p) + o).ok().filter(|q| (low..=high).contains(q) && !book.at(*q).is_some_and(|a| run.contains(&a)));
                let near = |q: u32| [q, q + 1, q.saturating_sub(1)].into_iter().find(|q| (low..=high).contains(q) && book.resembles(*q, &key));
                let labelled = labels.get(&p.to_string()).copied().filter(|q| (low..=high).contains(q));
                let seen = offsets.iter().filter_map(|o| place(*o)).chain(labelled).find_map(near);
                let sure = offsets.windows(2).all(|w| w[0] == w[1]);
                if let Some(page) = seen { entries.push(Entry { from, to, title: t, mark, page, seen: true }); }
                else if sure && let Some(page) = place(offsets[0]) { entries.push(Entry { from, to, title: t, mark, page, seen: false }); }
            }
            // Les pages liminaires n'ont que leur titre pour preuve.
            Printed::Roman(p) => {
                if n > first { continue }
                let found = book.find(&key, run).into_iter().map(|(at, _)| book.leaves[at].page)
                    .filter(|q| *q >= p.min(3) && *q <= chain[0].page && i64::from(*q) - i64::from(p) <= 12 && *q + 2 >= p).min();
                if let Some(page) = found { entries.push(Entry { from, to, title: t, mark, page, seen: true }); }
            }
        }
    }
    let listed = items.iter().enumerate().filter(|(n, i)| (first..=last).contains(n) && matches!(i.printed, Some(Printed::Arabic(_)))).count();
    let seen = entries.iter().filter(|e| e.seen).count();
    between(book, run, items, &mut entries);
    judge(book, run, items, entries, seen, listed, true)
}

/// Le titre d'une ligne qui n'a pas été retrouvée : on ne remonte aux lignes d'avant que si elles
/// l'appellent.
fn whole_title(items: &[Item], start: usize, n: usize) -> (usize, usize) {
    let mut from = n;
    while from > start && n - from < WRAP - 1 {
        let (here, before) = (&items[from].text, &items[from - 1].text);
        if from < n || !here.is_empty() {
            if numbering(here).0 != Mark::None { break }
            let calls = here.starts_with(char::is_lowercase) || before.ends_with(['-', ',', ':', '/']) || numbering(before).0 != Mark::None
                || before.rsplit(' ').next().is_some_and(|w| matches!(w.to_lowercase().as_str(), "of" | "the" | "and" | "in" | "for" | "to" | "on" | "with" | "a" | "by" | "de" | "des" | "du" | "et" | "la" | "les" | "le" | "en" | "from"));
            if !calls { break }
        }
        from -= 1;
    }
    (from, n)
}

/// Un mot que la coupure d'une ligne a doublé : « superacids superacids », « quantum- chemical
/// quantumchemical ».
fn undouble(title: &str) -> String {
    let mut out: Vec<&str> = vec![];
    for w in title.split_whitespace() {
        let k = squash(w);
        let double = k.chars().count() >= 4 && k.chars().all(char::is_alphabetic) && (out.last().is_some_and(|b| squash(b) == k)
            || out.len() >= 2 && squash(&out[out.len() - 2..].concat()) == k);
        // « Légumes, légumes secs » est voulu.
        if !double || out.last().is_some_and(|b| b.ends_with([',', ';', ':', '.', ')'])) { out.push(w); } else if out.last().is_some_and(|b| squash(b) == k) {
            out.pop();
            out.push(w);
        } else if let [.., a, b] = out[..] && squash(b) != k {
            // Le mot entier remplace ses deux morceaux.
            if a.ends_with('-') || b.len() < 4 { out.truncate(out.len() - 2); out.push(w); }
        }
    }
    out.join(" ")
}

const ROMANS: &[&str] = &["I", "II", "III", "IV", "V", "VI", "VII", "VIII", "IX", "X", "XI", "XII", "XIII", "XIV", "XV", "XVI", "XVII", "XVIII", "XIX", "XX"];
/// Un titre ne commence pas par eux, et ne finit pas dessus.
const JOINING: &[&str] = &["of", "the", "and", "in", "for", "to", "on", "with", "by", "from", "et", "de", "des", "du", "la", "les", "le", "en", "dans"];

/// Un mot-repère sans rien d'autre : l'en-tête d'une colonne du sommaire.
fn bare_label(title: &str) -> bool {
    matches!(squash(title).as_str(), "chapter" | "chapters" | "chapitre" | "chapitres" | "part" | "partie" | "contents" | "page" | "pages" | "section" | "sections"
        | "sommaire" | "tabledesmatieres" | "tableofcontents" | "figure" | "figures" | "table" | "tables" | "title" | "author" | "authors" | "lecture" | "kapitel" | "seite")
}

/// Des titres propres : ni auteurs, ni mots-repères, ni mots doublés ; un chapitre à la page où il commence.
fn polish(book: &Book, items: &[Item], entries: &mut Vec<Entry>) {
    // Le numéro de la page, écrit devant chaque titre.
    let paged = |e: &Entry| e.mark == Mark::Digits(1) && numbering(&e.title).1.parse() == Ok(e.page);
    let paged_too = entries.iter().filter(|e| paged(e)).count() >= 4;
    // Les numéros que le précédent annonce.
    let before: HashSet<(Mark, String)> = entries.iter().filter(|e| !book.only_names(&e.title, false)).filter_map(|e| {
        let (_, n, _) = numbering(&e.title);
        match e.mark {
            Mark::Letter => n.chars().next().and_then(|c| char::from_u32(c as u32 + 1)).map(|c| c.to_string()),
            Mark::Roman => roman(&n.to_lowercase()).and_then(|v| ROMANS.get(v as usize)).map(|r| (*r).to_owned()),
            _ => None,
        }.map(|n| (e.mark, n))
    }).chain([(Mark::Roman, "I".to_owned())]).collect();
    let mut kept: Vec<Entry> = vec![];
    for mut e in std::mem::take(entries) {
        // « l. Carbon » : un 1 mal lu. « VI TABLE OF CONTENTS … » : l'en-tête pris avec le titre.
        if let Some(t) = e.title.strip_prefix("l. ") { e.title = format!("1. {t}"); e.mark = Mark::Point; }
        e.title = RUNNING.replace(&e.title, "").into_owned();
        if paged_too && paged(&e) { e.title = numbering(&e.title).2.to_owned(); e.mark = numbering(&e.title).0; }
        e.title = undouble(&WITH_FIGURES.replace(&e.title, ""));
        if bare_label(&e.title) || CROWDED.is_match(&e.title) || !e.title.chars().any(char::is_alphabetic) { continue }
        // La fin d'un titre coupé en deux.
        let cut = |t: &str| t.split_whitespace().next_back().is_some_and(|w| JOINING.contains(&w.to_lowercase().as_str()));
        let continues = e.mark == Mark::None && e.title.split_whitespace().next().is_some_and(|w| JOINING.contains(&w));
        if let Some(b) = kept.last_mut() && b.to + 1 == e.from && e.page <= b.page + 1 && e.mark == Mark::None && (continues || cut(&b.title)) {
            b.title = format!("{} {}", b.title, e.title);
            b.to = e.to;
            continue;
        }
        if continues { continue }
        // « V. Summary » après « IV. » est numéroté, « V. Aquilone » non.
        let (_, number, _) = numbering(&e.title);
        let counted = before.contains(&(e.mark, number));
        let under = kept.last().is_some_and(|b: &Entry| b.to < e.from && e.mark == Mark::None);
        if !counted && book.only_names(&e.title, under) { continue }
        e.title = without_authors(book, items, &e);
        e.title = book.whole(e.page, mend(book, &e));
        if e.mark == Mark::None { e.mark = numbering(&e.title).0; }
        if kept.last().is_some_and(|b| b.page == e.page && squash(&b.title) == squash(&e.title)) { continue }
        kept.push(e);
    }
    // Un chapitre ne commence pas bien avant sa première section.
    for n in 0..kept.len() {
        if !matches!(kept[n].mark, Mark::Digits(1) | Mark::Point | Mark::Chapter) { continue }
        let first = format!("{}.1", numbering(&kept[n].title).1);
        let Some(section) = kept[n + 1..].iter().take_while(|e| !matches!(e.mark, Mark::Digits(1) | Mark::Point | Mark::Chapter))
            .find(|e| numbering(&e.title).1 == first).map(|e| e.page) else { continue };
        if section <= kept[n].page + 9 { continue }
        let key = squash(numbering(&kept[n].title).2);
        let on = |p: u32| book.at(p).is_some_and(|at| (0..book.leaves[at].rows.len()).any(|r| book.title_at(at, r, &key).is_some()));
        // Présent aussi sur les pages d'avant, c'est un titre courant.
        let opens = [section, section - 1].into_iter().find(|p| on(*p)).filter(|_| !(section - 4..section - 1).any(on));
        let own = book.at(kept[n].page).is_some_and(|at| (0..book.leaves[at].rows.len())
            .any(|r| book.title_at(at, r, &key).is_some() && book.number_of(at, r).1 == numbering(&kept[n].title).1));
        if let Some(p) = opens.or((!own && section > kept[n].page + 20).then_some(section)) { kept[n].page = p; }
    }
    kept.sort_by_key(|e| e.page);
    *entries = kept;
}

/// Coupe les auteurs collés au titre, quand le début de leur nom se voit : une initiale, le début d'une
/// ligne dans le sommaire ou sur la page, ou la fin des capitales.
fn without_authors(book: &Book, items: &[Item], e: &Entry) -> String {
    let words: Vec<&str> = e.title.split_whitespace().collect();
    // « MARGOT RINALDI / Swelling of… »
    if let Some((names, title)) = e.title.split_once('/') && title.split_whitespace().count() > 1 && names.split_whitespace().count() > 1 && PEOPLE.is_match(names)
        && !names.contains(|c: char| c.is_ascii_digit())
        && (INITIAL.is_match(names) && names.ends_with(' ') || !INITIAL.is_match(names) && !names.split(|c: char| !c.is_alphabetic()).any(|w| w.chars().count() > 2 && !w.eq_ignore_ascii_case("and") && book.common(w))) { return title.trim().to_owned() }
    // Devant : « H. EISENMANN; Shape of Polymers », « J. Dane and H.-G. Bosse Boundary Layers ».
    if words.len() > 3 && let (n, true) = book.names(&words, false) && (1..words.len() - 1).contains(&n) {
        let bar = words[n].trim() == "/" || words[n] == "|";
        if bar || words[n - 1].ends_with([';', ':', '/']) || words[..n].contains(&"and") { return words[n + usize::from(bar)..].join(" ") }
    }
    for n in 2..words.len().saturating_sub(1) {
        let before = words[n - 1];
        let by = matches!(before, "By" | "by" | "BY");
        if !by && (before.ends_with(['-', '–', '(', '/']) || before.chars().count() <= 4 && before.chars().all(|c| c.is_lowercase() || c == '.')) || words[n].starts_with('(') { continue }
        let (count, initial) = book.names(&words[n..], by);
        if count == 0 || n + count != words.len() { continue }
        // « … Bittmar, and Edmond B. Sung » : le début des noms n'a pas été reconnu, ne pas les couper au milieu.
        if !by && initial && before.chars().skip(1).any(char::is_lowercase) && before.starts_with(char::is_uppercase) && !before.ends_with([':', '.', ',']) && !book.common(before.trim_matches(|c: char| !c.is_alphabetic())) { return e.title.clone() }
        let title = words[..n - usize::from(by)].join(" ");
        if numbering(&title).2.chars().filter(|c| c.is_alphabetic()).count() < 5 { return e.title.clone() }
        let names = squash(&words[n..].concat());
        let line = |l: &str| names.starts_with(&squash(l)) && squash(l).chars().count() >= 5 || squash(l) == names;
        let capitals = |t: &str| !t.chars().any(char::is_lowercase);
        if by || initial || items[e.from + 1..=e.to.max(e.from + 1).min(items.len() - 1)].iter().any(|i| line(&i.text)) && e.to > e.from
            || capitals(numbering(&title).2) && !capitals(&words[n..].concat()) || book.at(e.page).is_some_and(|at| book.leaves[at].rows.iter().take(12).any(|r| line(r.rest))) { return title }
        return e.title.clone();
    }
    e.title.clone()
}

/// Recolle un mot que la lecture a coupé (« Conducti f »), si la page le porte entier.
fn mend(book: &Book, e: &Entry) -> String {
    let words: Vec<&str> = e.title.split_whitespace().collect();
    let bit = |w: &str| w.chars().count() == 1 && w.chars().all(char::is_lowercase);
    if !words.iter().any(|w| bit(w)) { return e.title.clone() }
    let near: HashSet<String> = [e.page, e.page + 1].iter().filter_map(|p| book.at(*p)).flat_map(|at| &book.leaves[at].lines)
        .flat_map(|l| l.split(|c: char| !c.is_alphanumeric())).map(str::to_lowercase).collect();
    let mut out: Vec<String> = vec![];
    for w in words {
        if bit(w) && let Some(b) = out.last_mut() && b.chars().count() >= 4 && b.chars().all(char::is_alphabetic) && (near.contains(&format!("{b}{w}").to_lowercase()) || book.common(&format!("{b}{w}"))) { *b += w; }
        else { out.push(w.to_owned()); }
    }
    out.join(" ")
}

fn entry(book: &Book, h: &Hit, title: String) -> Entry {
    let (mut mark, _, _) = numbering(&title);
    let mut title = title;
    if mark == Mark::None {
        // Le sommaire a perdu ses numéros (une colonne à part) ; la page les a gardés.
        let (there, number) = book.number_of(h.at, h.row);
        mark = there;
        if let Mark::Digits(_) = there { title = format!("{number} {title}"); }
    }
    Entry { from: h.from, to: h.to, title, mark, page: h.page, seen: true }
}

/// Les lignes sans numéro entre deux titres placés : un chapitre dont seules les sections ont une
/// page. Retrouvé seul sur sa ligne entre ses deux voisins, ou rien.
fn between(book: &Book, run: &std::ops::Range<usize>, items: &[Item], entries: &mut Vec<Entry>) {
    let mut added = vec![];
    for w in 0..entries.len() {
        let low = if w == 0 { continue } else { &entries[w - 1] };
        let high = &entries[w];
        let mut from = low.to + 1;
        while from < high.from {
            let found = (from..high.from.min(from + WRAP)).rev().find_map(|to| {
                if (from..=to).any(|i| items[i].printed.is_some()) { return None }
                let t = join(&items[from..=to]);
                let (_, _, rest) = numbering(&t);
                let key = squash(rest);
                if key.chars().count() < 6 || matches!(key.as_str(), "chapter" | "chapitre" | "section" | "partie" | "appendix") || people(&t) || bare_label(&t) { return None }
                // En haut de sa page, ou numéroté : au milieu, une ligne pareille peut être une phrase.
                let hit = book.find(&key, run).into_iter().find(|(at, row)| {
                    let p = book.leaves[*at].page;
                    p >= low.page && p <= high.page && p + 3 >= high.page && (*row < 6 || book.number_of(*at, *row).0 != Mark::None)
                })?;
                let h = Hit { item: to, from, to, at: hit.0, row: hit.1, page: book.leaves[hit.0].page, offset: None, weight: 1.0 };
                Some(entry(book, &h, t))
            });
            match found { Some(e) => { from = e.to + 1; added.push(e); } None => from += 1 }
        }
    }
    // Trois titres ajoutés sur une même page : elle les annonce, elle ne les porte pas.
    let mut on: HashMap<u32, usize> = HashMap::new();
    for e in &added { *on.entry(e.page).or_default() += 1; }
    added.retain(|e| on[&e.page] < 3);
    entries.extend(added);
    entries.sort_by_key(|e| e.from);
}

/// La meilleure suite de places, dans l'ordre du sommaire et des pages.
fn chain(all: &[Hit], cost: impl Fn(&Hit, &Hit) -> f64) -> Vec<Hit> {
    let mut score: Vec<(f64, usize)> = Vec::with_capacity(all.len());
    for (n, h) in all.iter().enumerate() {
        let mut best = (h.weight, usize::MAX);
        for m in (n.saturating_sub(1500)..n).rev() {
            let p = &all[m];
            if p.to >= h.from || p.item >= h.item || p.page > h.page { continue }
            let s = score[m].0 + h.weight - cost(p, h);
            if s > best.0 { best = (s, m); }
        }
        score.push(best);
    }
    let Some(mut at) = (0..all.len()).max_by(|a, b| score[*a].0.total_cmp(&score[*b].0).then(b.cmp(a))) else { return vec![] };
    let mut out = vec![all[at]];
    while score[at].1 != usize::MAX { at = score[at].1; out.push(all[at]); }
    out.reverse();
    out
}

/// Un sommaire sans numéros de page, ou dont la lecture les a mis à part : l'ordre des titres seul.
fn unnumbered(book: &Book, run: &std::ops::Range<usize>, items: &[Item]) -> Option<Contents> {
    let mut all = vec![];
    for n in 0..items.len() {
        for from in n.saturating_sub(WRAP - 1)..=n { hits(book, run, items, n, from, n, &mut all); }
    }
    // Une page qui porte beaucoup de ces titres est un autre sommaire : celui d'un chapitre.
    let mut titles: HashMap<usize, HashSet<usize>> = HashMap::new();
    let mut places: HashMap<usize, HashSet<usize>> = HashMap::new();
    for h in &all { titles.entry(h.at).or_default().insert(h.item); places.entry(h.item).or_default().insert(h.at); }
    all.retain(|h| titles[&h.at].len() <= 5);
    // Un titre sur deux lignes vaut ses deux lignes : sinon chacune passerait pour un titre.
    // À égalité, la première place : les titres reviennent dans les corrigés et les résumés.
    let mut nth: HashMap<(usize, usize), usize> = HashMap::new();
    for h in &mut all {
        let n = nth.entry((h.from, h.to)).or_default();
        h.offset = None;
        h.weight = (h.weight + (h.to - h.from) as f64) / (places[&h.item].len() as f64).sqrt() - 0.02 * (*n).min(10) as f64;
        *n += 1;
    }
    let chain = chain(&all, |_, _| 0.0);
    let entries: Vec<Entry> = chain.iter().map(|h| entry(book, h, join(&items[h.from..=h.to]))).collect();
    let (first, last) = (chain.first()?.from, chain.last()?.to);
    let used: usize = chain.iter().map(|h| h.to - h.from + 1).sum();
    let bare = items[first..=last].iter().filter(|i| i.text.chars().filter(|c| c.is_alphabetic()).count() < 3 || people(&i.text)).count();
    let seen = entries.len();
    let listed = seen + (last + 1 - first).saturating_sub(used + bare);
    judge(book, run, items, entries, seen, listed, false)
}

fn judge(book: &Book, run: &std::ops::Range<usize>, items: &[Item], mut entries: Vec<Entry>, seen: usize, listed: usize, numbered: bool) -> Option<Contents> {
    // Peu de titres : ils doivent presque tous se retrouver.
    let (few, share) = if numbered { (4, if seen < 6 { 0.8 } else if seen < 12 { 0.65 } else if seen < 25 { 0.5 } else { 0.33 }) } else { (8, 0.5) };
    if seen < few || (seen as f64) < share * listed as f64 { return None }
    entries.sort_by_key(|e| e.page);
    stray_numbers(&mut entries);
    let span = entries.last()?.page - entries[0].page;
    let (first, count) = (f64::from(entries[0].page), f64::from(book.count));
    // Un morceau de sommaire, ou celui d'un seul article.
    if f64::from(span) < 0.4 * count || first > 0.35 * count { return None }
    // Un index est rangé par ordre alphabétique ; deux colonnes lues ensemble ne font pas des titres.
    let keys: Vec<String> = entries.iter().map(|e| squash(numbering(&e.title).2)).collect();
    let sorted = keys.windows(2).filter(|w| w[0].chars().next() <= w[1].chars().next()).count();
    if keys.len() >= 4 && sorted * 100 >= 85 * (keys.len() - 1) && keys[0].chars().next() != keys[keys.len() - 1].chars().next() { return None }
    if entries.iter().filter(|e| MIXED.is_match(numbering(&e.title).2)).count() * 5 > entries.len() { return None }
    polish(book, items, &mut entries);
    let levels = levels(&entries);
    let chapters: Vec<Chapter> = entries.iter().zip(levels).map(|(e, level)| Chapter { page: e.page, level, title: tidy(&e.title) }).collect();
    let proven = entries.iter().map(|e| e.seen).collect();
    Some(Contents { proven, chapters, seen, listed, page: book.leaves[run.start].page, numbered })
}

/// Un numéro que ni le chapitre d'avant ni celui d'après ne continue est un numéro de page égaré.
fn stray_numbers(entries: &mut [Entry]) {
    let numbers: HashSet<i64> = entries.iter().filter(|e| matches!(e.mark, Mark::Digits(1) | Mark::Point)).filter_map(|e| numbering(&e.title).1.parse().ok()).collect();
    for e in entries.iter_mut().filter(|e| matches!(e.mark, Mark::Digits(1) | Mark::Point)) {
        let (_, n, rest) = numbering(&e.title);
        if rest.is_empty() || n.parse::<i64>().is_ok_and(|n| numbers.contains(&(n - 1)) || numbers.contains(&(n + 1))) { continue }
        (e.title, e.mark) = (rest.to_owned(), Mark::None);
    }
}

fn tidy(t: &str) -> String {
    let t = text::plain_letters(&t.split_whitespace().collect::<Vec<_>>().join(" "));
    text::prefix(t.trim_end_matches([' ', '.', ',', ';', ':', '·', '-', '–', '/', '"', '|', '•', '*', '_', '\\', '\'']), MAX_TITLE).to_owned()
}

fn levels(entries: &[Entry]) -> Vec<u8> {
    let count = |f: fn(&Mark) -> bool| entries.iter().filter(|e| f(&e.mark)).count();
    let dotted = count(|m| matches!(m, Mark::Digits(2..))) >= 3;
    // « 1. » qui recommence sous « 1 » compte des sections ; sinon les deux écritures se valent.
    let restarts = entries.iter().filter(|e| e.mark == Mark::Point && numbering(&e.title).1 == "1").count() >= 2;
    let rows: Vec<Mark> = entries.iter().map(|e| if e.mark == Mark::Point && (dotted || !restarts) { Mark::Digits(1) } else { e.mark }).collect();
    let roman = rows.iter().position(|m| *m == Mark::Roman);
    // « I. Première partie » au-dessus de « 1 Chapitre » et de « 1.1 ».
    let parts = count(|m| *m == Mark::Part) >= 2
        || dotted && count(|m| *m == Mark::Roman) >= 2 && roman < rows.iter().position(|m| matches!(m, Mark::Digits(1) | Mark::Chapter));
    let base = u8::from(parts);
    // « A. » qui recommence sous « 1.1 » le divise ; une seule suite de lettres est faite d'annexes.
    let nested = dotted && entries.iter().filter(|e| e.mark == Mark::Letter && numbering(&e.title).1 == "A").count() >= 2;
    let mut last_digits = base + 1;
    let numbered = |e: &Entry| e.mark != Mark::None;
    let first = entries.iter().position(numbered);
    let last = entries.iter().rposition(numbered);
    // Sans rangs écrits (« I. », « A. », « 1. »), l'ordre où les genres apparaissent.
    let mut order: Vec<Mark> = vec![];
    if !dotted {
        // Ce qui recommence (« I. » dans chaque chapitre) est dessous ce qui ne recommence pas (« 2 », « 3 »).
        let first = |m: Mark| entries.iter().zip(&rows).filter(|(e, r)| **r == m && matches!(numbering(&e.title).1.as_str(), "1" | "I" | "A")).count();
        if count(|m| *m == Mark::Chapter) > 0 { order.push(Mark::Chapter); }
        for m in &rows { if !matches!(m, Mark::None | Mark::Part | Mark::Appendix) && !order.contains(m) { order.push(*m); } }
        order.sort_by_key(|m| first(*m) >= 2);
    }
    let mut out: Vec<u8> = vec![];
    let mut around = 1;
    for (n, e) in entries.iter().enumerate() {
        let level = match rows[n] {
            Mark::Part => 1,
            Mark::Chapter | Mark::Appendix => base + 1,
            Mark::None if first.is_none_or(|f| n < f) || last.is_none_or(|l| n > l) => 1,
            Mark::None => (around + 1).min(base + 3),
            Mark::Digits(d) if dotted => base + d,
            Mark::Roman if dotted => 1,
            Mark::Letter if nested => last_digits + 1,
            Mark::Letter if dotted => base + 1,
            m => base + 1 + order.iter().position(|o| *o == m).unwrap_or(0) as u8,
        };
        if matches!(rows[n], Mark::Digits(_)) { last_digits = level; }
        if numbered(e) { around = level; }
        out.push(level.min(out.last().map_or(1, |l| l + 1)).max(1));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAN: &[(&str, u32)] = &[
        ("1 Les colloïdes", 1), ("1.1 Forces en présence", 2), ("1.2 Stabilité d'une suspension", 8), ("2 Mouillage des surfaces", 15),
        ("2.1 Angle de contact", 16), ("2.2 Hystérésis du mouillage", 23), ("3 Gels et réseaux", 31), ("3.1 Seuil de percolation", 34),
        ("3.2 Élasticité entropique", 40), ("Index", 52),
    ];
    /// Le livre imaginaire : quatre pages liminaires, un titre courant, chaque titre sur sa page.
    fn book(contents: &str) -> Vec<(u32, String)> {
        let mut out = vec![(1, "Traité imaginaire de la matière molle".into()), (2, "Tous droits réservés".into()), (3, contents.to_owned()), (4, "Remerciements à personne en particulier.".into())];
        for n in 1..=56u32 {
            let chapter = PLAN.iter().rev().find(|(t, p)| *p < n && !t[1..].starts_with('.')).map_or("", |(t, _)| &t[2..]);
            let titles: Vec<&str> = PLAN.iter().filter(|(_, p)| *p == n).map(|(t, _)| *t).collect();
            out.push((n + 4, format!("{chapter} {n}\nUne phrase ordinaire qui parle de tout et de rien, ligne après ligne.\n{}\nLa suite du texte reprend ici sans rien annoncer de neuf.", titles.join("\n"))));
        }
        out
    }
    fn found(contents: &str) -> Option<Vec<(u32, u8, String)>> {
        rebuild(&book(contents), 60, &HashMap::new()).map(|c| c.chapters.into_iter().map(|c| (c.page, c.level, c.title)).collect())
    }
    fn expected() -> Vec<(u32, u8, String)> {
        PLAN.iter().map(|(t, p)| (p + 4, if t[1..].starts_with('.') { 2 } else { 1 }, (*t).to_owned())).collect()
    }
    fn lines(f: impl Fn(&str, u32) -> String) -> String { PLAN.iter().map(|(t, p)| f(t, *p)).collect::<Vec<_>>().join("\n") }

    #[test]
    fn un_sommaire_numerote_donne_les_pages_reelles() {
        assert_eq!(found(&format!("Table des matières\n{}", lines(|t, p| format!("{t} . . . . . . {p}")))), Some(expected()));
        // Le numéro sur sa propre ligne, comme le rendent certains PDF.
        assert_eq!(found(&format!("SOMMAIRE\n{}", lines(|t, p| format!("{t}\n{p}")))), Some(expected()));
    }
    #[test]
    fn un_titre_mal_lu_se_place_par_ses_voisins() {
        let got = found(&format!("Contents\n{}", lines(|t, p| format!("{} {p}", t.replace("Angle de contact", "Angie de c0ntact"))))).unwrap();
        assert_eq!((got[4].0, got.len()), (20, PLAN.len()));
    }
    #[test]
    fn sans_numeros_de_page_l_ordre_suffit() {
        let got = found(&format!("Contents\n{}", lines(|t, _| t.to_owned()))).unwrap();
        assert_eq!(got.iter().map(|c| c.0).collect::<Vec<_>>(), expected().iter().map(|c| c.0).collect::<Vec<_>>());
    }
    #[test]
    fn rien_plutot_que_du_faux() {
        // Le sommaire d'un autre livre, un index, un tableau, pas de sommaire.
        assert_eq!(found("Contents\nPlasma froid 3\nGaz rares 9\nDécharge couronne 17\nSondes électriques 24\nArcs soufflés 33\nTorches 41\nParois 50"), None);
        assert_eq!(found("Contents\nAngle de contact 16\nÉlasticité entropique 40\nForces en présence 2\nGels et réseaux 31\nLes colloïdes 1\nMouillage des surfaces 15\nSeuil de percolation 34"), None);
        assert_eq!(found("Mesure 12\nMesure 14\nMesure 15\nMesure 19\nMesure 22\nMesure 30"), None);
        assert_eq!(found("Une page de prose."), None);
        assert_eq!(rebuild(&[], 0, &HashMap::new()), None);
    }
    #[test]
    fn numerotations() {
        let n = |l| { let (m, n, r) = numbering(l); (m, n, r.to_owned()) };
        assert_eq!(n("2.3.1 Angle"), (Mark::Digits(3), "2.3.1".into(), "Angle".into()));
        assert_eq!(n("Chapitre IV : Gels"), (Mark::Chapter, "IV".into(), "Gels".into()));
        assert_eq!(n("Part Two Methods"), (Mark::Part, "TWO".into(), "Methods".into()));
        assert_eq!(n("II KERNELS").0, Mark::Roman);
        assert_eq!(n("A model of gels").0, Mark::None);
        assert_eq!(n("1-Ethyl-3-methyl").0, Mark::None);
        assert!(people("J. H. Bourdel and P. Vernois") && people("By Paul Vernois") && !people("Angle de contact") && !people("X-Ray Sources"));
    }

    #[test]
    fn le_rattrapage_ne_passe_qu_une_fois_et_respecte_les_vraies_tables() {
        use fouine_core::{DocMeta, DocRecord, DocState, Extraction, OcrState, PageSource, PageText};
        let d = tempfile::tempdir().unwrap();
        let store = Store::open(&d.path().join("base.db")).unwrap();
        let contents = format!("Contents\n{}", lines(|t, p| format!("{t} {p}")));
        let file = |name: &str, chapters: Vec<Chapter>, scanned: bool| {
            let id = store.upsert_doc(&DocRecord { vol_uuid: "V".into(), rel_path: name.into(), ext: "pdf".into(), top_folder: "L".into(), size: 1, mtime: 1.0,
                n_pages: 0, state: DocState::Discovered, ocr_state: OcrState::NotNeeded, lang: None, err: None, inode: 0, doc_date: None }).unwrap();
            let pages = book(&contents).into_iter().filter(|p| !scanned || p.0 != 3).map(|(page, text)| PageText { page, text, source: PageSource::Native }).collect();
            store.store_extraction(id, &Extraction { pages, page_count: 60, ocr_candidates: if scanned { vec![3] } else { vec![] },
                meta: DocMeta { chapters, ..Default::default() } }, 1).unwrap();
            id
        };
        let run = || catch_up(&store, 2, &|| false, |f| store.file_contents(f)).unwrap();
        let own = vec![Chapter { page: 9, level: 1, title: "Le seul".into() }];
        let (without, with, scan) = (file("a.pdf", vec![], false), file("b.pdf", own.clone(), false), file("c.pdf", vec![], true));
        assert_eq!((run(), run()), ((2, 1), (0, 0)));
        assert_eq!(store.chapters(without).unwrap().len(), PLAN.len());
        assert_eq!(store.chapters(with).unwrap(), own);
        assert_eq!([without, with, scan].map(|i| store.contents_rebuilt(i).unwrap()), [true, false, false]);
        // Le sommaire scanné vient d'être reconnu.
        let read = fouine_core::OcrPage { text: contents.clone(), lines: vec![], engine: fouine_core::OcrEngineId::PaddleOcr, engine_rev: "1".into(), mean_confidence: 0.9 };
        store.complete_ocr(scan, 3, &read).unwrap();
        assert_eq!((run(), run()), ((1, 1), (0, 0)));
        assert!(store.contents_rebuilt(scan).unwrap());
        // Relu avec une table à lui : la sienne remplace, et plus rien n'y touche.
        file("a.pdf", own.clone(), false);
        assert_eq!((run(), store.chapters(without).unwrap(), store.contents_rebuilt(without).unwrap()), ((0, 0), own, false));
        // Arrêté avant de commencer : tout reste à faire.
        file("d.pdf", vec![], false);
        assert_eq!(catch_up(&store, 2, &|| true, |f| store.file_contents(f)).unwrap(), (0, 0));
        assert_eq!(run(), (1, 1));
    }

    /// Un recueil : auteurs sous les titres ou collés à eux, en-tête de colonne, mots doublés.
    #[test]
    fn des_titres_sans_auteurs_ni_reperes() {
        let plan: &[(&str, &str, u32)] = &[("1 Forces et suspensions", "By B.F. Tremblor and S. Quillonec (With 2 Figures)", 1), ("2 Mouillage des surfaces", "R. J. Gavrillon", 13),
            ("3 Gels et réseaux aqueux", "S. De Bonnefoi, M. Dilombre, and C. Gorsic (With 34 Figures)", 25), ("4 Transport dans les pores", "Ernesto Vallombre", 37), ("5 Mesures optiques", "H. Zéphirin", 49)];
        let contents = format!("Contents\nChapter\n{}", plan.iter().map(|(t, a, p)| match p {
            13 | 49 => format!("{t} {a} {p}"),
            25 => format!("3 Gels et réseaux aqueux aqueux\n{a} {p}"),
            _ => format!("{t} {p}\n{a}"),
        }).collect::<Vec<_>>().join("\n"));
        let mut pages = vec![(1, "Un recueil".to_owned()), (2, contents)];
        for n in 1..=58u32 {
            let head = plan.iter().find(|x| x.2 == n).map_or(String::new(), |(t, a, _)| format!("{t}\n{a}\n"));
            pages.push((n + 2, format!("{head}Le texte va son chemin, des forces aux mesures, sans nommer personne.\n{n}")));
        }
        let got = rebuild(&pages, 60, &HashMap::new()).unwrap().chapters;
        assert_eq!(got.iter().map(|c| (c.page, c.title.as_str())).collect::<Vec<_>>(), plan.iter().map(|x| (x.2 + 2, x.0)).collect::<Vec<_>>());
    }
    #[test]
    fn mots_doubles() {
        for (from, to) in [("acids and superacids superacids", "acids and superacids"), ("quantum- chemical quantumchemical methods", "quantumchemical methods"),
                           ("Fruits, légumes, légumes secs", "Fruits, légumes, légumes secs"), ("a a priori", "a a priori"), ("Renormalized Renormalized, extended", "Renormalized, extended")] {
            assert_eq!(undouble(from), to);
        }
    }
    #[test]
    fn des_noms_et_des_titres() {
        let pages = vec![(1, "electrode surfaces band marsh summary\ncapitan@exemple.fr".to_owned())];
        let b = Book::new(&pages, 1);
        for l in ["By P. Marsh", "S. De Benoît, M. Dilombre, and C. Gorsic", "Ivan Shalimov and Boris Tarkhanov", "D. Capitan"] { assert!(b.only_names(l, false), "{l}"); }
        for l in ["B. Summary", "Electrode Surfaces", "Monte Carlo", "By Electrode", "Surfaces of J. Gibbon"] { assert!(!b.only_names(l, false), "{l}"); }
        assert!(b.only_names("Lina Wong", true) && !b.only_names("Band Surfaces", true));
    }
    /// Annoncé au milieu du chapitre d'avant, il commence avec sa première section.
    #[test]
    fn un_chapitre_commence_avec_sa_premiere_section() {
        let mut pages = book("");
        pages[14].1 += "\nGels et réseaux";
        for n in 0..12 { let p = &mut pages[34 - n].1; *p = p.replace("3 Gels et réseaux", ""); }
        let b = Book::new(&pages, 60);
        let e = |title: &str, page| Entry { from: 0, to: 0, title: title.into(), mark: numbering(title).0, page, seen: true };
        let mut entries = vec![e("2 Mouillage des surfaces", 14), e("3 Gels et réseaux", 15), e("3.1 Seuil de percolation", 38)];
        polish(&b, &[Item { text: String::new(), printed: None }], &mut entries);
        assert_eq!(entries.iter().map(|e| e.page).collect::<Vec<_>>(), [14, 38, 38]);
    }
}
