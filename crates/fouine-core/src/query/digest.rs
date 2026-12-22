//! Le résultat d'une recherche, prêt à afficher : pages rangées sous leur document, en texte
//! ou en JSON. Les mêmes noms partout : la commande, puis le serveur d'un assistant.
use super::explain::{self, Evidence, Explanation, QueryWord};
use super::place::{Place, first_time, source_label, stores_images_after_text, time_in_snippet};
use super::{FacetKey, Hit, SearchQuery, SearchResults, advice, relevance_percentages};
use crate::{DeepLink, PageSource, Result, Store, volumes::Mounts};
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Copy, Default)]
pub struct DigestOptions { pub facet: Option<FacetKey>, /// Un lien `fouine://` par document.
    pub links: bool }

#[derive(Debug, Clone, PartialEq)]
pub struct DigestHit {
    pub hit: Hit,
    pub relevance: u32,
    pub place: Place,
    /// Numéro imprimé, quand il diffère du rang.
    pub page_label: Option<String>,
    pub chapter: Option<String>,
    pub why: Option<Explanation>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DigestDocument {
    pub id: i64,
    /// Absolu si le volume est monté, sinon relatif.
    pub path: String,
    pub mounted: bool,
    pub pages: i64,
    pub link: Option<String>,
    /// Les documents de même texte dont les pages ont été tues.
    pub copies: Vec<i64>,
}

#[derive(Debug, Clone)]
pub struct Digest {
    pub hits: Vec<DigestHit>,
    /// Dans l'ordre d'apparition, puis ceux que seul leur nom amène.
    pub documents: Vec<DigestDocument>,
    /// Totaux, notes et documents trouvés par leur nom (`hits` y est vide).
    pub results: SearchResults,
    pub facet: Option<(FacetKey, Vec<(String, i64)>)>,
    pub next_offset: Option<usize>,
    /// Pour un assistant : la suite par un curseur opaque, à la place du décalage.
    pub cursor: Option<String>,
    /// Raccourci pour tenir dans une réponse : il faut le dire.
    pub truncated: bool,
    /// Le temps moteur, que la commande publie (le banc de mesure le lit).
    pub timed: bool,
    pub notes: Vec<&'static str>,
}

impl Store {
    /// Cherche et met en forme. `words` vient de [`explain::words_of`] ; vide pour du FTS5 brut.
    pub fn digest(&self, q: &SearchQuery, words: &[QueryWord], o: DigestOptions) -> Result<Digest> {
        // Une page de plus que demandé : c'est elle qui dit s'il en reste.
        let wide = SearchQuery { limit: q.limit + 1, ..q.clone() };
        let mut results = self.search(&wide)?;
        let facet = o.facet.map(|k| Ok::<_, crate::FouineError>((k, self.facets(&wide, k)?))).transpose()?;
        let next_offset = (results.hits.len() > q.limit).then_some(q.offset + q.limit);
        let mut hits = std::mem::take(&mut results.hits);
        hits.truncate(q.limit);
        let notes = advice::notes(&SearchResults { hits: hits.clone(), ..results.clone() });
        let relevance = relevance_percentages(&hits.iter().map(|h| h.score).collect::<Vec<_>>());

        let relevance: HashMap<(i64, u32), u32> = hits.iter().zip(relevance).map(|(h, r)| ((h.doc_id, h.page), r)).collect();
        let copies = self.fold_copies(&mut hits)?;
        let mut ids: Vec<i64> = Vec::new();
        for id in hits.iter().map(|h| h.doc_id).chain(results.name_matches.iter().map(|d| d.id)) {
            if !ids.contains(&id) { ids.push(id); }
        }
        let mounts = Mounts::now();
        let (mut documents, mut exts) = (Vec::new(), HashMap::new());
        for id in ids {
            let Some(d) = self.doc_row(id)? else { continue };
            let absolute = mounts.absolute(&d.record.vol_uuid, &d.record.rel_path);
            documents.push(DigestDocument {
                id, pages: d.record.n_pages, mounted: absolute.is_some(),
                link: o.links.then(|| DeepLink::open(absolute.as_deref(), id, None).to_string()),
                path: absolute.map_or_else(|| d.record.rel_path.clone(), |p| p.to_string_lossy().into_owned()),
                copies: copies.get(&id).cloned().unwrap_or_default(),
            });
            exts.insert(id, d.record.ext);
        }

        let keys: Vec<(i64, u32)> = hits.iter().map(|h| (h.doc_id, h.page)).collect();
        let (mut chapters, mut labels) = (self.chapter_titles(&keys)?, self.page_labels(&keys)?);
        let containers: Vec<i64> = exts.iter().filter(|e| stores_images_after_text(e.1)).map(|e| *e.0).collect();
        let text_pages = if containers.is_empty() { HashMap::new() } else { self.text_page_counts(&containers)? };
        let asked = results.widened.as_deref().unwrap_or(q);
        let evidence = if results.quorum { Evidence::QuorumSnippet } else { Evidence::Snippet };
        let mut out = Vec::new();
        for hit in hits {
            let key = (hit.doc_id, hit.page);
            let ext = exts.get(&hit.doc_id).map_or("", String::as_str);
            let mut place = Place::of(hit.page, ext, text_pages.get(&hit.doc_id).map(|n| *n as u32));
            if hit.source == PageSource::Transcript {
                place.time_seconds = match time_in_snippet(&hit.snippet, &q.snippet_markers.0) {
                    None => self.page_start(hit.doc_id, hit.page, 64)?.as_deref().and_then(first_time),
                    t => t,
                };
            }
            out.push(DigestHit {
                relevance: relevance[&key], place, page_label: labels.remove(&key), chapter: chapters.remove(&key),
                why: explain::explain_in(asked, words, &hit.snippet, hit.fuzzy_distance, evidence, Some(hit.translated)), hit,
            });
        }
        Ok(Digest { hits: out, documents, results, facet, next_offset, cursor: None, truncated: false, timed: true, notes })
    }

    /// Deux copies du même livre montrent les mêmes pages : on garde celles de la première.
    /// Rend, par document gardé, les copies tues.
    pub fn fold_copies(&self, hits: &mut Vec<Hit>) -> Result<HashMap<i64, Vec<i64>>> {
        let ids: HashSet<i64> = hits.iter().map(|h| h.doc_id).collect();
        let prints = self.fingerprints(&ids.into_iter().collect::<Vec<_>>())?;
        let (mut keeper, mut copies): (HashMap<&String, i64>, HashMap<i64, Vec<i64>>) = Default::default();
        hits.retain(|h| {
            let Some(p) = prints.get(&h.doc_id) else { return true };
            let first = *keeper.entry(p).or_insert(h.doc_id);
            if first == h.doc_id { return true }
            let list = copies.entry(first).or_default();
            if !list.contains(&h.doc_id) { list.push(h.doc_id); }
            false
        });
        Ok(copies)
    }
}

impl DigestHit {
    /// Un mot exact n'explique rien que l'extrait ne montre déjà.
    fn telling(&self) -> Option<&Explanation> {
        self.why.as_ref().filter(|w| self.hit.table_of_contents || !matches!(w, Explanation::Exact { .. }))
    }

    fn json(&self) -> Value {
        let h = &self.hit;
        let mut out = json!({"doc_id": h.doc_id, "page": h.page, "snippet": h.snippet, "relevance_pct": self.relevance});
        if let Some(l) = &self.page_label { out["page_label"] = l.as_str().into(); }
        if let Some(c) = &self.chapter { out["chapter"] = c.as_str().into(); }
        self.place.add_to(&mut out);
        if h.source != PageSource::Native { out["source"] = source_label(h.source).into(); }
        if h.fuzzy_distance > 0 { out["fuzzy_distance"] = h.fuzzy_distance.into(); }
        if let Some(w) = self.telling() { out["why"] = w.json(h.table_of_contents); }
        out
    }

    /// Ce que la page est vraiment, quand son rang ne le dit pas : « printed “xi”, slide 12 ».
    pub fn about(&self) -> Option<String> {
        let mut about: Vec<String> = self.page_label.iter().map(|l| format!("printed “{l}”")).collect();
        about.extend(self.place.phrase());
        (!about.is_empty()).then(|| about.join(", "))
    }

    /// Ce qui distingue ce résultat d'un mot exact dans un texte tapé : « ocr », « partial »…
    pub fn tags(&self) -> Vec<String> {
        let h = &self.hit;
        let mut tags = Vec::new();
        if h.source == PageSource::Ocr { tags.push("ocr".to_owned()); }
        match self.telling() {
            Some(Explanation::Partial { .. }) => tags.push("partial".into()),
            Some(Explanation::Fuzzy { found, .. }) => tags.push(format!("close spelling: {found}")),
            Some(w @ Explanation::Translated { .. }) => tags.push(format!("translated: {}", w.found_words())),
            _ if h.fuzzy_distance > 0 => tags.push("close spelling".into()),
            _ => {}
        }
        if h.table_of_contents { tags.push("contents page".into()); }
        tags
    }

    /// L'extrait sur une ligne.
    pub fn snippet(&self) -> String { self.hit.snippet.replace("\r\n", " ").replace('\n', " ") }

    fn line(&self) -> String {
        let about = self.about().map(|a| format!(" ({a})")).unwrap_or_default();
        let tags = self.tags();
        let tags = if tags.is_empty() { String::new() } else { format!(" [{}]", tags.join(", ")) };
        format!("  p.{}{about} {}% {}{tags}", self.hit.page, self.relevance, self.snippet())
    }
}

impl DigestDocument {
    fn json(&self) -> Value {
        let mut out = json!({"path": self.path, "pages": self.pages});
        if !self.mounted { out["unmounted"] = true.into(); }
        if let Some(l) = &self.link { out["link"] = l.as_str().into(); }
        if !self.copies.is_empty() { out["copies"] = json!(self.copies); }
        out
    }
    /// Ce qui suit le chemin et le nombre de pages, quand il y a quelque chose à dire.
    pub fn remarks(&self) -> String {
        let mut out = String::new();
        if !self.mounted { out += " — volume not mounted"; }
        if !self.copies.is_empty() {
            out += &format!(" — same text as {}", self.copies.iter().map(|c| format!("[{c}]")).collect::<Vec<_>>().join(", "));
        }
        out
    }
    fn line(&self) -> String { format!("[{}] {} ({} p.){}", self.id, self.path, self.pages, self.remarks()) }
}

/// `50 000`.
fn grouped(n: i64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) { out.push(' '); }
        out.push(c);
    }
    out
}

impl Digest {
    pub fn json(&self) -> Value {
        let r = &self.results;
        let documents: Map<String, Value> = self.documents.iter().map(|d| (d.id.to_string(), d.json())).collect();
        let mut out = json!({
            "total_pages": r.total_pages, "total_docs": r.total_docs,
            "hits": self.hits.iter().map(DigestHit::json).collect::<Vec<_>>(), "documents": documents,
        });
        for (k, v) in [("totals_approximate", r.totals_approximate), ("quorum", r.quorum), ("fuzzy_fallback", r.fuzzy_fallback),
                       ("fuzzy_expanded", self.hits.iter().any(|h| h.hit.fuzzy_distance > 0))] {
            if v { out[k] = true.into(); }
        }
        if !r.translations.is_empty() { out["also_searched"] = json!(r.translations); }
        if !self.notes.is_empty() { out["note"] = self.notes.join(" · ").into(); }
        if !r.name_matches.is_empty() { out["name_matches"] = r.name_matches.iter().map(|d| d.id).collect(); }
        if let Some((k, counts)) = &self.facet {
            let counts: Map<String, Value> = counts.iter().filter(|c| !c.0.is_empty()).map(|c| (c.0.clone(), c.1.into())).collect();
            out["facets"] = json!({k.name(): counts});
        }
        if self.truncated { out["truncated"] = true.into(); }
        if let Some(n) = self.next_offset { out["next_offset"] = n.into(); }
        if let Some(c) = &self.cursor { out["next_cursor"] = c.as_str().into(); }
        if self.timed { out["elapsed_ms"] = crate::rounded(r.elapsed_ms, 2).into(); }
        out
    }

    /// « 58 pages », « 7 documents » ; « more than 50 000 pages » quand le compte s'est arrêté au seuil.
    pub fn totals(&self) -> (String, String) {
        let r = &self.results;
        let count = |n: i64, one: &str| if r.totals_approximate { format!("more than {} {one}s", grouped(n)) }
                                        else { format!("{n} {one}{}", if n == 1 { "" } else { "s" }) };
        (count(r.total_pages, "page"), count(r.total_docs, "document"))
    }

    /// La ligne des facettes, s'il y en a une.
    pub fn facet_line(&self) -> Option<String> {
        let (k, counts) = self.facet.as_ref().filter(|f| !f.1.is_empty())?;
        let counts: Vec<_> = counts.iter().filter(|c| !c.0.is_empty()).map(|c| format!("{} {}", c.0, c.1)).collect();
        Some(format!("facet {}: {}", k.name(), counts.join(" · ")))
    }

    /// « also searched: glass transition », quand l'autre langue a été cherchée.
    pub fn also_line(&self) -> Option<String> {
        let t = &self.results.translations;
        (!t.is_empty()).then(|| format!("also searched: {}", t.iter().map(|t| t.also.join(" / ")).collect::<Vec<_>>().join(" · ")))
    }

    pub fn text(&self) -> String {
        let r = &self.results;
        let (pages, docs) = self.totals();
        let mut head = format!("{pages} in {docs}");
        if self.timed { head += &format!(" ({:.0} ms)", r.elapsed_ms); }
        let mut lines = vec![head];
        lines.extend(self.also_line());
        lines.extend(self.notes.iter().map(|n| format!("note: {n}")));
        let find = |id: i64| self.documents.iter().find(|d| d.id == id);
        if !r.name_matches.is_empty() {
            lines.push("file names that match:".into());
            lines.extend(r.name_matches.iter().filter_map(|d| find(d.id)).map(DigestDocument::line));
            if !self.hits.is_empty() { lines.push("pages:".into()); }
        }
        for d in self.documents.iter().filter(|d| self.hits.iter().any(|h| h.hit.doc_id == d.id)) {
            lines.push(d.line());
            lines.extend(d.link.iter().map(|l| format!("  link: {l}")));
            lines.extend(self.hits.iter().filter(|h| h.hit.doc_id == d.id).map(DigestHit::line));
        }
        lines.extend(self.facet_line());
        if self.truncated { lines.push("(shortened to fit the size limit)".into()); }
        lines.extend(self.next_offset.map(|n| format!("more: --offset {n}")));
        lines.extend(self.cursor.as_ref().map(|c| format!("more: cursor=\"{c}\"")));
        lines.join("\n")
    }
}
