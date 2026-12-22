//! La recherche : une requête FTS5, des bonus de classement, puis la tranche demandée.
//!
//! Trois règles tiennent tout le fichier. `doc_id` et `page` se tirent du ROWID : lire les
//! colonnes de `page_fts` relirait le texte de chaque page. Les filtres s'appliquent DANS la
//! sous-requête FTS, avant `LIMIT`. Extraits et chemins ne se lisent que pour la tranche rendue.
use super::morphology::{self, Expansions};
use super::parser::{self, quote};
use super::{FacetKey, FuzzyMode, FuzzyScope, Hit, SearchQuery, SearchResults, UNDETERMINED_LANGUAGE, fuzzy, place, toc};
use crate::store::{bm25, page_meta};
use crate::{DocumentListing, PageSource, Result, Store, schema, text};
use rusqlite::types::Value;
use rusqlite::{Connection, OptionalExtension, params_from_iter};
use std::collections::{HashMap, HashSet};
use std::time::Instant;

/// En mode `auto`, les orthographes proches n'entrent que sous ce nombre de pages exactes.
const AUTO_FUZZY_THRESHOLD: i64 = 20;
pub(crate) const FUZZY_VARIANT_CAP: usize = 12;
/// Trois mots à trois formes : au-delà, la phrase ne se cherche que telle que tapée.
const PROBE_COMBINATIONS_CAP: usize = 27;
const PER_DOC: i64 = schema::PAGES_PER_DOC;
/// Les pages trouvées se lisent en seize tranches d'autant de pages de l'index, que se
/// partagent les lecteurs (un par cœur, au plus six : huit ne gagnent plus rien), à partir de
/// tant de pages dans l'index.
const SCAN_PIECES: i64 = 16;
const SCAN_WORKERS_MAX: usize = 6;
const SCAN_SPLIT_FROM: i64 = 20_000;
/// Pages trouvées au-delà desquelles le reste se lit en parallèle : en deçà, des fils et des
/// lecteurs neufs (ceux d'une commande d'un coup) coûtent plus que bm25 ne gagne.
pub(super) const SCAN_PARALLEL_FROM: usize = 2000;
const SCAN_CUTS_KEPT: std::time::Duration = std::time::Duration::from_secs(300);
/// Les extraits se partagent entre au plus quatre lecteurs, trois pages au moins chacun.
const SNIPPET_READERS: usize = 4;
const SNIPPETS_PER_READER: usize = 3;

type Args = Vec<Value>;
/// Les valeurs d'une facette et leur nombre de pages, la plus fournie d'abord.
pub type FacetValues = Vec<(String, i64)>;

fn text_args(v: &[String]) -> impl Iterator<Item = Value> { v.iter().map(|s| Value::Text(s.clone())) }
fn lower_args(v: &[String]) -> impl Iterator<Item = Value> { v.iter().map(|s| Value::Text(s.to_lowercase())) }
fn marks(n: usize) -> String { vec!["?"; n].join(",") }
fn list<T: ToString>(v: impl IntoIterator<Item = T>) -> String { v.into_iter().map(|x| x.to_string()).collect::<Vec<_>>().join(",") }

impl Store {
    /// Où couper l'index en tranches d'autant de pages : début de la deuxième, de la troisième…
    /// Revu toutes les cinq minutes ; une coupe vieillie déséquilibre, elle n'oublie rien.
    fn scan_cuts(&self, c: &Connection) -> Result<Vec<i64>> {
        let mut kept = self.scan_cuts.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some((_, cuts)) = kept.as_ref().filter(|k| k.0.elapsed() < SCAN_CUTS_KEPT) { return Ok(cuts.clone()) }
        let docs: Vec<(i64, i64)> = c.prepare("SELECT id, n_pages FROM docs WHERE n_pages > 0 ORDER BY id")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
        let total: i64 = docs.iter().map(|d| d.1).sum();
        let mut cuts = Vec::new();
        if total >= SCAN_SPLIT_FROM {
            let (mut sum, mut k) = (0, 1);
            for (id, n) in docs {
                sum += n;
                while k < SCAN_PIECES && sum * SCAN_PIECES >= total * k { k += 1; if cuts.last() != Some(&((id + 1) * PER_DOC)) { cuts.push((id + 1) * PER_DOC); } }
            }
        }
        *kept = Some((Instant::now(), cuts.clone()));
        Ok(cuts)
    }

    /// La tranche `offset`, `limit` des pages que trouve `q`. Le classement d'une requête est gardé
    /// (voir [`Rankings`]) : la tranche suivante de la même requête, ses facettes et ses comptes par
    /// document ne relisent plus l'index, tant que personne n'y a écrit.
    pub fn search(&self, q: &SearchQuery) -> Result<SearchResults> {
        let start = Instant::now();
        let resume = Resume::at(self.epoch());
        let mut out = self.read(|c| search(self, c, q, &resume))?;
        if self.outdated(&resume) { out = self.read(|c| search(self, c, q, &Resume::at(None)))?; }
        out.elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;
        Ok(out)
    }

    /// Une écriture a eu lieu pendant la lecture : ce qui a été gardé ne vaut plus, et ce qui a
    /// été repris (vrai) est à refaire sans reprise.
    fn outdated(&self, resume: &Resume) -> bool {
        if resume.epoch.is_none() || self.epoch() == resume.epoch { return false }
        self.forget_rankings();
        resume.used.get()
    }

    /// Oublie les classements gardés : pour rendre leur mémoire, ou mesurer une recherche entière.
    pub fn forget_rankings(&self) { self.rankings.kept().clear(); }

    /// Nombre de pages par valeur, la plus fournie d'abord. Après une recherche élargie,
    /// passer [`SearchResults::widened`] pour compter ce qui est affiché.
    pub fn facets(&self, q: &SearchQuery, key: FacetKey) -> Result<Vec<(String, i64)>> {
        if q.fts.trim().is_empty() && !q.searches_names_only() { return Ok(vec![]) }
        if q.searches_names_only() { return self.read(|c| facets_sql(self, c, q, key)) }
        Ok(self.counts(q, &[key])?.0.pop().unwrap_or_default())
    }

    /// Les facettes `keys` et les pages par document d'une même requête, d'une seule lecture des
    /// pages : ce que valent [`Store::facets`] pour chaque clé puis [`Store::matched_page_counts`],
    /// pour le prix d'une facette (six fois moins quand aucun filtre n'est posé).
    pub fn counts(&self, q: &SearchQuery, keys: &[FacetKey]) -> Result<(Vec<FacetValues>, HashMap<i64, i64>)> {
        let q = &*q.in_both_languages();
        if q.searches_names_only() || q.fts.trim().is_empty() {
            let facets = keys.iter().map(|k| self.facets(q, *k)).collect::<Result<_>>()?;
            return Ok((facets, self.matched_page_counts(q)?))
        }
        let count = |resume: &Resume| self.read(|c| {
            let ids = match self.rankings.pages(q, resume) { Some(ids) => ids, None => matched_rowids(self, c, q)? };
            let facets = keys.iter().map(|k| facet_counts(c, &ids, *k)).collect::<Result<_>>()?;
            Ok((facets, per_doc(&ids).into_iter().collect()))
        });
        let resume = Resume::at(self.epoch());
        let out = count(&resume)?;
        if self.outdated(&resume) { count(&Resume::at(None)) } else { Ok(out) }
    }

    /// Pages touchées par document, sur tout le résultat et pas seulement la tranche rendue.
    pub fn matched_page_counts(&self, q: &SearchQuery) -> Result<HashMap<i64, i64>> {
        let q = &*q.in_both_languages();
        if q.fts.trim().is_empty() { return Ok(HashMap::new()) }
        self.read(|c| {
            if !q.searches_names_only() { return Ok(per_doc(&matched_rowids(self, c, q)?).into_iter().collect()) }
            let (prelude, args) = grouping_prelude(self, c, q, None)?;
            let mut st = c.prepare(&format!("{prelude} SELECT doc_id, count(*)
                FROM (SELECT doc_id, page FROM u GROUP BY doc_id, page) GROUP BY doc_id"))?;
            Ok(st.query_map(params_from_iter(args), |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?)
        })
    }

    /// La carte du livre : les pages de ce document qui répondent, dans l'ordre.
    pub fn matched_pages(&self, q: &SearchQuery, doc_id: i64) -> Result<Vec<u32>> {
        if q.fts.trim().is_empty() { return Ok(vec![]) }
        let q = &*q.in_both_languages();
        if let Some(other) = q.other_half() {
            let mut pages = self.matched_pages(&q.typed_half(), doc_id)?;
            pages.extend(self.matched_pages(&other, doc_id)?);
            pages.sort_unstable();
            pages.dedup();
            return Ok(pages)
        }
        self.read(|c| {
            let (prelude, args) = grouping_prelude(self, c, q, Some(doc_id))?;
            let mut st = c.prepare(&format!("{prelude} SELECT DISTINCT page FROM u WHERE doc_id = {doc_id} ORDER BY page"))?;
            Ok(st.query_map(params_from_iter(args), |r| r.get(0))?.collect::<Result<_, _>>()?)
        })
    }
}

impl Store {
    /// Les documents que laissent passer les filtres de `q`, ses mots mis à part : de quoi
    /// restreindre ce qui ne passe pas par `page_fts` (le périmètre d'un serveur MCP).
    /// `None` : aucun filtre, tous les documents.
    pub fn doc_ids_matching_filters(&self, q: &SearchQuery) -> Result<Option<Vec<i64>>> {
        if !q.filters_documents() && negative(q, false).is_none() { return Ok(None) }
        let (from, args) = name_candidates(q);
        self.read(|c| {
            let mut st = c.prepare(&format!("SELECT d.id {from} ORDER BY d.id"))?;
            Ok(Some(st.query_map(params_from_iter(&args), |r| r.get(0))?.collect::<Result<_, _>>()?))
        })
    }

    /// Les mots de ce document que la requête a trouvés, tels qu'ils sont écrits (déclinaisons
    /// comprises) : de quoi les surligner sur la page elle-même. `pages` borne la lecture.
    pub fn marked_forms(&self, q: &SearchQuery, doc_id: i64, pages: &[u32]) -> Result<Vec<String>> {
        if q.fts.trim().is_empty() || pages.is_empty() { return Ok(vec![]) }
        let q = &*q.in_both_languages();
        if let Some(other) = q.other_half() {
            let mut forms = self.marked_forms(&q.typed_half(), doc_id, pages)?;
            for f in self.marked_forms(&other, doc_id, pages)? { if !forms.contains(&f) { forms.push(f); } }
            return Ok(forms)
        }
        self.read(|c| {
            let fts = morphology::effective(&q.fts, applies_morphology(q));
            let rows = list(pages.iter().map(|p| schema::rowid(doc_id, *p)));
            let mut st = c.prepare(&format!("SELECT highlight(page_fts, 0, char(1), char(2)) FROM page_fts
                WHERE page_fts MATCH ? AND +rowid IN ({rows})"))?;
            let (mut out, mut found) = (Vec::new(), st.query([fts])?);
            while let Some(r) = found.next()? {
                for piece in r.get_ref(0)?.as_str().unwrap_or("").split('\u{1}').skip(1) {
                    let form = text::fold(piece.split('\u{2}').next().unwrap_or(""));
                    if !form.is_empty() && !out.contains(&form) { out.push(form); }
                }
            }
            Ok(worth_marking(out, q.terms.last()))
        })
    }
}

/// Les mots à surligner : « de » et « dans » noirciraient la page. `last`, le dernier mot tapé, reste
/// (« vitamine D »), et des mots de liaison seuls se montrent.
pub fn worth_marking(mut words: Vec<String>, last: Option<&String>) -> Vec<String> {
    let last = last.map(|t| morphology::fold(t));
    let dull = |w: &String| { let w = morphology::fold(w); parser::is_linking(&w) && last.as_ref() != Some(&w) };
    if !words.iter().all(dull) { words.retain(|w| !dull(w)); }
    words
}

// Les filtres

/// `docs.lang` absent, vide ou « und » : la même chose pour qui cherche.
fn language_sql(column: &str) -> String {
    format!("CASE WHEN {column} IS NULL OR {column} = '' THEN '{UNDETERMINED_LANGUAGE}' ELSE lower({column}) END")
}

/// Ce qui se juge sur la ligne de `docs`. `a` : préfixe de colonne, « d. » ou rien.
pub(crate) fn doc_clauses(q: &SearchQuery, a: &str) -> (Vec<String>, Args) {
    let (mut sql, mut args) = (Vec::new(), Args::new());
    if !q.folders.is_empty() { sql.push(format!("{a}top_folder IN ({})", marks(q.folders.len()))); args.extend(text_args(&q.folders)); }
    if !q.exts.is_empty() { sql.push(format!("{a}ext IN ({})", marks(q.exts.len()))); args.extend(lower_args(&q.exts)); }
    if !q.langs.is_empty() {
        sql.push(format!("{} IN ({})", language_sql(&format!("{a}lang")), marks(q.langs.len())));
        args.extend(lower_args(&q.langs));
    }
    if let Some(t) = q.modified_after { sql.push(format!("{a}mtime >= ?")); args.push(t.into()); }
    for (needles, op) in [(&q.path_contains, ">"), (&q.path_excludes, "=")] {
        for n in needles { sql.push(format!("instr(fold({a}rel_path), ?) {op} 0")); args.push(text::fold(n).into()); }
    }
    if !q.folder_excludes.is_empty() {
        sql.push(format!("{a}top_folder NOT IN ({})", marks(q.folder_excludes.len())));
        args.extend(text_args(&q.folder_excludes));
    }
    if !q.ext_excludes.is_empty() {
        sql.push(format!("{a}ext NOT IN ({})", marks(q.ext_excludes.len())));
        args.extend(lower_args(&q.ext_excludes));
    }
    (sql, args)
}

/// Un mot part avec ses déclinaisons, une valeur à espace est une phrase.
fn name_match(q: &SearchQuery) -> Option<String> {
    if q.name_terms.is_empty() { return None }
    let words: Vec<&String> = q.name_terms.iter().filter(|v| !v.contains(char::is_whitespace)).collect();
    Some(q.name_terms.iter().map(|v| {
        if v.contains(char::is_whitespace) { return quote(v) }
        any_of(&if q.morphology { morphology::forms_among(v, &words) } else { vec![morphology::fold(v)] })
    }).collect::<Vec<_>>().join(" AND "))
}

pub(crate) fn name_exclude(q: &SearchQuery) -> Option<String> {
    (!q.name_excludes.is_empty()).then(|| q.name_excludes.iter().map(|v| quote(v)).collect::<Vec<_>>().join(" OR "))
}

fn any_of(forms: &[String]) -> String {
    let quoted: Vec<_> = forms.iter().map(|f| quote(f)).collect();
    if quoted.len() == 1 { quoted.into_iter().next().unwrap() } else { format!("({})", quoted.join(" OR ")) }
}

fn source_codes(q: &SearchQuery) -> String {
    let mut v: Vec<i64> = q.sources.iter().map(|s| s.code()).collect();
    v.sort_unstable();
    list(v)
}

/// Une page absente de `page_src` est du texte natif : d'où le `LEFT JOIN` quand il est demandé.
pub(crate) fn source_filter(q: &SearchQuery, rowid: &str) -> (String, String) {
    if q.keeps_all_sources() { return Default::default() }
    let on = format!("pf.doc_id = {rowid} / {PER_DOC} AND pf.page = {rowid} % {PER_DOC}");
    let codes = source_codes(q);
    if q.sources.contains(&PageSource::Native) {
        (format!(" LEFT JOIN page_src pf ON {on}"), format!(" AND coalesce(pf.src, 0) IN ({codes})"))
    } else { (format!(" JOIN page_src pf ON {on}"), format!(" AND pf.src IN ({codes})")) }
}

/// `one_doc` : un seul document, déjà une plage de rowid.
pub(crate) struct Filter { pub(crate) join: String, pub(crate) sql: String, pub(crate) args: Args, pub(crate) one_doc: bool }

/// Tous les filtres, sur les pages d'une table FTS désignée par son rowid.
pub(crate) fn page_filter(q: &SearchQuery, rowid: &str) -> Filter {
    let doc = format!("({rowid} / {PER_DOC})");
    let (join, mut sql) = source_filter(q, rowid);
    let (clauses, mut args) = doc_clauses(q, "");
    if !clauses.is_empty() { sql += &format!(" AND {doc} IN (SELECT id FROM docs WHERE {})", clauses.join(" AND ")); }
    match q.in_doc_ids[..] {
        [] => {}
        // Une plage : FTS5 saute alors tout ce qui n'est pas ce document.
        [id] => { let (lo, hi) = schema::rowid_range(id); sql += &format!(" AND {rowid} BETWEEN {lo} AND {hi}"); }
        _ => sql += &format!(" AND {doc} IN ({})", list(&q.in_doc_ids)),
    }
    for (names, op) in [(name_match(q), "IN"), (name_exclude(q), "NOT IN")] {
        let Some(names) = names else { continue };
        sql += &format!(" AND {doc} {op} (SELECT rowid FROM docs_fts WHERE docs_fts MATCH ?)");
        args.push(names.into());
    }
    if let Some(n) = negative(q, applies_morphology(q)) {
        sql += &format!(" AND {doc} NOT IN (SELECT page_fts.rowid / {PER_DOC} FROM page_fts WHERE page_fts MATCH ?)");
        args.push(n.into());
    }
    Filter { join, sql, args, one_doc: q.in_doc_ids.len() == 1 }
}

fn negative(q: &SearchQuery, morphology: bool) -> Option<String> {
    q.negative.as_ref().filter(|n| !n.trim().is_empty()).map(|n| morphology::effective(n, morphology))
}

/// Jamais sur une chaîne FTS5 brute : elle part telle quelle.
fn applies_morphology(q: &SearchQuery) -> bool { q.morphology && !q.terms.is_empty() }

// Une recherche

fn search(db: &Store, c: &Connection, q: &SearchQuery, resume: &Resume) -> Result<SearchResults> {
    if q.searches_names_only() { return by_name(c, q) }
    let both = q.in_both_languages();
    let r = search_words(db, c, &both, resume)?;
    let Some(also) = both.also.as_ref().filter(|_| q.bilingual) else { return Ok(r) };
    let translations = also.translations();
    Ok(SearchResults { translations, widened: Some(r.widened.unwrap_or_else(|| Box::new(both.into_owned()))), ..r })
}

fn search_words(db: &Store, c: &Connection, q: &SearchQuery, resume: &Resume) -> Result<SearchResults> {
    let exact = search_once(db, c, q, q, resume)?;
    let name_matches = if q.offset == 0 { documents_matching_name(c, q, NAMES_SHOWN)? } else { vec![] };
    // Le quorum d'abord : il garde les mots tapés, la tolérance en change l'orthographe.
    if let Some(r) = quorum_pass(db, c, q, &exact, resume)? { return Ok(SearchResults { name_matches, ..r }) }
    // Sur le TOTAL : une tranche vide au-delà du dernier résultat n'est pas une recherche vide.
    let deserves = exact.total_pages == 0 && !q.terms.is_empty() && q.fuzzy != FuzzyMode::Off
        && !(q.fuzzy == FuzzyMode::On && q.fuzzy_scope == FuzzyScope::All);
    if deserves {
        let retry = SearchQuery { fuzzy: FuzzyMode::On, fuzzy_scope: FuzzyScope::All, ..q.clone() };
        let r = search_once(db, c, &retry, &retry, resume)?;
        if !r.hits.is_empty() {
            return Ok(SearchResults { fuzzy_fallback: true, name_matches, widened: Some(Box::new(retry)), ..r })
        }
    }
    Ok(SearchResults { name_matches, ..exact })
}

#[derive(Clone, Copy)]
struct Row { doc: i64, page: u32, fz: u32, r: f64 }
impl Row { fn rowid(&self) -> i64 { schema::rowid(self.doc, self.page) } }

#[derive(Clone, Copy)]
struct Totals { pages: i64, docs: i64, approximate: bool }
impl Totals {
    fn capped(pages: i64, docs: i64, at: i64) -> Self {
        if pages > at { Self { pages: at, docs: docs.min(at), approximate: true } } else { Self { pages, docs, approximate: false } }
    }
    /// Sur les `at + 1` premières lignes, dans l'ordre où elles viennent.
    fn of(rows: &[Row], at: i64) -> Self {
        let head = &rows[..rows.len().min(at as usize + 1)];
        let docs = head.iter().map(|r| r.doc).collect::<HashSet<_>>().len();
        Self::capped(head.len() as i64, docs as i64, at)
    }
}

/// Le classement entier d'une requête : toutes ses pages avec leur score final (bonus et
/// diversité compris), rangées jusqu'à `sorted` seulement — ce que les tranches ont demandé.
///
/// `other` : le classement de la même question dans l'autre langue. Les deux ne se mélangent pas
/// par leur score : un mot français rare dans un index anglais vaudrait dix fois sa traduction, et
/// ses pages passeraient toutes devant. Elles alternent par rang, la langue tapée d'abord.
struct Ranking { rows: Vec<Row>, sorted: usize, totals: Totals, widest: String, other: Option<Box<Ranking>> }

impl Ranking {
    /// La tranche demandée, et parmi elle les pages venues de l'autre langue.
    fn slice(&mut self, offset: usize, limit: usize) -> (Vec<Row>, HashSet<i64>) {
        let Some(mut other) = self.other.take() else { return (self.own(offset, limit), HashSet::new()) };
        // Les `end` premières de chacun suffisent aux `end` premières de l'ensemble.
        let end = offset.saturating_add(limit);
        let (typed, translated) = (self.own(0, end), other.own(0, end));
        self.other = Some(other);
        // Un score se lit comme une part du meilleur : chaque langue a le sien, ramené au même.
        let scale = match (typed.first(), translated.first()) { (Some(a), Some(b)) if b.r != 0.0 && a.r != 0.0 => a.r / b.r, _ => 1.0 };
        let (mut out, mut seen, mut from_other) = (Vec::new(), HashSet::new(), HashSet::new());
        for i in 0..typed.len().max(translated.len()) {
            for (row, is_translated) in [(typed.get(i), false), (translated.get(i), true)] {
                let Some(row) = row.filter(|r| seen.insert(r.rowid())) else { continue };
                if is_translated { from_other.insert(row.rowid()); }
                out.push(if is_translated { Row { r: row.r * scale, ..*row } } else { *row });
            }
        }
        (out.get(offset..end.min(out.len())).unwrap_or_default().to_vec(), from_other)
    }

    /// L'expression qui découpe l'extrait de chaque page. Il montre les mots des deux langues, mais
    /// une page que l'autre n'a pas trouvée se passe d'en relire les listes : le quart du temps.
    fn cuts(&self, rows: &[Row]) -> Vec<(Vec<Row>, String)> {
        let Some(other) = self.other.as_ref().filter(|o| !o.rows.is_empty()) else { return vec![(rows.to_vec(), self.widest.clone())] };
        let wanted: HashSet<i64> = rows.iter().map(Row::rowid).collect();
        let among = |r: &Ranking| r.rows.iter().map(Row::rowid).filter(|id| wanted.contains(id)).collect::<HashSet<_>>();
        let (typed, translated) = (among(self), among(other));
        let pick = |a: bool, b: bool| rows.iter().filter(|r| (typed.contains(&r.rowid()), translated.contains(&r.rowid())) == (a, b)).copied().collect();
        let both = format!("({}) OR ({})", self.widest, other.widest);
        [(pick(true, false), self.widest.clone()), (pick(false, true), other.widest.clone()), (pick(true, true), both)]
            .into_iter().filter(|(rows, _): &(Vec<Row>, _)| !rows.is_empty()).collect()
    }

    /// Une tranche des seules lignes de ce classement ; ce qui vient après reste en vrac, pour la
    /// suivante.
    fn own(&mut self, offset: usize, limit: usize) -> Vec<Row> {
        let end = offset.saturating_add(limit).min(self.rows.len());
        if end > self.sorted {
            // Tout ce qui reste vaut moins que ce qui est déjà rangé : on range la suite sur place.
            let (rest, k) = (&mut self.rows[self.sorted..], end - self.sorted);
            if k < rest.len() { rest.select_nth_unstable_by(k, rank_order); }
            rest[..k].sort_unstable_by(rank_order);
            self.sorted = end;
        }
        self.rows.get(offset..end).unwrap_or_default().to_vec()
    }
}

/// L'état de l'index quand une lecture commence : il change dès qu'un programme y écrit.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Epoch(pub(crate) i64, pub(crate) Option<(u64, std::time::SystemTime)>);

/// Ce qu'une lecture a le droit de reprendre : les classements de son époque. `used` : elle en
/// a repris un.
struct Resume { epoch: Option<Epoch>, used: std::cell::Cell<bool> }
impl Resume { fn at(epoch: Option<Epoch>) -> Self { Self { epoch, used: Default::default() } } }

struct Kept { epoch: Epoch, q: SearchQuery, typed: SearchQuery, ranking: Ranking }

/// Les classements des dernières requêtes d'un `Store`, pour que la tranche suivante d'une même
/// requête, ses facettes et ses comptes ne refassent pas la recherche (80 ms pour deux mots
/// présents partout). Une requête se reconnaît à tout sauf sa tranche et ses extraits ; un
/// classement ne sert que dans l'état de l'index où il a été fait. Quatre requêtes : la stricte,
/// l'élargie et la tolérante d'une même saisie tiennent ensemble. 24 octets par page trouvée.
#[derive(Default)]
pub(crate) struct Rankings(std::sync::Mutex<Vec<Kept>>);

const RANKINGS_KEPT: usize = 4;

/// Ce qui ne change pas le classement ne distingue pas deux requêtes.
fn ranking_key(q: &SearchQuery) -> SearchQuery {
    SearchQuery { offset: 0, limit: 0, snippet_words: 0, snippet_markers: Default::default(), demote_table_of_contents: false, quorum: false, ..q.clone() }
}

impl Rankings {
    fn kept(&self) -> std::sync::MutexGuard<'_, Vec<Kept>> { self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner) }

    /// Sorti de la réserve le temps de s'en servir : deux recherches ne se le disputent pas.
    fn take(&self, q: &SearchQuery, typed: &SearchQuery, resume: &Resume) -> Option<Ranking> {
        let epoch = resume.epoch?;
        let (q, typed) = (ranking_key(q), ranking_key(typed));
        let mut kept = self.kept();
        kept.retain(|k| k.epoch == epoch);
        let i = kept.iter().position(|k| k.q == q && k.typed == typed)?;
        resume.used.set(true);
        Some(kept.remove(i).ranking)
    }

    fn keep(&self, q: &SearchQuery, typed: &SearchQuery, resume: &Resume, ranking: Ranking) {
        let Some(epoch) = resume.epoch else { return };
        let mut kept = self.kept();
        if kept.len() >= RANKINGS_KEPT { kept.remove(0); }
        kept.push(Kept { epoch, q: ranking_key(q), typed: ranking_key(typed), ranking });
    }

    /// Les pages d'un classement gardé, par rowid croissant : celles que `matched_rowids` relirait.
    /// Les bonus n'y changent rien : n'importe quelle requête d'origine convient.
    fn pages(&self, q: &SearchQuery, resume: &Resume) -> Option<Vec<i64>> {
        let (epoch, q) = (resume.epoch?, ranking_key(q));
        let kept = self.kept();
        let ranking = &kept.iter().find(|k| k.epoch == epoch && k.q == q)?.ranking;
        let mut ids: Vec<i64> = ranking.rows.iter().chain(ranking.other.iter().flat_map(|o| &o.rows)).map(Row::rowid).collect();
        drop(kept);
        resume.used.set(true);
        ids.sort_unstable();
        ids.dedup();
        Some(ids)
    }
}

/// `typed` : la requête d'où viennent les bonus, quand ce n'est pas `q` (quorum).
fn search_once(db: &Store, c: &Connection, q: &SearchQuery, typed: &SearchQuery, resume: &Resume) -> Result<SearchResults> {
    if q.fts.trim().is_empty() { return Ok(SearchResults::default()) }
    let mut ranking = match db.rankings.take(q, typed, resume) { Some(r) => r, None => rank_languages(db, c, q, typed)? };
    let (rows, translated) = ranking.slice(q.offset, q.limit);
    let (totals, cuts) = (ranking.totals, ranking.cuts(&rows));
    db.rankings.keep(q, typed, resume, ranking);

    // Les sommaires se cherchent pendant que les extraits se découpent : mêmes pages, autre lecteur.
    let keys: Vec<(i64, u32)> = rows.iter().map(|r| (r.doc, r.page)).collect();
    let (tables, mut snippets, meta, paths) = std::thread::scope(|s| {
        let tables = s.spawn(|| db.read(|c| tables_of_contents(c, q, &rows)));
        let rest = (snippets(db, c, q, &cuts), page_meta(c, &keys), rel_paths(c, &keys));
        Ok::<_, crate::FouineError>((tables.join().unwrap_or_else(|e| std::panic::resume_unwind(e))?, rest.0?, rest.1?, rest.2?))
    })?;
    let mut rows = rows;
    let depth = rows.len().min(schema::TOC_PROBE_DEPTH);
    rows[..depth].sort_by_key(|r| tables.contains(&r.rowid())); // tri stable
    Ok(SearchResults {
        hits: rows.iter().map(|r| Hit {
            doc_id: r.doc, page: r.page, score: r.r, fuzzy_distance: r.fz,
            path: paths.get(&r.doc).cloned().unwrap_or_default(),
            snippet: snippets.remove(&r.rowid()).unwrap_or_default(),
            source: meta.get(&r.rowid()).map_or(PageSource::Native, |m| m.source),
            table_of_contents: tables.contains(&r.rowid()), translated: translated.contains(&r.rowid()),
        }).collect(),
        total_pages: totals.pages, total_docs: totals.docs, totals_approximate: totals.approximate,
        ..Default::default()
    })
}

/// Le classement de `q`, et celui de sa traduction à côté.
fn rank_languages(db: &Store, c: &Connection, q: &SearchQuery, typed: &SearchQuery) -> Result<Ranking> {
    let Some(other) = q.other_half() else { return rank(db, c, q, |n| probes(typed, n)) };
    let groups = q.also.as_ref().map(|a| a.forms()).unwrap_or_default();
    let (ours, theirs) = std::thread::scope(|s| {
        let theirs = s.spawn(|| db.read(|c| rank(db, c, &other, |n| translated_probes(typed, &groups, n))));
        let ours = rank(db, c, &q.typed_half(), |n| probes(typed, n));
        (ours, theirs.join().unwrap_or_else(|e| std::panic::resume_unwind(e)))
    });
    let (mut ours, theirs) = (ours?, theirs?);
    if !theirs.rows.is_empty() {
        let mut all: Vec<Row> = ours.rows.iter().chain(&theirs.rows).copied().collect();
        all.sort_unstable_by_key(Row::rowid);
        all.dedup_by_key(|r| r.rowid());
        ours.totals = Totals::of(&all, q.approximate_threshold);
    }
    ours.other = Some(Box::new(theirs));
    Ok(ours)
}

/// Toutes les pages de `q` et leur score. Le score, la diversité et la tranche se calculent ici
/// plutôt qu'en SQL : SQLite rangeait toutes les pages trouvées par une fonction de fenêtre, des
/// millisecondes par millier.
fn rank(db: &Store, c: &Connection, q: &SearchQuery, probes: impl Fn(i64) -> Probes) -> Result<Ranking> {
    let fts = morphology::effective(&q.fts, applies_morphology(q));
    let filter = page_filter(q, "page_fts.rowid");
    let exact = Branch::exact(&fts, &filter);
    let mut rows = exact.rows(db, c, true)?;
    // Les mêmes pages, dans le même ordre, qu'un comptage arrêté au seuil.
    let mut totals = Totals::of(&rows, q.approximate_threshold);
    let plan = fuzzy_plan(db, c, q, &fts, &filter, totals.pages)?;
    let probes = probes(totals.pages);
    let diversity = q.diversify_documents && totals.pages < q.approximate_threshold && q.in_doc_ids.len() != 1;
    let widest = match plan {
        Some(plan) => {
            for b in &plan.branches { rows.extend(b.rows(db, c, true)?); }
            // Une page trouvée par plusieurs orthographes : sa plus petite distance, son meilleur score.
            rows.sort_unstable_by_key(Row::rowid);
            rows.dedup_by(|b, a| {
                if a.rowid() != b.rowid() { return false }
                (a.fz, a.r) = (a.fz.min(b.fz), if b.r < a.r { b.r } else { a.r });
                true
            });
            totals = Totals::of(&rows, q.approximate_threshold);
            plan.widest
        }
        None => fts,
    };
    boost(db, c, &probes, &mut rows)?;
    if diversity { diversify(&mut rows); }
    Ok(Ranking { rows, sorted: 0, totals, widest, other: None })
}

/// L'ordre rendu : score croissant (bm25 est négatif), puis distance, document, page.
fn rank_order(a: &Row, b: &Row) -> std::cmp::Ordering {
    a.r.partial_cmp(&b.r).unwrap_or(std::cmp::Ordering::Equal).then(a.fz.cmp(&b.fz)).then(a.doc.cmp(&b.doc)).then(a.page.cmp(&b.page))
}

/// Les bonus multiplient un score NÉGATIF : plus grand, plus haut. Même somme, dans le même
/// ordre, que `r * (1.0 + 0.8 * x + …)` en SQL.
fn boost(db: &Store, c: &Connection, p: &Probes, rows: &mut [Row]) -> Result<()> {
    // Chaque sonde parcourt l'index pour son compte (une phrase de mots fréquents : des dizaines
    // de millisecondes) : une par lecteur, la première ici.
    let probe = |c: &Connection, expr: &str, doc: bool| -> Result<HashSet<i64>> {
        let fts = if doc { "docs_fts" } else { "page_fts" };
        Ok(c.prepare(&format!("SELECT rowid FROM {fts} WHERE {fts} MATCH ?"))?.query_map([expr], |r| r.get(0))?.collect::<Result<_, _>>()?)
    };
    let all: Vec<_> = p.each().collect();
    if all.is_empty() { return Ok(()) }
    let found = std::thread::scope(|s| {
        let probe = &probe;
        let others: Vec<_> = all.iter().skip(1).map(|&(_, expr, _, doc)| s.spawn(move || db.read(|c| probe(c, expr, doc)))).collect();
        let first = probe(c, all[0].1, all[0].3);
        std::iter::once(first).chain(others.into_iter().map(|h| h.join().unwrap_or_else(|e| std::panic::resume_unwind(e)))).collect::<Result<Vec<_>>>()
    })?;
    // Dans l'ordre des sondes : la somme se fait comme avant, au bit près.
    let sets: Vec<(HashSet<i64>, f64, bool)> = found.into_iter().zip(&all).map(|(ids, &(_, _, weight, doc))| (ids, weight, doc)).collect();
    for row in rows {
        let mut m = 1.0;
        for (ids, weight, doc) in &sets { m += weight * f64::from(u8::from(ids.contains(&if *doc { row.doc } else { row.rowid() }))); }
        row.r *= m;
    }
    Ok(())
}

/// Les pages d'un même document au-delà de la troisième perdent la moitié de leur score. Les
/// lignes viennent par rowid, donc par document : il suffit de trouver les trois meilleures de
/// chacun, sans ranger les autres.
fn diversify(rows: &mut [Row]) {
    let within = |x: &Row, y: &Row| x.r.partial_cmp(&y.r).unwrap_or(std::cmp::Ordering::Equal).then(x.fz.cmp(&y.fz)).then(x.page.cmp(&y.page));
    if !rows.is_sorted_by_key(|r| r.doc) { rows.sort_unstable_by_key(Row::rowid); }
    let full = schema::DIVERSITY_FULL_STRENGTH_PAGES;
    for pages in rows.chunk_by_mut(|a, b| a.doc == b.doc) {
        if pages.len() <= full { continue }
        // Les pages ne bougent pas : on cherche les meilleures par leur place.
        let mut order: Vec<usize> = (0..pages.len()).collect();
        order.select_nth_unstable_by(full, |&a, &b| within(&pages[a], &pages[b]));
        for &i in &order[full..] { pages[i].r *= schema::DIVERSITY_DEMOTION; }
    }
}

/// Pages et documents en un seul parcours, arrêté au seuil.
fn count(c: &Connection, fts: &str, f: &Filter, at: i64) -> Result<Totals> {
    let args = std::iter::once(Value::Text(fts.into())).chain(f.args.iter().cloned());
    let (p, d) = c.prepare(&format!("SELECT count(*), count(DISTINCT doc_id) FROM (
            SELECT page_fts.rowid / {PER_DOC} AS doc_id FROM page_fts{} WHERE page_fts MATCH ?{} LIMIT {})", f.join, f.sql, at + 1))?
        .query_row(params_from_iter(args), |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(Totals::capped(p, d, at))
}

/// Un extrait coûte un tiers de milliseconde (la page est relue et découpée en mots) : au-delà
/// de quelques pages, des lecteurs en parallèle se les partagent.
fn snippets(db: &Store, c: &Connection, q: &SearchQuery, cuts: &[(Vec<Row>, String)]) -> Result<HashMap<i64, String>> {
    let count: usize = cuts.iter().map(|(rows, _)| rows.len()).sum();
    let share = count.div_ceil(SNIPPETS_PER_READER).min(SNIPPET_READERS);
    if share <= 1 { return cut(c, q, cuts.iter().map(|(rows, fts)| (&rows[..], &fts[..]))) }
    // Par rowid : un préfixe rejoue son expression sur une plage, chaque lecteur a la sienne.
    let sorted: Vec<(Vec<Row>, &str)> = cuts.iter().map(|(rows, fts)| {
        let mut rows = rows.clone();
        rows.sort_unstable_by_key(Row::rowid);
        (rows, &fts[..])
    }).collect();
    // Chacun sa part de pages, à cheval sur deux expressions s'il le faut.
    let (size, mut parts, mut room) = (count.div_ceil(share), vec![vec![]], count.div_ceil(share));
    for (rows, fts) in &sorted {
        let mut rest = &rows[..];
        while !rest.is_empty() {
            if room == 0 { parts.push(vec![]); room = size; }
            let (now, later) = rest.split_at(rest.len().min(room));
            parts.last_mut().unwrap().push((now, *fts));
            (room, rest) = (room - now.len(), later);
        }
    }
    let first = parts.swap_remove(0);
    std::thread::scope(|s| {
        let others: Vec<_> = parts.into_iter().map(|part| s.spawn(move || db.read(|c| cut(c, q, part.iter().copied())))).collect();
        let mut out = cut(c, q, first.into_iter())?;
        for h in others { out.extend(h.join().unwrap_or_else(|e| std::panic::resume_unwind(e))?); }
        Ok(out)
    })
}

fn cut<'a>(c: &Connection, q: &SearchQuery, parts: impl Iterator<Item = (&'a [Row], &'a str)>) -> Result<HashMap<i64, String>> {
    let mut out = HashMap::new();
    for (rows, fts) in parts { out.extend(snippets_of(c, q, rows, fts)?); }
    Ok(out)
}

/// Par rowid, FTS5 rejoue l'expression pour chaque page : ruineux pour un préfixe (800 ms
/// contre 30). `+rowid` la joue une seule fois, entre la première et la dernière page voulues,
/// et garde les bonnes. `rows` : par rowid croissant pour un préfixe.
fn snippets_of(c: &Connection, q: &SearchQuery, rows: &[Row], fts: &str) -> Result<HashMap<i64, String>> {
    let (Some(lo), Some(hi)) = (rows.iter().map(Row::rowid).min(), rows.iter().map(Row::rowid).max()) else { return Ok(HashMap::new()) };
    let once = if fts.contains('*') { format!("rowid BETWEEN {lo} AND {hi} AND +") } else { String::new() };
    let mut st = c.prepare(&format!("SELECT rowid, snippet(page_fts, 0, ?, ?, '…', {}) FROM page_fts
        WHERE page_fts MATCH ? AND {once}rowid IN ({})", q.snippet_words.clamp(1, 64), list(rows.iter().map(Row::rowid))))?;
    Ok(st.query_map((&q.snippet_markers.0, &q.snippet_markers.1, fts), |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?)
}

fn rel_paths(c: &Connection, keys: &[(i64, u32)]) -> Result<HashMap<i64, String>> {
    if keys.is_empty() { return Ok(HashMap::new()) }
    let ids: HashSet<i64> = keys.iter().map(|k| k.0).collect();
    let mut st = c.prepare(&format!("SELECT id, rel_path FROM docs WHERE id IN ({})", list(ids)))?;
    Ok(st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?)
}

/// Les sommaires des premières lignes, qui descendront à leur fin ; rien ne disparaît. Première
/// tranche seulement : plus bas, reculer une page ne change plus rien d'utile.
fn tables_of_contents(c: &Connection, q: &SearchQuery, rows: &[Row]) -> Result<HashSet<i64>> {
    let mut tables = HashSet::new();
    if !q.demote_table_of_contents || q.offset != 0 || rows.is_empty() { return Ok(tables) }
    let depth = rows.len().min(schema::TOC_PROBE_DEPTH);
    let mut st = c.prepare(&format!("SELECT rowid, body FROM page_fts WHERE rowid IN ({})", list(rows[..depth].iter().map(Row::rowid))))?;
    let mut found = st.query([])?;
    while let Some(r) = found.next()? {
        if toc::is_table_of_contents(r.get_ref(1)?.as_str().unwrap_or("")) { tables.insert(r.get(0)?); }
    }
    Ok(tables)
}

// Le quorum

/// Trois mots au moins, peu de pages qui les portent tous, et rien que des mots nus : une
/// phrase, un `pres:`, un préfixe ou une exclusion disent déjà ce qui est voulu.
pub(crate) fn quorum_expression(q: &SearchQuery, strict_pages: i64) -> Option<String> {
    let ok = q.quorum && q.negative.is_none() && strict_pages < schema::QUORUM_TRIGGER && q.terms.len() >= 3
        && q.name_terms.is_empty() && q.keeps_all_sources() && only_bare_words(q);
    if ok { parser::quorum_fts(&q.terms) } else { None }
}

/// « sous-titre » ou « 1512,50 » sont des mots comme les autres : ils n'éteignent rien.
fn only_bare_words(q: &SearchQuery) -> bool {
    parser::is_only(&q.terms, &q.fts)
}

/// Combien de pages portent tous les mots TELS QUE TAPÉS, jusqu'au seuil : beaucoup de pages dans
/// l'autre langue ne doivent pas faire taire celles que le quorum trouve dans la première.
fn typed_pages(db: &Store, c: &Connection, q: &SearchQuery, strict: &SearchResults) -> Result<i64> {
    if q.other_half().is_none() || strict.total_pages < schema::QUORUM_TRIGGER { return Ok(strict.total_pages) }
    let typed = q.typed_half();
    let exact = count(c, &morphology::effective(&typed.fts, applies_morphology(&typed)), &page_filter(&typed, "page_fts.rowid"), schema::QUORUM_TRIGGER)?.pages;
    if exact >= schema::QUORUM_TRIGGER { Ok(exact) } else { Ok(matched_rowids(db, c, &typed)?.len() as i64) }
}

/// Les pages qui portent tous les mots d'abord, puis celles qui en portent la plupart.
fn quorum_pass(db: &Store, c: &Connection, q: &SearchQuery, strict: &SearchResults, resume: &Resume) -> Result<Option<SearchResults>> {
    if quorum_expression(q, 0).is_none() { return Ok(None) }
    let Some(fts) = quorum_expression(q, typed_pages(db, c, q, strict)?) else { return Ok(None) };
    // Les deux langues se relâchent ensemble, sauf si la traduction a déjà fait le compte ; celle qui
    // n'a pas trois termes porteurs reste stricte.
    let few = strict.total_pages < schema::QUORUM_TRIGGER;
    let also = q.also.clone().map(|mut a| { if few && let Some(fts) = a.relaxed() { a.fts = fts; } a });
    // Les langues alternent : deux fois le seuil, pour que toute page stricte de la langue tapée y soit.
    let trigger = schema::QUORUM_TRIGGER as usize * if few { 1 } else { 2 };
    let head = if few && q.offset == 0 && q.limit >= trigger { strict.hits.clone() }
               else { search_once(db, c, &SearchQuery { offset: 0, limit: trigger, ..q.clone() }, q, resume)?.hits };
    // Sans reculer les sommaires : cette fenêtre grandit d'une tranche à l'autre, l'ordre changerait.
    let wide = SearchQuery { fts, also, offset: 0, limit: q.offset + q.limit + head.len(), demote_table_of_contents: false, ..q.clone() };
    let relaxed = search_once(db, c, &wide, q, resume)?;
    // À total égal, rien n'a été relâché : ne pas l'annoncer.
    if relaxed.total_pages <= strict.total_pages { return Ok(None) }
    let known: HashSet<(i64, u32)> = head.iter().map(|h| (h.doc_id, h.page)).collect();
    let tail = relaxed.hits.into_iter().filter(|h| !known.contains(&(h.doc_id, h.page)));
    let first = head.len().saturating_sub(q.offset).min(q.limit);
    let mut hits: Vec<Hit> = head.into_iter().chain(tail).skip(q.offset).take(q.limit).collect();
    // Ils descendent à la fin de la première tranche, comme sans quorum.
    let tail = &mut hits[first..];
    let rows: Vec<Row> = tail.iter().map(|h| Row { doc: h.doc_id, page: h.page, fz: h.fuzzy_distance, r: h.score }).collect();
    let tables = tables_of_contents(c, q, &rows)?;
    for h in &mut *tail { h.table_of_contents = tables.contains(&schema::rowid(h.doc_id, h.page)); }
    let depth = tail.len().min(schema::TOC_PROBE_DEPTH);
    tail[..depth].sort_by_key(|h| h.table_of_contents);
    let widened = Some(Box::new(SearchQuery { offset: q.offset, limit: q.limit, demote_table_of_contents: q.demote_table_of_contents, ..wide }));
    Ok(Some(SearchResults { hits, quorum: true, widened, total_pages: relaxed.total_pages, total_docs: relaxed.total_docs,
                            totals_approximate: relaxed.totals_approximate, ..Default::default() }))
}

// Les bonus de classement

#[derive(Default)]
pub(crate) struct Probes {
    pub(crate) phrase: Option<String>, pub(crate) near: Option<String>, pub(crate) name: Option<String>,
    pub(crate) typed: Option<String>,
}

/// Vide au-delà du seuil de comptage : une phrase de mots-outils parcourrait des listes
/// gigantesques pour départager des pages que personne ne saurait classer.
pub(crate) fn probes(q: &SearchQuery, matched: i64) -> Probes {
    let none = Probes::default();
    if !(q.ranking_boosts || q.typed_form_boost) || q.terms.is_empty() || matched >= q.approximate_threshold
        || !only_bare_words(q) { return none }
    let forms = term_forms(q);
    // Seulement si la déclinaison a ajouté une forme : sinon toutes les pages l'auraient.
    let typed = (q.typed_form_boost && applies_morphology(q) && forms.iter().any(|f| f.len() > 1))
        .then(|| forms.iter().map(|f| quote(&f[0])).collect::<Vec<_>>().join(" AND "));
    // Deux mots au moins, pour le nom aussi : à un seul, toutes les pages du livre dont le
    // titre porte le mot montent d'un bloc.
    if !q.ranking_boosts || q.terms.len() < 2 { return Probes { typed, ..none } }
    Probes { typed, ..nearness(q, &forms) }
}

/// Les bonus de la moitié traduite : ses mots proches, et ceux du nom. Pas la phrase : l'ordre des
/// mots change d'une langue à l'autre, et un terme de plusieurs mots en est déjà une.
fn translated_probes(typed: &SearchQuery, groups: &[Vec<String>], matched: i64) -> Probes {
    if !typed.ranking_boosts || groups.len() < 2 || matched >= typed.approximate_threshold { return Probes::default() }
    Probes { phrase: None, ..nearness(typed, groups) }
}

fn nearness(q: &SearchQuery, forms: &[Vec<String>]) -> Probes {
    let combinations = forms.iter().map(Vec::len).product::<usize>();
    let sequences: Vec<Vec<&str>> = if combinations <= PROBE_COMBINATIONS_CAP {
        forms.iter().fold(vec![vec![]], |out, list| {
            out.iter().flat_map(|p| list.iter().map(|f| { let mut p = p.clone(); p.push(f.as_str()); p })).collect()
        })
    } else { vec![forms.iter().map(|f| f[0].as_str()).collect()] };
    let or = |f: &dyn Fn(&Vec<&str>) -> String| Some(sequences.iter().map(f).collect::<Vec<_>>().join(" OR "));
    let mut names: Vec<&String> = Vec::new();
    for f in forms.iter().flatten() { if !names.contains(&f) { names.push(f); } }
    Probes {
        phrase: or(&|s| quote(&s.join(" "))),
        near: or(&|s| format!("NEAR({}, {})", s.iter().map(|w| quote(w)).collect::<Vec<_>>().join(" "), schema::PROXIMITY_WINDOW)),
        name: q.name_boost.then(|| names.iter().map(|n| quote(n)).collect::<Vec<_>>().join(" OR ")),
        typed: None,
    }
}

/// Les formes de chaque mot, la forme tapée en tête.
fn term_forms(q: &SearchQuery) -> Vec<Vec<String>> {
    let m = applies_morphology(q);
    q.terms.iter().map(|t| match parser::amount_forms(t) {
        Some(both) => both.to_vec(),
        None if m => morphology::forms_among(t, &q.terms),
        None => vec![morphology::fold(t)],
    }).collect()
}

impl Probes {
    /// (nom, expression, poids, sur le document plutôt que sur la page)
    pub(crate) fn each(&self) -> impl Iterator<Item = (&'static str, &String, f64, bool)> {
        [("ph", &self.phrase, schema::PHRASE_BOOST, false), ("nr", &self.near, schema::NEAR_BOOST, false),
         ("dn", &self.name, schema::DOCUMENT_NAME_BOOST, true), ("tf", &self.typed, schema::TYPED_FORM_BOOST, false)]
            .into_iter().filter_map(|(t, e, w, d)| Some((t, e.as_ref()?, w, d)))
    }
}

// La tolérance aux fautes

/// Ce qu'une lecture de pages rend de chacune : son score, ses fréquences et sa longueur (le
/// score se fait après), ou rien (pour compter).
#[derive(Clone, Copy, PartialEq)]
enum Read { Score, Parts, Pages }

/// Une requête FTS : `rowid` et score (bm25 divisé par `divisor`) lus sur `from` ; ses pages sont
/// à la distance `fz`.
/// `one_phrase` : une seule phrase et aucun filtre, toutes les pages qui la portent sont lues.
struct Branch { rowid: &'static str, divisor: f64, from: String, args: Args, fz: u32, split: bool, one_phrase: bool }

/// Un mot, un préfixe ou une phrase entre guillemets, et rien d'autre.
fn is_one_phrase(fts: &str) -> bool {
    let body = fts.strip_suffix('*').unwrap_or(fts);
    match body.strip_prefix('"').and_then(|b| b.strip_suffix('"')) {
        Some(inner) => !inner.is_empty() && !inner.contains('"'),
        None => !body.is_empty() && body.chars().all(|c| !c.is_ascii() || c == '_' || c.is_ascii_alphanumeric()),
    }
}

impl Branch {
    fn exact(fts: &str, filter: &Filter) -> Self {
        Self { rowid: "page_fts.rowid", divisor: 1.0, fz: 0, split: !filter.one_doc,
               one_phrase: filter.join.is_empty() && filter.sql.is_empty() && is_one_phrase(fts),
               from: format!("FROM page_fts{} WHERE page_fts MATCH ?{}", filter.join, filter.sql),
               args: std::iter::once(Value::Text(fts.into())).chain(filter.args.iter().cloned()).collect() }
    }
    /// Dans l'ordre des rowid, celui de FTS5. bm25 coûte une lecture par page trouvée : passé
    /// `SCAN_PARALLEL_FROM` pages, la lecture s'arrête et le reste se lit en tranches parallèles,
    /// remises bout à bout. Le score ne change pas (FTS5 compte l'IDF sur toute la table) ; une
    /// recherche plus légère reste une seule lecture, sans coupes à calculer.
    /// `ranked` faux : les pages seules, sans score (`r` à 0).
    fn rows(&self, db: &Store, c: &Connection, ranked: bool) -> Result<Vec<Row>> {
        if !self.split { return Ok(self.scan(c, None, None, if ranked { Read::Score } else { Read::Pages })?.0) }
        // Les fréquences d'abord, le score après : l'IDF se calcule à côté, la lecture ne l'attend pas.
        // Un préfixe vaut des centaines de mots : tout en parallèle d'emblée.
        let read = if ranked { Read::Parts } else { Read::Pages };
        let prefix = matches!(self.args.first(), Some(Value::Text(t)) if t.contains('*'));
        let (mut rows, mut parts, from) = if prefix { (Vec::new(), Vec::new(), i64::MIN) } else {
            let (rows, parts, more) = self.scan(c, None, Some(SCAN_PARALLEL_FROM), read)?;
            if !more { return if ranked { let idf = self.idf(c, Some(rows.len()))?; self.scored(c, rows, &parts, &idf) } else { Ok(rows) } }
            let from = rows.last().map_or(0, |r| r.doc * PER_DOC + r.page as i64) + 1;
            (rows, parts, from)
        };
        let mut cuts = db.scan_cuts(c)?;
        let workers = std::thread::available_parallelism().map_or(2, |n| n.get() / 2).clamp(2, SCAN_WORKERS_MAX);
        // Un préfixe paie sa mise en route à chaque tranche : une par lecteur.
        if prefix {
            let pick = |k: usize| (k * (cuts.len() + 1) / workers).checked_sub(1).and_then(|i| cuts.get(i)).copied();
            cuts = (1..workers).filter_map(pick).collect();
            cuts.dedup();
        }
        let starts: Vec<i64> = std::iter::once(from).chain(cuts.into_iter().filter(|&k| k > from)).collect();
        let ends: Vec<i64> = starts.iter().skip(1).map(|k| k - 1).chain([i64::MAX]).collect();
        let ranges: Vec<(i64, i64)> = starts.into_iter().zip(ends).collect();
        // Chaque lecteur prend la tranche suivante ; elles se remettent bout à bout, dans l'ordre.
        let next = std::sync::atomic::AtomicUsize::new(0);
        // (rang de la tranche, pages, fréquences et longueurs)
        type Piece = (usize, Vec<Row>, Vec<f64>);
        let work = |c: &Connection| -> Result<Vec<Piece>> {
            let mut done = Vec::new();
            loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some(&r) = ranges.get(i) else { return Ok(done) };
                let (rows, parts, _) = self.scan(c, Some(r), None, read)?;
                done.push((i, rows, parts));
            }
        };
        fn joined<T>(h: std::thread::ScopedJoinHandle<'_, Result<T>>) -> Result<T> { h.join().unwrap_or_else(|e| std::panic::resume_unwind(e)) }
        std::thread::scope(|s| {
            // Une seule phrase : son IDF se déduit du nombre de pages lues, sans la rejouer à côté.
            let idf = (ranked && !self.one_phrase).then(|| s.spawn(|| db.read(|c| self.idf(c, None))));
            let others: Vec<_> = (1..workers.min(ranges.len())).map(|_| s.spawn(|| db.read(|c| work(c)))).collect();
            let mut pieces = work(c)?;
            for h in others { pieces.extend(joined(h)?); }
            pieces.sort_unstable_by_key(|p| p.0);
            for (_, r, p) in pieces { rows.extend(r); parts.extend(p); }
            match idf {
                Some(idf) => self.scored(c, rows, &parts, &joined(idf)?),
                None if ranked => { let idf = self.idf(c, Some(rows.len()))?; self.scored(c, rows, &parts, &idf) }
                None => Ok(rows),
            }
        })
    }

    /// `cap` : arrivée à tant de pages, la lecture s'arrête (vrai). Avec `Read::Parts`, les
    /// fréquences et la longueur de chaque page, à la suite (`bm25::PARTS`).
    fn scan(&self, c: &Connection, range: Option<(i64, i64)>, cap: Option<usize>, read: Read) -> Result<(Vec<Row>, Vec<f64>, bool)> {
        let within = range.map_or(String::new(), |(lo, hi)| format!(" AND {} BETWEEN {lo} AND {hi}", self.rowid));
        let f = match read { Read::Score => format!(", {}(page_fts)", bm25::NAME), Read::Parts => format!(", {}(page_fts)", bm25::PARTS), Read::Pages => String::new() };
        let mut st = c.prepare(&format!("SELECT {}{f} {}{within}", self.rowid, self.from))?;
        let parts = read == Read::Parts;
        if parts { bm25::begin_parts(); }
        let mut found = st.query(params_from_iter(&self.args))?;
        let (mut rows, mut more) = (Vec::new(), false);
        while let Some(r) = found.next()? {
            let rowid: i64 = r.get(0)?;
            let score = if read == Read::Score { r.get::<_, f64>(1)? / self.divisor } else { 0.0 };
            rows.push(Row { doc: rowid / PER_DOC, page: (rowid % PER_DOC) as u32, r: score, fz: self.fz });
            if cap.is_some_and(|n| rows.len() >= n) { more = true; break }
        }
        drop(found);
        Ok((rows, if parts { bm25::take_parts() } else { Vec::new() }, more))
    }

    /// L'IDF de l'expression, sur toute la table (les filtres n'y changent rien). `found` : le
    /// nombre de pages lues, qui suffit quand elles sont toutes celles d'une seule phrase.
    fn idf(&self, c: &Connection, found: Option<usize>) -> Result<Vec<f64>> {
        if let Some(n) = found.filter(|_| self.one_phrase) { return bm25::idf_of_one_phrase(c, n as i64) }
        let sql = format!("SELECT {}(page_fts) FROM page_fts WHERE page_fts MATCH ? LIMIT 1", bm25::IDF);
        let found: Option<Vec<u8>> = c.prepare_cached(&sql)?.query_row(params_from_iter(&self.args[..1]), |r| r.get(0)).optional()?;
        Ok(found.map(|b| bm25::decode_idf(&b)).unwrap_or_default())
    }

    /// Le score de chaque page, d'après ses fréquences, sa longueur et l'IDF. Une écriture entre
    /// deux lectures peut les désaccorder : tout se relit alors d'une seule.
    fn scored(&self, c: &Connection, mut rows: Vec<Row>, parts: &[f64], idf: &[f64]) -> Result<Vec<Row>> {
        let n = idf.len();
        if rows.is_empty() { return Ok(rows) }
        if n < 2 || parts.len() != rows.len() * n { return Ok(self.scan(c, None, None, Read::Score)?.0) }
        for (r, p) in rows.iter_mut().zip(parts.chunks_exact(n)) { r.r = bm25::combine(idf, &p[..n - 1], p[n - 1]) / self.divisor; }
        Ok(rows)
    }

    /// Les pages seules, pour les comptes en SQL.
    fn pages(&self) -> String { format!("SELECT {0} / {PER_DOC} AS doc_id, {0} % {PER_DOC} AS page {1}", self.rowid, self.from) }
}

struct FuzzyPlan { exact: Branch, branches: Vec<Branch>, widest: String }

impl FuzzyPlan {
    /// `WITH … u AS (doc_id, page)` : toutes les branches, pour les comptes en SQL.
    fn prelude(self) -> (String, Args) {
        let mut sql = format!("WITH ex AS ({})", self.exact.pages());
        let (mut args, mut union) = (self.exact.args, String::from("SELECT * FROM ex"));
        for (i, b) in self.branches.into_iter().enumerate() {
            sql += &format!(", fz{i} AS ({})", b.pages());
            union += &format!(" UNION ALL SELECT * FROM fz{i}");
            args.extend(b.args);
        }
        (format!("{sql}, u AS ({union})"), args)
    }
}

/// `None` quand il n'y a aucune orthographe proche à ajouter.
fn fuzzy_plan(db: &Store, c: &Connection, q: &SearchQuery, exact: &str, filter: &Filter, matched: i64) -> Result<Option<FuzzyPlan>> {
    let variants = fuzzy_variants(db, c, q, matched)?;
    if variants.is_empty() { return Ok(None) }
    let (mut branches, mut widest) = (Vec::new(), exact.to_owned());
    let f = page_filter(q, "f.rowid");
    let (join, clause) = if q.fuzzy_scope == FuzzyScope::OcrOnly {
        (format!("JOIN page_src s ON s.doc_id = f.rowid / {PER_DOC} AND s.page = f.rowid % {PER_DOC}"), " AND s.src != 0")
    } else { Default::default() };
    // Une branche par distance : une page à une faute près ne doit pas payer pour deux.
    for d in 1..=2usize {
        let mut table: Expansions = if applies_morphology(q) { morphology::expansions(&q.fts) } else { Expansions::new() };
        for (term, list) in &variants {
            let kept: Vec<_> = list.iter().filter(|v| v.0 <= d).map(|v| v.1.clone()).collect();
            if !kept.is_empty() { table.entry(term.to_lowercase()).or_default().extend(kept); }
        }
        let expanded = morphology::substitute(&q.fts, &table);
        if expanded == exact || expanded == widest { continue }
        branches.push(Branch {
            rowid: "f.rowid", divisor: (1 + d) as f64, fz: d as u32, split: !f.one_doc, one_phrase: false,
            from: format!("FROM page_fts f {join}{} WHERE page_fts MATCH ?{clause}{}", f.join, f.sql),
            args: std::iter::once(Value::Text(expanded.clone())).chain(f.args.iter().cloned()).collect(),
        });
        widest = expanded;
    }
    if widest == exact { return Ok(None) }
    Ok(Some(FuzzyPlan { exact: Branch::exact(exact, filter), branches, widest }))
}

/// Pour chaque terme tapé, ses voisins et leur distance.
type Variants = Vec<(String, Vec<(usize, String)>)>;

fn fuzzy_variants(db: &Store, c: &Connection, q: &SearchQuery, matched: i64) -> Result<Variants> {
    let mut out = Variants::new();
    if q.fuzzy == FuzzyMode::Off || (q.fuzzy == FuzzyMode::Auto && matched >= AUTO_FUZZY_THRESHOLD) || q.terms.is_empty() {
        return Ok(out)
    }
    // `> 0` et pas `!= 0` : l'index répond en un saut.
    if q.fuzzy_scope == FuzzyScope::OcrOnly
        && !c.query_row("SELECT EXISTS(SELECT 1 FROM page_src WHERE src > 0)", [], |r| r.get(0))? { return Ok(out) }
    let mut terms: Vec<&String> = Vec::new();
    for t in &q.terms {
        if terms.contains(&t) || text::char_count(&text::fold(t)) < fuzzy::MIN_LENGTH || !morphology::is_substitutable(t, &q.fts) { continue }
        terms.push(t);
    }
    // Un mot par lecteur : les voisins d'une queue courte coûtent des dizaines de millisecondes.
    let expand = |c: &Connection, t: &str| fuzzy::expand(c, t, FUZZY_VARIANT_CAP, fuzzy::max_distance(t, q.fuzzy_scope));
    let found = std::thread::scope(|s| {
        let others: Vec<_> = terms.iter().skip(1).map(|t| s.spawn(move || db.read(|c| expand(c, t)))).collect();
        let first = terms.first().map(|t| expand(c, t)).into_iter();
        first.chain(others.into_iter().map(|h| h.join().unwrap_or_else(|e| std::panic::resume_unwind(e)))).collect::<Result<Vec<_>>>()
    })?;
    for (t, mut near) in terms.into_iter().zip(found) {
        near.retain(|n| n.0 > 0);
        if !near.is_empty() { out.push((t.clone(), near)); }
    }
    Ok(out)
}

// Les noms

/// Les documents annoncés parce que leur nom répond.
const NAMES_SHOWN: usize = 5;

/// Le NOM DU FICHIER porte-t-il une forme de chaque mot ? `docs_fts` connaît aussi le dossier
/// parent, qui ferait annoncer « cours » pour tout ce qui est rangé dans « Cours ».
fn name_carries(forms: &[Vec<String>], rel_path: &str) -> bool {
    let name = morphology::fold(schema::strip_extension(rel_path.rsplit('/').next().unwrap_or(rel_path)));
    // Un terme traduit de plusieurs mots : « Glass_transition » le porte aussi.
    let spaced = name.split(|c: char| !c.is_alphanumeric()).collect::<Vec<_>>().join(" ");
    forms.iter().all(|list| list.iter().any(|f| name.contains(f.as_str()) || spaced.contains(f.as_str())))
}

pub(crate) fn documents_matching_name(c: &Connection, q: &SearchQuery, limit: usize) -> Result<Vec<DocumentListing>> {
    if !q.name_boost || !q.terms.iter().any(|t| text::char_count(t) >= 3) { return Ok(vec![]) }
    let mut out = names_carrying(c, q, &term_forms(q), limit)?;
    if let Some(also) = q.also.as_ref().filter(|_| q.bilingual && out.len() < limit) {
        let more = names_carrying(c, q, &also.forms(), limit)?;
        out.extend(more.into_iter().filter(|m| !out.iter().any(|d| d.id == m.id)).collect::<Vec<_>>());
        out.truncate(limit);
    }
    Ok(out)
}

fn names_carrying(c: &Connection, q: &SearchQuery, forms: &[Vec<String>], limit: usize) -> Result<Vec<DocumentListing>> {
    if forms.iter().any(|f| f.iter().all(String::is_empty)) { return Ok(vec![]) }
    let mut expr = forms.iter().map(|f| any_of(f)).collect::<Vec<_>>().join(" AND ");
    if let Some(n) = name_match(q) { expr += &format!(" AND {n}"); }
    let (clauses, more) = doc_clauses(q, "d.");
    let mut args: Args = vec![expr.into()];
    let mut sql: String = clauses.iter().map(|c| format!(" AND {c}")).collect();
    args.extend(more);
    if !q.in_doc_ids.is_empty() { sql += &format!(" AND d.id IN ({})", list(&q.in_doc_ids)); }
    if !q.keeps_all_sources() {
        sql += &format!(" AND EXISTS (SELECT 1 FROM page_src ps WHERE ps.doc_id = d.id AND ps.src IN ({}))", source_codes(q));
    }
    if let Some(x) = name_exclude(q) {
        sql += " AND d.id NOT IN (SELECT rowid FROM docs_fts WHERE docs_fts MATCH ?)";
        args.push(x.into());
    }
    // Quatre fois la place : le tamis du nom écarte ce que seul le dossier faisait répondre.
    let mut st = c.prepare(&format!("SELECT {} FROM docs_fts f JOIN docs d ON d.id = f.rowid
        WHERE docs_fts MATCH ?{sql} ORDER BY d.mtime DESC, d.id ASC LIMIT {}", DocumentListing::COLUMNS, limit * 4))?;
    let rows = st.query_map(params_from_iter(args), DocumentListing::from_row)?.collect::<Result<Vec<_>, _>>()?;
    Ok(rows.into_iter().filter(|d| name_carries(forms, &d.rel_path)).take(limit).collect())
}

/// `FROM … WHERE …` des documents choisis par `nom:` ou `chemin:`.
fn name_candidates(q: &SearchQuery) -> (String, Args) {
    let mut args = Args::new();
    let mut sql = match name_match(q) {
        None => "FROM docs d WHERE 1".to_owned(),
        Some(m) => { args.push(m.into()); "FROM docs_fts JOIN docs d ON d.id = docs_fts.rowid WHERE docs_fts MATCH ?".into() }
    };
    let (clauses, more) = doc_clauses(q, "d.");
    for c in clauses { sql += &format!(" AND {c}"); }
    args.extend(more);
    if !q.in_doc_ids.is_empty() { sql += &format!(" AND d.id IN ({})", list(&q.in_doc_ids)); }
    if let Some(x) = name_exclude(q) {
        sql += " AND d.id NOT IN (SELECT rowid FROM docs_fts WHERE docs_fts MATCH ?)";
        args.push(x.into());
    }
    if let Some(n) = negative(q, q.morphology) {
        sql += &format!(" AND d.id NOT IN (SELECT page_fts.rowid / {PER_DOC} FROM page_fts WHERE page_fts MATCH ?)");
        args.push(n.into());
    }
    (sql, args)
}

/// Rowid de la première page qui porte du texte, celle qu'ouvre un document trouvé par son nom.
fn first_text_rowid(q: &SearchQuery, doc: &str) -> String {
    let (join, sql) = source_filter(q, "t.rowid");
    format!("(SELECT t.rowid FROM page_fts t{join} WHERE t.rowid BETWEEN {doc} * {PER_DOC} + 1 AND {doc} * {PER_DOC} + {}{sql}
        ORDER BY t.rowid LIMIT 1)", PER_DOC - 1)
}

/// Une ligne par document : pertinence du nom, puis le plus récent. Les totaux comptent des documents.
fn by_name(c: &Connection, q: &SearchQuery) -> Result<SearchResults> {
    let (from, args) = name_candidates(q);
    let rank = if q.name_terms.is_empty() { "0.0" } else { "bm25(docs_fts)" };
    let order = "ORDER BY r ASC, mtime DESC, doc_id";
    let base = format!("WITH n AS MATERIALIZED (SELECT d.id AS doc_id, d.mtime AS mtime, {rank} AS r {from})");
    let slice = args.iter().cloned().chain([(q.limit as i64).into(), (q.offset as i64).into()]);
    let (total, rows) = if q.keeps_all_sources() {
        (format!("{base} SELECT count(*) FROM n"),
         format!("{base}, s AS MATERIALIZED (SELECT doc_id, mtime, r FROM n {order} LIMIT ? OFFSET ?)
                  SELECT doc_id, r, {} FROM s {order}", first_text_rowid(q, "s.doc_id")))
    } else {
        // La provenance décide de qui entre : la première page se lit pour tous.
        let s = format!("{base}, s AS MATERIALIZED (SELECT doc_id, mtime, r, {} AS rid FROM n)", first_text_rowid(q, "n.doc_id"));
        (format!("{s} SELECT count(*) FROM s WHERE rid IS NOT NULL"),
         format!("{s} SELECT doc_id, r, rid FROM s WHERE rid IS NOT NULL {order} LIMIT ? OFFSET ?"))
    };
    let total: i64 = c.query_row(&total, params_from_iter(&args), |r| r.get(0))?;
    let rows: Vec<(i64, f64, u32)> = c.prepare(&rows)?.query_map(params_from_iter(slice), |r| {
        Ok((r.get(0)?, r.get(1)?, r.get::<_, Option<i64>>(2)?.map_or(1, |id| (id % PER_DOC) as u32)))
    })?.collect::<Result<_, _>>()?;
    let keys: Vec<_> = rows.iter().map(|r| (r.0, r.2)).collect();
    let (meta, paths) = (page_meta(c, &keys)?, rel_paths(c, &keys)?);
    let hits = rows.into_iter().map(|(doc_id, score, page)| {
        let path = paths.get(&doc_id).cloned().unwrap_or_default();
        Hit { doc_id, page, score, snippet: path.rsplit('/').next().unwrap_or("").to_owned(), path, fuzzy_distance: 0,
              source: meta.get(&schema::rowid(doc_id, page)).map_or(PageSource::Native, |m| m.source), table_of_contents: false, translated: false }
    }).collect();
    Ok(SearchResults { hits, total_pages: total, total_docs: total, ..Default::default() })
}

// Les comptes

/// `WITH u AS (doc_id, page)` : les pages du résultat, sans score. `only` restreint à un
/// document SANS changer la décision de tolérance, prise sur tout le résultat.
fn grouping_prelude(db: &Store, c: &Connection, q: &SearchQuery, only: Option<i64>) -> Result<(String, Args)> {
    if q.searches_names_only() {
        let (from, args) = name_candidates(q);
        let kept = if q.keeps_all_sources() { "" } else { " WHERE rid IS NOT NULL" };
        return Ok((format!("WITH n AS (SELECT d.id AS doc_id, {} AS rid {from}),
            u AS (SELECT doc_id, coalesce(rid % {PER_DOC}, 1) AS page FROM n{kept})", first_text_rowid(q, "d.id")), args))
    }
    let fts = morphology::effective(&q.fts, applies_morphology(q));
    let mut filter = page_filter(q, "page_fts.rowid");
    let matched = count(c, &fts, &filter, AUTO_FUZZY_THRESHOLD)?.pages;
    let narrowed = only.map(|id| SearchQuery { in_doc_ids: vec![id], ..q.clone() });
    if let Some(n) = &narrowed { filter = page_filter(n, "page_fts.rowid"); }
    if let Some(p) = fuzzy_plan(db, c, narrowed.as_ref().unwrap_or(q), &fts, &filter, matched)? { return Ok(p.prelude()) }
    let mut args: Args = vec![fts.into()];
    args.extend(filter.args);
    Ok((format!("WITH u AS (SELECT page_fts.rowid / {PER_DOC} AS doc_id, page_fts.rowid % {PER_DOC} AS page
        FROM page_fts{} WHERE page_fts MATCH ?{})", filter.join, filter.sql), args))
}

/// Toutes les pages que trouve `q`, toutes orthographes comprises, par rowid croissant et sans
/// doublon : les comptes se font ensuite en Rust. En SQL, chaque facette triait toutes les pages
/// et lisait leur document une à une, un tiers de seconde pour un mot présent partout.
fn matched_rowids(db: &Store, c: &Connection, q: &SearchQuery) -> Result<Vec<i64>> {
    if let Some(other) = q.other_half() {
        let mut ids = matched_rowids(db, c, &q.typed_half())?;
        ids.extend(matched_rowids(db, c, &other)?);
        ids.sort_unstable();
        ids.dedup();
        return Ok(ids)
    }
    let fts = morphology::effective(&q.fts, applies_morphology(q));
    let filter = page_filter(q, "page_fts.rowid");
    let matched = count(c, &fts, &filter, AUTO_FUZZY_THRESHOLD)?.pages;
    let branches = match fuzzy_plan(db, c, q, &fts, &filter, matched)? {
        Some(p) => std::iter::once(p.exact).chain(p.branches).collect(),
        None => vec![Branch::exact(&fts, &filter)],
    };
    let mut ids = Vec::new();
    for b in &branches { ids.extend(b.rows(db, c, false)?.iter().map(Row::rowid)); }
    if !ids.is_sorted_by(|a, b| a < b) { ids.sort_unstable(); ids.dedup(); }
    Ok(ids)
}

/// (document, pages) de rowid triés.
fn per_doc(ids: &[i64]) -> Vec<(i64, i64)> {
    let mut out: Vec<(i64, i64)> = Vec::new();
    for id in ids {
        match out.last_mut() { Some((d, n)) if *d == id / PER_DOC => *n += 1, _ => out.push((id / PER_DOC, 1)) }
    }
    out
}

/// Une valeur de facette, rangée comme SQLite range les siennes : NULL, puis les nombres, puis le texte.
#[derive(PartialEq, Eq, PartialOrd, Ord, Hash, Clone)]
enum FacetValue { Null, Int(i64), Text(String) }

/// Une facette des pages `ids` (triées).
fn facet_counts(c: &Connection, ids: &[i64], key: FacetKey) -> Result<Vec<(String, i64)>> {
    let docs = per_doc(ids);
    let lang = language_sql("d.lang");
    let value = match key {
        FacetKey::Folder => "d.top_folder",
        FacetKey::Ext => "d.ext",
        FacetKey::Lang => lang.as_str(),
        FacetKey::ModifiedYear => "strftime('%Y', d.mtime, 'unixepoch', 'localtime')",
        FacetKey::DocYear => "coalesce(strftime('%Y', d.doc_date, 'unixepoch'), '')",
        FacetKey::Source => "NULL",
    };
    // La valeur de chaque document trouvé, par la même expression SQL qu'avant ; une page sans
    // document (effacé entre-temps) ne compte pas.
    let list = format!("[{}]", docs.iter().map(|d| d.0.to_string()).collect::<Vec<_>>().join(","));
    let mut st = c.prepare(&format!("SELECT d.id, {value} FROM json_each(?1) j JOIN docs d ON d.id = j.value"))?;
    let values: HashMap<i64, FacetValue> = st.query_map([list], |r| Ok((r.get(0)?, match r.get(1)? {
        Value::Integer(n) => FacetValue::Int(n),
        Value::Text(t) => FacetValue::Text(t),
        _ => FacetValue::Null,
    })))?.collect::<Result<_, _>>()?;
    let mut counts: HashMap<FacetValue, i64> = HashMap::new();
    if key == FacetKey::Source {
        // Une page absente de `page_src` est du texte natif (0), comme une page à 0.
        let mut st = c.prepare(&format!("SELECT doc_id * {PER_DOC} + page, src FROM page_src WHERE src > 0"))?;
        let other: HashMap<i64, i64> = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
        for id in ids.iter().filter(|id| values.contains_key(&(*id / PER_DOC))) {
            *counts.entry(FacetValue::Int(other.get(id).copied().unwrap_or(0))).or_default() += 1;
        }
    } else {
        for (doc, n) in docs { if let Some(v) = values.get(&doc) { *counts.entry(v.clone()).or_default() += n; } }
    }
    let mut out: Vec<(FacetValue, i64)> = counts.into_iter().collect();
    out.sort_unstable_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    Ok(out.into_iter().map(|(k, n)| (match k {
        // Le mot du filtre d'entrée (`--source ocr`), décision 2.
        FacetValue::Int(n) => place::source_label(PageSource::from_code(n).unwrap_or(PageSource::Native)).to_owned(),
        FacetValue::Text(t) => t,
        FacetValue::Null => String::new(),
    }, n)).collect())
}

/// Les noms seuls (sans mots) : leurs pages viennent d'une requête sur les documents.
fn facets_sql(db: &Store, c: &Connection, q: &SearchQuery, key: FacetKey) -> Result<Vec<(String, i64)>> {
    let lang = language_sql("d.lang");
    let (value, join) = match key {
        FacetKey::Folder => ("d.top_folder", ""),
        FacetKey::Ext => ("d.ext", ""),
        FacetKey::Lang => (lang.as_str(), ""),
        FacetKey::ModifiedYear => ("strftime('%Y', d.mtime, 'unixepoch', 'localtime')", ""),
        // Sans fuseau : c'est un jour civil, écrit à midi UTC.
        FacetKey::DocYear => ("coalesce(strftime('%Y', d.doc_date, 'unixepoch'), '')", ""),
        FacetKey::Source => ("coalesce(s.src, 0)", "LEFT JOIN page_src s ON s.doc_id = x.doc_id AND s.page = x.page"),
    };
    let (prelude, args) = grouping_prelude(db, c, q, None)?;
    let mut st = c.prepare(&format!("{prelude} SELECT {value} AS k, count(*) AS n
        FROM (SELECT doc_id, page FROM u GROUP BY doc_id, page) AS x JOIN docs d ON d.id = x.doc_id {join}
        GROUP BY k ORDER BY n DESC, k"))?;
    let rows = st.query_map(params_from_iter(args), |r| {
        let k = match r.get(0)? {
            // Le mot du filtre d'entrée (`--source ocr`), décision 2.
            Value::Integer(n) => place::source_label(PageSource::from_code(n).unwrap_or(PageSource::Native)).to_owned(),
            Value::Text(t) => t,
            _ => String::new(),
        };
        Ok((k, r.get(1)?))
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// L'ancienne diversité, qui rangeait toutes les lignes : la référence.
    fn by_sorting(rows: &mut [Row]) {
        let mut order: Vec<usize> = (0..rows.len()).collect();
        order.sort_unstable_by(|&a, &b| {
            let (x, y) = (&rows[a], &rows[b]);
            x.doc.cmp(&y.doc).then(x.r.partial_cmp(&y.r).unwrap_or(std::cmp::Ordering::Equal)).then(x.fz.cmp(&y.fz)).then(x.page.cmp(&y.page))
        });
        let (mut doc, mut k) = (None, 0);
        for i in order {
            if doc != Some(rows[i].doc) { (doc, k) = (Some(rows[i].doc), 0); }
            k += 1;
            if k > schema::DIVERSITY_FULL_STRENGTH_PAGES { rows[i].r *= schema::DIVERSITY_DEMOTION; }
        }
    }

    #[test]
    fn la_diversite_sans_tout_ranger_donne_les_memes_scores() {
        let mut seed = 0x9e3779b97f4a7c15u64;
        let mut next = move || { seed ^= seed << 13; seed ^= seed >> 7; seed ^= seed << 17; seed };
        for round in 0..40 {
            let mut rows = Vec::new();
            for doc in 1..(2 + round % 9) as i64 {
                for page in 1..=(next() % 12) as u32 {
                    // Peu de scores distincts : les égalités se départagent par la distance puis la page.
                    rows.push(Row { doc, page, fz: (next() % 3) as u32, r: -((next() % 4) as f64) });
                }
            }
            let (mut a, mut b) = (rows.clone(), rows);
            diversify(&mut a);
            by_sorting(&mut b);
            assert!(a.iter().zip(&b).all(|(x, y)| (x.doc, x.page, x.fz, x.r.to_bits()) == (y.doc, y.page, y.fz, y.r.to_bits())), "tour {round}");
        }
    }

    /// Le classement se garde, se reprend une fois (deux lectures ne se le disputent pas), et ne
    /// vaut plus dès qu'on écrit dans l'index.
    #[test]
    fn un_classement_se_garde_jusqu_a_la_prochaine_ecriture() {
        let db = crate::store::testing::db();
        db.doc("a.pdf", &["azote liquide", "azote"]);
        let q = super::super::parser::query("azote").unwrap();
        let held = |db: &Store| db.rankings.take(&q, &q, &Resume::at(db.epoch())).map(|r| r.rows.len());
        assert_eq!(held(&db), None);
        db.search(&SearchQuery { limit: 1, ..q.clone() }).unwrap();
        assert_eq!((held(&db), held(&db)), (Some(2), None));
        db.search(&SearchQuery { limit: 1, offset: 1, snippet_words: 30, ..q.clone() }).unwrap();
        db.doc("b.pdf", &["azote"]);
        assert_eq!(held(&db), None);
        assert_eq!(db.search(&q).unwrap().total_pages, 3);
        assert_eq!(held(&db), Some(3));
    }

    #[test]
    fn les_tranches_se_rangent_a_la_demande() {
        let rows: Vec<Row> = (0..200u32).map(|i| Row { doc: 1, page: i + 1, fz: 0, r: -f64::from((i * 37) % 101) }).collect();
        let mut sorted = rows.clone();
        sorted.sort_unstable_by(rank_order);
        let mut ranking = Ranking { rows, sorted: 0, totals: Totals { pages: 200, docs: 1, approximate: false }, widest: String::new(), other: None };
        for (offset, limit) in [(40, 10), (0, 5), (45, 30), (190, 50), (0, 200), (300, 4)] {
            let got: Vec<u32> = ranking.slice(offset, limit).0.iter().map(|r| r.page).collect();
            let want: Vec<u32> = sorted.iter().skip(offset).take(limit).map(|r| r.page).collect();
            assert_eq!(got, want, "{offset}+{limit}");
        }
    }
}
