//! Les résultats : ce que le fil de recherche rend par tranches, et la liste qu'en fait la fenêtre
//! (regroupée par document, filtrée, triée).
use crate::moteur::titre;
use crate::surligne::extrait;
use crate::export::{Ligne, extrait_brut};
use crate::surligne::{Marque, Termes};
use fouine_core::query::{Hit, dates, parser, place};
use fouine_core::{DocState, DocumentFilter, DocumentListing, DocumentOrder, FacetKey, FouineError, FuzzyMode, PageSource, SearchQuery, Store, cite, volumes::Mounts};
use fouine_core::deeplink::DeepLink;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Genre { Dossier, Type, Langue, Datee, Annee, Origine, Depuis }
impl Genre {
    pub const TOUS: [Self; 7] = [Self::Dossier, Self::Type, Self::Langue, Self::Datee, Self::Annee, Self::Origine, Self::Depuis];
    pub fn nom(self) -> &'static str {
        match self {
            Self::Dossier => t!("Folders"), Self::Type => t!("File types"), Self::Langue => t!("Languages"), Self::Datee => t!("Dated"),
            Self::Annee => t!("Modified in"), Self::Origine => t!("Origin of the text"), Self::Depuis => t!("Modified"),
        }
    }
    /// Le moteur ne connaît pas l'année : ce filtre ne trie que ce qui est chargé, et le dit.
    pub fn affichage(self) -> bool { matches!(self, Self::Annee | Self::Datee) }
    pub fn aide(self) -> Option<&'static str> {
        match self {
            Self::Annee => Some(t!("The date of the file’s last change, not the document’s. This filter applies to the results already loaded, not to the whole index.")),
            Self::Datee => Some(t!("The year written in the document itself (PDF, Word, EPUB, email, photo), when it carries one. This filter applies to the results already loaded, not to the whole index.")),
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
            Self::Dossier => t!("folder: {name}", name = v), Self::Type => format!(".{v}"), Self::Langue => t!("language: {language}", language = langue(v)),
            Self::Datee => t!("dated {year}", year = v), Self::Annee => t!("year: {year}", year = v), Self::Origine => t!("source: {origin}", origin = origine(v)),
            Self::Depuis => depuis(v).into(),
        }
    }
}
pub type Filtre = (Genre, String);

/// Années civiles : « cette année » veut dire depuis le 1er janvier, comme la facette des années.
pub const DEPUIS: [&str; 2] = ["cette-annee", "cinq-ans"];
fn depuis(v: &str) -> &'static str { if v == "cinq-ans" { t!("Modified in the last 5 years") } else { t!("Modified this year") } }
pub const SCANS: &str = "ocr";

pub fn origine(v: &str) -> &'static str {
    match v { "native" => t!("typed text"), "ocr" => t!("scanned, recognised by Fouine"), "transcript" => t!("written down from sound"), _ => t!("other") }
}

/// Le nom d'une langue dans celle de l'interface ; le code en capitales faute de mieux.
pub fn langue(code: &str) -> String {
    const NOMS: [(&str, &str); 30] = [("fr", cle!("French")), ("en", cle!("English")), ("de", cle!("German")), ("es", cle!("Spanish")), ("it", cle!("Italian")),
        ("pt", cle!("Portuguese")), ("nl", cle!("Dutch")), ("la", cle!("Latin")), ("el", cle!("Greek")), ("ru", cle!("Russian")), ("uk", cle!("Ukrainian")), ("pl", cle!("Polish")),
        ("cs", cle!("Czech")), ("sv", cle!("Swedish")), ("da", cle!("Danish")), ("nb", cle!("Norwegian")), ("no", cle!("Norwegian")), ("fi", cle!("Finnish")), ("hu", cle!("Hungarian")),
        ("ro", cle!("Romanian")), ("ca", cle!("Catalan")), ("tr", cle!("Turkish")), ("ar", cle!("Arabic")), ("he", cle!("Hebrew")), ("zh", cle!("Chinese")), ("ja", cle!("Japanese")),
        ("ko", cle!("Korean")), ("hi", cle!("Hindi")), ("eo", cle!("Esperanto")), ("br", cle!("Breton"))];
    if code.is_empty() || code == fouine_core::query::UNDETERMINED_LANGUAGE { return t!("undetermined language").into() }
    NOMS.iter().find(|n| n.0 == code).map_or_else(|| code.to_uppercase(), |n| crate::textes::texte(n.1).into())
}

/// L'ordre de la liste. Aucun n'est poussé dans la requête : le moteur classe par pertinence, et
/// c'est cet ordre qui choisit les pages rapportées. Trier autrement porte sur ce qui est chargé.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Tri { #[default] Pertinence, Recents, Anciens, Nom, Chemin }
impl Tri {
    pub const TOUS: [Self; 5] = [Self::Pertinence, Self::Recents, Self::Anciens, Self::Nom, Self::Chemin];
    pub fn nom(self) -> &'static str {
        match self { Self::Pertinence => t!("Relevance"), Self::Recents => t!("Date modified (newest first)"), Self::Anciens => t!("Date modified (oldest first)"),
                     Self::Nom => t!("File name (A → Z)"), Self::Chemin => t!("Path (A → Z)") }
    }
    pub fn court(self) -> &'static str {
        match self { Self::Pertinence => t!("relevance"), Self::Recents => "date ↓", Self::Anciens => "date ↑", Self::Nom => t!("name"), Self::Chemin => t!("path") }
    }
    pub fn cle(self) -> &'static str { match self { Self::Pertinence => "score", Self::Recents => "dateDesc", Self::Anciens => "dateAsc", Self::Nom => "title", Self::Chemin => "path" } }
    pub fn de_cle(s: &str) -> Self { Self::TOUS.into_iter().find(|t| t.cle() == s).unwrap_or_default() }
}

/// Une tranche de pages par requête. Au plus `PLAFOND_TRI` pour trier autrement que par pertinence :
/// les 2 000 meilleures contiennent déjà le document le plus récent dans tous les cas mesurés.
pub const TRANCHE: usize = 200;
/// La première tranche d'une recherche : de quoi remplir l'écran, deux fois plus vite que
/// `TRANCHE` sur un mot courant. Le moteur demande le reste aussitôt après.
pub const PREMIERE: usize = 40;
pub const PLAFOND_TRI: usize = 2_000;

/// Où chercher.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum Portee { #[default] Tout, Document(i64, String), Resultats(Vec<i64>) }
impl Portee {
    pub fn ids(&self) -> Vec<i64> { match self { Self::Tout => vec![], Self::Document(id, _) => vec![*id], Self::Resultats(v) => v.clone() } }
    pub fn etiquette(&self) -> Option<String> {
        match self {
            Self::Tout => None,
            Self::Document(_, nom) => Some(t!("in “{name}”", name = nom)),
            Self::Resultats(v) => Some(tn!(v.len(), "in the {n} document found", "in the {n} documents found")),
        }
    }
}

/// L'ordre de « tous les documents », quand rien n'est cherché. Pas de pertinence ici, et c'est le
/// nom qu'on parcourt : trier par chemin garde ensemble les documents d'un dossier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Parcours { #[default] Recents, Nom, Pages }
impl Parcours {
    pub const TOUS: [Self; 3] = [Self::Recents, Self::Nom, Self::Pages];
    pub fn nom(self) -> &'static str { match self { Self::Recents => t!("Recent"), Self::Nom => t!("Name"), Self::Pages => t!("Pages") } }
    pub fn ordre(self) -> DocumentOrder { match self { Self::Recents => DocumentOrder::Recent, Self::Nom => DocumentOrder::Path, Self::Pages => DocumentOrder::Pages } }
}

#[derive(Debug, Clone)]
pub struct Demande {
    pub texte: String, pub filtres: Vec<Filtre>, pub portee: Vec<i64>, pub fautes: FuzzyMode,
    /// Sans mots : l'ordre des documents, et s'il ne faut que ceux que Fouine n'a pas pu lire.
    pub parcours: Parcours, pub illisibles: bool,
    pub depart: usize, pub limite: usize, pub generation: u64,
    /// Les mêmes mots, l'index a grandi : rien ne doit bouger sous les yeux.
    pub suite: bool,
    /// Chercher aussi les termes connus dans l'autre langue.
    pub deux_langues: bool,
}

/// Une page trouvée.
#[derive(Debug, Clone)]
pub struct Touche {
    pub doc: i64, pub page: u32, pub score: f64, pub extrait: String, pub marques: Vec<Marque>,
    /// 0 : le mot tapé ou sa déclinaison.
    pub distance: u32, pub source: PageSource, pub lieu: String,
    /// La seconde d'un enregistrement où l'extrait est dit.
    pub temps: Option<u32>,
}

#[derive(Debug, Clone, Default)]
pub struct InfoDoc {
    pub rel: String, pub titre: String,
    /// Les dossiers entre celui qu'on a choisi et le fichier : « M1/Rhéologie ».
    pub dedans: String, pub ext: String, pub racine: String, pub mtime: f64, pub date: Option<f64>,
    pub n_pages: i64, pub absolu: Option<PathBuf>,
    /// Les copies identiques, repliées sous ce document.
    pub copies: Vec<String>,
    /// Pas encore lu, ou pourquoi il ne l'a pas été.
    pub etat: Option<String>,
}

#[derive(Debug, Default)]
pub struct Tranche {
    pub generation: u64, pub depart: usize, pub suite: bool, pub touches: Vec<Touche>, pub infos: HashMap<i64, InfoDoc>,
    /// Pages rendues par le moteur avant le repli des copies : le départ de la tranche suivante.
    pub bruts: usize,
    pub pages: i64, pub docs: i64, pub environ: bool, pub flou: bool, pub quorum: bool, pub ms: f64,
    pub noms: Vec<(DocumentListing, String)>, pub requete: Option<Arc<SearchQuery>>, pub termes: Termes, pub exclus: Vec<String>, pub erreur: Option<String>,
    /// Liste des documents récents, sans requête.
    pub vide: bool, pub facettes: Vec<(Genre, Vec<(String, i64)>)>,
    /// L'erreur vient de l'ouverture de l'index, pas de la requête.
    pub panne: bool,
    /// Le cœur dit qu'un autre programme écrit (`store::is_busy`).
    pub occupe: bool,
    /// Documents que Fouine n'a pas pu lire, dans tout l'index.
    pub illisibles: i64,
    pub dossiers: Dossiers,
    /// Ce qui a aussi été cherché dans l'autre langue.
    pub traductions: Vec<String>,
}

/// Les dossiers lus, et ce que chacun donne à cette recherche (des pages ; sans mots, des documents).
/// `None` : pas encore compté.
pub type Dossiers = Vec<(String, Option<i64>)>;

/// Ce qui arrive après les pages : les valeurs des filtres et les pages touchées de chaque document.
#[derive(Debug, Default)]
pub struct Comptes { pub generation: u64, pub facettes: Vec<(Genre, Vec<(String, i64)>)>, pub touchees: HashMap<i64, i64>, pub dossiers: Dossiers }

/// Un filtre, ses valeurs les plus fréquentes et combien il en a en tout.
pub type Facette = (Genre, Vec<(String, i64)>, usize);

/// Une ligne de la liste : un document et sa meilleure page.
#[derive(Debug, Clone)]
pub struct Groupe {
    pub doc: i64, pub titre: String, pub ext: String, pub page: u32, pub lieu: String, pub extrait: String, pub marques: Vec<Marque>,
    pub distance: u32, pub chargees: i64, pub touchees: Option<i64>, pub copies: Vec<String>, pub n_pages: i64, pub source: PageSource,
    pub etat: Option<String>, pub racine: String, pub temps: Option<u32>,
    /// Le dossier du fichier, ou ce qui le distingue de ses homonymes dans la liste.
    pub ou: String,
}

/// La liste telle que la fenêtre la tient : les tranches reçues, et ce qu'on en montre.
#[derive(Debug, Default)]
pub struct Reponse {
    pub touches: Vec<Touche>, pub infos: HashMap<i64, InfoDoc>, pub groupes: Vec<Groupe>, pub bruts: usize,
    pub pages: i64, pub docs: i64, pub environ: bool, pub flou: bool, pub quorum: bool, pub ms: f64,
    pub noms: Vec<(DocumentListing, String)>, pub requete: Option<Arc<SearchQuery>>, pub termes: Termes, pub exclus: Vec<String>, pub erreur: Option<String>,
    pub vide: bool, pub panne: bool, pub occupe: bool, pub illisibles: i64,
    /// Valeurs de chaque filtre, et combien il y en a en tout.
    pub facettes: Vec<Facette>,
    pub dossiers: Dossiers,
    pub traductions: Vec<String>,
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
               quorum: t.quorum, ms: t.ms, noms: t.noms, requete: t.requete, termes: t.termes, exclus: t.exclus, erreur: t.erreur, vide: t.vide, panne: t.panne, occupe: t.occupe, illisibles: t.illisibles,
               facettes, dossiers: t.dossiers, traductions: t.traductions, ..Default::default() }
    }
    /// Le tri autre que par pertinence s'est arrêté au plafond : il ne range qu'une partie des pages.
    pub fn tri_partiel(&self, tri: Tri) -> bool { tri != Tri::Pertinence && !self.en_route && self.bruts >= PLAFOND_TRI && self.plus() }
    /// La tranche suivante s'ajoute ; une copie déjà repliée sous un document reste repliée.
    pub fn ajoute(&mut self, t: Tranche) {
        self.en_route = false;
        if t.erreur.is_some() { self.erreur = t.erreur; return }
        let replies: std::collections::HashSet<String> = self.infos.values().flat_map(|i| i.copies.iter().cloned()).collect();
        for (id, i) in t.infos { self.infos.entry(id).or_insert(i); }
        self.touches.extend(t.touches.into_iter().filter(|h| self.infos.get(&h.doc).is_none_or(|i| !replies.contains(&format!("/{}", i.rel)))));
        self.bruts += t.bruts;
        // Le temps affiché reste celui des premiers résultats, ceux qu'on a attendus.
        (self.pages, self.docs, self.environ) = (t.pages, t.docs, t.environ);
    }
    pub fn plus(&self) -> bool {
        if self.erreur.is_some() || self.bruts == 0 { return false }
        if self.vide { (self.bruts as i64) < self.docs } else { self.requete.is_some() && (self.bruts as i64) < self.pages }
    }
    /// Ce que « Charger plus » compte : des documents sans mots, des pages avec.
    pub fn total(&self) -> i64 { if self.vide { self.docs } else { self.pages } }
    pub fn comptes(&mut self, c: Comptes) {
        self.facettes = c.facettes.into_iter().map(|(g, v)| { let n = v.len(); (g, v.into_iter().take(VALEURS).collect(), n) }).collect();
        self.touchees = c.touchees;
        self.dossiers = c.dossiers;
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
        let ids = ordre.clone();
        let mut groupes: Vec<Groupe> = ordre.into_iter().map(|id| {
            let (n, chargees) = par_doc[&id];
            let (h, i) = (&self.touches[n], &self.infos[&id]);
            Groupe { doc: id, titre: i.titre.clone(), ext: i.ext.clone(), page: h.page, temps: h.temps, lieu: h.lieu.clone(), extrait: h.extrait.clone(), marques: h.marques.clone(),
                     distance: h.distance, chargees, touchees: self.touchees.get(&id).copied(), copies: i.copies.clone(), n_pages: i.n_pages, source: h.source, etat: i.etat.clone(), racine: i.racine.clone(), ou: String::new() }
        }).collect();
        for (g, ou) in groupes.iter_mut().zip(ou(&self.infos, &ids)) { g.ou = ou; }
        let info = |g: &Groupe| &self.infos[&g.doc];
        // Sans mots, l'ordre est celui de l'index, choisi à part.
        match if self.vide { Tri::Pertinence } else { tri } {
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

/// Où est chaque fichier : son dossier. Entre homonymes (« main.tex », « README.md »), le premier
/// dossier, en remontant, que les autres n'ont pas : « TP2/…/rapport » contre « TP3/…/rapport ».
fn ou(infos: &HashMap<i64, InfoDoc>, ids: &[i64]) -> Vec<String> {
    let nom = |id: &i64| { let i = &infos[id]; (fouine_core::text::fold(&i.titre), i.ext.to_lowercase()) };
    let mut homonymes: HashMap<_, Vec<Vec<&str>>> = HashMap::new();
    let dossiers = |id: &i64| infos[id].dedans.rsplit('/').filter(|d| !d.is_empty()).collect::<Vec<_>>();
    for id in ids { homonymes.entry(nom(id)).or_default().push(dossiers(id)); }
    ids.iter().map(|id| {
        let (moi, tous) = (dossiers(id), &homonymes[&nom(id)]);
        let Some(dernier) = moi.first() else { return String::new() };
        // Les copies d'un même chemin sous deux racines ne se départagent pas ici : la racine le dit.
        let k = (1..=moi.len()).find(|k| tous.iter().filter(|x| x.get(..*k) == Some(&moi[..*k])).count() == 1).unwrap_or(1);
        match k { 1 => (*dernier).to_owned(), 2 => format!("{}/{dernier}", moi[1]), _ => format!("{}/…/{dernier}", moi[k - 1]) }
    }).collect()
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

/// « ext:ods » ou « dossier:Cours » sans un mot : la liste des documents, réduite à ceux-là.
fn que_des_filtres(s: &Store, d: &Demande) -> fouine_core::Result<Option<Demande>> {
    if !matches!(parser::parse(&d.texte), Err(parser::QueryError::Empty)) { return Ok(None) }
    // L'analyse refuse une requête sans mot : on lui en prête un pour lire ses filtres.
    let Ok(q) = parser::parse(&format!("{} mot", d.texte)) else { return Ok(None) };
    if q.nodes.len() != 1 || q.exts.len() > 1 || q.folders.len() > 1 || q.exts.len() + q.folders.len() == 0 { return Ok(None) }
    let mut lus = vec![];
    if let Some(e) = q.exts.first() { lus.push((Genre::Type, e.clone())); }
    if let Some(f) = q.folders.first() {
        let pareil = |a: &str| fouine_core::text::fold(a) == fouine_core::text::fold(f);
        let Some(f) = dossiers(s)?.into_iter().find(|x| pareil(x)) else { return Ok(None) };
        lus.push((Genre::Dossier, f));
    }
    // Ce qui est tapé passe devant le panneau.
    let filtres = lus.into_iter().chain(d.filtres.iter().cloned()).collect();
    Ok(Some(Demande { texte: String::new(), filtres, ..d.clone() }))
}

fn requete(d: &Demande, sans: Option<Genre>) -> fouine_core::Result<SearchQuery> {
    let mut q = fouine_core::query(&d.texte).map_err(|e| FouineError::Usage(match e {
        parser::QueryError::Empty | parser::QueryError::ExclusionOnly => t!("Add a word to search for.").into(),
        e => e.to_string(),
    }))?;
    (q.limit, q.offset, q.snippet_words) = (d.limite, d.depart, 30);
    q.snippet_markers = ("\u{1}".into(), "\u{2}".into());
    q.fuzzy = d.fautes;
    q.bilingual = d.deux_langues;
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

fn info(d: fouine_core::DocRow, m: &Mounts, racines: &[(String, String)]) -> InfoDoc {
    let r = d.record;
    InfoDoc { dedans: dedans(racines, &r.vol_uuid, &r.rel_path).into(), titre: titre(&r.rel_path), absolu: m.absolute(&r.vol_uuid, &r.rel_path), ext: r.ext, racine: r.top_folder, mtime: r.mtime, date: r.doc_date,
              n_pages: r.n_pages, rel: r.rel_path, copies: vec![], etat: None }
}

/// Au plus autant de pages dépliées sous un document.
pub const PAGES_DOC: usize = 1_000;

/// Toutes les pages d'un document qui répondent à la requête faite, dans l'ordre où on les lit.
pub fn pages(s: &Store, faite: &SearchQuery, termes: &Termes, doc: i64) -> fouine_core::Result<Vec<Touche>> {
    let Some(row) = s.doc_row(doc)? else { return Ok(vec![]) };
    // `faite` dit déjà si un mot peut manquer : un seul document répond peu, et le quorum s'y rouvrirait.
    let q = SearchQuery { in_doc_ids: vec![doc], limit: PAGES_DOC, offset: 0, quorum: false, ..faite.clone() };
    let infos = HashMap::from([(doc, info(row, &Mounts::now(), &[]))]);
    let mut v = touches(s, &s.search(&q)?.hits, &infos, termes)?;
    v.sort_by_key(|h| h.page);
    v.dedup_by_key(|h| h.page);
    Ok(v)
}

/// Les pages trouvées telles que la liste les montre : leur lieu, leur extrait et ses mots.
fn touches(s: &Store, hits: &[Hit], infos: &HashMap<i64, InfoDoc>, termes: &Termes) -> fouine_core::Result<Vec<Touche>> {
    let cles: Vec<(i64, u32)> = hits.iter().map(|h| (h.doc_id, h.page)).collect();
    let (chapitres, etiquettes) = (s.chapter_titles(&cles)?, s.page_labels(&cles)?);
    Ok(hits.iter().filter(|h| infos.contains_key(&h.doc_id)).map(|h| {
        let cle = (h.doc_id, h.page);
        // Le moment s'écrit comme dans la transcription, « 00:41 ».
        let temps = (h.source == PageSource::Transcript).then(|| place::time_in_snippet(&h.snippet, "\u{1}").unwrap_or_else(|| moment(s, h)));
        let mut lieu = match temps {
            Some(t) => crate::transcription::moment(t),
            _ if h.page == 1 && crate::transcription::enregistrement(&infos[&h.doc_id].ext) => t!("description").into(),
            _ => cite::locator(h.page, etiquettes.get(&cle).map(String::as_str), None),
        };
        let toile = crate::moteur::toile(&infos[&h.doc_id].ext);
        if let Some(c) = chapitres.get(&cle) { lieu = if toile { format!("{}, {lieu}", crate::tex::sans_tex(c)) } else { format!("{c}, {lieu}") }; }
        // Un extrait de Markdown se lit sans son balisage, celui d'une page web sans son TeX.
        let md = infos.get(&h.doc_id).is_some_and(|i| crate::moteur::markdown(&i.ext));
        let brut = if toile { std::borrow::Cow::Owned(crate::tex::sans_tex(&h.snippet)) } else if md { std::borrow::Cow::Owned(crate::markdown::en_clair(&h.snippet)) } else { std::borrow::Cow::Borrowed(h.snippet.as_str()) };
        let (extrait, marques) = extrait(&brut, '\u{1}', '\u{2}');
        let (extrait, marques) = if h.source == PageSource::Transcript { crate::transcription::sans_reperes(&extrait, &marques) } else { (extrait, marques) };
        let marques = marques.into_iter().map(|m| { let terme = termes.terme(&extrait[m.clone()]); (m, terme) }).collect();
        Touche { doc: h.doc_id, page: h.page, score: h.score, extrait, marques, distance: h.fuzzy_distance, source: h.source, lieu, temps }
    }).collect())
}

/// Le moment d'une page entendue dont l'extrait commence après son repère : celui du paragraphe qui
/// porte le mot, sinon le premier de la page.
fn moment(s: &Store, h: &Hit) -> u32 {
    let texte = s.page_texts(h.doc_id, h.page, 1).ok().and_then(|v| v.into_iter().find(|p| p.0 == h.page)).map_or_else(String::new, |p| p.1);
    crate::transcription::tete(&texte, passage(&texte, &h.snippet), crate::transcription::debut(h.page, 1))
}

/// Où, dans la page, est le premier mot marqué de l'extrait : avec ce qui le suit, car le même mot a
/// souvent été dit plus tôt.
fn passage(texte: &str, extrait: &str) -> Option<usize> {
    let suite: String = extrait.split_once('\u{1}')?.1.chars().filter(|c| !matches!(c, '\u{1}' | '\u{2}')).take(40).collect();
    let mot = extrait.split_once('\u{1}')?.1.split('\u{2}').next()?;
    texte.find(suite.trim_end_matches('…').trim_end()).or_else(|| texte.find(mot))
}

/// `None` : une demande plus récente attend, celle-ci ne sert plus.
pub fn cherche(s: &Store, d: &Demande, perimee: &dyn Fn() -> bool) -> fouine_core::Result<Option<Tranche>> {
    if d.texte.trim().is_empty() { return recents(s, d).map(Some) }
    if let Some(d) = que_des_filtres(s, d)? { return recents(s, &d).map(Some) }
    let q = requete(d, None)?;
    let mut r = s.search(&q)?;
    if perimee() { return Ok(None) }
    let q = r.widened.take().map_or(q, |w| *w);
    let bruts = r.hits.len();
    let copies = s.fold_copies(&mut r.hits)?;
    let (m, racines) = (Mounts::now(), racines(s)?);
    let mut infos = HashMap::new();
    // Les documents trouvés par leur nom aussi : le clic droit et le glisser y prennent leur chemin.
    for id in r.hits.iter().map(|h| h.doc_id).chain(r.name_matches.iter().map(|d| d.id)) {
        if !infos.contains_key(&id) && let Some(row) = s.doc_row(id)? { infos.insert(id, info(row, &m, &racines)); }
    }
    for (id, v) in &copies {
        let chemins = v.iter().filter_map(|c| s.doc_row(*c).ok().flatten())
            .map(|c| m.absolute(&c.record.vol_uuid, &c.record.rel_path).map_or(c.record.rel_path, |p| fouine_crawl::policy::display(&p))).collect();
        if let Some(i) = infos.get_mut(id) { i.copies = chemins; }
    }
    let termes = Termes::new(&d.texte, Some(&q));
    let touches = touches(s, &r.hits, &infos, &termes)?;
    let exclus = parser::parse(&d.texte).map(|p| p.nodes.into_iter().filter_map(|n| match n { parser::Node::Not(t) => Some(t), _ => None }).collect()).unwrap_or_default();
    let noms = std::mem::take(&mut r.name_matches).into_iter().map(|l| { let lieu = lieu(&racines, &l); (l, lieu) }).collect();
    Ok(Some(Tranche {
        generation: d.generation, depart: d.depart, suite: d.suite, touches, infos, bruts, pages: r.total_pages, docs: r.total_docs, environ: r.totals_approximate,
        flou: r.fuzzy_fallback, quorum: r.quorum, ms: r.elapsed_ms, noms, requete: Some(Arc::new(q)), termes, exclus,
        dossiers: dossiers(s)?.into_iter().map(|d| (d, None)).collect(), traductions: r.translations.into_iter().flat_map(|t| t.also).collect(), ..Default::default()
    }))
}

/// Les valeurs des filtres : chacune compte sans son propre filtre, pour ne pas cacher ses voisines.
/// Les genres sans filtre posé comptent sur la requête faite : tous d'une seule lecture des pages,
/// avec les pages par document. Sans filtre du tout, c'est la seule.
pub fn comptes(s: &Store, d: &Demande, faite: &SearchQuery, perimee: &dyn Fn() -> bool) -> fouine_core::Result<Option<Comptes>> {
    let genres: Vec<(Genre, FacetKey)> = Genre::TOUS.into_iter().filter_map(|g| Some((g, g.facette()?))).collect();
    let pose = |g: Genre| !g.affichage() && d.filtres.iter().any(|f| f.0 == g);
    let libres: Vec<FacetKey> = genres.iter().filter(|x| !pose(x.0)).map(|x| x.1).collect();
    if perimee() { return Ok(None) }
    let (valeurs, touchees) = s.counts(faite, &libres)?;
    let mut valeurs = valeurs.into_iter();
    let mut facettes = vec![];
    let mut par_dossier = HashMap::new();
    for (g, k) in genres {
        let v = if pose(g) {
            if perimee() { return Ok(None) }
            let sans = requete(d, Some(g))?;
            // La requête élargie par le moteur garde ses mots ; seuls les filtres changent.
            let q = SearchQuery { exts: sans.exts, folders: sans.folders, langs: sans.langs, sources: sans.sources, limit: faite.limit, ..faite.clone() };
            s.counts(&q, &[k])?.0.pop().unwrap_or_default()
        } else { valeurs.next().unwrap_or_default() };
        if g == Genre::Dossier { par_dossier = v.iter().cloned().collect(); }
        facettes.push((g, v.into_iter().filter(|f| !f.0.is_empty()).collect()));
    }
    if perimee() { return Ok(None) }
    Ok(Some(Comptes { generation: d.generation, facettes, touchees,
        dossiers: dossiers(s)?.into_iter().map(|d| { let n = par_dossier.get(&d).copied().unwrap_or(0); (d, Some(n)) }).collect() }))
}

/// Dans l'ordre où ils ont été choisis, quoi que trouve la recherche : chacun garde sa place pendant la frappe.
fn dossiers(s: &Store) -> fouine_core::Result<Vec<String>> { Ok(s.roots()?.into_iter().filter(|r| r.enabled).map(|r| r.label).collect()) }

fn racines(s: &Store) -> fouine_core::Result<Vec<(String, String)>> { Ok(s.roots()?.into_iter().map(|r| (r.vol_uuid, r.rel_path)).collect()) }

/// Le dossier lu, puis le chemin sous lui : le chemin depuis la racine du disque ne dit rien.
fn lieu(racines: &[(String, String)], l: &DocumentListing) -> String {
    match dedans(racines, &l.vol_uuid, &l.rel_path) { "" => l.top_folder.clone(), d => format!("{} › {}", l.top_folder, d.replace('/', " › ")) }
}

/// Les dossiers entre le dossier lu et le fichier ; vide s'il est directement dedans.
fn dedans<'a>(racines: &[(String, String)], volume: &str, chemin: &'a str) -> &'a str {
    let sous = racines.iter().filter(|r| r.0 == volume && (r.1.is_empty() || chemin.starts_with(&format!("{}/", r.1))))
        .max_by_key(|r| r.1.len()).map_or("", |r| chemin[r.1.len()..].trim_start_matches('/'));
    sous.rsplit_once('/').map_or("", |x| x.0)
}

/// Sans mots : tous les documents que Fouine connaît, lus ou non, par tranches de l'index (son
/// ordre est total : la suite ne saute ni ne redonne une ligne si l'index grandit entre-temps).
fn recents(s: &Store, d: &Demande) -> fouine_core::Result<Tranche> {
    let un = |g| d.filtres.iter().find(|f| f.0 == g).map(|f| f.1.clone());
    let f = DocumentFilter { folder: un(Genre::Dossier), ext: un(Genre::Type), unreadable: d.illisibles, ..Default::default() };
    let m = Mounts::now();
    let mut infos = HashMap::new();
    // Limitée à des documents, la liste les montre, eux et rien d'autre.
    if !d.portee.is_empty() { return portee_seule(s, d) }
    let liste = s.list_documents(&f, d.parcours.ordre(), d.limite, d.depart)?;
    let racines = racines(s)?;
    let bruts = liste.len();
    let touches = liste.into_iter().map(|l| {
        let lieu = lieu(&racines, &l);
        infos.insert(l.id, InfoDoc { dedans: dedans(&racines, &l.vol_uuid, &l.rel_path).into(), titre: titre(&l.rel_path), absolu: m.absolute(&l.vol_uuid, &l.rel_path), ext: l.ext, racine: l.top_folder, mtime: l.mtime,
                                     date: l.doc_date, n_pages: l.n_pages, rel: l.rel_path, copies: vec![], etat: etat(l.state, l.err.as_deref()) });
        Touche { doc: l.id, page: 1, score: 0., extrait: String::new(), marques: vec![], distance: 0, source: PageSource::Native, lieu, temps: None }
    }).collect();
    let st = s.stats()?;
    let dossiers = dossiers(s)?.into_iter()
        .map(|d| { let n = s.count_documents(&DocumentFilter { folder: Some(d.clone()), ..f.clone() })?; Ok((d, Some(n))) }).collect::<fouine_core::Result<_>>()?;
    let facettes = vec![(Genre::Dossier, s.roots()?.into_iter().map(|r| (r.label, 0)).collect()),
                        (Genre::Type, s.document_extensions(&[], VALEURS)?.into_iter().map(|e| (e, 0)).collect())];
    Ok(Tranche { generation: d.generation, depart: d.depart, suite: d.suite, touches, infos, bruts, docs: s.count_documents(&f)?, vide: true, facettes, dossiers,
                 illisibles: st.docs_unreadable(), ..Default::default() })
}

fn portee_seule(s: &Store, d: &Demande) -> fouine_core::Result<Tranche> {
    let (m, racines) = (Mounts::now(), racines(s)?);
    let (mut infos, mut touches) = (HashMap::new(), vec![]);
    for id in d.portee.iter().skip(d.depart).take(d.limite) {
        let Some(row) = s.doc_row(*id)? else { continue };
        let i = info(row, &m, &racines);
        let lieu = if i.dedans.is_empty() { i.racine.clone() } else { format!("{} › {}", i.racine, i.dedans.replace('/', " › ")) };
        touches.push(Touche { doc: *id, page: 1, score: 0., extrait: String::new(), marques: vec![], distance: 0, source: PageSource::Native, lieu, temps: None });
        infos.insert(*id, i);
    }
    Ok(Tranche { generation: d.generation, depart: d.depart, suite: d.suite, bruts: touches.len(), touches, infos, docs: d.portee.len() as i64, vide: true,
                 dossiers: dossiers(s)?.into_iter().map(|d| (d, None)).collect(), ..Default::default() })
}

/// « Pas encore lu » n'est pas un échec ; un échec dit pourquoi.
pub fn pas_encore_lu() -> &'static str { t!("Not read yet.") }
pub fn etat(e: DocState, err: Option<&str>) -> Option<String> {
    match e {
        DocState::Discovered => Some(pas_encore_lu().into()),
        DocState::Failed | DocState::Skipped => Some(crate::illisibles::decrit(err)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fouine_core::{DocRecord, DocState, OcrState, PageText};

    fn demande(texte: &str) -> Demande {
        Demande { texte: texte.into(), filtres: vec![], portee: vec![], fautes: FuzzyMode::Auto, depart: 0, limite: TRANCHE, generation: 1, suite: false, parcours: Parcours::Recents, illisibles: false, deux_langues: true }
    }

    #[test]
    fn le_nom_naturel_et_les_langues() {
        assert!(naturel("doc 9.pdf") < naturel("doc 10.pdf"));
        assert!(naturel("Été") < naturel("hiver"));
        assert_eq!((langue("fr"), langue("und"), langue("xx")), (crate::textes::texte("French").into(), t!("undetermined language").into(), "XX".into()));
        assert_eq!(Genre::Type.etiquette("pdf"), ".pdf");
        assert_eq!(Tri::de_cle("title"), Tri::Nom);
        assert_eq!(Tri::de_cle("?"), Tri::Pertinence);
        assert_eq!(Portee::Resultats(vec![1, 2]).etiquette(), Some(tn!(2, "in the {n} document found", "in the {n} documents found")));
    }

    #[test]
    fn le_moment_est_celui_du_passage_montre() {
        let page = "[00:00] deux polymères presque identiques\n\n[00:52] un solvant et un polymère. ou deux polymères";
        let extrait = "un solvant et un \u{1}polymère\u{2}. ou deux \u{1}polymères\u{2}";
        assert_eq!(crate::transcription::tete(page, passage(page, extrait), 0), 52);
        // Un extrait remanié : le mot seul.
        assert_eq!(passage(page, "x \u{1}solvant\u{2} y…"), page.find("solvant"));
        assert_eq!(passage(page, "rien de marqué"), None);
    }

    /// Deux « main.tex » ne se confondent plus : chacun dit le dossier que l'autre n'a pas.
    #[test]
    fn les_homonymes_se_distinguent_par_leur_dossier() {
        let i = |titre: &str, ext: &str, dedans: &str| InfoDoc { titre: titre.into(), ext: ext.into(), dedans: dedans.into(), ..Default::default() };
        let infos: HashMap<i64, InfoDoc> = [(1, i("main", "tex", "TP2/rapport")), (2, i("main", "tex", "TP3/rapport")), (3, i("main", "tex", "TP3/annexe")), (4, i("main", "tex", "S8/TP3/x/annexe")),
            (5, i("Rhéologie", "pdf", "M1/Polymères")), (6, i("notes", "md", "")), (7, i("notes", "md", ""))].into();
        assert_eq!(ou(&infos, &[1, 2, 3, 4, 5, 6, 7]), ["TP2/rapport", "TP3/rapport", "TP3/annexe", "x/annexe", "Polymères", "", ""]);
        // Seul de son nom dans la liste, son dossier suffit.
        assert_eq!(ou(&infos, &[1, 5]), ["rapport", "Polymères"]);
        let racines = [("V".to_owned(), "home/a/Cours".to_owned()), ("V".to_owned(), String::new())];
        assert_eq!((dedans(&racines, "V", "home/a/Cours/M1/TP/x.tex"), dedans(&racines, "V", "home/a/Cours/x.tex"), dedans(&racines, "W", "a/x.tex")), ("M1/TP", "", ""));
    }

    /// La liste déplie les pages que l'en-tête compte. Limité à un document, le moteur trouvait trop peu et
    /// se contentait de deux mots sur trois.
    #[test]
    fn les_pages_depliees_sont_celles_que_la_page_compte() {
        let dir = tempfile::tempdir().unwrap();
        let s = &Store::open(&dir.path().join("fouine.db")).unwrap();
        let r = DocRecord { vol_uuid: "ESSAI".into(), rel_path: "home/essai/gadolinium.txt".into(), ext: "txt".into(), top_folder: "Essai".into(), size: 10,
                            mtime: 1e6, n_pages: 2, state: DocState::Extracted, ocr_state: OcrState::NotNeeded, lang: None, err: None, inode: 0, doc_date: None };
        let id = s.upsert_doc(&r).unwrap();
        s.replace_pages(id, &[PageText { page: 1, text: "un module élastique de polymère".into(), source: PageSource::Native },
                              PageText { page: 2, text: "un module élastique".into(), source: PageSource::Native }]).unwrap();
        let faite = fouine_core::query("module élastique polymère").unwrap();
        assert!(faite.quorum && s.search(&faite).unwrap().quorum, "sans quoi l'essai ne prouve rien");
        let p: Vec<u32> = pages(s, &faite, &Termes::default(), id).unwrap().iter().map(|h| h.page).collect();
        assert_eq!((&p, s.matched_pages(&faite, id).unwrap()), (&vec![1], vec![1]));
        // Trouvé par son nom seul, il est connu de la liste : le clic droit et le glisser y prennent son chemin.
        let t = cherche(s, &demande("gadolinium"), &|| false).unwrap().unwrap();
        assert_eq!((t.touches.len(), t.noms.len(), t.infos.contains_key(&id)), (0, 1, true));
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
        // Tout est là : le tri n'est pas partiel ; au plafond avec une suite, il l'est, et on le dit.
        assert!(!r.tri_partiel(Tri::Recents));
        let plafond = Reponse { bruts: PLAFOND_TRI, pages: 5_000, requete: Some(Arc::new(fouine_core::query("x").unwrap())), ..Default::default() };
        assert!(plafond.tri_partiel(Tri::Recents) && !plafond.tri_partiel(Tri::Pertinence));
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
        // Toutes ses pages, dans l'ordre où on les lit, à partir de la recherche faite partout.
        let p = pages(s, r.requete.as_deref().unwrap(), &r.termes, ids[1]).unwrap();
        assert_eq!(p.iter().map(|h| (h.doc, h.page)).collect::<Vec<_>>(), [(ids[1], 1), (ids[1], 2)]);
        assert!(p.iter().all(|h| !h.marques.is_empty()));
        // Sans mots, une liste limitée à un document ne montre que lui.
        let seul = cherche(s, &Demande { portee: vec![ids[2]], ..demande("") }, &|| false).unwrap().unwrap();
        assert_eq!((seul.docs, seul.touches.iter().map(|h| h.doc).collect::<Vec<_>>()), (1, vec![ids[2]]));
        assert_eq!(cherche(s, &demande("alpha -encore"), &|| false).unwrap().unwrap().exclus, ["encore"]);
        // Un filtre sans mot donne la liste de ces documents, pas une erreur.
        let t = cherche(s, &demande("ext:txt"), &|| false).unwrap().unwrap();
        assert_eq!((t.vide, t.docs), (true, 3));
        assert_eq!(cherche(s, &demande("ext:pdf"), &|| false).unwrap().unwrap().docs, 0);
        assert_eq!(cherche(s, &demande("-alpha"), &|| false).unwrap_err().to_string(), t!("Add a word to search for."));
    }

    /// Le Swift : SearchModelExclusion et SearchModelDocYear. Un mot exclu écarte le document
    /// entier, dans chaque tranche et dans les comptes des filtres ; l'année que porte le document
    /// se filtre et se compte sans valeur vide.
    #[test]
    fn exclusions_et_annee_du_document() {
        let dir = tempfile::tempdir().unwrap();
        let s = &Store::open(&dir.path().join("fouine.db")).unwrap();
        for (i, (nom, texte, date)) in [("a.txt", "alpha beta", Some(1.5617e9)), ("b.txt", "alpha gamma", Some(1.6249e9)), ("c.txt", "alpha delta", None)].into_iter().enumerate() {
            let r = DocRecord { vol_uuid: "ESSAI".into(), rel_path: format!("Notes/{nom}"), ext: "txt".into(), top_folder: "Notes".into(), size: 10,
                                mtime: 1e6 * (i as f64 + 1.), n_pages: 1, state: DocState::Extracted, ocr_state: OcrState::NotNeeded, lang: None, err: None, inode: 0, doc_date: date };
            let id = s.upsert_doc(&r).unwrap();
            let meta = fouine_core::DocMeta { doc_date: date, ..Default::default() };
            s.store_extraction(id, &fouine_core::Extraction { pages: vec![PageText { page: 1, text: texte.into(), source: PageSource::Native }], page_count: 1, ocr_candidates: vec![], meta }, 0).unwrap();
        }
        let noms = |t: &Tranche| { let mut v: Vec<String> = t.touches.iter().map(|h| t.infos[&h.doc].rel.clone()).collect(); v.sort(); v };
        let t = cherche(s, &demande("alpha -beta"), &|| false).unwrap().unwrap();
        assert_eq!((noms(&t), t.exclus.clone(), t.docs), (vec!["Notes/b.txt".to_owned(), "Notes/c.txt".to_owned()], vec!["beta".to_owned()], 2));
        // Le mot exclu ne se surligne pas.
        assert_eq!(crate::moteur::mots_tapes("alpha -beta"), ["alpha"]);
        // Tranche par tranche, l'exclusion tient.
        let d = Demande { limite: 1, ..demande("alpha -beta") };
        let mut r = Reponse::de(cherche(s, &d, &|| false).unwrap().unwrap());
        while r.plus() { r.ajoute(cherche(s, &Demande { depart: r.bruts, ..d.clone() }, &|| false).unwrap().unwrap()); }
        assert!(r.infos.values().all(|i| i.rel != "Notes/a.txt") && r.touches.len() == 2);
        // Les filtres se comptent sans le document exclu.
        let c = comptes(s, &d, r.requete.as_deref().unwrap(), &|| false).unwrap().unwrap();
        assert!(c.facettes.iter().any(|(g, v)| *g == Genre::Type && v == &[("txt".to_owned(), 2)]), "{:?}", c.facettes);
        // L'année du document : la valeur vide (un document sans date) n'est pas un choix.
        let d = demande("alpha");
        let mut r = Reponse::de(cherche(s, &d, &|| false).unwrap().unwrap());
        let c = comptes(s, &d, r.requete.as_deref().unwrap(), &|| false).unwrap().unwrap();
        let annees = &c.facettes.iter().find(|(g, _)| *g == Genre::Datee).expect("le filtre des années").1;
        assert!(!annees.is_empty() && annees.iter().all(|(v, _)| !v.is_empty()), "{annees:?}");
        r.regroupe(&[(Genre::Datee, "2019".into())], Tri::Pertinence);
        assert_eq!(r.groupes.iter().map(|g| r.infos[&g.doc].rel.as_str()).collect::<Vec<_>>(), ["Notes/a.txt"]);
    }

    #[test]
    fn tous_les_documents_par_tranches_lus_ou_non() {
        let dir = tempfile::tempdir().unwrap();
        let s = &Store::open(&dir.path().join("fouine.db")).unwrap();
        let docs = [("Livres", "physique.pdf", 5, DocState::Extracted, None), ("Livres", "chimie-IP2022.pdf", 9, DocState::Extracted, None),
                    ("Notes", "IP2022-notes.txt", 1, DocState::Extracted, None), ("Notes", "casse.pdf", 0, DocState::Skipped, Some("password-protected PDF")),
                    ("Notes", "neuf.txt", 0, DocState::Discovered, None)];
        for (i, (racine, nom, n, etat, err)) in docs.into_iter().enumerate() {
            let ext = nom.rsplit('.').next().unwrap().into();
            s.upsert_doc(&DocRecord { vol_uuid: "ESSAI".into(), rel_path: format!("{racine}/{nom}"), ext, top_folder: racine.into(), size: 10, mtime: 1e6 * (i as f64 + 1.),
                                      n_pages: n, state: etat, ocr_state: OcrState::NotNeeded, lang: None, err: err.map(Into::into), inode: 0, doc_date: None }).unwrap();
        }
        let noms = |t: &Tranche| t.touches.iter().map(|h| t.infos[&h.doc].rel.rsplit('/').next().unwrap().to_owned()).collect::<Vec<_>>();
        // Tout, le plus récent d'abord, illisibles compris : ils portent leur raison.
        let t = cherche(s, &demande(""), &|| false).unwrap().unwrap();
        assert_eq!((t.docs, t.illisibles, t.vide), (5, 1, true));
        assert_eq!(noms(&t)[0], "neuf.txt");
        let etats: Vec<Option<String>> = t.touches.iter().map(|h| t.infos[&h.doc].etat.clone()).collect();
        assert_eq!(etats[0].as_deref(), Some(pas_encore_lu()));
        assert_eq!(etats[1].as_deref(), Some(crate::illisibles::phrase(crate::illisibles::Raison::MotDePasse)));
        assert!(etats[2..].iter().all(Option::is_none));
        // Par tranches : la suite ne redonne aucune ligne, le total reste celui du filtre.
        let d = Demande { limite: 2, parcours: Parcours::Nom, ..demande("") };
        let mut r = Reponse::de(cherche(s, &d, &|| false).unwrap().unwrap());
        while r.plus() { r.ajoute(cherche(s, &Demande { depart: r.bruts, ..d.clone() }, &|| false).unwrap().unwrap()); }
        r.regroupe(&[], Tri::Recents);
        let vus: Vec<String> = r.groupes.iter().map(|g| r.infos[&g.doc].rel.clone()).collect();
        assert_eq!(vus, ["Livres/chimie-IP2022.pdf", "Livres/physique.pdf", "Notes/IP2022-notes.txt", "Notes/casse.pdf", "Notes/neuf.txt"], "l'ordre de l'index, pas le tri des résultats");
        // Les filtres de dossier et de type réduisent la liste et le compte.
        let t = cherche(s, &Demande { filtres: vec![(Genre::Dossier, "Notes".into()), (Genre::Type, "pdf".into())], ..demande("") }, &|| false).unwrap().unwrap();
        assert_eq!((t.docs, noms(&t)), (1, vec!["casse.pdf".to_owned()]));
        let t = cherche(s, &Demande { parcours: Parcours::Pages, ..demande("") }, &|| false).unwrap().unwrap();
        assert_eq!(noms(&t)[0], "chimie-IP2022.pdf");
        // Les illisibles seuls.
        let t = cherche(s, &Demande { illisibles: true, ..demande("") }, &|| false).unwrap().unwrap();
        assert_eq!((t.docs, noms(&t)), (1, vec!["casse.pdf".to_owned()]));
    }
}
