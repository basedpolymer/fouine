//! Ce qu'on demande à l'index et ce qu'il répond.
pub mod advice;
pub mod bilingual;
pub mod digest;
pub mod dates;
pub mod entry;
pub mod explain;
pub mod folders;
pub mod fuzzy;
pub mod grouping;
pub mod morphology;
pub mod parser;
pub mod place;
mod rerank;
pub(crate) mod search;
mod stem;
pub mod toc;
pub use search::worth_marking;

use crate::{DocumentListing, PageSource, schema};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FuzzyMode { Off, /// Seulement si la recherche exacte est maigre.
    #[default] Auto, On }

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum FuzzyScope { /// Pages reconnues seulement : c'est là que sont les fautes.
    #[default] #[serde(rename = "ocr")] OcrOnly, #[serde(rename = "all")] All }

#[derive(Debug, Clone, PartialEq)]
pub struct SearchQuery {
    /// Termes nus tels que tapés, pour les déclinaisons et les orthographes proches.
    pub terms: Vec<String>,
    /// Expression FTS5.
    pub fts: String,
    /// Expression FTS5 dont les documents sont écartés (`-mot`), document entier.
    pub negative: Option<String>,
    pub limit: usize,
    pub offset: usize,
    pub folders: Vec<String>,
    pub exts: Vec<String>,
    pub langs: Vec<String>,
    pub in_doc_ids: Vec<i64>,
    pub modified_after: Option<f64>,
    /// Vide = toutes.
    pub sources: Vec<PageSource>,
    pub name_terms: Vec<String>,
    pub path_contains: Vec<String>,
    pub folder_excludes: Vec<String>,
    pub ext_excludes: Vec<String>,
    pub name_excludes: Vec<String>,
    pub path_excludes: Vec<String>,
    pub fuzzy: FuzzyMode,
    pub fuzzy_scope: FuzzyScope,
    /// Au-delà, les totaux sont bornés.
    pub approximate_threshold: i64,
    /// Relire les meilleures pages de bm25 pour les classer d'après leur texte (`rerank`).
    pub rerank: bool,
    pub morphology: bool,
    /// Faire reculer les pages d'un document au-delà de la troisième.
    pub diversify_documents: bool,
    pub quorum: bool,
    /// Chercher aussi les termes connus du lexique dans l'autre langue (français, anglais).
    /// Des guillemets, un préfixe ou `pres:` l'éteignent : ces lettres-là, et elles seules.
    pub bilingual: bool,
    /// La question dans l'autre langue. La recherche la remplit et la rend dans
    /// [`SearchResults::widened`] ; sans effet si `bilingual` est éteint.
    pub also: Option<Box<bilingual::OtherLanguage>>,
    /// Les écritures de chaque terme, quand `terms` est vide : la moitié traduite d'une question.
    pub groups: Vec<Vec<String>>,
    /// Faux après `texte:` : le nom du document ne compte pas.
    pub name_boost: bool,
    pub snippet_markers: (String, String),
    pub snippet_words: usize,
}

/// Contexte d'un extrait destiné à un programme ou à un assistant.
pub const AGENT_SNIPPET_WORDS: usize = 24;

impl Default for SearchQuery {
    fn default() -> Self {
        Self {
            terms: vec![], fts: String::new(), negative: None, limit: 50, offset: 0,
            folders: vec![], exts: vec![], langs: vec![], in_doc_ids: vec![], modified_after: None, sources: vec![],
            name_terms: vec![], path_contains: vec![],
            folder_excludes: vec![], ext_excludes: vec![], name_excludes: vec![], path_excludes: vec![],
            fuzzy: FuzzyMode::Auto, fuzzy_scope: FuzzyScope::OcrOnly,
            approximate_threshold: schema::APPROXIMATE_COUNT_THRESHOLD,
            rerank: true, morphology: true, diversify_documents: true,
            quorum: true, bilingual: false, also: None, groups: vec![], name_boost: true,
            snippet_markers: ("«".into(), "»".into()), snippet_words: 12,
        }
    }
}

impl SearchQuery {
    pub fn keeps_all_sources(&self) -> bool {
        self.sources.is_empty() || PageSource::ALL.iter().all(|s| self.sources.contains(s))
    }
    /// Au moins un filtre choisit des documents.
    pub fn filters_documents(&self) -> bool {
        self.modified_after.is_some() || !self.in_doc_ids.is_empty()
            || [&self.folders, &self.exts, &self.langs, &self.name_terms, &self.path_contains, &self.folder_excludes,
                &self.ext_excludes, &self.name_excludes, &self.path_excludes].iter().any(|v| !v.is_empty())
    }
    /// `nom:` ou `chemin:` seuls : la liste des documents, une ligne chacun.
    pub fn searches_names_only(&self) -> bool {
        (!self.name_terms.is_empty() || !self.path_contains.is_empty()) && self.fts.trim().is_empty()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub doc_id: i64,
    /// Relatif au volume.
    pub path: String,
    pub page: u32,
    /// Plus il est négatif, meilleur il est.
    pub score: f64,
    pub snippet: String,
    pub source: PageSource,
    /// 0 = le mot tapé ou sa déclinaison.
    pub fuzzy_distance: u32,
    pub table_of_contents: bool,
    /// Trouvée dans l'autre langue : la page ne porte pas forcément les mots tapés.
    pub translated: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SearchResults {
    pub hits: Vec<Hit>,
    pub total_pages: i64,
    pub total_docs: i64,
    pub totals_approximate: bool,
    /// Rien d'exact : la recherche a été rejouée en tolérant les fautes partout.
    pub fuzzy_fallback: bool,
    /// Documents dont le NOM répond.
    pub name_matches: Vec<DocumentListing>,
    /// Peu de pages portaient tous les mots : celles qui en portent la plupart sont aussi rendues.
    pub quorum: bool,
    /// La requête élargie qui a donné ces pages, s'il a fallu élargir (mots relâchés, fautes, autre
    /// langue) : c'est elle qu'il faut donner à `facets`, `matched_pages` et `marked_forms` pour
    /// compter et surligner ce qui est affiché.
    pub widened: Option<Box<SearchQuery>>,
    /// Ce qui a aussi été cherché dans l'autre langue, dans l'ordre de la requête.
    pub translations: Vec<Translation>,
    pub elapsed_ms: f64,
}

/// Un terme de la requête et ce que le lexique en donne dans l'autre langue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Translation { /// Tel que tapé : « transition vitreuse ».
    pub typed: String, /// « glass transition ».
    pub also: Vec<String> }

impl SearchResults {
    pub fn fuzzy_expanded(&self) -> bool { self.hits.iter().any(|h| h.fuzzy_distance > 0) }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FacetKey { Folder, Ext, Source, Lang, /// Année de modification du fichier.
    ModifiedYear, /// Année inscrite dans le document.
    DocYear }

impl FacetKey {
    pub const ALL: [Self; 6] = [Self::DocYear, Self::ModifiedYear, Self::Folder, Self::Ext, Self::Source, Self::Lang];
    pub fn name(self) -> &'static str {
        match self {
            Self::Folder => "folder", Self::Ext => "ext", Self::Source => "source", Self::Lang => "lang",
            Self::ModifiedYear => "modified_year", Self::DocYear => "doc_year",
        }
    }
    pub fn from_name(s: &str) -> Option<Self> { Self::ALL.into_iter().find(|k| k.name() == s) }
}

/// Langue d'un document dont le texte ne permet pas de trancher.
pub const UNDETERMINED_LANGUAGE: &str = "und";

/// Pertinence affichée : part du meilleur score de la liste, 0 à 100.
pub fn relevance_percentages(scores: &[f64]) -> Vec<u32> {
    let best = scores.iter().copied().reduce(f64::min).unwrap_or(0.0);
    scores.iter().map(|&s| {
        if best == 0.0 || !(s / best > 0.0 || s == 0.0) { return 100 }
        (100.0 * s / best).round().clamp(0.0, 100.0) as u32
    }).collect()
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod relevance {
    use super::*;
    #[test]
    fn pertinence() {
        assert_eq!(relevance_percentages(&[-8.0, -4.0, -2.0, 0.0]), [100, 50, 25, 0]);
        assert_eq!(relevance_percentages(&[0.0, 0.0]), [100, 100]);
        assert_eq!(relevance_percentages(&[-10.0, -8.6, -8.1, -5.0]), [100, 86, 81, 50]);
        // Un score de l'autre côté de zéro ne se compare pas : 100, comme le Swift.
        assert_eq!(relevance_percentages(&[-10.0, 0.0, 3.0]), [100, 0, 100]);
        assert!(relevance_percentages(&[]).is_empty());
    }
}
