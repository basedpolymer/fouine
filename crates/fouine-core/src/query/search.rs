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

    pub fn search(&self, q: &SearchQuery) -> Result<SearchResults> {
        let start = Instant::now();
        let mut out = self.read(|c| search(self, c, q))?;
        out.elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;
        Ok(out)
    }

    /// Nombre de pages par valeur, la plus fournie d'abord. Après une recherche élargie,
    /// passer [`SearchResults::widened`] pour compter ce qui est affiché.
    pub fn facets(&self, q: &SearchQuery, key: FacetKey) -> Result<Vec<(String, i64)>> {
        if q.fts.trim().is_empty() && !q.searches_names_only() { return Ok(vec![]) }
        self.read(|c| facets(self, c, q, key))
    }

    /// Les facettes `keys` et les pages par document d'une même requête, d'une seule lecture des
    /// pages : ce que valent [`Store::facets`] pour chaque clé puis [`Store::matched_page_counts`],
    /// pour le prix d'une facette (six fois moins quand aucun filtre n'est posé).
    pub fn counts(&self, q: &SearchQuery, keys: &[FacetKey]) -> Result<(Vec<FacetValues>, HashMap<i64, i64>)> {
        if q.searches_names_only() || q.fts.trim().is_empty() {
            let facets = keys.iter().map(|k| self.facets(q, *k)).collect::<Result<_>>()?;
            return Ok((facets, self.matched_page_counts(q)?))
        }
        self.read(|c| {
            let ids = matched_rowids(self, c, q)?;
            let facets = keys.iter().map(|k| facet_counts(c, &ids, *k)).collect::<Result<_>>()?;
            Ok((facets, per_doc(&ids).into_iter().collect()))
        })
    }

    /// Pages touchées par document, sur tout le résultat et pas seulement la tranche rendue.
    pub fn matched_page_counts(&self, q: &SearchQuery) -> Result<HashMap<i64, i64>> {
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
            Ok(out)
        })
    }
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

fn search(db: &Store, c: &Connection, q: &SearchQuery) -> Result<SearchResults> {
    if q.searches_names_only() { return by_name(c, q) }
    let exact = search_once(db, c, q, q)?;
    let name_matches = if q.offset == 0 { documents_matching_name(c, q, 5)? } else { vec![] };
    // Le quorum d'abord : il garde les mots tapés, la tolérance en change l'orthographe.
    if let Some(r) = quorum_pass(db, c, q, &exact)? { return Ok(SearchResults { name_matches, ..r }) }
    // Sur le TOTAL : une tranche vide au-delà du dernier résultat n'est pas une recherche vide.
    let deserves = exact.total_pages == 0 && !q.terms.is_empty() && q.fuzzy != FuzzyMode::Off
        && !(q.fuzzy == FuzzyMode::On && q.fuzzy_scope == FuzzyScope::All);
    if deserves {
        let retry = SearchQuery { fuzzy: FuzzyMode::On, fuzzy_scope: FuzzyScope::All, ..q.clone() };
        let r = search_once(db, c, &retry, &retry)?;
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

/// `typed` : la requête d'où viennent les bonus, quand ce n'est pas `q` (quorum).
///
/// Le score, la diversité et la tranche se calculent ici plutôt qu'en SQL : SQLite rangeait
/// toutes les pages trouvées par une fonction de fenêtre, des millisecondes par millier.
fn search_once(db: &Store, c: &Connection, q: &SearchQuery, typed: &SearchQuery) -> Result<SearchResults> {
    if q.fts.trim().is_empty() { return Ok(SearchResults::default()) }
    let fts = morphology::effective(&q.fts, applies_morphology(q));
    let filter = page_filter(q, "page_fts.rowid");
    let exact = Branch::exact(&fts, &filter);
    let mut rows = exact.rows(db, c, true)?;
    // Les mêmes pages, dans le même ordre, qu'un comptage arrêté au seuil.
    let mut totals = Totals::of(&rows, q.approximate_threshold);
    let plan = fuzzy_plan(db, c, q, &fts, &filter, totals.pages)?;
    let probes = probes(typed, totals.pages);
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
    boost(c, &probes, &mut rows)?;
    if diversity { diversify(&mut rows); }
    let rows = slice(rows, q.offset, q.limit);

    // Les sommaires se cherchent pendant que les extraits se découpent : mêmes pages, autre lecteur.
    let keys: Vec<(i64, u32)> = rows.iter().map(|r| (r.doc, r.page)).collect();
    let (tables, mut snippets, meta, paths) = std::thread::scope(|s| {
        let tables = s.spawn(|| db.read(|c| tables_of_contents(c, q, &rows)));
        let rest = (snippets(db, c, q, &rows, &widest), page_meta(c, &keys), rel_paths(c, &keys));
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
            table_of_contents: tables.contains(&r.rowid()),
        }).collect(),
        total_pages: totals.pages, total_docs: totals.docs, totals_approximate: totals.approximate,
        ..Default::default()
    })
}

/// L'ordre rendu : score croissant (bm25 est négatif), puis distance, document, page.
fn rank_order(a: &Row, b: &Row) -> std::cmp::Ordering {
    a.r.partial_cmp(&b.r).unwrap_or(std::cmp::Ordering::Equal).then(a.fz.cmp(&b.fz)).then(a.doc.cmp(&b.doc)).then(a.page.cmp(&b.page))
}

/// La tranche demandée, sans ranger ce qui vient après.
fn slice(mut rows: Vec<Row>, offset: usize, limit: usize) -> Vec<Row> {
    let end = offset.saturating_add(limit);
    if end < rows.len() { rows.select_nth_unstable_by(end, rank_order); rows.truncate(end); }
    rows.sort_unstable_by(rank_order);
    rows.into_iter().skip(offset).collect()
}

/// Les bonus multiplient un score NÉGATIF : plus grand, plus haut. Même somme, dans le même
/// ordre, que `r * (1.0 + 0.8 * x + …)` en SQL.
fn boost(c: &Connection, p: &Probes, rows: &mut [Row]) -> Result<()> {
    let mut sets = Vec::new();
    for (_, expr, weight, doc) in p.each() {
        let fts = if doc { "docs_fts" } else { "page_fts" };
        let ids: HashSet<i64> = c.prepare(&format!("SELECT rowid FROM {fts} WHERE {fts} MATCH ?"))?
            .query_map([expr], |r| r.get(0))?.collect::<Result<_, _>>()?;
        sets.push((ids, weight, doc));
    }
    if sets.is_empty() { return Ok(()) }
    for row in rows {
        let mut m = 1.0;
        for (ids, weight, doc) in &sets { m += weight * f64::from(u8::from(ids.contains(&if *doc { row.doc } else { row.rowid() }))); }
        row.r *= m;
    }
    Ok(())
}

/// Les pages d'un même document au-delà de la troisième perdent la moitié de leur score.
fn diversify(rows: &mut [Row]) {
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
fn snippets(db: &Store, c: &Connection, q: &SearchQuery, rows: &[Row], fts: &str) -> Result<HashMap<i64, String>> {
    // Un préfixe rejoue toute l'expression à chaque lecteur (voir `snippets_of`) : un seul.
    let share = if fts.contains('*') { 1 } else { rows.len().div_ceil(SNIPPETS_PER_READER).min(SNIPPET_READERS) };
    if share <= 1 { return snippets_of(c, q, rows, fts) }
    let mut parts = rows.chunks(rows.len().div_ceil(share));
    let first = parts.next().unwrap_or_default();
    std::thread::scope(|s| {
        let others: Vec<_> = parts.map(|part| s.spawn(move || db.read(|c| snippets_of(c, q, part, fts)))).collect();
        let mut out = snippets_of(c, q, first, fts)?;
        for h in others { out.extend(h.join().unwrap_or_else(|e| std::panic::resume_unwind(e))?); }
        Ok(out)
    })
}

/// Par rowid, FTS5 rejoue l'expression pour chaque page : ruineux pour un préfixe (800 ms
/// contre 30). `+rowid` la joue une seule fois et garde les bonnes pages.
fn snippets_of(c: &Connection, q: &SearchQuery, rows: &[Row], fts: &str) -> Result<HashMap<i64, String>> {
    if rows.is_empty() { return Ok(HashMap::new()) }
    let once = if fts.contains('*') { "+" } else { "" };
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

fn only_bare_words(q: &SearchQuery) -> bool {
    !q.fts.contains(['"', '*', '(', ')']) && !q.fts.contains(" OR ")
        && q.terms.iter().all(|t| morphology::is_substitutable(t, &q.fts))
}

/// Les pages qui portent tous les mots d'abord, puis celles qui en portent la plupart.
fn quorum_pass(db: &Store, c: &Connection, q: &SearchQuery, strict: &SearchResults) -> Result<Option<SearchResults>> {
    let Some(fts) = quorum_expression(q, strict.total_pages) else { return Ok(None) };
    let trigger = schema::QUORUM_TRIGGER as usize;
    let head = if q.offset == 0 && q.limit >= trigger { strict.hits.clone() }
               else { search_once(db, c, &SearchQuery { offset: 0, limit: trigger, ..q.clone() }, q)?.hits };
    let wide = SearchQuery { fts, offset: 0, limit: q.offset + q.limit + head.len(), ..q.clone() };
    let relaxed = search_once(db, c, &wide, q)?;
    // À total égal, rien n'a été relâché : ne pas l'annoncer.
    if relaxed.total_pages <= strict.total_pages { return Ok(None) }
    let known: HashSet<(i64, u32)> = head.iter().map(|h| (h.doc_id, h.page)).collect();
    let tail = relaxed.hits.into_iter().filter(|h| !known.contains(&(h.doc_id, h.page)));
    let hits = head.into_iter().chain(tail).skip(q.offset).take(q.limit).collect();
    let widened = Some(Box::new(SearchQuery { offset: q.offset, limit: q.limit, ..wide }));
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
        typed,
    }
}

/// Les formes de chaque mot, la forme tapée en tête.
fn term_forms(q: &SearchQuery) -> Vec<Vec<String>> {
    let m = applies_morphology(q);
    q.terms.iter().map(|t| if m { morphology::forms_among(t, &q.terms) } else { vec![morphology::fold(t)] }).collect()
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
struct Branch { rowid: &'static str, divisor: f64, from: String, args: Args, fz: u32, split: bool }

impl Branch {
    fn exact(fts: &str, filter: &Filter) -> Self {
        Self { rowid: "page_fts.rowid", divisor: 1.0, fz: 0, split: !filter.one_doc,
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
            if !more { return if ranked { self.scored(c, rows, &parts, &self.idf(c)?) } else { Ok(rows) } }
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
            let idf = ranked.then(|| s.spawn(|| db.read(|c| self.idf(c))));
            let others: Vec<_> = (1..workers.min(ranges.len())).map(|_| s.spawn(|| db.read(|c| work(c)))).collect();
            let mut pieces = work(c)?;
            for h in others { pieces.extend(joined(h)?); }
            pieces.sort_unstable_by_key(|p| p.0);
            for (_, r, p) in pieces { rows.extend(r); parts.extend(p); }
            match idf { Some(idf) => self.scored(c, rows, &parts, &joined(idf)?), None => Ok(rows) }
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

    /// L'IDF de l'expression, sur toute la table (les filtres n'y changent rien).
    fn idf(&self, c: &Connection) -> Result<Vec<f64>> {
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
            rowid: "f.rowid", divisor: (1 + d) as f64, fz: d as u32, split: !f.one_doc,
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

/// Le NOM DU FICHIER porte-t-il une forme de chaque mot ? `docs_fts` connaît aussi le dossier
/// parent, qui ferait annoncer « cours » pour tout ce qui est rangé dans « Cours ».
fn name_carries(forms: &[Vec<String>], rel_path: &str) -> bool {
    let name = morphology::fold(schema::strip_extension(rel_path.rsplit('/').next().unwrap_or(rel_path)));
    forms.iter().all(|list| list.iter().any(|f| name.contains(f.as_str())))
}

pub(crate) fn documents_matching_name(c: &Connection, q: &SearchQuery, limit: usize) -> Result<Vec<DocumentListing>> {
    if !q.name_boost || !q.terms.iter().any(|t| text::char_count(t) >= 3) { return Ok(vec![]) }
    let forms = term_forms(q);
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
    Ok(rows.into_iter().filter(|d| name_carries(&forms, &d.rel_path)).take(limit).collect())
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
              source: meta.get(&schema::rowid(doc_id, page)).map_or(PageSource::Native, |m| m.source), table_of_contents: false }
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

fn facets(db: &Store, c: &Connection, q: &SearchQuery, key: FacetKey) -> Result<Vec<(String, i64)>> {
    if q.searches_names_only() { return facets_sql(db, c, q, key) }
    facet_counts(c, &matched_rowids(db, c, q)?, key)
}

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
