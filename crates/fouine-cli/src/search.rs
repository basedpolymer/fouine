//! `fouine search`, `fouine list`, `fouine read`. Lecture seule : jamais d'index créé, jamais de verrou.
use crate::{names, open_reader, out, say, usage};
use clap::{Args, ValueEnum};
pub use fouine_core::query::entry::state_word;
use fouine_core::query::entry::DocumentEntry;
use crate::signe::Signe;
use fouine_core::query::{AGENT_SNIPPET_WORDS, UNDETERMINED_LANGUAGE, dates, digest::{Digest, DigestOptions}, explain, folders};
use fouine_core::{DocState, DocumentFilter, DocumentOrder, FacetKey, FuzzyMode, FuzzyScope, PageSource, QueryError,
    Result, SearchQuery, Store, parse, schema, volumes::Mounts};
use serde_json::{Value, json};

const SYNTAX: &str = "\
Query syntax:
  azote reduction          both words
  \"gaz parfait\"            exact phrase
  spectro*                 prefix (at least 4 letters before *)
  -biologie                exclude the documents that carry this word
  near:5 azote reduction   within 5 words of each other (pres:)
  folder:Cours ext:pdf     one folder, one extension (dossier:)
  name:rapport             file or folder name only (nom:)
  body:rapport             page text only (texte:)
  path:Offres              the whole path contains this (chemin:)
  -ext:md                  exclude; also -folder:, -name:, -path:

A query that starts with “-” goes after “--”: fouine search --json -- '-ext:md polymer'";

#[derive(Clone, Copy, ValueEnum)] enum Fuzzy { Off, Auto, On }
#[derive(Clone, Copy, ValueEnum)] enum Scope { Ocr, All }
#[derive(Clone, Copy, ValueEnum)] enum Origin { Native, Ocr, Transcript }
#[derive(Clone, Copy, PartialEq, ValueEnum)] enum Mark { Guillemets, Brackets, Asterisks, None }
#[derive(Clone, Copy, ValueEnum)]
#[value(rename_all = "snake_case")]
enum Facet { DocYear, #[value(alias = "year")] ModifiedYear, Folder, Ext, Source, Lang }

#[derive(Args)]
#[command(after_help = SYNTAX)]
pub struct SearchArgs {
    query: String,
    /// Pages returned
    #[arg(long, default_value_t = 10)] limit: usize,
    /// Pages skipped
    #[arg(long, default_value_t = 0)] offset: usize,
    /// Count the results by this facet (doc_year: the year the document carries)
    #[arg(long)] facet: Option<Facet>,
    /// Restrict to this document; repeatable
    #[arg(long = "in", value_name = "DOC_ID")] documents: Vec<i64>,
    /// Restrict to this language, ISO 639-1 (`und` = undetermined); repeatable
    #[arg(long)] lang: Vec<String>,
    /// Only documents modified on or after this date
    #[arg(long, value_name = "YYYY-MM-DD", value_parser = since)] since: Option<f64>,
    /// Restrict to pages whose text has this origin
    #[arg(long)] source: Option<Origin>,
    /// Also return up to N files found by their name, that Fouine does not read (`files` in the JSON)
    #[arg(long, value_name = "N", default_value_t = 0)] names: usize,
    /// JSON output, for programs
    #[arg(long)] json: bool,
    /// Words in each snippet, 8 to 64
    #[arg(long, default_value_t = AGENT_SNIPPET_WORDS as u64, value_parser = clap::value_parser!(u64).range(8..=64))] snippet_words: u64,
    /// Send the query to FTS5 as it is
    #[arg(long)] raw_fts: bool,
    /// Tolerate typos
    #[arg(long, default_value = "auto")] fuzzy: Fuzzy,
    /// Where typos are tolerated
    #[arg(long, default_value = "ocr")] fuzzy_scope: Scope,
    /// What surrounds the matched words [default: guillemets; in a terminal, a highlight alone]
    #[arg(long)] mark: Option<Mark>,
    /// Calibration: no bonus for phrases, nearby words and file names
    #[arg(long)] no_proximity: bool,
    /// Calibration: the words as typed, without singular and plural
    #[arg(long)] no_morphology: bool,
    /// Calibration: do not demote the fourth and later pages of a document
    #[arg(long)] no_diversity: bool,
    /// Calibration: no bonus for the words as typed
    #[arg(long)] no_typed_form: bool,
    /// Calibration: always require every word
    #[arg(long)] no_quorum: bool,
    /// Calibration: leave tables of contents where they rank
    #[arg(long)] no_demote_toc: bool,
}

fn since(s: &str) -> Result<f64, String> { dates::start_of_day(s).ok_or_else(|| "expects a date written YYYY-MM-DD".into()) }

/// Marques d'un terminal : aucun document ne porte ces caractères d'usage privé, alors qu'un texte
/// français est plein de guillemets.
const LIVE: (char, char) = ('\u{E0F1}', '\u{E0F2}');
/// De même pour ce qui s'écrit atténué autour de l'extrait.
const DIM: (char, char) = ('\u{E0F3}', '\u{E0F4}');

pub fn search(a: SearchArgs) -> Result<()> {
    // Une requête refusée l'est avant d'ouvrir l'index.
    let mut q = if a.raw_fts { SearchQuery { fts: a.query.clone(), morphology: false, ..Default::default() } }
                else { parse(&a.query).unwrap_or_else(|e| refuse(e)).into_query() };
    let store = open_reader()?;
    check_filters(&store, &mut q, &a)?;
    let ink = out::ink().filter(|_| !a.json);
    let marks = match a.mark.unwrap_or(if ink.is_some() { Mark::None } else { Mark::Guillemets }) {
        Mark::Guillemets => ("«", "»"), Mark::Brackets => ("[", "]"), Mark::Asterisks => ("**", "**"), Mark::None => ("", "") };
    let used = if ink.is_some() { (LIVE.0.to_string(), LIVE.1.to_string()) } else { (marks.0.to_owned(), marks.1.to_owned()) };
    q = SearchQuery {
        limit: a.limit, offset: a.offset, in_doc_ids: a.documents, langs: a.lang, modified_after: a.since,
        sources: a.source.map(|s| match s { Origin::Native => PageSource::Native, Origin::Ocr => PageSource::Ocr,
                                            Origin::Transcript => PageSource::Transcript }).into_iter().collect(),
        fuzzy: match a.fuzzy { Fuzzy::Off => FuzzyMode::Off, Fuzzy::Auto => FuzzyMode::Auto, Fuzzy::On => FuzzyMode::On },
        fuzzy_scope: match a.fuzzy_scope { Scope::Ocr => FuzzyScope::OcrOnly, Scope::All => FuzzyScope::All },
        ranking_boosts: !a.no_proximity, morphology: q.morphology && !a.no_morphology, typed_form_boost: !a.no_typed_form,
        diversify_documents: !a.no_diversity, quorum: !a.no_quorum, demote_table_of_contents: !a.no_demote_toc,
        snippet_markers: used, snippet_words: a.snippet_words as usize, ..q
    };
    let words = if a.raw_fts { vec![] } else { explain::words_of(&a.query) };
    let facet = a.facet.map(|f| match f { Facet::DocYear => FacetKey::DocYear, Facet::ModifiedYear => FacetKey::ModifiedYear,
        Facet::Folder => FacetKey::Folder, Facet::Ext => FacetKey::Ext, Facet::Source => FacetKey::Source, Facet::Lang => FacetKey::Lang });
    let found = store.digest(&q, &words, DigestOptions { facet, links: false })?;
    let files = (a.names > 0 && !a.raw_fts).then(|| names::elsewhere(&store, &a.query, a.names.min(1_000)));
    if a.json {
        let mut v = found.json();
        if let Some(f) = files { v["files"] = f; }
        out::json(&v);
        return Ok(());
    }
    match ink {
        Some(ink) => say!("{}", live(&found, ink, marks)),
        None => say!("{}", out::plain(&found.text())),
    }
    if let Some(files) = files.as_ref().and_then(Value::as_array).filter(|f| !f.is_empty()) {
        say!("files found by their name, elsewhere on this computer:");
        for f in files { say!("{}", names::line(f)); }
    }
    Ok(())
}

/// Dans un terminal : le signe et le bilan, puis les pages sous leur document, numéros dans
/// l'accent, pages et pertinences en colonnes, mots trouvés au surligneur.
fn live(d: &Digest, ink: &out::Ink, marks: (&str, &str)) -> String {
    let r = &d.results;
    let (pages, docs) = d.totals();
    let names = r.name_matches.len();
    let mut lines = vec![match (r.total_pages, names) {
        (0, 0) => Signe::Rien.line(Some(ink), &format!("no page found, {:.0} ms", r.elapsed_ms)),
        (0, n) => Signe::Trouve.line(Some(ink), &format!("no page, {n} file name{}, {:.0} ms", if n == 1 { "" } else { "s" }, r.elapsed_ms)),
        _ => Signe::Trouve.line(Some(ink), &format!("{pages}, {docs}, {:.0} ms", r.elapsed_ms)),
    }];
    lines.extend(d.notes.iter().map(|n| format!("{} {n}", out::dim("note:"))));
    let document = |doc: &fouine_core::query::digest::DigestDocument| {
        let shown = out::plain(&doc.path);
        let path = if doc.mounted { out::link(doc.path.as_ref(), &shown) } else { shown };
        format!("{} \x1b[1m{path}\x1b[0m {}{}", out::number(doc.id), out::dim(&format!("({} p.)", doc.pages)), out::plain(&doc.remarks()))
    };
    let find = |id: i64| d.documents.iter().find(|doc| doc.id == id);
    if names > 0 {
        lines.push("file names that match:".into());
        lines.extend(r.name_matches.iter().filter_map(|m| find(m.id)).map(document));
        if !d.hits.is_empty() { lines.push("pages:".into()); }
    }
    // « p.123 100% », puis l'extrait, replié sous lui-même à la largeur du terminal.
    let width = d.hits.iter().map(|h| h.hit.page.to_string().len()).max().unwrap_or(1) + 2;
    let margin = 2 + width + 1 + 4 + 1;
    let room = out::columns().map_or(usize::MAX, |c| c.saturating_sub(margin + 1).max(30));
    for doc in d.documents.iter().filter(|doc| d.hits.iter().any(|h| h.hit.doc_id == doc.id)) {
        lines.push(document(doc));
        for h in d.hits.iter().filter(|h| h.hit.doc_id == doc.id) {
            let mut text = h.about().map(|a| format!("{}({a}){} ", DIM.0, DIM.1)).unwrap_or_default();
            text += &h.snippet().replace(LIVE.0, &format!("{}{}", LIVE.0, marks.0)).replace(LIVE.1, &format!("{}{}", marks.1, LIVE.1));
            let tags = h.tags();
            if !tags.is_empty() { text += &format!(" {}[{}]{}", DIM.0, tags.join(", "), DIM.1); }
            let mut head = format!("  {:>width$} {} ", format!("p.{}", h.hit.page), out::dim(&format!("{:>3}%", h.relevance)));
            for piece in out::wrap(&out::plain(&text), room, &[LIVE, DIM]) {
                let piece = piece.replace(LIVE.0, &format!("\x1b[{}m", ink.mark)).replace(DIM.0, "\x1b[2m").replace([LIVE.1, DIM.1], "\x1b[0m");
                lines.push(std::mem::replace(&mut head, " ".repeat(margin)) + &piece);
            }
        }
    }
    lines.extend(d.facet_line());
    lines.extend(d.next_offset.map(|n| out::dim(&format!("more: --offset {n}"))));
    lines.join("\n")
}

/// Une requête que l'analyseur refuse est une faute d'argument : dite comme les autres, avec l'usage.
fn refuse(e: QueryError) -> ! {
    use clap::CommandFactory;
    let mut fouine = crate::Cli::command();
    fouine.build();
    let search = fouine.find_subcommand_mut("search").expect("la sous-commande search");
    crate::signe::usage_error(&search.error(clap::error::ErrorKind::ValueValidation, e));
    std::process::exit(64)
}

/// Une valeur que l'index contredit rendrait zéro résultat, comme un corpus muet sur le sujet.
fn check_filters(store: &Store, q: &mut SearchQuery, a: &SearchArgs) -> Result<()> {
    if !q.folders.is_empty() || !q.folder_excludes.is_empty() {
        let known: Vec<_> = store.roots()?.into_iter().map(|r| r.label).collect();
        q.folders = folders::resolve(&q.folders, &known)?;
        q.folder_excludes = folders::resolve(&q.folder_excludes, &known)?;
    }
    if !a.lang.is_empty() {
        let known = store.known_languages(&[])?;
        let unknown = a.lang.iter().find(|l| **l != UNDETERMINED_LANGUAGE && !known.iter().any(|k| k.eq_ignore_ascii_case(l)));
        if let Some(l) = unknown.filter(|_| !known.is_empty()) {
            return usage(format!("unknown language “{l}” — languages in this index: {}", known.join(", ")));
        }
    }
    let unknown = store.unknown_doc_ids(&a.documents)?;
    if unknown.is_empty() { return Ok(()) }
    let ids = unknown.iter().map(i64::to_string).collect::<Vec<_>>().join(", ");
    usage(format!("unknown document id{} {ids} — `fouine search … --json` gives doc_id", if unknown.len() > 1 { "s" } else { "" }))
}

#[derive(Clone, Copy, ValueEnum)] enum State { Indexed, Failed, Skipped, Pending }
#[derive(Clone, Copy, ValueEnum)] enum Order { Path, Pages, Recent }

#[derive(Args)]
pub struct ListArgs {
    /// One folder, by its label
    #[arg(long)] folder: Option<String>,
    /// Extension, without the dot
    #[arg(long)] ext: Option<String>,
    /// A fragment of the path, matched literally
    #[arg(long)] path_contains: Option<String>,
    /// Keep only these states; repeatable (default: all)
    #[arg(long)] state: Vec<State>,
    /// recent: newest first; path: alphabetical; pages: longest first
    #[arg(long, default_value = "recent")] order: Order,
    /// Documents per page, 500 at most
    #[arg(long, default_value_t = 20, value_parser = clap::value_parser!(u64).range(1..=500))] limit: u64,
    /// Documents skipped
    #[arg(long, default_value_t = 0)] offset: usize,
    /// JSON output, for programs
    #[arg(long)] json: bool,
}

pub fn list(a: ListArgs) -> Result<()> {
    let store = open_reader()?;
    if let Some(f) = a.folder.as_ref().filter(|f| !f.is_empty()) {
        let known: Vec<_> = store.roots()?.into_iter().map(|r| r.label).collect();
        if !known.is_empty() && !known.contains(f) {
            return usage(format!("unknown folder “{f}” — folders in this index: {}", known.join(", ")));
        }
    }
    let states = a.state.iter().map(|s| match s { State::Indexed => DocState::Extracted, State::Failed => DocState::Failed,
                                                  State::Skipped => DocState::Skipped, State::Pending => DocState::Discovered }).collect::<Vec<_>>();
    let filter = DocumentFilter { folder: a.folder, ext: a.ext, path_contains: a.path_contains, states: (!states.is_empty()).then_some(states) };
    let order = match a.order { Order::Path => DocumentOrder::Path, Order::Pages => DocumentOrder::Pages, Order::Recent => DocumentOrder::Recent };
    let (total, limit) = (store.count_documents(&filter)?, a.limit as usize);
    // Un de plus que demandé : la suite s'observe, le total a pu changer entre deux requêtes.
    let mut rows = store.list_documents(&filter, order, limit + 1, a.offset)?;
    let next = (rows.len() > limit).then_some(a.offset + limit);
    rows.truncate(limit);
    let ocr = store.ocr_page_counts(&rows.iter().map(|r| r.id).collect::<Vec<_>>())?;
    let mounts = Mounts::now();
    let entries: Vec<_> = rows.iter()
        .map(|r| DocumentEntry::new(r, mounts.absolute(&r.vol_uuid, &r.rel_path), ocr.get(&r.id).copied().unwrap_or(0), false)).collect();
    if a.json {
        let mut out = json!({"documents": entries.iter().map(|e| e.json.clone()).collect::<Vec<_>>(), "total": total});
        if let Some(n) = next { out["next_offset"] = n.into(); }
        out::json(&out);
        return Ok(());
    }
    for e in &entries { say!("{}", line(e)); }
    let sign = if entries.is_empty() { Signe::Rien } else { Signe::Trouve };
    say!("{}", sign.line(out::ink(), &format!("{} of {total} documents{}", entries.len(), next.map(|n| format!(" — more: --offset {n}")).unwrap_or_default())));
    Ok(())
}

/// La ligne de `fouine list` : le chemin cliquable dans un terminal, le reste débarrassé des contrôles.
fn line(e: &DocumentEntry) -> String {
    let shown = e.absolute.as_ref().map_or_else(|| out::plain(&e.path), |p| out::link(p, &out::plain(&e.path)));
    std::iter::once(format!("{} {shown}", out::number(e.id))).chain(e.details.iter().map(|d| out::plain(d))).collect::<Vec<_>>().join(" · ")
}

#[derive(Args)]
pub struct ReadArgs {
    /// The number in brackets in `fouine search` or `fouine list`
    #[arg(value_parser = clap::value_parser!(i64).range(1..))] doc_id: i64,
    #[arg(value_parser = clap::value_parser!(u32).range(1..=schema::MAX_PAGE as i64))] page: u32,
    /// Characters read from this page and from each context page, 200 to 40000
    #[arg(long, default_value_t = 4_000, value_parser = clap::value_parser!(u64).range(200..=40_000))] max_chars: u64,
    /// Start this many characters in
    #[arg(long, default_value_t = 0)] offset: usize,
    /// Also read N pages before and after, 0 to 2
    #[arg(long, default_value_t = 0, value_parser = clap::value_parser!(u32).range(0..=2))] context: u32,
    /// JSON output
    #[arg(long)] json: bool,
}

pub fn read(a: ReadArgs) -> Result<()> {
    let store = open_reader()?;
    let Some(doc) = store.doc_row(a.doc_id)? else {
        return usage(format!("no document {} in this index — `fouine list` shows what is indexed", a.doc_id));
    };
    let mut page = store.read_page(a.doc_id, a.page, a.max_chars as usize, a.offset, a.context)?;
    if doc.record.ext == "pdf" && store.doc_info(a.doc_id)? == Default::default() { read_printed_numbers(&mut page); }
    if a.json { out::json(&page.json()); } else { say!("{}", out::plain(&page.text())); }
    Ok(())
}

/// Un PDF lu par le Mac n'a pas ses numéros imprimés dans l'index (ni rien de ce que range la
/// lecture Rust) : un lecteur les relit dans le fichier, comme le Swift à chaque lecture. Sans
/// fichier ou sans réponse, la page garde son rang.
fn read_printed_numbers(r: &mut fouine_core::PageReading) {
    let Some(path) = r.path.clone() else { return };
    let pages: Vec<&mut fouine_core::Page> = std::iter::once(&mut r.page).chain(r.context.iter_mut()).collect();
    if pages.iter().any(|p| p.label.is_some()) { return }
    let numbers: Vec<u32> = pages.iter().map(|p| p.number).collect();
    let Ok(readers) = crate::index::this_program().and_then(|me| fouine_extract::WorkerPool::new(&me, 1, Default::default())) else { return };
    let Ok(labels) = readers.page_labels(&path, &numbers, &|| false) else { return };
    for p in pages { p.label = labels.iter().find(|l| l.0 == p.number).map(|l| l.1.clone()); }
}
