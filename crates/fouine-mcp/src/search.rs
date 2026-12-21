//! `fouine_search`. La règle du fichier : un repli s'annonce, il ne se tait jamais. Le pire mode
//! de panne d'un serveur d'agent n'est pas l'erreur mais la réponse plausible et fausse ; une
//! recherche élargie rend donc un succès qui le DIT (`fuzzy_fallback`, `quorum`, `note`), et un
//! filtre dont la valeur n'existe pas est refusé en nommant celles qui existent : zéro résultat
//! se lirait comme « le corpus ne traite pas le sujet ».
use crate::budget::{self, cursor};
use crate::index::describe;
use crate::protocol::{RpcError, ToolResult};
use crate::server::Server;
use crate::tools::{SEARCH_LIMIT, SEARCH_MAX_LIMIT};
use crate::{int, string};
use fouine_core::query::digest::DigestOptions;
use fouine_core::query::{AGENT_SNIPPET_WORDS, UNDETERMINED_LANGUAGE, dates, explain, folders};
use fouine_core::{FacetKey, FuzzyMode, PageSource, Result, SearchQuery, text};
use serde_json::{Map, Value};
use std::collections::HashSet;

impl Server {
    pub(crate) fn search(&mut self, a: &Map<String, Value>) -> Result<ToolResult, RpcError> {
        let query = a.get("query").and_then(Value::as_str).unwrap_or("");
        let limit = int(a, "limit", SEARCH_LIMIT).clamp(1, SEARCH_MAX_LIMIT) as usize;
        let words = int(a, "snippet_words", AGENT_SNIPPET_WORDS as i64).clamp(8, 64) as usize;
        let offset = cursor::offset(a)?;
        // Une requête refusée est une erreur d'OUTIL : l'argument est une chaîne valide, c'est son
        // contenu que le modèle doit réécrire, et un `isError` met la phrase là où il la lit.
        let mut q = match fouine_core::parse(query) {
            Ok(p) => p.into_query(),
            Err(e) => return Ok(ToolResult::failure(format!("fouine_search.query: {e}"))),
        };
        // Les filtres en arguments s'ajoutent à ceux de la syntaxe : l'intersection.
        if let Some(f) = string(a, "folder") { q.folders.push(f.into()); }
        if let Some(e) = string(a, "ext") { q.exts.push(e.to_lowercase().trim_matches('.').into()); }
        if let Some(l) = string(a, "lang") { q.langs.push(l.to_lowercase()); }
        q.sources = match string(a, "source") {
            Some("ocr") => vec![PageSource::Ocr],
            Some("native") => vec![PageSource::Native],
            Some("transcript") => vec![PageSource::Transcript],
            _ => vec![],
        };
        q.in_doc_ids = a.get("doc_ids").and_then(Value::as_array).into_iter().flatten().filter_map(crate::protocol::integer).collect();
        // Une date illisible est une erreur : filtrer sur rien répondrait à une autre question.
        if let Some(s) = string(a, "since") {
            match dates::start_of_day(s) {
                Some(t) => q.modified_after = Some(t),
                None => return Ok(ToolResult::failure("fouine_search.since: write the date as YYYY-MM-DD (for example 2025-01-31)")),
            }
        }
        q.fuzzy = match string(a, "fuzzy") { Some("off") => FuzzyMode::Off, Some("on") => FuzzyMode::On, _ => FuzzyMode::Auto };
        q.snippet_markers = match string(a, "marks") {
            Some("brackets") => ("[".into(), "]".into()),
            Some("asterisks") => ("**".into(), "**".into()),
            Some("none") => (String::new(), String::new()),
            _ => ("«".into(), "»".into()),
        };
        q.bilingual = a.get("bilingual").and_then(Value::as_bool).unwrap_or(true);
        (q.snippet_words, q.limit, q.offset) = (words, limit, offset);
        Ok(self.lexical(q, query, a).unwrap_or_else(|e| ToolResult::failure(format!("cannot search the Fouine index: {}", describe(&e)))))
    }

    fn lexical(&mut self, mut q: SearchQuery, query: &str, a: &Map<String, Value>) -> Result<ToolResult> {
        let index = &self.index;
        if !q.folders.is_empty() || !q.folder_excludes.is_empty() {
            // Les racines SERVIES : un dossier hors périmètre est refusé comme un inconnu.
            let known: Vec<String> = index.roots()?.into_iter().map(|r| r.label).collect();
            match (folders::resolve(&q.folders, &known), folders::resolve(&q.folder_excludes, &known)) {
                (Ok(f), Ok(x)) => (q.folders, q.folder_excludes) = (f, x),
                (Err(e), _) | (_, Err(e)) => return Ok(ToolResult::failure(format!("fouine_search: {e}"))),
            }
        }
        if !q.langs.is_empty() {
            // On ne refuse que ce qu'on peut contredire : sans langue connue, le filtre passe.
            let known = index.known_languages()?;
            let unknown = q.langs.iter().find(|l| *l != UNDETERMINED_LANGUAGE && !known.iter().any(|k| k.eq_ignore_ascii_case(l)));
            if let Some(l) = unknown.filter(|_| !known.is_empty()) {
                return Ok(ToolResult::failure(format!("fouine_search: unknown language “{l}” — languages in this index: {}", known.join(", "))));
            }
        }
        if !q.exts.is_empty() && let Err(e) = folders::check_extensions(&q.exts, &index.known_extensions()?) {
            return Ok(ToolResult::failure(format!("fouine_search: {e}")));
        }
        let unknown = index.unknown_doc_ids(&q.in_doc_ids)?;
        if !unknown.is_empty() {
            let ids: Vec<_> = unknown.iter().map(i64::to_string).collect();
            return Ok(ToolResult::failure(format!("fouine_search: unknown document id(s): {} — use fouine_list_documents to find the right ones", ids.join(", "))));
        }
        let offset = q.offset;
        let q = index.scoped(q)?;
        // Les facettes décrivent toute la recherche : la première page seulement, un curseur
        // recompterait les mêmes nombres au prix d'un balayage complet.
        let facet = string(a, "facet").filter(|_| offset == 0).and_then(FacetKey::from_name);
        let mut d = index.store()?.digest(&q, &explain::words_of(query), DigestOptions { facet, links: self.opts.links })?;

        let (n, more) = (d.hits.len(), d.next_offset.is_some());
        (d.next_offset, d.timed) = (None, false);
        // Les extraits d'abord, les pages ensuite ; le curseur suit les pages vraiment rendues.
        let render = |chars: Option<usize>, count: usize, cut: bool| {
            let mut t = d.clone();
            t.hits.truncate(count);
            if let Some(c) = chars { for h in &mut t.hits { h.hit.snippet = text::prefix(&h.hit.snippet, c).to_owned(); } }
            let cited: HashSet<i64> = t.hits.iter().map(|h| h.hit.doc_id).chain(t.results.name_matches.iter().map(|m| m.id)).collect();
            t.documents.retain(|doc| cited.contains(&doc.id));
            t.cursor = (more || count < n).then(|| cursor::encode_offset(offset + count, a));
            t.truncated = cut || count < n;
            t
        };
        let ((chars, count), cut) = budget::fit(800, n, |c, k| (render(c, k, false).json(), (c, k)));
        let shown = render(chars, count, cut);
        Ok(ToolResult::ok(shown.json(), shown.text()))
    }
}
