//! Les résultats : ce que le fil de recherche rend par tranches, et la liste qu'en fait la fenêtre
//! (regroupée par document, filtrée, triée).
use crate::moteur::titre;
use crate::surligne::extrait;
use crate::export::{Ligne, extrait_brut};
use fouine_core::query::{dates, parser, place};
use fouine_core::{DocumentFilter, DocumentListing, DocumentOrder, FacetKey, FouineError, FuzzyMode, PageSource, SearchQuery, Store, cite, volumes::Mounts};
use fouine_core::deeplink::DeepLink;
use std::collections::HashMap;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Genre { Dossier, Type, Langue, Datee, Annee, Origine, Depuis }
impl Genre {
    pub const TOUS: [Self; 7] = [Self::Dossier, Self::Type, Self::Langue, Self::Datee, Self::Annee, Self::Origine, Self::Depuis];
    pub fn nom(self) -> &'static str {
        match self {
            Self::Dossier => "Dossiers", Self::Type => "Types de fichiers", Self::Langue => "Langues", Self::Datee => "Datés de",
            Self::Annee => "Modifiés en", Self::Origine => "Origine du texte", Self::Depuis => "Modifié",
        }
    }
    /// Le moteur ne connaît pas l'année : ce filtre ne trie que ce qui est chargé, et le dit.
    pub fn affichage(self) -> bool { matches!(self, Self::Annee | Self::Datee) }
    pub fn aide(self) -> Option<&'static str> {
        match self {
            Self::Annee => Some("La date du dernier changement du fichier, pas celle du document. Ce filtre porte sur les résultats déjà chargés, pas sur tout l’index."),
            Self::Datee => Some("L’année écrite dans le document lui-même (PDF, Word, EPUB, courriel, photo), quand il en porte une. Ce filtre porte sur les résultats déjà chargés, pas sur tout l’index."),
            _ => None,
        }
    }
    pub fn cle(self) -> &'static str {
        match self { Self::Dossier => "dossier", Self::Type => "type", Self::Langue => "langue", Self::Datee => "datee", Self::Annee => "annee", Self::Origine => "origine", Self::Depuis => "depuis" }
    }
    pub fn de_cle(s: &str) -> Option<Self> { Self::TOUS.into_iter().find(|g| g.cle() == s) }
    fn facette(self) -> Option<FacetKey> {
        match self {
            Self::Dossier => Some(FacetKey::Folder), Self::Type => Some(FacetKey::Ext), Self::Langue => Some(FacetKey::Lang),
            Self::Datee => Some(FacetKey::DocYear), Self::Annee => Some(FacetKey::ModifiedYear), Self::Origine => Some(FacetKey::Source), Self::Depuis => None,
        }
    }
    /// Une valeur telle qu'on la lit dans la liste des filtres.
    pub fn valeur(self, v: &str) -> String {
        match self { Self::Langue => langue(v), Self::Origine => origine(v).into(), Self::Depuis => depuis(v).into(), _ => v.into() }
    }
    /// L'étiquette posée dans le champ.
    pub fn etiquette(self, v: &str) -> String {
        match self {
            Self::Dossier => format!("dossier : {v}"), Self::Type => format!(".{v}"), Self::Langue => format!("langue : {}", langue(v)),
            Self::Datee => format!("daté de {v}"), Self::Annee => format!("année : {v}"), Self::Origine => format!("provenance : {}", origine(v)),
            Self::Depuis => depuis(v).into(),
        }
    }
}
pub type Filtre = (Genre, String);

/// Années civiles : « cette année » veut dire depuis le 1er janvier, comme la facette des années.
pub const DEPUIS: [&str; 2] = ["cette-annee", "cinq-ans"];
fn depuis(v: &str) -> &'static str { if v == "cinq-ans" { "Modifié ces 5 dernières années" } else { "Modifié cette année" } }
pub const SCANS: &str = "ocr";

pub fn origine(v: &str) -> &'static str {
    match v { "native" => "texte tapé", "ocr" => "scanné, reconnu par Fouine", "transcript" => "mis par écrit depuis le son", _ => "autre" }
}

/// Le nom d'une langue en français ; le code en capitales faute de mieux.
pub fn langue(code: &str) -> String {
    const NOMS: [(&str, &str); 30] = [("fr", "Français"), ("en", "Anglais"), ("de", "Allemand"), ("es", "Espagnol"), ("it", "Italien"),
        ("pt", "Portugais"), ("nl", "Néerlandais"), ("la", "Latin"), ("el", "Grec"), ("ru", "Russe"), ("uk", "Ukrainien"), ("pl", "Polonais"),
        ("cs", "Tchèque"), ("sv", "Suédois"), ("da", "Danois"), ("nb", "Norvégien"), ("no", "Norvégien"), ("fi", "Finnois"), ("hu", "Hongrois"),
        ("ro", "Roumain"), ("ca", "Catalan"), ("tr", "Turc"), ("ar", "Arabe"), ("he", "Hébreu"), ("zh", "Chinois"), ("ja", "Japonais"),
        ("ko", "Coréen"), ("hi", "Hindi"), ("eo", "Espéranto"), ("br", "Breton")];
    if code.is_empty() || code == fouine_core::query::UNDETERMINED_LANGUAGE { return "langue non déterminée".into() }
    NOMS.iter().find(|n| n.0 == code).map_or_else(|| code.to_uppercase(), |n| n.1.into())
}

/// L'ordre de la liste. Aucun n'est poussé dans la requête : le moteur classe par pertinence, et
/// c'est cet ordre qui choisit les pages rapportées. Trier autrement porte sur ce qui est chargé.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Tri { #[default] Pertinence, Recents, Anciens, Nom, Chemin }
impl Tri {
    pub const TOUS: [Self; 5] = [Self::Pertinence, Self::Recents, Self::Anciens, Self::Nom, Self::Chemin];
    pub fn nom(self) -> &'static str {
        match self { Self::Pertinence => "Pertinence", Self::Recents => "Date de modification (récent d’abord)", Self::Anciens => "Date de modification (ancien d’abord)",
                     Self::Nom => "Nom du fichier (A → Z)", Self::Chemin => "Chemin (A → Z)" }
    }
    pub fn court(self) -> &'static str {
        match self { Self::Pertinence => "pertinence", Self::Recents => "date ↓", Self::Anciens => "date ↑", Self::Nom => "nom", Self::Chemin => "chemin" }
    }
    pub fn cle(self) -> &'static str { match self { Self::Pertinence => "score", Self::Recents => "dateDesc", Self::Anciens => "dateAsc", Self::Nom => "title", Self::Chemin => "path" } }
    pub fn de_cle(s: &str) -> Self { Self::TOUS.into_iter().find(|t| t.cle() == s).unwrap_or_default() }
}

/// Une tranche de pages par requête. Au plus `PLAFOND_TRI` pour trier autrement que par pertinence :
/// les 2 000 meilleures contiennent déjà le document le plus récent dans tous les cas mesurés.
pub const TRANCHE: usize = 200;
pub const PLAFOND_TRI: usize = 2_000;

/// Où chercher.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum Portee { #[default] Tout, Document(i64, String), Resultats(Vec<i64>) }
impl Portee {
    pub fn ids(&self) -> Vec<i64> { match self { Self::Tout => vec![], Self::Document(id, _) => vec![*id], Self::Resultats(v) => v.clone() } }
    pub fn etiquette(&self) -> Option<String> {
        match self {
            Self::Tout => None,
            Self::Document(_, nom) => Some(format!("dans « {nom} »")),
            Self::Resultats(v) if v.len() == 1 => Some("dans 1 document trouvé".into()),
            Self::Resultats(v) => Some(format!("dans les {} documents trouvés", crate::vue::milliers(v.len() as i64))),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Demande {
    pub texte: String, pub filtres: Vec<Filtre>, pub portee: Vec<i64>, pub fautes: FuzzyMode,
    pub depart: usize, pub limite: usize, pub generation: u64,
    /// Les mêmes mots, l'index a grandi : rien ne doit bouger sous les yeux.
    pub suite: bool,
}

/// Une page trouvée.
#[derive(Debug, Clone)]
pub struct Touche {
    pub doc: i64, pub page: u32, pub score: f64, pub extrait: String, pub marques: Vec<Range<usize>>,
    /// 0 : le mot tapé ou sa déclinaison.
    pub distance: u32, pub source: PageSource, pub lieu: String,
}

#[derive(Debug, Clone, Default)]
pub struct InfoDoc {
    pub rel: String, pub titre: String, pub ext: String, pub racine: String, pub mtime: f64, pub date: Option<f64>,
    pub n_pages: i64, pub absolu: Option<PathBuf>,
    /// Les copies identiques, repliées sous ce document.
    pub copies: Vec<String>,
}

#[derive(Debug, Default)]
pub struct Tranche {
    pub generation: u64, pub depart: usize, pub suite: bool, pub touches: Vec<Touche>, pub infos: HashMap<i64, InfoDoc>,
    /// Pages rendues par le moteur avant le repli des copies : le départ de la tranche suivante.
    pub bruts: usize,
    pub pages: i64, pub docs: i64, pub environ: bool, pub flou: bool, pub quorum: bool, pub ms: f64,
    pub noms: Vec<DocumentListing>, pub requete: Option<Arc<SearchQuery>>, pub exclus: Vec<String>, pub erreur: Option<String>,
    /// Liste des documents récents, sans requête.
    pub vide: bool, pub facettes: Vec<(Genre, Vec<(String, i64)>)>,
    /// L'erreur vient de l'ouverture de l'index, pas de la requête.
    pub panne: bool,
}

/// Ce qui arrive après les pages : les valeurs des filtres et les pages touchées de chaque document.
#[derive(Debug, Default)]
pub struct Comptes { pub generation: u64, pub facettes: Vec<(Genre, Vec<(String, i64)>)>, pub touchees: HashMap<i64, i64> }

/// Un filtre, ses valeurs les plus fréquentes et combien il en a en tout.
pub type Facette = (Genre, Vec<(String, i64)>, usize);

/// Une ligne de la liste : un document et sa meilleure page.
#[derive(Debug, Clone)]
pub struct Groupe {
    pub doc: i64, pub titre: String, pub ext: String, pub page: u32, pub lieu: String, pub extrait: String, pub marques: Vec<Range<usize>>,
    pub distance: u32, pub chargees: i64, pub touchees: Option<i64>, pub copies: Vec<String>, pub n_pages: i64, pub source: PageSource,
}

/// La liste telle que la fenêtre la tient : les tranches reçues, et ce qu'on en montre.
#[derive(Debug, Default)]
pub struct Reponse {
    pub touches: Vec<Touche>, pub infos: HashMap<i64, InfoDoc>, pub groupes: Vec<Groupe>, pub bruts: usize,
    pub pages: i64, pub docs: i64, pub environ: bool, pub flou: bool, pub quorum: bool, pub ms: f64,
    pub noms: Vec<DocumentListing>, pub requete: Option<Arc<SearchQuery>>, pub exclus: Vec<String>, pub erreur: Option<String>,
    pub vide: bool, pub panne: bool,
    /// Valeurs de chaque filtre, et combien il y en a en tout.
    pub facettes: Vec<Facette>,
    pub touchees: HashMap<i64, i64>,
    /// La tranche demandée n'est pas arrivée.
    pub en_route: bool,
    /// La dernière tranche a rendu quelque chose de visible : la suivante peut se charger seule.
    pub auto: bool,
}

/// Au plus autant de valeurs par filtre.
pub const VALEURS: usize = 12;

impl Reponse {
    pub fn de(t: Tranche) -> Self {
        let facettes = t.facettes.into_iter().map(|(g, v)| { let n = v.len(); (g, v.into_iter().take(VALEURS).collect(), n) }).collect();
        Self { touches: t.touches, infos: t.infos, bruts: t.bruts, pages: t.pages, docs: t.docs, environ: t.environ, flou: t.flou,
               quorum: t.quorum, ms: t.ms, noms: t.noms, requete: t.requete, exclus: t.exclus, erreur: t.erreur, vide: t.vide, panne: t.panne,
               facettes, ..Default::default() }
    }
    /// La tranche suivante s'ajoute ; une copie déjà repliée sous un document reste repliée.
    pub fn ajoute(&mut self, t: Tranche) {
        self.en_route = false;
        if t.erreur.is_some() { self.erreur = t.erreur; return }
        let replies: std::collections::HashSet<String> = self.infos.values().flat_map(|i| i.copies.iter().cloned()).collect();
        for (id, i) in t.infos { self.infos.entry(id).or_insert(i); }
        self.touches.extend(t.touches.into_iter().filter(|h| self.infos.get(&h.doc).is_none_or(|i| !replies.contains(&format!("/{}", i.rel)))));
        self.bruts += t.bruts;
        (self.pages, self.docs, self.environ, self.ms) = (t.pages, t.docs, t.environ, t.ms);
    }
    pub fn plus(&self) -> bool { !self.vide && self.requete.is_some() && (self.bruts as i64) < self.pages && self.bruts > 0 && self.erreur.is_none() }
    pub fn comptes(&mut self, c: Comptes) {
        self.facettes = c.facettes.into_iter().map(|(g, v)| { let n = v.len(); (g, v.into_iter().take(VALEURS).collect(), n) }).collect();
        self.touchees = c.touchees;
    }

    /// Regroupe par document dans l'ordre de leur meilleure page, filtre l'affichage, trie.
    pub fn regroupe(&mut self, filtres: &[Filtre], tri: Tri) {
        let avant: usize = self.groupes.iter().map(|g| g.chargees as usize).sum();
        let annees: Vec<&str> = filtres.iter().filter(|f| f.0 == Genre::Annee).map(|f| f.1.as_str()).collect();
        let datees: Vec<&str> = filtres.iter().filter(|f| f.0 == Genre::Datee).map(|f| f.1.as_str()).collect();
        let garde = |i: &InfoDoc| {
            (annees.is_empty() || annees.contains(&annee_locale(i.mtime).as_str()))
                && (datees.is_empty() || i.date.is_some_and(|d| datees.contains(&dates::day(d).get(..4).unwrap_or(""))))
        };
        let mut ordre: Vec<i64> = vec![];
        let mut par_doc: HashMap<i64, (usize, i64)> = HashMap::new();
        for (n, h) in self.touches.iter().enumerate() {
            if !self.infos.get(&h.doc).is_some_and(garde) { continue }
            par_doc.entry(h.doc).and_modify(|e| e.1 += 1).or_insert_with(|| { ordre.push(h.doc); (n, 1) });
        }
        let mut groupes: Vec<Groupe> = ordre.into_iter().map(|id| {
            let (n, chargees) = par_doc[&id];
            let (h, i) = (&self.touches[n], &self.infos[&id]);
            Groupe { doc: id, titre: i.titre.clone(), ext: i.ext.clone(), page: h.page, lieu: h.lieu.clone(), extrait: h.extrait.clone(), marques: h.marques.clone(),
                     distance: h.distance, chargees, touchees: self.touchees.get(&id).copied(), copies: i.copies.clone(), n_pages: i.n_pages, source: h.source }
        }).collect();
        let info = |g: &Groupe| &self.infos[&g.doc];
        match tri {
            Tri::Pertinence => {}
            Tri::Recents => groupes.sort_by(|a, b| info(b).mtime.total_cmp(&info(a).mtime)),
            Tri::Anciens => groupes.sort_by(|a, b| info(a).mtime.total_cmp(&info(b).mtime)),
            Tri::Nom => groupes.sort_by_cached_key(|g| naturel(info(g).rel.rsplit('/').next().unwrap_or(""))),
            Tri::Chemin => groupes.sort_by_cached_key(|g| naturel(&info(g).rel)),
        }
        let apres: usize = groupes.iter().map(|g| g.chargees as usize).sum();
        self.auto = apres > avant || (avant == 0 && apres > 0);
        self.groupes = groupes;
    }

    /// Les pages chargées, dans l'ordre affiché, pour l'export.
    pub fn lignes(&self) -> Vec<Ligne> {
        let ordre: HashMap<i64, usize> = self.groupes.iter().enumerate().map(|(n, g)| (g.doc, n)).collect();
        let mut v: Vec<&Touche> = self.touches.iter().filter(|h| ordre.contains_key(&h.doc)).collect();
        v.sort_by_key(|h| ordre[&h.doc]);
        v.into_iter().map(|h| {
            let i = &self.infos[&h.doc];
            Ligne { chemin: i.rel.clone(), page: h.page, score: h.score, extrait: extrait_brut(&h.extrait, ('\u{1}', '\u{2}')).trim_start_matches("… ").into(), racine: i.racine.clone(),
                    modifie: Some(i.mtime), lien: lien(i.absolu.as_deref(), h.doc, h.page) }
        }).collect()
    }
}

/// `fouine://open?path=…&page=…` : le chemin survit à une réindexation, l'identifiant non.
pub fn lien(absolu: Option<&std::path::Path>, doc: i64, page: u32) -> String { DeepLink::open(absolu, doc, Some(page)).to_string() }

/// « nom, page 12 », puis le lien seul sur sa ligne.
pub fn reference(nom: &str, lieu: &str, lien: &str) -> String { format!("{nom}, {lieu}\n{}", crate::export::lien_seul(lien)) }

fn annee_locale(t: f64) -> String {
    jiff::Timestamp::from_second(t.floor() as i64).map(|t| t.to_zoned(jiff::tz::TimeZone::system()).year().to_string()).unwrap_or_default()
}

/// Comparer « doc 9 » et « doc 10 » comme on les lit.
fn naturel(s: &str) -> Vec<(String, u64)> {
    let plie = fouine_core::text::fold(s);
    let mut v: Vec<(String, u64)> = vec![];
    let (mut mot, mut nombre) = (String::new(), None::<u64>);
    for c in plie.chars() {
        if let Some(d) = c.to_digit(10) { nombre = Some(nombre.unwrap_or(0).saturating_mul(10).saturating_add(d as u64)); continue }
        if let Some(n) = nombre.take() { v.push((std::mem::take(&mut mot), n)); }
        mot.push(c);
    }
    v.push((mot, nombre.unwrap_or(0)));
    v
}

// Le fil de recherche

fn requete(d: &Demande, sans: Option<Genre>) -> fouine_core::Result<SearchQuery> {
    let mut q = fouine_core::query(&d.texte).map_err(|e| FouineError::Usage(e.to_string()))?;
    (q.limit, q.offset, q.snippet_words) = (d.limite, d.depart, 30);
    q.snippet_markers = ("\u{1}".into(), "\u{2}".into());
    q.fuzzy = d.fautes;
    q.in_doc_ids = d.portee.clone();
    for (g, v) in d.filtres.iter().filter(|f| Some(f.0) != sans) {
        match g {
            Genre::Type => if !q.exts.contains(v) { q.exts.push(v.clone()) },
            Genre::Dossier => if !q.folders.contains(v) { q.folders.push(v.clone()) },
            Genre::Langue => q.langs.push(v.clone()),
            Genre::Origine => if let Some(s) = [PageSource::Native, PageSource::Ocr, PageSource::Transcript].into_iter().find(|s| place::source_label(*s) == v) { q.sources.push(s) },
            Genre::Depuis => q.modified_after = dates::start_of_year(if v == "cinq-ans" { 4 } else { 0 }),
            Genre::Annee | Genre::Datee => {}
        }
    }
    Ok(q)
}

fn info(d: fouine_core::DocRow, m: &Mounts) -> InfoDoc {
    let r = d.record;
    InfoDoc { titre: titre(&r.rel_path), absolu: m.absolute(&r.vol_uuid, &r.rel_path), ext: r.ext, racine: r.top_folder, mtime: r.mtime, date: r.doc_date,
              n_pages: r.n_pages, rel: r.rel_path, copies: vec![] }
}

/// `None` : une demande plus récente attend, celle-ci ne sert plus.
pub fn cherche(s: &Store, d: &Demande, perimee: &dyn Fn() -> bool) -> fouine_core::Result<Option<Tranche>> {
    if d.texte.trim().is_empty() { return recents(s, d).map(Some) }
    let q = requete(d, None)?;
    let mut r = s.search(&q)?;
    if perimee() { return Ok(None) }
    let q = r.widened.take().map_or(q, |w| *w);
    let bruts = r.hits.len();
    let copies = s.fold_copies(&mut r.hits)?;
    let m = Mounts::now();
    let mut infos = HashMap::new();
    for h in &r.hits {
        if !infos.contains_key(&h.doc_id) && let Some(row) = s.doc_row(h.doc_id)? { infos.insert(h.doc_id, info(row, &m)); }
    }
    for (id, v) in &copies {
        let chemins = v.iter().filter_map(|c| s.doc_row(*c).ok().flatten()).map(|c| format!("/{}", c.record.rel_path)).collect();
        if let Some(i) = infos.get_mut(id) { i.copies = chemins; }
    }
    let cles: Vec<(i64, u32)> = r.hits.iter().map(|h| (h.doc_id, h.page)).collect();
    let (chapitres, etiquettes) = (s.chapter_titles(&cles)?, s.page_labels(&cles)?);
    let touches = r.hits.iter().filter(|h| infos.contains_key(&h.doc_id)).map(|h| {
        let cle = (h.doc_id, h.page);
        let seconde = if h.source == PageSource::Transcript { place::time_in_snippet(&h.snippet, "\u{1}") } else { None };
        let mut lieu = cite::locator(h.page, etiquettes.get(&cle).map(String::as_str), seconde);
        if let Some(c) = chapitres.get(&cle) { lieu = format!("{c}, {lieu}"); }
        let (extrait, marques) = extrait(&h.snippet, '\u{1}', '\u{2}');
        Touche { doc: h.doc_id, page: h.page, score: h.score, extrait, marques, distance: h.fuzzy_distance, source: h.source, lieu }
    }).collect();
    let exclus = parser::parse(&d.texte).map(|p| p.nodes.into_iter().filter_map(|n| match n { parser::Node::Not(t) => Some(t), _ => None }).collect()).unwrap_or_default();
    Ok(Some(Tranche {
        generation: d.generation, depart: d.depart, suite: d.suite, touches, infos, bruts, pages: r.total_pages, docs: r.total_docs, environ: r.totals_approximate,
        flou: r.fuzzy_fallback, quorum: r.quorum, ms: r.elapsed_ms, noms: std::mem::take(&mut r.name_matches), requete: Some(Arc::new(q)), exclus, ..Default::default()
    }))
}

/// Les valeurs des filtres : chacune compte sans son propre filtre, pour ne pas cacher ses voisines.
pub fn comptes(s: &Store, d: &Demande, faite: &SearchQuery, perimee: &dyn Fn() -> bool) -> fouine_core::Result<Option<Comptes>> {
    let mut facettes = vec![];
    for g in Genre::TOUS {
        let Some(k) = g.facette() else { continue };
        if perimee() { return Ok(None) }
        let sans = requete(d, Some(g))?;
        // La requête élargie par le moteur garde ses mots ; seuls les filtres changent.
        let q = SearchQuery { exts: sans.exts, folders: sans.folders, langs: sans.langs, sources: sans.sources, limit: faite.limit, ..faite.clone() };
        facettes.push((g, s.facets(&q, k)?.into_iter().filter(|f| !f.0.is_empty()).collect()));
    }
    if perimee() { return Ok(None) }
    let touchees = s.matched_page_counts(faite)?;
    Ok(Some(Comptes { generation: d.generation, facettes, touchees }))
}

fn recents(s: &Store, d: &Demande) -> fouine_core::Result<Tranche> {
    let un = |g| d.filtres.iter().find(|f| f.0 == g).map(|f| f.1.clone());
    let f = DocumentFilter { folder: un(Genre::Dossier), ext: un(Genre::Type), ..Default::default() };
    let m = Mounts::now();
    let mut infos = HashMap::new();
    let touches = s.list_documents(&f, DocumentOrder::Recent, 60, 0)?.into_iter().map(|l| {
        let lieu = if l.n_pages > 1 { format!("{}, {} pages", l.top_folder, l.n_pages) } else { l.top_folder.clone() };
        infos.insert(l.id, InfoDoc { titre: titre(&l.rel_path), absolu: m.absolute(&l.vol_uuid, &l.rel_path), ext: l.ext, racine: l.top_folder, mtime: l.mtime,
                                     date: l.doc_date, n_pages: l.n_pages, rel: l.rel_path, copies: vec![] });
        Touche { doc: l.id, page: 1, score: 0., extrait: String::new(), marques: vec![], distance: 0, source: PageSource::Native, lieu }
    }).collect();
    let facettes = vec![(Genre::Dossier, s.roots()?.into_iter().map(|r| (r.label, 0)).collect()),
                        (Genre::Type, s.document_extensions(VALEURS)?.into_iter().map(|e| (e, 0)).collect())];
    Ok(Tranche { generation: d.generation, suite: d.suite, touches, infos, docs: s.stats()?.docs_total, vide: true, facettes, ..Default::default() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use fouine_core::{DocRecord, DocState, OcrState, PageText};

    fn demande(texte: &str) -> Demande {
        Demande { texte: texte.into(), filtres: vec![], portee: vec![], fautes: FuzzyMode::Auto, depart: 0, limite: TRANCHE, generation: 1, suite: false }
    }

    #[test]
    fn le_nom_naturel_et_les_langues() {
        assert!(naturel("doc 9.pdf") < naturel("doc 10.pdf"));
        assert!(naturel("Été") < naturel("hiver"));
        assert_eq!((langue("fr"), langue("und"), langue("xx")), ("Français".into(), "langue non déterminée".into(), "XX".into()));
        assert_eq!(Genre::Type.etiquette("pdf"), ".pdf");
        assert_eq!(Tri::de_cle("title"), Tri::Nom);
        assert_eq!(Tri::de_cle("?"), Tri::Pertinence);
        assert_eq!(Portee::Resultats(vec![1, 2]).etiquette().as_deref(), Some("dans les 2 documents trouvés"));
    }

    #[test]
    fn tranches_tri_filtres_et_export() {
        let dir = tempfile::tempdir().unwrap();
        let s = &Store::open(&dir.path().join("fouine.db")).unwrap();
        let mut ids = vec![];
        for (i, nom) in ["zebre.txt", "abeille.txt", "castor.txt"].iter().enumerate() {
            let r = DocRecord { vol_uuid: "ESSAI".into(), rel_path: format!("home/essai/{nom}"), ext: "txt".into(), top_folder: "Essai".into(), size: 10,
                                mtime: [1e6, 4e7, 8e7][i], n_pages: 2, state: DocState::Extracted, ocr_state: OcrState::NotNeeded, lang: None,
                                err: None, inode: 0, doc_date: None };
            let id = s.upsert_doc(&r).unwrap();
            s.replace_pages(id, &[PageText { page: 1, text: format!("alpha chez {nom}"), source: PageSource::Native },
                                  PageText { page: 2, text: "alpha encore".into(), source: PageSource::Native }]).unwrap();
            ids.push(id);
        }
        let d = Demande { limite: 4, ..demande("alpha") };
        let premiere = cherche(s, &d, &|| false).unwrap().unwrap();
        assert_eq!((premiere.pages, premiere.touches.len()), (6, 4));
        let mut r = Reponse::de(premiere);
        assert!(r.plus());
        r.regroupe(&[], Tri::Pertinence);
        let suite = cherche(s, &Demande { depart: r.bruts, ..d.clone() }, &|| false).unwrap().unwrap();
        r.ajoute(suite);
        r.regroupe(&[], Tri::Nom);
        assert!(!r.plus());
        assert_eq!(r.groupes.iter().map(|g| g.titre.as_str()).collect::<Vec<_>>(), ["abeille", "castor", "zebre"]);
        assert!(r.groupes.iter().all(|g| g.chargees == 2));
        r.regroupe(&[], Tri::Recents);
        assert_eq!(r.groupes[0].doc, ids[2]);
        // L'année du fichier ne garde que ce qui est chargé.
        r.regroupe(&[(Genre::Annee, annee_locale(4e7))], Tri::Pertinence);
        assert_eq!(r.groupes.iter().map(|g| g.doc).collect::<Vec<_>>(), [ids[1]]);
        r.regroupe(&[], Tri::Nom);
        let lignes = r.lignes();
        assert_eq!(lignes.len(), 6);
        assert!(lignes[0].chemin.ends_with("abeille.txt") && lignes[0].lien.starts_with("fouine://open?"), "{:?}", lignes[0]);
        let c = comptes(s, &d, r.requete.as_deref().unwrap(), &|| false).unwrap().unwrap();
        assert_eq!(c.touchees.values().sum::<i64>(), 6);
        assert!(c.facettes.iter().any(|(g, v)| *g == Genre::Type && v == &[("txt".to_owned(), 6)]));
        // Dans un seul document.
        let un = cherche(s, &Demande { portee: vec![ids[0]], ..demande("alpha") }, &|| false).unwrap().unwrap();
        assert!(un.touches.iter().all(|h| h.doc == ids[0]));
        assert_eq!(cherche(s, &demande("alpha -encore"), &|| false).unwrap().unwrap().exclus, ["encore"]);
    }
}
