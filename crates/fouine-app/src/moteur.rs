//! Les fils qui parlent à l'index. La vue poste une demande ; seule la dernière compte.
use crate::dossiers::{Avancement, Dossier};
use crate::surligne::{Formes, extrait};
use fouine_core::{cite::{self, Reference}, open};
use fouine_daemon::{Client, Request};
use fouine_names::{Names, answer, path_for};
use serde_json::Value;
use fouine_core::query::{explain, grouping, place::Place};
use fouine_core::{Chapter, DocumentFilter, DocumentListing, DocumentOrder, FacetKey, FouineError, OcrLine, Passage, SearchQuery, Store, volumes::Mounts};
use std::collections::HashMap;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Genre { Type, Dossier, Langue, Depuis }
impl Genre {
    pub fn nom(self) -> &'static str { match self { Self::Type => "Type", Self::Dossier => "Dossier", Self::Langue => "Langue", Self::Depuis => "Modifié" } }
}
pub type Filtre = (Genre, String);
/// Libellé et âge en jours.
pub const DEPUIS: [(&str, f64); 4] = [("depuis 7 jours", 7.), ("depuis 30 jours", 30.), ("depuis un an", 365.), ("depuis 5 ans", 1826.)];

pub struct Groupe {
    pub doc: i64, pub titre: String, pub ext: String, pub page: u32, pub lieu: String,
    pub extrait: String, pub marques: Vec<Range<usize>>, pub pages: i64, pub copies: Vec<String>,
}
#[derive(Default)]
pub struct Reponse {
    pub groupes: Vec<Groupe>, pub noms: Vec<DocumentListing>, pub docs: i64, pub pages: i64, pub environ: bool,
    pub elargie: Option<&'static str>, pub erreur: Option<String>, pub requete: Option<Arc<SearchQuery>>,
    pub facettes: Vec<(Genre, Vec<(String, i64)>)>, pub ms: f64, pub vide: bool,
    /// Les mêmes mots cherchés à nouveau parce que l'index a grandi : rien ne doit bouger sous les yeux.
    pub suite: bool,
}
pub struct Ailleurs { pub chemin: PathBuf, pub nom: String, pub dossier: String, pub est_dossier: bool }
pub enum Contenu { Attente, Pdf { tailles: Vec<(f32, f32)> }, Texte { pages: Vec<(u32, Arc<str>)>, mise: Mise } }
/// Comment les lignes du texte extrait se remettent en page.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Mise { Code, /// Une ligne, un paragraphe.
    Paragraphes, /// Lignes coupées à la largeur d'une page.
    Coupee }
pub struct Doc {
    pub id: i64, pub titre: String, pub chemin: Option<PathBuf>, pub n: u32,
    pub chapitres: Vec<Chapter>, pub touches: Vec<u32>, pub formes: Formes, pub etiquettes: HashMap<u32, String>,
    pub reference: Reference, pub contenu: Contenu, pub duree: bool,
}
impl Doc {
    pub fn lieu(&self, page: u32) -> String {
        if self.duree { return format!("partie {page}") }
        cite::locator(page, self.etiquettes.get(&page).map(String::as_str), None)
    }
    pub fn chapitre(&self, page: u32) -> Option<&Chapter> { self.chapitres.iter().rfind(|c| c.page <= page) }
    /// Les chapitres du plan : le niveau le plus haut qui en compte plus d'un.
    pub fn parties(&self) -> Vec<&Chapter> {
        let haut = (1..=6).find(|n| self.chapitres.iter().filter(|c| c.level == *n).count() > 1).unwrap_or(1);
        let mut v: Vec<&Chapter> = self.chapitres.iter().filter(|c| c.level <= haut).collect();
        v.sort_by_key(|c| c.page);
        v.dedup_by_key(|c| c.page);
        v
    }
}

struct Boite<T>(Arc<(Mutex<Option<T>>, Condvar)>);
impl<T> Clone for Boite<T> { fn clone(&self) -> Self { Self(self.0.clone()) } }
impl<T> Boite<T> {
    fn new() -> Self { Self(Arc::new((Mutex::new(None), Condvar::new()))) }
    fn pose(&self, t: T) { *self.0.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(t); self.0.1.notify_one(); }
    fn attend(&self) -> T {
        let mut g = self.0.0.lock().unwrap_or_else(|e| e.into_inner());
        loop { if let Some(t) = g.take() { return t } g = self.0.1.wait(g).unwrap_or_else(|e| e.into_inner()); }
    }
    fn perimee(&self) -> bool { self.0.0.lock().unwrap_or_else(|e| e.into_inner()).is_some() }
}

pub struct Ouvre { pub doc: i64, pub page: Option<u32>, pub requete: Option<Arc<SearchQuery>>, pub mots: Vec<String>,
    /// Son image ne se dessine pas : montrer le texte de l'index.
    pub texte: bool }
pub enum Carnet { Relis, Garde { doc: i64, page: u32, texte: String }, Retire(i64) }
pub enum Nouvelle { Reponse(Reponse), Doc(Box<Doc>, u32), Carnet(Vec<Passage>), Erreur(String), Dossiers(Vec<Dossier>), Avancement(Option<Avancement>),
    /// `fouined` sert-il cet index ?
    Demon(bool), /// L'index a changé sans nous.
    Grandi,
    /// Des fichiers trouvés par leur nom, hors des documents lus, pour ces mots.
    Ailleurs(String, Vec<Ailleurs>),
    /// Les lignes reconnues d'une page scannée.
    Calque { doc: i64, page: u32, lignes: Vec<OcrLine> } }

#[derive(Clone)]
pub struct Moteur { recherche: Boite<(String, Vec<Filtre>, bool)>, ouvre: Boite<Ouvre>, carnet: std::sync::mpsc::Sender<Carnet>, calques: std::sync::mpsc::Sender<(i64, u32)>, noms: Boite<String>,
    dehors: std::sync::mpsc::Sender<Dehors> }

/// Un document à montrer dans son application, ou dans le gestionnaire de fichiers.
pub struct Dehors { pub chemin: PathBuf, pub page: Option<u32>, pub dossier: bool }

impl Moteur {
    pub fn demarre(base: PathBuf, envoie: impl Fn(Nouvelle) + Send + Clone + 'static) -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        let (dehors, sortants) = std::sync::mpsc::channel::<Dehors>();
        let (calques, voulus) = std::sync::mpsc::channel::<(i64, u32)>();
        let m = Self { recherche: Boite::new(), ouvre: Boite::new(), carnet: tx, calques, noms: Boite::new(), dehors };
        let (b, e, d) = (m.noms.clone(), envoie.clone(), base.clone());
        fil("noms", move || {
            let mut noms = Noms::default();
            loop {
                let mots = b.attend();
                let v = noms.cherche(&d, &mots);
                if !b.perimee() { e(Nouvelle::Ailleurs(mots, v)); }
            }
        });
        let e = envoie.clone();
        fil("dehors", move || for x in sortants {
            // Demander au bureau quel lecteur ouvre ce type prend un instant : pas dans la fenêtre.
            let c = if x.dossier { open::reveal(&x.chemin) } else { open::command(&x.chemin, x.page, None) };
            if sans_ecran() {
                let c = c.iter().map(|m| m.to_string_lossy()).collect::<Vec<_>>().join(" ");
                eprintln!("fouine-app: {c}");
                e(Nouvelle::Erreur(c));
                continue
            }
            match open::launch(&c) {
                // Ramassé quand il finit, sans retenir la suite.
                Ok(mut p) => fil("lecteur", move || { let _ = p.wait(); }),
                Err(x) => e(Nouvelle::Erreur(format!("Impossible d’ouvrir : {x}"))),
            }
        });
        let (e, d) = (envoie.clone(), base.clone());
        fil("calques", move || {
            let mut store = None;
            for (doc, page) in voulus {
                // Sans calque, la page se lit quand même : rien à dire.
                if let Ok(Some(lignes)) = lecteur(&mut store, &d).and_then(|s| s.ocr_layout(doc, page)) { e(Nouvelle::Calque { doc, page, lignes }); }
            }
        });
        let (b, e, d) = (m.recherche.clone(), envoie.clone(), base.clone());
        fil("recherche", move || {
            let mut store = None;
            loop {
                let (texte, filtres, suite) = b.attend();
                let r = lecteur(&mut store, &d).and_then(|s| cherche(s, &texte, &filtres, &|| b.perimee()));
                match r { Ok(Some(r)) => e(Nouvelle::Reponse(Reponse { suite, ..r })), Ok(None) => {}, Err(x) => e(Nouvelle::Reponse(Reponse { erreur: Some(dit(&x)), suite, ..Default::default() })) }
            }
        });
        let (b, e, d) = (m.ouvre.clone(), envoie.clone(), base.clone());
        fil("document", move || {
            let mut store = None;
            loop {
                let o = b.attend();
                match lecteur(&mut store, &d).and_then(|s| document(s, &o)) { Ok((doc, page)) => e(Nouvelle::Doc(Box::new(doc), page)), Err(x) => e(Nouvelle::Erreur(dit(&x))) }
            }
        });
        fil("carnet", move || for c in rx {
            // Avant le premier dossier choisi, il n'y a rien à lire ni à créer.
            if !base.exists() { continue }
            let r = (|| {
                let s = match c {
                    Carnet::Relis => Store::open_read_only(&base)?,
                    Carnet::Garde { doc, page, texte } => { let s = Store::open(&base)?; s.keep_passage(doc, page, &texte, None)?; s }
                    Carnet::Retire(id) => { let s = Store::open(&base)?; s.remove_passage(id)?; s }
                };
                s.passages(None)
            })();
            match r { Ok(p) => envoie(Nouvelle::Carnet(p)), Err(x) => envoie(Nouvelle::Erreur(dit(&x))) }
        });
        m
    }
    pub fn cherche(&self, texte: &str, filtres: &[Filtre], suite: bool) { self.recherche.pose((texte.into(), filtres.to_vec(), suite)); }
    pub fn ouvre(&self, o: Ouvre) { self.ouvre.pose(o); }
    pub fn noms(&self, mots: &str) { self.noms.pose(mots.into()); }
    pub fn dehors(&self, d: Dehors) { let _ = self.dehors.send(d); }
    pub fn calque(&self, doc: i64, page: u32) { let _ = self.calques.send((doc, page)); }
    pub fn carnet(&self, c: Carnet) { let _ = self.carnet.send(c); }
}

/// Une capture sans écran ne doit rien ouvrir sur le bureau : elle dit ce qui le serait.
fn sans_ecran() -> bool { std::env::args().any(|a| matches!(a.as_str(), "--snap" | "--tree" | "--script" | "--video")) }

/// Au plus autant de noms d'ailleurs.
const AILLEURS: usize = 6;

/// Les noms de la machine : par le démon, sinon dans le fichier que `fouine names --update` ou un
/// démon arrêté a laissé. Ni l'un ni l'autre : rien.
#[derive(Default)]
struct Noms { store: Option<Store>, lus: Option<(Names, std::time::SystemTime)> }
impl Noms {
    fn cherche(&mut self, base: &std::path::Path, mots: &str) -> Vec<Ailleurs> {
        if mots.trim().chars().count() < 3 { return vec![] }
        let demande = Request::Search { query: mots.into(), limit: 1, offset: 0, names: AILLEURS };
        let reponse = match Client::connect(base).and_then(|mut c| c.ask::<Value>(&demande).ok()) { Some(v) => v, None => self.ici(base, mots).unwrap_or_default() };
        reponse["files"].as_array().into_iter().flatten().filter(|f| f["approximate"] != true).filter_map(|f| Some(Ailleurs {
            chemin: f["path"].as_str()?.into(), nom: f["name"].as_str()?.into(), est_dossier: f["is_dir"] == true,
            dossier: fouine_crawl::policy::display(std::path::Path::new(f["folder"].as_str()?)),
        })).collect()
    }
    fn ici(&mut self, base: &std::path::Path, mots: &str) -> Option<Value> {
        let fichier = path_for(base);
        let date = std::fs::metadata(&fichier).ok()?.modified().ok()?;
        if self.lus.as_ref().is_none_or(|l| l.1 != date) { self.lus = Some((Names::open(&fichier)?, date)); }
        let n = &self.lus.as_ref()?.0;
        Some(answer(n, &n.elsewhere(lecteur(&mut self.store, base).ok()?, mots, AILLEURS), Default::default()))
    }
}

fn fil(nom: &str, f: impl FnOnce() + Send + 'static) { std::thread::Builder::new().name(nom.into()).spawn(f).expect("fil"); }
fn lecteur<'a>(store: &'a mut Option<Store>, base: &std::path::Path) -> fouine_core::Result<&'a Store> {
    if store.is_none() { *store = Some(Store::open_read_only(base)?); }
    Ok(store.as_ref().unwrap())
}
fn dit(e: &FouineError) -> String { e.to_string() }

pub fn titre(rel: &str) -> String {
    let nom = rel.rsplit('/').next().unwrap_or(rel);
    nom.rsplit_once('.').filter(|(a, e)| !a.is_empty() && e.len() <= 5).map_or(nom, |x| x.0).replace('_', " ")
}

fn requete(texte: &str, filtres: &[Filtre]) -> fouine_core::Result<SearchQuery> {
    let mut q = fouine_core::query(texte).map_err(|e| FouineError::Usage(e.to_string()))?;
    (q.limit, q.snippet_words) = (120, 30);
    q.snippet_markers = ("\u{1}".into(), "\u{2}".into());
    for (g, v) in filtres {
        match g {
            Genre::Type => q.exts.push(v.clone()),
            Genre::Dossier => q.folders.push(v.clone()),
            Genre::Langue => q.langs.push(v.clone()),
            Genre::Depuis => q.modified_after = DEPUIS.iter().find(|d| d.0 == v).map(|d| maintenant() - d.1 * 86400.),
        }
    }
    Ok(q)
}
fn maintenant() -> f64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0., |d| d.as_secs_f64()) }

/// `None` : une frappe plus récente attend, celle-ci ne sert plus.
fn cherche(s: &Store, texte: &str, filtres: &[Filtre], perimee: &dyn Fn() -> bool) -> fouine_core::Result<Option<Reponse>> {
    if texte.trim().is_empty() { return recents(s, filtres).map(Some) }
    let q = requete(texte, filtres)?;
    let mut r = s.search(&q)?;
    if perimee() { return Ok(None) }
    let q = r.widened.take().map_or(q, |w| *w);
    let copies = s.fold_copies(&mut r.hits)?;
    let mut meilleures = HashMap::new();
    for h in &r.hits { meilleures.entry(h.doc_id).or_insert(h); }
    let cles: Vec<(i64, u32)> = meilleures.values().map(|h| (h.doc_id, h.page)).collect();
    let (chapitres, etiquettes) = (s.chapter_titles(&cles)?, s.page_labels(&cles)?);
    let comptes = s.matched_page_counts(&q)?;
    let mut chemins = HashMap::new();
    for id in copies.values().flatten() { if let Some(d) = s.doc_row(*id)? { chemins.insert(*id, format!("/{}", d.record.rel_path)); } }
    let groupes = grouping::group(&r.hits).into_iter().map(|g| {
        let h = meilleures[&g.doc_id];
        let cle = (h.doc_id, h.page);
        let ext = g.path.rsplit_once('.').map_or(String::new(), |e| e.1.to_lowercase());
        let temps = h.source == fouine_core::PageSource::Transcript;
        let seconde = if temps { fouine_core::query::place::time_in_snippet(&h.snippet, "\u{1}") } else { None };
        let mut lieu = cite::locator(h.page, etiquettes.get(&cle).map(String::as_str), seconde);
        if let Some(c) = chapitres.get(&cle) { lieu = format!("{c}, {lieu}"); }
        let (extrait, marques) = extrait(&h.snippet, '\u{1}', '\u{2}');
        Groupe { doc: g.doc_id, titre: titre(&g.path), ext, page: h.page, lieu, extrait, marques,
                 pages: comptes.get(&g.doc_id).copied().unwrap_or(g.hits.len() as i64),
                 copies: copies.get(&g.doc_id).into_iter().flatten().filter_map(|c| chemins.remove(c)).collect() }
    }).collect();
    if perimee() { return Ok(None) }
    let facettes = [(Genre::Type, FacetKey::Ext), (Genre::Dossier, FacetKey::Folder), (Genre::Langue, FacetKey::Lang)].into_iter()
        .map(|(g, k)| {
            // Un filtre posé ne doit pas cacher les autres valeurs de son genre.
            let mut q = q.clone();
            match g { Genre::Type => q.exts.clear(), Genre::Dossier => q.folders.clear(), _ => q.langs.clear() }
            Ok((g, s.facets(&q, k)?.into_iter().filter(|f| !f.0.is_empty() && f.0 != "und").take(9).collect()))
        }).collect::<fouine_core::Result<_>>()?;
    Ok(Some(Reponse {
        groupes, noms: std::mem::take(&mut r.name_matches), docs: r.total_docs, pages: r.total_pages, environ: r.totals_approximate,
        elargie: if r.fuzzy_fallback { Some("Rien d’exact : voici les mots proches.") } else if r.quorum { Some("Peu de pages ont tous les mots : suivent celles qui en ont la plupart.") } else { None },
        facettes, ms: r.elapsed_ms, requete: Some(Arc::new(q)), ..Default::default()
    }))
}

fn recents(s: &Store, filtres: &[Filtre]) -> fouine_core::Result<Reponse> {
    let un = |g| filtres.iter().find(|f| f.0 == g).map(|f| f.1.clone());
    let f = DocumentFilter { folder: un(Genre::Dossier), ext: un(Genre::Type), ..Default::default() };
    let groupes = s.list_documents(&f, DocumentOrder::Recent, 60, 0)?.into_iter().map(|d| Groupe {
        doc: d.id, titre: titre(&d.rel_path), page: 1, extrait: String::new(), marques: vec![], pages: 0, copies: vec![],
        lieu: if d.n_pages > 1 { format!("{}, {} pages", d.top_folder, d.n_pages) } else { d.top_folder.clone() }, ext: d.ext,
    }).collect();
    let facettes = vec![(Genre::Type, s.document_extensions(9)?.into_iter().map(|e| (e, 0)).collect()),
                        (Genre::Dossier, s.roots()?.into_iter().filter_map(|r| r.label.into()).map(|l: String| (l, 0)).collect())];
    Ok(Reponse { groupes, facettes, docs: s.stats()?.docs_total, vide: true, ..Default::default() })
}

fn document(s: &Store, o: &Ouvre) -> fouine_core::Result<(Doc, u32)> {
    let d = s.doc_row(o.doc)?.ok_or_else(|| FouineError::Usage("ce document n’est plus dans l’index".into()))?.record;
    let touches = match &o.requete { Some(q) => s.matched_pages(q, o.doc)?, None => vec![] };
    let page = o.page.or_else(|| touches.first().copied()).unwrap_or(1).max(1);
    let mut formes = o.mots.clone();
    if let Some(q) = &o.requete {
        // Quelques centaines de pages suffisent à connaître toutes les formes du mot.
        let mut lues: Vec<u32> = touches.iter().copied().take(300).collect();
        if !lues.contains(&page) { lues.push(page); }
        formes.extend(s.marked_forms(q, o.doc, &lues)?);
    }
    let chemin = Mounts::now().absolute(&d.vol_uuid, &d.rel_path).filter(|p| p.is_file());
    let pdf = matches!(d.ext.as_str(), "pdf" | "ai") && chemin.is_some() && !o.texte;
    let n = (d.n_pages.max(1)) as u32;
    let cles: Vec<(i64, u32)> = (1..=n).map(|p| (o.doc, p)).collect();
    let duree = Place::of(1, &d.ext, None).phrase().is_none() && s.page_meta(&[(o.doc, 1)])?.values().any(|m| m.source == fouine_core::PageSource::Transcript);
    let contenu = if pdf { Contenu::Attente } else {
        let pages = s.page_texts(o.doc, 1, 20_000)?.into_iter().map(|(p, t)| (p, Arc::from(t))).collect();
        let e = d.ext.as_str();
        Contenu::Texte { pages, mise: if CODE.contains(&e) { Mise::Code } else if PARAGRAPHES.contains(&e) { Mise::Paragraphes } else { Mise::Coupee } }
    };
    Ok((Doc {
        id: o.doc, titre: titre(&d.rel_path), chemin, n, chapitres: s.chapters(o.doc)?, touches, formes: Formes::new(formes),
        etiquettes: s.page_labels(&cles)?.into_iter().map(|(k, v)| (k.1, v)).collect(),
        reference: s.references(&[o.doc])?.into_iter().next().unwrap_or_default(), contenu, duree,
    }, page))
}
const CODE: [&str; 34] = ["py", "rs", "c", "h", "cpp", "hpp", "js", "ts", "tsx", "jsx", "java", "kt", "swift", "go", "rb", "sh", "fish", "zsh", "bash", "lua", "r", "jl",
    "json", "toml", "yaml", "yml", "xml", "css", "scss", "sql", "ini", "conf", "csv", "tsv"];
const PARAGRAPHES: [&str; 14] = ["docx", "doc", "odt", "rtf", "epub", "html", "htm", "pptx", "ppt", "odp", "xlsx", "xls", "ods", "ipynb"];

/// Les mots tapés, pour surligner même ce que le moteur n'a pas marqué (titre, faute tolérée).
pub fn mots_tapes(texte: &str) -> Vec<String> { explain::words_of(texte).into_iter().map(|w| w.text).collect() }
