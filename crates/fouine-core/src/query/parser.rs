//! De la saisie à l'expression FTS5.
//!
//! `azote reduction` = ET ; `"gaz parfait"` ; `spectro*` ; `-biologie` (écarte le DOCUMENT) ;
//! `pres:5 a b` ; filtres `dossier:` `ext:` `nom:` `chemin:`, qui s'excluent avec un tiret ;
//! `texte:mot` ignore le nom du fichier. Chaque préfixe a son alias anglais.
//!
//! Un mot se cherche sans ce que la phrase lui a collé : `l'azote`, `polyester ?`, `Young's`,
//! `produit-elle` (voir [`core_word`]).
use super::{SearchQuery, morphology, stem};
use crate::{FouineError, number, relpath, text};
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QueryError {
    PrefixTooShort(String),
    Empty,
    ExclusionOnly,
    /// `AND`, `OR`, `NOT`, `NEAR(` tapés tels quels.
    Operator(String),
    UnknownFolder { asked: String, known: Vec<String> },
    /// Aucun document de ce type : le filtre rendrait zéro, lu « rien sur le sujet ».
    UnknownExtension { asked: String, known: Vec<String> },
    /// `type:pdf` : ressemble à un filtre et n'en est pas un.
    UnknownPrefix(String),
    /// `-texte:mot`, `-pres:5` : un filtre qui ne s'exclut pas.
    NotExcludable(String),
}

const FILTERS: &str = "dossier:/folder:, ext:, pres:/near:, nom:/name:, texte:/body:, chemin:/path:";
const EXCLUDABLE: &str = "dossier:/folder:, ext:, nom:/name:, chemin:/path:";

impl fmt::Display for QueryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PrefixTooShort(_) => f.write_str("prefix too short, give at least 4 letters"),
            Self::Empty => f.write_str("empty query: give at least one term to search for"),
            Self::ExclusionOnly => f.write_str("exclusion alone (-term): add at least one term to search for"),
            Self::Operator(w) => write!(f, "“{w}” is a search operator, not a word: Fouine combines words with AND by \
                default; to exclude a word, write -word (put it in quotes to search for the word itself)"),
            Self::UnknownFolder { asked, known } => write!(f, "unknown folder “{asked}” — yours are: {}", known.join(", ")),
            Self::UnknownExtension { asked, known } => write!(f, "no “{asked}” file in this index — it holds: {}", known.join(", ")),
            Self::UnknownPrefix(p) => write!(f, "“{p}” is not a filter — filters are {FILTERS}"),
            Self::NotExcludable(p) => write!(f, "“{p}” cannot be excluded. The filters that can are {EXCLUDABLE}. \
                To leave out a word, write -word."),
        }
    }
}
impl std::error::Error for QueryError {}
impl From<QueryError> for FouineError { fn from(e: QueryError) -> Self { Self::Usage(e.to_string()) } }

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Node { Term(String), Phrase(String), Prefix(String), Not(String), Near(Vec<String>, i64) }

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedQuery {
    pub nodes: Vec<Node>,
    pub folders: Vec<String>,
    pub exts: Vec<String>,
    pub names: Vec<String>,
    pub paths: Vec<String>,
    pub folder_excludes: Vec<String>,
    pub ext_excludes: Vec<String>,
    pub name_excludes: Vec<String>,
    pub path_excludes: Vec<String>,
    /// Au moins un `texte:` : le nom du fichier ne compte pas.
    pub body_only: bool,
}

impl ParsedQuery {
    /// Mots nus et membres de `pres:`.
    pub fn terms(&self) -> Vec<String> {
        self.nodes.iter().flat_map(|n| match n {
            Node::Term(t) => vec![t.clone()],
            Node::Near(ts, _) => ts.clone(),
            _ => vec![],
        }).collect()
    }

    /// Les nœuds positifs. Les exclusions valent pour le document : voir [`Self::negative`].
    pub fn fts(&self) -> String {
        self.nodes.iter().filter_map(|n| Some(match n {
            Node::Term(t) => term_fts(t),
            Node::Phrase(p) => quote(p),
            Node::Prefix(p) => bare(p) + "*",
            Node::Near(ts, n) => format!("NEAR({}, {n})", ts.iter().map(|t| bare(t)).collect::<Vec<_>>().join(" ")),
            Node::Not(_) => return None,
        })).collect::<Vec<_>>().join(" AND ")
    }

    pub fn negative(&self) -> Option<String> {
        let out: Vec<_> = self.nodes.iter().filter_map(|n| match n { Node::Not(t) => Some(bare(t)), _ => None }).collect();
        (!out.is_empty()).then(|| out.join(" OR "))
    }

    pub fn into_query(self) -> SearchQuery {
        SearchQuery {
            terms: self.terms(), fts: self.fts(), negative: self.negative(), name_boost: !self.body_only,
            folders: self.folders, exts: self.exts, name_terms: self.names, path_contains: self.paths,
            folder_excludes: self.folder_excludes, ext_excludes: self.ext_excludes,
            name_excludes: self.name_excludes, path_excludes: self.path_excludes, ..Default::default()
        }
    }
}

/// La saisie, prête à chercher. Reste à confronter les dossiers ([`super::folders::resolve`]).
pub fn query(input: &str) -> Result<SearchQuery, QueryError> { Ok(parse(input)?.into_query()) }

#[derive(Clone, Copy, PartialEq)]
enum Filter { Folder, Ext, Near, Name, Body, Path }

const PREFIXES: [(&str, Filter); 11] = [
    ("dossier:", Filter::Folder), ("folder:", Filter::Folder), ("ext:", Filter::Ext), ("pres:", Filter::Near),
    ("near:", Filter::Near), ("nom:", Filter::Name), ("name:", Filter::Name), ("texte:", Filter::Body),
    ("body:", Filter::Body), ("chemin:", Filter::Path), ("path:", Filter::Path),
];

fn split_filter(word: &str) -> Option<(&'static str, Filter, &str)> {
    PREFIXES.iter().find_map(|(p, f)| {
        let head = word.get(..p.len())?;
        head.eq_ignore_ascii_case(p).then(|| (*p, *f, &word[p.len()..]))
    })
}

pub fn parse(input: &str) -> Result<ParsedQuery, QueryError> {
    let tokens = tokenize(input);
    let mut q = ParsedQuery::default();
    let mut i = 0;
    while let Some(token) = tokens.get(i) {
        i += 1;
        let raw = match token {
            Token::Quoted(p) => {
                if !p.trim().is_empty() { q.nodes.push(Node::Phrase(text::plain_letters(p.trim()))); }
                continue;
            }
            Token::Word(w) => w.as_str(),
        };
        // `NEAR` n'est un opérateur que devant une parenthèse.
        if raw == "NEAR" && matches!(tokens.get(i), Some(Token::Word(w)) if w.starts_with('(')) {
            return Err(QueryError::Operator("NEAR".into()));
        }
        check_operator(raw)?;
        let excluded = raw.strip_prefix('-').filter(|r| !r.is_empty());
        match split_filter(excluded.unwrap_or(raw)) {
            Some((prefix, Filter::Near | Filter::Body, _)) if excluded.is_some() =>
                return Err(QueryError::NotExcludable(prefix.into())),
            Some((_, Filter::Near, n)) => {
                let mut members = Vec::new();
                while let Some(Token::Word(w)) = tokens.get(i) {
                    if split_filter(w).is_some() || (w.len() > 1 && w.starts_with('-')) { break }
                    check_operator(w)?;
                    check_prefix(w)?;
                    members.extend(core_word(w).map(text::plain_letters));
                    i += 1;
                }
                let n = n.parse::<i64>().unwrap_or(5).max(1);
                if members.len() >= 2 { q.nodes.push(Node::Near(members, n)); }
                else { q.nodes.extend(members.pop().map(Node::Term)); }
            }
            Some((_, Filter::Body, v)) => {
                q.body_only = true;
                let v = v.trim();
                if v.contains(char::is_whitespace) { q.nodes.push(Node::Phrase(text::plain_letters(v))); }
                else if !v.is_empty() { check_operator(v)?; q.nodes.extend(word(v)?); }
            }
            Some((_, kind, v)) => {
                let v = v.trim();
                let (value, list) = match (kind, excluded.is_some()) {
                    (Filter::Ext, no) => (v.to_lowercase().trim_matches('.').to_owned(),
                                          if no { &mut q.ext_excludes } else { &mut q.exts }),
                    (Filter::Folder, false) => (v.to_owned(), &mut q.folders),
                    (Filter::Folder, true) => (v.to_owned(), &mut q.folder_excludes),
                    (Filter::Name, false) => (v.to_owned(), &mut q.names),
                    (Filter::Name, true) => (v.to_owned(), &mut q.name_excludes),
                    (_, false) => (v.to_owned(), &mut q.paths),
                    (_, true) => (v.to_owned(), &mut q.path_excludes),
                };
                if !value.is_empty() { list.push(value); }
            }
            None => if let Some(w) = excluded {
                check_prefix(w)?;
                q.nodes.extend(core_word(w).map(|w| Node::Not(text::plain_letters(w))));
            } else {
                if !raw.ends_with('*') { check_prefix(raw)?; }
                // « 1 512,50 » arrive en deux jetons.
                match joined_amount(raw, &tokens, &mut i) {
                    Some(amount) => q.nodes.push(Node::Term(amount)),
                    None => q.nodes.extend(word(raw)?),
                }
            },
        }
    }
    let positive = !q.names.is_empty() || !q.paths.is_empty() || q.nodes.iter().any(|n| !matches!(n, Node::Not(_)));
    if positive { return Ok(q) }
    let excludes = !q.nodes.is_empty()
        || [&q.folder_excludes, &q.ext_excludes, &q.name_excludes, &q.path_excludes].iter().any(|v| !v.is_empty());
    Err(if excludes { QueryError::ExclusionOnly } else { QueryError::Empty })
}

/// Mot nu ou `racine*`. Sous quatre lettres, un préfixe ramènerait la moitié de l'index.
/// `None` : rien à chercher (« ? » entre deux blancs).
fn word(w: &str) -> Result<Option<Node>, QueryError> {
    let Some(w) = core_word(w).map(text::plain_letters) else { return Ok(None) };
    match w.strip_suffix('*') {
        Some(stem) if !stem.is_empty() => {
            if text::char_count(stem) < 4 { return Err(QueryError::PrefixTooShort(stem.into())) }
            Ok(Some(Node::Prefix(stem.into())))
        }
        _ => Ok(Some(Node::Term(w))),
    }
}

/// Ce qui s'élide devant une voyelle. « aujourd'hui », « presqu'île », « quelqu'un » et
/// « prud'homme » n'y sont pas : ce sont des mots, cherchés comme une phrase.
const ELISIONS: [&str; 13] = ["l", "d", "j", "m", "t", "s", "n", "c", "qu", "jusqu", "lorsqu", "puisqu", "quoiqu"];
/// Le pronom d'une question, derrière un verbe en -t ou -d : « produit-elle », « peut-on ».
const INVERSIONS: [&str; 6] = ["il", "ils", "elle", "elles", "on", "ce"];

/// Le mot, sans la ponctuation de la phrase, l'article ou le pronom élidé, le possessif anglais ni
/// le pronom d'une question. Restaient collés, ils en faisaient une phrase entre guillemets : ni
/// pluriel, ni fautes tolérées, et plus aucun élargissement pour toute la requête. L'index coupe
/// déjà sur l'apostrophe : « azote » y trouve « l'azote ». `None` : il ne reste rien à chercher.
fn core_word(raw: &str) -> Option<&str> {
    let mut w = raw.trim_matches(|c: char| "?!,;:.…¿¡[]{}".contains(c));
    // « c(n) » garde les siennes.
    if !w.trim_start_matches('(').contains('(') { w = w.trim_end_matches(')'); }
    if !w.trim_end_matches(')').contains(')') { w = w.trim_start_matches('('); }
    w = w.trim_matches(|c: char| "?!,;:.…".contains(c));
    let elided = |head: &str| ELISIONS.iter().any(|e| head.eq_ignore_ascii_case(e));
    // « l'"énergie libre" » : l'article reste seul devant la phrase.
    if w.strip_suffix('\'').is_some_and(elided) { return None }
    w = w.trim_matches('\'');
    while let Some((head, rest)) = w.split_once('\'') && elided(head) && rest.starts_with(char::is_alphabetic) { w = rest; }
    if let Some(owner) = w.strip_suffix("'s").or_else(|| w.strip_suffix("'S")) { w = owner; }
    if let Some((verb, pronoun)) = w.rsplit_once('-') && INVERSIONS.iter().any(|i| pronoun.eq_ignore_ascii_case(i)) {
        let linked = ["-t", "-T"].iter().find_map(|t| verb.strip_suffix(t));
        // « add-on », « head-on » et « bolt-on » sont des mots anglais.
        let english = ["add", "head", "bolt"].iter().any(|v| verb.eq_ignore_ascii_case(v));
        if linked.is_some() || !english && verb.ends_with(['t', 'd', 'T', 'D']) { w = linked.unwrap_or(verb); }
    }
    w.contains(char::is_alphanumeric).then_some(w)
}

fn check_operator(raw: &str) -> Result<(), QueryError> {
    let w = raw.strip_prefix('-').filter(|r| !r.is_empty()).unwrap_or(raw);
    if ["AND", "OR", "NOT"].contains(&w) { return Err(QueryError::Operator(w.into())) }
    if w.starts_with("NEAR(") { return Err(QueryError::Operator("NEAR".into())) }
    Ok(())
}

/// `type:pdf` → `type:`. Ni une URL, ni une heure, ni une seule lettre, ni un filtre connu.
pub fn unknown_prefix(word: &str) -> Option<String> {
    let (head, value) = word.split_once(':')?;
    if text::char_count(head) < 2 || !head.chars().all(char::is_alphabetic) { return None }
    if value.is_empty() || value.starts_with('/') || split_filter(word).is_some() { return None }
    Some(head.to_lowercase() + ":")
}

fn check_prefix(w: &str) -> Result<(), QueryError> {
    unknown_prefix(w).map_or(Ok(()), |p| Err(QueryError::UnknownPrefix(p)))
}

pub(crate) fn quote(s: &str) -> String { format!("\"{}\"", s.replace('"', "\"\"")) }

/// Tel quel si FTS5 le lit comme un mot (liste blanche : `v1.2` ou `a-b` sont des erreurs de syntaxe).
fn bare(s: &str) -> String {
    let ok = !s.is_empty() && s.chars().all(|c| !c.is_ascii() || c == '_' || c.is_ascii_alphanumeric());
    if ok { s.to_owned() } else { quote(s) }
}

/// Un terme dans l'expression : tel quel, entre guillemets s'il le faut, ou les écritures d'un
/// nombre, la forme tapée d'abord.
fn term_fts(t: &str) -> String {
    match amount_forms(t) { Some(forms) => format!("({})", forms.iter().map(|f| quote(f)).collect::<Vec<_>>().join(" OR ")), None => bare(t) }
}

/// L'expression ne demande que ces termes, tous : ni phrase, ni préfixe, ni `pres:`.
pub(crate) fn is_only(terms: &[String], fts: &str) -> bool {
    !terms.is_empty() && all_of(terms) == fts
}

// Montants : le document porte « 1 512,50 », on tape « 1512,50 ».

fn is_number(s: &str) -> bool { !s.is_empty() && s.chars().all(char::is_numeric) }

/// (compact, groupé). Seulement avec une décimale : sinon une année deviendrait « 2 003 ».
fn amount_variants(term: &str) -> Option<(String, String)> {
    let mut groups: Vec<&str> = term.split(' ').collect();
    let last = groups.pop()?;
    let at = last.find([',', '.'])?;
    let (head, sep, decimals) = (&last[..at], &last[at..at + 1], &last[at + 1..]);
    groups.push(head);
    if !is_number(decimals) || !groups.iter().all(|g| is_number(g)) { return None }
    let len = |s: &str| s.chars().count();
    let grouped = if groups.len() > 1 {
        if len(groups[0]) > 3 || groups[1..].iter().any(|g| len(g) != 3) { return None }
        groups.join(" ")
    } else {
        let digits: Vec<char> = head.chars().collect();
        if digits.len() < 4 { return None }
        let first = (digits.len() - 1) % 3 + 1;
        let mut out: String = digits[..first].iter().collect();
        for chunk in digits[first..].chunks(3) { out.push(' '); out.extend(chunk); }
        out
    };
    Some((format!("{}{sep}{decimals}", groups.concat()), format!("{grouped}{sep}{decimals}")))
}

/// Les écritures d'un nombre, la forme tapée en tête : groupé ou non, et tel qu'une feuille de calcul
/// le montre quand on tape ce que montre sa barre de formule (« 0,262608695652174 » pour « 0,262608696 »).
pub(crate) fn amount_forms(t: &str) -> Option<Vec<String>> {
    let mut forms = match amount_variants(t) {
        Some((compact, grouped)) => if t.contains(' ') { vec![grouped, compact] } else { vec![compact, grouped] },
        None => vec![],
    };
    if let Some(shown) = number::as_shown(t) {
        if forms.is_empty() { forms.push(t.into()); }
        forms.push(shown);
    }
    (!forms.is_empty()).then_some(forms)
}

fn joined_amount(raw: &str, tokens: &[Token], i: &mut usize) -> Option<String> {
    if !is_number(raw) || raw.chars().count() > 3 { return None }
    let mut out = raw.to_owned();
    for (j, t) in tokens.iter().enumerate().skip(*i) {
        let Token::Word(w) = t else { return None };
        out = format!("{out} {w}");
        if is_number(w) && w.chars().count() == 3 { continue }
        amount_variants(&out)?;
        *i = j + 1;
        return Some(out);
    }
    None
}

/// Guillemets typographiques → `"`, apostrophe courbe → `'`.
pub fn normalize_quotes(input: &str) -> String {
    input.chars().map(|c| match c {
        '“' | '”' | '„' | '‟' | '«' | '»' | '″' => '"',
        '’' | '‘' | 'ʼ' => '\'',
        c => c,
    }).collect()
}

enum Token { Word(String), Quoted(String) }

fn tokenize(input: &str) -> Vec<Token> {
    let (mut out, mut cur) = (Vec::new(), String::new());
    // `dossier:"Mes cours"` : ces guillemets-là n'ouvrent pas une phrase.
    let (mut quoted, mut value) = (false, false);
    for c in relpath::normalized(&normalize_quotes(input)).chars() {
        if c == '"' {
            if !quoted {
                value = split_filter(cur.strip_prefix('-').unwrap_or(&cur)).is_some_and(|f| f.2.is_empty());
                if !value && !cur.is_empty() { out.push(Token::Word(std::mem::take(&mut cur))); }
            } else if !value { out.push(Token::Quoted(std::mem::take(&mut cur))); }
            quoted = !quoted;
        } else if c.is_whitespace() && !quoted {
            if !cur.is_empty() { out.push(Token::Word(std::mem::take(&mut cur))); }
        } else { cur.push(c); }
    }
    if !cur.is_empty() { out.push(if quoted && !value { Token::Quoted(cur) } else { Token::Word(cur) }); }
    out
}

// Quorum : peu de pages portent tous les mots, on en exige alors six sur dix.

const QUORUM_MAX_WORDS: usize = 6;
const QUORUM_FRACTION: f64 = 0.6;
/// Mots vides d'au moins quatre lettres, repliés : jamais exigés.
const STOPWORDS: &[&str] = &[
    "dans", "avec", "pour", "sans", "sous", "chez", "vers", "entre", "cette", "cettes", "celui", "celle", "ceux",
    "cela", "leur", "leurs", "mais", "donc", "alors", "comme", "quand", "aussi", "encore", "meme", "tout", "tous",
    "toute", "toutes", "autre", "autres", "plus", "moins", "tres", "bien", "peut", "peuvent", "faire", "fait", "etre",
    "etait", "sont", "soit", "avoir", "avait", "elle", "elles", "nous", "vous", "quel", "quels", "quelle", "quelles",
    "quoi", "dont", "comment", "pourquoi", "lequel", "laquelle", "ceci",
    "with", "from", "that", "this", "these", "those", "what", "which", "about", "into", "does", "have", "been", "were",
    "where", "when", "there", "their", "them", "they", "than", "then", "such", "some", "each", "other", "would",
    "could", "should", "will", "shall", "also", "very", "more", "most", "between", "under", "over", "through",
];

/// `(A AND B AND C) OR (A AND B AND D) …` ; `None` sous trois mots porteurs.
pub(crate) fn quorum_fts(terms: &[String]) -> Option<String> {
    most_of(terms.iter().filter(|t| carries_meaning(t)).map(|t| (text::char_count(t), term_fts(t))).collect())
}

/// Ni une lettre seule, ni un mot-outil : « PID » et « SN1 » en disent plus que bien des mots longs.
pub(crate) fn carries_meaning(t: &str) -> bool { text::char_count(t) >= 2 && !is_dispensable(&morphology::fold(t)) }
pub(crate) fn is_stopword(folded: &str) -> bool { STOPWORDS.contains(&folded) }
/// Un mot qui relie les autres, et n'a pas d'autre sens (« son », « or » et « est » en ont un).
pub(crate) fn is_linking(folded: &str) -> bool {
    stem::is_article(folded) || is_stopword(folded) || ["par", "sur", "ou", "que", "qui", "in", "on", "to", "for", "by", "at", "is", "are", "how"].contains(&folded)
}

/// Un mot qu'une page peut ne pas porter : la question le dit, la réponse pas toujours. Ceux qui ont
/// un autre sens n'y sont pas : « or », « son », « si », « as », « no », « can ».
pub(crate) fn is_dispensable(folded: &str) -> bool {
    const OTHERS: [&str; 26] = ["et", "ce", "ces", "cet", "se", "sa", "ses", "est", "il", "ils", "ne", "pas", "y", "qu", "s", "c", "be", "it", "its", "why",
                                "who", "do", "not", "was", "has", "sert"];
    is_linking(folded) || OTHERS.contains(&folded)
}

/// Les mots qu'une page doit porter. Une lettre seule qui finit la question compte (« vitamine C »),
/// et une question qui n'a que des mots-outils les garde.
pub(crate) fn required(terms: &[String]) -> Vec<String> {
    let last = terms.len().saturating_sub(1);
    let kept: Vec<String> = terms.iter().enumerate().filter(|(i, t)| !is_dispensable(&morphology::fold(t)) || (*i == last && last > 0 && text::char_count(t) == 1))
        .map(|(_, t)| t.clone()).collect();
    if kept.iter().all(|t| text::char_count(t) == 1) { terms.to_vec() } else { kept }
}

/// L'expression qui exige tous ces mots.
pub(crate) fn all_of(terms: &[String]) -> String { terms.iter().map(|t| term_fts(t)).collect::<Vec<_>>().join(" AND ") }

/// Six sur dix de ces expressions (longueur du terme, expression) ; `None` sous trois.
pub(crate) fn most_of(terms: Vec<(usize, String)>) -> Option<String> {
    let mut kept: Vec<_> = terms.into_iter().enumerate().collect();
    if kept.len() < 3 { return None }
    // Au-delà de six, les plus longs : ce sont les plus discriminants.
    kept.sort_by_key(|(i, t)| (std::cmp::Reverse(t.0), *i));
    kept.truncate(QUORUM_MAX_WORDS);
    kept.sort_by_key(|k| k.0);
    let words: Vec<String> = kept.into_iter().map(|k| k.1.1).collect();
    let k = (QUORUM_FRACTION * words.len() as f64).ceil() as usize;
    let mut groups = Vec::new();
    combine(&words, k, &mut Vec::new(), &mut groups);
    Some(groups.join(" OR "))
}

fn combine<'a>(words: &'a [String], k: usize, taken: &mut Vec<&'a str>, out: &mut Vec<String>) {
    if k == 0 { out.push(format!("({})", taken.join(" AND "))); return }
    for i in 0..=words.len() - k {
        taken.push(&words[i]);
        combine(&words[i + 1..], k - 1, taken, out);
        taken.pop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fts(s: &str) -> String { parse(s).unwrap().fts() }
    fn err(s: &str) -> QueryError { parse(s).unwrap_err() }

    #[test]
    fn traduction() {
        for (typed, want) in [
            ("azote reduction", "azote AND reduction"), ("\"gaz parfait\" azote", "\"gaz parfait\" AND azote"),
            ("spectro*", "spectro*"), ("pres:5 azote reduction", "NEAR(azote reduction, 5)"),
            ("NEAR:5 azote reduction", "NEAR(azote reduction, 5)"), ("pres:5 azote", "azote"),
            ("pres:3 a b ext:pdf c", "NEAR(a b, 3) AND c"),
            ("or", "or"), ("and not", "and AND not"), ("\"OR\"", "\"OR\""), ("azote NEAR carbone", "azote AND NEAR AND carbone"),
            ("c(n)", "\"c(n)\""), ("a:b", "\"a:b\""), ("sous-titre azote", "\"sous-titre\" AND azote"),
            ("https://exemple.org", "\"https://exemple.org\""), ("10:30", "\"10:30\""), ("\"type:pdf\"", "\"type:pdf\""),
            ("batch_uree.py", "\"batch_uree.py\""), ("uree.py*", "\"uree.py\"*"), ("batch_uree", "batch_uree"),
            ("re\u{301}acteur", "réacteur"), ("“gaz parfait”", "\"gaz parfait\""), ("« catalyse »", "\"catalyse\""),
            ("H₂SO₄ ﬁltration", "H2SO4 AND filtration"),
        ] { assert_eq!(fts(typed), want, "{typed}"); }
    }
    #[test]
    fn un_mot_se_cherche_sans_ce_que_la_phrase_lui_colle() {
        for (typed, want) in [
            ("l'azote", "azote"), ("L’Azote", "Azote"), ("rôle de l'eau", "rôle AND de AND eau"), ("jusqu'au", "au"),
            ("qu'est-ce que l'entropie ?", "est AND que AND entropie"), ("lorsqu'on d'abord", "on AND abord"),
            ("aujourd'hui", "\"aujourd'hui\""), ("presqu'île", "\"presqu'île\""), ("d'aujourd'hui", "\"aujourd'hui\""),
            ("quelqu'un", "\"quelqu'un\""), ("\"l'azote\"", "\"l'azote\""), ("O'Brien", "\"O'Brien\""),
            ("Young's modulus", "Young AND modulus"), ("Young’s", "Young"), ("the students' work", "the AND students AND work"),
            ("polyester ?", "polyester"), ("polyester?", "polyester"), ("azote, carbone; fer.", "azote AND carbone AND fer"),
            ("(azote)", "azote"), ("c(n),", "\"c(n)\""), ("Fe(OH)3", "\"Fe(OH)3\""), ("CH3(CH2)2", "\"CH3(CH2)2\""), ("définition:", "définition"),
            ("l'\"énergie libre\"", "\"énergie libre\""), ("l'hydro*", "hydro*"), ("azote / carbone", "azote AND carbone"),
            ("produit-elle", "produit"), ("y a-t-il", "y AND a"), ("peut-on", "peut"), ("Saint-Malo", "\"Saint-Malo\""),
            ("add-ons", "\"add-ons\""), ("add-on", "\"add-on\""), ("rendez-vous", "\"rendez-vous\""), ("pres:5 l'eau d’azote", "NEAR(eau azote, 5)"),
            ("texte:l'azote", "azote"), ("C++ 50%", "\"C++\" AND \"50%\""), ("1512,50 ?", "(\"1512,50\" OR \"1 512,50\")"), ("0.262608695652174", "(\"0.262608695652174\" OR \"0,262608696\")"), ("3.10", "\"3.10\""),
        ] { assert_eq!(fts(typed), want, "{typed}"); }
        assert_eq!(query("azote -l'eau").unwrap().negative.as_deref(), Some("eau"));
        assert_eq!((err("?"), err("- ' …")), (QueryError::Empty, QueryError::Empty));
        assert_eq!(err("l'eau*"), QueryError::PrefixTooShort("eau".into()));
    }
    #[test]
    fn montants() {
        for (typed, want) in [
            ("1512,50", "(\"1512,50\" OR \"1 512,50\")"), ("1 512,50", "(\"1 512,50\" OR \"1512,50\")"),
            ("12345,67", "(\"12345,67\" OR \"12 345,67\")"), ("1 234 567.8", "(\"1 234 567.8\" OR \"1234567.8\")"),
            ("facture 1 512,50", "facture AND (\"1 512,50\" OR \"1512,50\")"), ("2003", "2003"),
            ("512,50", "\"512,50\""), ("1 512", "1 AND 512"), ("12 mars", "12 AND mars"),
        ] { assert_eq!(fts(typed), want, "{typed}"); }
    }
    #[test]
    fn filtres_et_exclusions() {
        let q = query("dossier:\"Mes cours\" ext:.PDF nom:rapport chemin:Offres enthalpie").unwrap();
        assert_eq!((q.fts.as_str(), &q.folders[0][..], &q.exts[0][..], &q.name_terms[0][..], &q.path_contains[0][..]),
                   ("enthalpie", "Mes cours", "pdf", "rapport", "Offres"));
        assert_eq!(parse("x folder:\"Mes cours").unwrap().folders, ["Mes cours"]);
        assert_eq!(parse("dossier:«\u{202f}Mes cours\u{202f}» x").unwrap().folders, ["Mes cours"]);
        let q = query("azote -biologie -v1.2 -ext:md -nom:brouillon -dossier:X -path:\"a b\"").unwrap();
        assert_eq!((q.fts.as_str(), q.negative.as_deref()), ("azote", Some("biologie OR \"v1.2\"")));
        assert_eq!((q.ext_excludes, q.name_excludes, q.folder_excludes, q.path_excludes),
                   (vec!["md".into()], vec!["brouillon".into()], vec!["X".into()], vec!["a b".to_string()]));
        let q = query("texte:rapport annuel").unwrap();
        assert!(!q.name_boost && q.fts == "rapport AND annuel" && q.terms == ["rapport", "annuel"]);
        assert_eq!(parse("body:\"gaz parfait\"").unwrap().nodes, [Node::Phrase("gaz parfait".into())]);
        assert!(query("nom:rapport").unwrap().searches_names_only());
    }
    #[test]
    fn refus() {
        assert_eq!(err("abc*"), QueryError::PrefixTooShort("abc".into()));
        for s in ["", "  ", "dossier:Cours", "nom:"] { assert_eq!(err(s), QueryError::Empty, "{s}"); }
        for s in ["-biologie", "-ext:md", "-10:30"] { assert_eq!(err(s), QueryError::ExclusionOnly, "{s}"); }
        for s in ["a OR b", "a -OR", "pres:3 a OR b", "texte:OR"] { assert_eq!(err(s), QueryError::Operator("OR".into()), "{s}"); }
        for s in ["NEAR(a b, 5)", "NEAR (a b, 5)"] { assert_eq!(err(s), QueryError::Operator("NEAR".into()), "{s}"); }
        for s in ["azote type:pdf", "pres:5 azote Type:pdf", "azote -type:pdf"] {
            assert_eq!(err(s), QueryError::UnknownPrefix("type:".into()), "{s}");
        }
        assert_eq!(err("a -texte:b"), QueryError::NotExcludable("texte:".into()));
        assert_eq!(FouineError::from(err("a -pres:5")).exit_code(), 64);
    }
    #[test]
    fn quorum() {
        let q = |s: &str| quorum_fts(&s.split(' ').map(String::from).collect::<Vec<_>>());
        assert_eq!(q("chaleur degagee reaction").unwrap(),
                   "(chaleur AND degagee) OR (chaleur AND reaction) OR (degagee AND reaction)");
        assert_eq!(q("la chaleur dans une réaction"), None);
        assert_eq!(q("aaaa bbbbb cccccc ddddddd eeeeeeee fffffffff gggggggggg").unwrap().matches(" OR ").count(), 14);
        assert!(!q("aaaa bbbbb cccccc ddddddd eeeeeeee fffffffff gggggggggg").unwrap().contains("aaaa"));
    }
}
