//! Les fils qui parlent à l'index. La vue poste une demande ; seule la dernière compte.
use crate::surligne::{Formes, Termes};
use fouine_core::{cite::{self, Reference}, open};
use fouine_daemon::{Client, Request};
use fouine_names::{Names, answer, path_for};
use serde_json::Value;
use crate::resultats::{self, Comptes, Demande, Touche, Tranche};
use fouine_core::query::{explain, place::Place, worth_marking};
use fouine_core::{Chapter, FouineError, OcrLine, Passage, ReadInterrupt, SearchQuery, Store, volumes::Mounts};
use std::sync::OnceLock;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};

pub struct Ailleurs { pub chemin: PathBuf, pub nom: String, pub dossier: String, pub est_dossier: bool }
/// `Dessin` : le document lui-même, page à page ; `Texte` : ce que l'index en garde.
pub enum Contenu { Attente, Dessin { tailles: Vec<(f32, f32)> }, Texte { pages: Vec<(u32, Arc<str>)>, mise: Mise } }
/// Comment les lignes du texte extrait se remettent en page.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Mise { Code, /// Une ligne, un paragraphe.
    Paragraphes, /// Du Markdown, mis en forme.
    Markdown, /// Une parole mise par écrit : des paragraphes qui s'ouvrent sur leur moment.
    Transcription, /// Une feuille de calcul.
    Tableau, /// Une page web, dont on relit la mise en page.
    Toile, /// Lignes coupées à la largeur d'une page.
    Coupee }
pub struct Doc {
    pub id: i64, pub titre: String, pub ext: String, pub chemin: Option<PathBuf>, pub n: u32,
    pub chapitres: Vec<Chapter>, pub touches: Vec<u32>, pub formes: Formes, pub etiquettes: HashMap<u32, String>,
    /// Le volume et le chemin : ce qui reste le même quand l'index est refait.
    pub cle: String,
    /// Ouvert sans dire où : ni page demandée, ni page trouvée.
    pub sans_page: bool,
    pub reference: Reference, pub contenu: Contenu, pub duree: bool, pub tableaux: Vec<crate::tableau::Feuille>,
    /// La mise en page d'une page web.
    pub toile: Option<crate::toile::Toile>,
    /// La première page transcrite : celle des balises, s'il y en a une, la précède.
    pub premiere: u32,
    /// Pourquoi cette page est dans la liste : ailleurs dans le document, la phrase ne vaut plus.
    pub pourquoi: Option<(u32, String)>,
    /// Pas encore lu, ou pourquoi Fouine n'a pas pu le lire.
    pub illisible: Option<String>,
    /// Le dossier du document, tel qu'on l'écrit, et sa date à lui (celle qu'il porte, pas celle du
    /// fichier) : ce que dit l'info-bulle du titre.
    pub dossier: String, pub date: Option<f64>,
    /// Un paquet Anki recopié par Fouine, et Anki installé : de quoi le lancer.
    pub anki: Option<PathBuf>,
    /// Combien de fois la recherche paraît dans chaque page touchée : la carte du livre en montre
    /// la densité. Compté après l'ouverture, pour ne pas la retarder.
    pub densite: Densite,
}
impl Doc {
    pub fn lieu(&self, page: u32) -> String {
        // La page des balises précède la parole : elle n'a pas de moment.
        if self.duree && page < self.premiere { return t!("description").into() }
        if self.duree { return t!("at {time}", time = crate::transcription::moment(crate::transcription::debut(page, self.premiere))) }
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

/// La dernière demande faite à un fil, et si elle est fermée : le fil s'arrête alors.
type Case<T> = (Option<T>, bool);
struct Boite<T>(Arc<(Mutex<Case<T>>, Condvar)>);
impl<T> Clone for Boite<T> { fn clone(&self) -> Self { Self(self.0.clone()) } }
impl<T> Boite<T> {
    fn new() -> Self { Self(Arc::new((Mutex::new((None, false)), Condvar::new()))) }
    fn pose(&self, t: T) { self.pose_puis(t, || {}) }
    /// `f` passe avant que le fil ne puisse prendre `t` ; s'il rend la main sur ce qu'il faisait,
    /// `perimee` le lui dit déjà.
    fn pose_puis(&self, t: T, f: impl FnOnce()) {
        let mut g = self.0.0.lock().unwrap_or_else(|e| e.into_inner());
        g.0 = Some(t);
        f();
        drop(g);
        self.0.1.notify_one();
    }
    fn ferme(&self) { self.0.0.lock().unwrap_or_else(|e| e.into_inner()).1 = true; self.0.1.notify_one(); }
    /// La demande suivante ; `None` une fois fermée.
    fn attend(&self) -> Option<T> {
        let mut g = self.0.0.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if g.1 { return None }
            if let Some(t) = g.0.take() { return Some(t) }
            g = self.0.1.wait(g).unwrap_or_else(|e| e.into_inner());
        }
    }
    fn perimee(&self) -> bool { let g = self.0.0.lock().unwrap_or_else(|e| e.into_inner()); g.1 || g.0.is_some() }
}

pub struct Ouvre { pub doc: i64, pub page: Option<u32>, pub requete: Option<Arc<SearchQuery>>, pub mots: Vec<String>,
    /// La requête telle que tapée, et l'écart d'orthographe de la page trouvée : de quoi dire pourquoi.
    pub tape: String, pub distance: u32,
    /// Son image ne se dessine pas : montrer le texte de l'index.
    pub texte: bool }
pub enum Carnet { Relis, Garde { doc: i64, page: u32, texte: String }, Retire(i64), Note(i64, String), Sujet(i64, String) }
pub enum Nouvelle { Tranche(Tranche), Comptes(Comptes), Doc(Box<Doc>, u32), Carnet(Vec<Passage>), Erreur(String),
    /// Des fichiers trouvés par leur nom, hors des documents lus, pour ces mots.
    Ailleurs(String, Vec<Ailleurs>),
    /// Les lignes reconnues d'une page scannée.
    Calque { doc: i64, page: u32, lignes: Vec<OcrLine> },
    /// Ce que répond `fouine doctor`.
    Diagnostic(String),
    /// Les occurrences par page touchée d'un document ouvert.
    Densite { doc: i64, comptes: Densite },
    /// Un dessin d'une page web, rempli à la finesse demandée ; rien s'il ne se dessine pas.
    Figure { tour: u64, cle: (usize, usize), cote: u32, faite: Option<crate::toile::Fait> },
    /// Toutes les pages d'un document qui répondent à cette requête, pour les déplier dans la liste.
    Pages { doc: i64, faite: Arc<SearchQuery>, pages: Vec<Touche> } }

#[derive(Clone)]
pub struct Moteur { base: PathBuf, diagnostic: std::sync::mpsc::Sender<()>, recherche: Boite<Demande>,
    /// De quoi arrêter la recherche en cours quand une autre la dépasse.
    arret: Arc<OnceLock<ReadInterrupt>>, vocabulaire: Arc<OnceLock<Vec<(String, usize)>>>, ouvre: Boite<Ouvre>, carnet: std::sync::mpsc::Sender<Carnet>, calques: std::sync::mpsc::Sender<(i64, u32)>, noms: Boite<String>, pages: Boite<(i64, Arc<SearchQuery>, Termes)>,
    dehors: std::sync::mpsc::Sender<Dehors>, figures: std::sync::mpsc::Sender<Figure> }

/// Un dessin à remplir, et le tour du document où il se trouve.
pub struct Figure { pub tour: u64, pub cle: (usize, usize), pub source: crate::toile::Source, pub cote: u32 }

/// Un document à montrer dans son application, ou dans le gestionnaire de fichiers.
pub struct Dehors { pub chemin: PathBuf, pub page: Option<u32>, pub dossier: bool,
    /// `chemin` est un programme à lancer, pas un document.
    pub programme: bool,
    /// Le moment d'un enregistrement où ouvrir le lecteur.
    pub temps: Option<u32> }

impl Moteur {
    /// Tout ce que la fenêtre principale demande : chercher, et lire.
    pub fn demarre(base: PathBuf, envoie: impl Fn(Nouvelle) + Send + Clone + 'static) -> Self {
        let mut m = Self::lit(base.clone(), envoie.clone());
        let (diagnostic, demandes) = std::sync::mpsc::channel::<()>();
        m.diagnostic = diagnostic;
        let e = envoie.clone();
        fil("diagnostic", move || for () in demandes {
            // L'outil en ligne de commande est installé à côté de l'application.
            let fouine = std::env::current_exe().ok().map(|p| p.with_file_name("fouine")).filter(|p| p.exists()).unwrap_or_else(|| "fouine".into());
            let dit = match std::process::Command::new(fouine).arg("doctor").stdin(std::process::Stdio::null()).output() {
                Ok(o) => format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)).trim_end().to_owned(),
                Err(x) => t!("The diagnostic tool is not available: {error}", error = x),
            };
            e(Nouvelle::Diagnostic(dit));
        });
        let (b, e, d) = (m.noms.clone(), envoie.clone(), base.clone());
        fil("noms", move || {
            let mut noms = Noms::default();
            while let Some(mots) = b.attend() {
                let v = noms.cherche(&d, &mots);
                if !b.perimee() { e(Nouvelle::Ailleurs(mots, v)); }
            }
        });
        let (b, e, d, arret) = (m.recherche.clone(), envoie.clone(), base.clone(), m.arret.clone());
        // Le vocabulaire attend la première réponse : au lancement, il lui prendrait le disque.
        let (premiere, attendue) = std::sync::mpsc::channel::<()>();
        fil("recherche", move || {
            let mut store = None;
            while let Some(q) = b.attend() {
                let perimee = || b.perimee();
                // Un index qui ne s'ouvre pas a son écran ; un index pas encore créé n'est pas une panne.
                let panne = store.is_none() && d.exists();
                let ouvert = lecteur(&mut store, &d).map_err(|x| (x, panne));
                rune::marks::mark("fouine.index.ouvert");
                if let Ok(s) = &ouvert { arret.get_or_init(|| s.read_interrupt()); }
                let r = ouvert.and_then(|s| resultats::cherche(s, &q, &perimee).map_err(|x| (x, false)));
                rune::marks::mark("fouine.recherche.fin");
                let _ = premiere.send(());
                match r {
                    Ok(Some(t)) => {
                        let faite = t.requete.clone().filter(|_| q.depart == 0 && !t.vide);
                        // La première tranche est courte pour paraître vite ; la suite part aussitôt,
                        // avant les filtres.
                        let reste = (q.depart == 0 && q.limite == resultats::PREMIERE && t.bruts == q.limite)
                            .then(|| Demande { depart: t.bruts, limite: resultats::TRANCHE - t.bruts, ..q.clone() });
                        e(Nouvelle::Tranche(t));
                        if let Some(r) = reste && !perimee() {
                            match lecteur(&mut store, &d).and_then(|s| resultats::cherche(s, &r, &perimee)) {
                                Ok(Some(t)) => e(Nouvelle::Tranche(t)),
                                Err(x) if !perimee() => e(Nouvelle::Tranche(Tranche { erreur: Some(dit(&x)), generation: r.generation, depart: r.depart, ..Default::default() })),
                                _ => {}
                            }
                        }
                        // Les valeurs des filtres coûtent plusieurs requêtes : après les pages, jamais avant.
                        if let Some(f) = faite && let Ok(Some(c)) = lecteur(&mut store, &d).and_then(|s| resultats::comptes(s, &q, &f, &perimee)) { e(Nouvelle::Comptes(c)); }
                    }
                    Ok(None) => {}
                    // Interrompue : une autre attend déjà.
                    Err(_) if perimee() => {}
                    Err((x, panne)) => e(Nouvelle::Tranche(Tranche { erreur: Some(dit(&x)), panne, occupe: fouine_core::store::is_busy(&x), generation: q.generation, depart: q.depart, suite: q.suite, ..Default::default() })),
                }
            }
        });
        let (v, d) = (m.vocabulaire.clone(), base.clone());
        // Les mots de l'index, une fois : quelques secondes sur un gros index, puis tout en mémoire.
        fil("vocabulaire", move || {
            let _ = attendue.recv_timeout(std::time::Duration::from_secs(2));
            let mots = Store::open_read_only(&d).and_then(|s| s.top_vocabulary(60_000, 3)).unwrap_or_default();
            let mut rangs: Vec<(String, usize)> = mots.into_iter().enumerate().map(|(i, m)| (m, i)).collect();
            rangs.sort();
            let _ = v.set(rangs);
        });
        let (b, e, d) = (m.pages.clone(), envoie.clone(), base.clone());
        fil("pages", move || {
            let mut store = None;
            while let Some((doc, faite, termes)) = b.attend() {
                match lecteur(&mut store, &d).and_then(|s| resultats::pages(s, &faite, &termes, doc)) {
                    Ok(pages) => if !b.perimee() { e(Nouvelle::Pages { doc, faite, pages }) },
                    // La liste garde sa ligne : le document se lit quand même.
                    Err(x) => e(Nouvelle::Erreur(dit(&x))),
                }
            }
        });
        m
    }
    /// De quoi lire un document du même index, sans chercher : une seconde fenêtre n'a besoin que de cela.
    pub fn a_cote(&self, envoie: impl Fn(Nouvelle) + Send + Clone + 'static) -> Self { Self::lit(self.base.clone(), envoie) }
    fn lit(base: PathBuf, envoie: impl Fn(Nouvelle) + Send + Clone + 'static) -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        let (dehors, sortants) = std::sync::mpsc::channel::<Dehors>();
        let (figures, dessins) = std::sync::mpsc::channel::<Figure>();
        let (calques, voulus) = std::sync::mpsc::channel::<(i64, u32)>();
        let m = Self { base: base.clone(), diagnostic: std::sync::mpsc::channel().0, recherche: Boite::new(), arret: Arc::default(), vocabulaire: Arc::default(), ouvre: Boite::new(), carnet: tx, calques, noms: Boite::new(), pages: Boite::new(), dehors, figures };
        let e = envoie.clone();
        fil("dehors", move || for x in sortants {
            // Demander au bureau quel lecteur ouvre ce type prend un instant : pas dans la fenêtre.
            let c = if x.programme { if cfg!(target_os = "macos") { vec!["/usr/bin/open".into(), x.chemin.into_os_string()] } else { vec![x.chemin.into_os_string()] } } else if x.dossier { open::reveal(&x.chemin) } else { open::command(&x.chemin, x.page, x.temps) };
            if sans_ecran() {
                let c = c.iter().map(|m| m.to_string_lossy()).collect::<Vec<_>>().join(" ");
                eprintln!("fouine-app: {c}");
                e(Nouvelle::Erreur(c));
                continue
            }
            match open::launch(&c) {
                // Ramassé quand il finit, sans retenir la suite.
                Ok(mut p) => fil("lecteur", move || { let _ = p.wait(); }),
                Err(x) => e(Nouvelle::Erreur(t!("It does not open: {error}", error = x))),
            }
        });
        let e = envoie.clone();
        fil("figures", move || for f in dessins {
            let faite = f.source.remplit(f.cote);
            e(Nouvelle::Figure { tour: f.tour, cle: f.cle, cote: f.cote, faite });
        });
        let (e, d) = (envoie.clone(), base.clone());
        fil("calques", move || {
            let mut store = None;
            for (doc, page) in voulus {
                // Sans calque, la page se lit quand même : rien à dire.
                if let Ok(Some(lignes)) = lecteur(&mut store, &d).and_then(|s| s.ocr_layout(doc, page)) { e(Nouvelle::Calque { doc, page, lignes }); }
            }
        });
        let (b, e, d) = (m.ouvre.clone(), envoie.clone(), base.clone());
        fil("document", move || {
            let mut store = None;
            while let Some(o) = b.attend() {
                match lecteur(&mut store, &d).and_then(|s| document(s, &o)) {
                    Ok((doc, page)) => {
                        let (id, touches, formes, toile) = (doc.id, doc.touches.clone(), doc.formes.clone(), doc.toile.is_some());
                        e(Nouvelle::Doc(Box::new(doc), page));
                        // Un autre document demandé entre-temps : son compte ne servirait à rien.
                        if !b.perimee() && let Ok(comptes) = lecteur(&mut store, &d).and_then(|s| densite(s, id, &touches, &formes, toile)) { e(Nouvelle::Densite { doc: id, comptes }); }
                    }
                    Err(x) => e(Nouvelle::Erreur(dit(&x))),
                }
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
                    Carnet::Note(id, n) => { let s = Store::open(&base)?; s.set_passage_note(id, Some(&n))?; s }
                    Carnet::Sujet(id, t) => { let s = Store::open(&base)?; s.set_passage_topic(id, Some(&t))?; s }
                };
                s.passages(None)
            })();
            match r { Ok(p) => envoie(Nouvelle::Carnet(p)), Err(x) => envoie(Nouvelle::Erreur(dit(&x))) }
        });
        m
    }
    /// Une demande nouvelle arrête celle qui tourne : sur un mot présent presque partout, une
    /// recherche dépassée par la frappe prendrait des centaines de ms à la suivante.
    pub fn cherche(&self, d: Demande) {
        self.recherche.pose_puis(d, || if let Some(a) = self.arret.get() { a.interrupt() });
    }
    /// Les mots de l'index qui commencent comme `debut`, les plus fréquents d'abord.
    pub fn suggestions(&self, debut: &str) -> Vec<String> {
        let debut = fouine_core::text::fold(debut);
        let Some(v) = self.vocabulaire.get().filter(|_| debut.chars().count() >= 2) else { return vec![] };
        let i = v.partition_point(|m| m.0 < debut);
        let mut trouves: Vec<&(String, usize)> = v[i..].iter().take_while(|m| m.0.starts_with(&debut)).filter(|m| m.0 != debut).take(400).collect();
        trouves.sort_by_key(|m| m.1);
        trouves.into_iter().take(8).map(|m| m.0.clone()).collect()
    }
    /// La fenêtre se ferme : ses fils finissent, les autres avec l'état qui tenait leur canal.
    pub fn finit(&self) { self.recherche.ferme(); self.noms.ferme(); self.pages.ferme(); self.ouvre.ferme(); }
    pub fn ouvre(&self, o: Ouvre) { self.ouvre.pose(o); }
    pub fn pages(&self, doc: i64, faite: Arc<SearchQuery>, termes: Termes) { self.pages.pose((doc, faite, termes)); }
    pub fn noms(&self, mots: &str) { self.noms.pose(mots.into()); }
    pub fn dehors(&self, d: Dehors) { let _ = self.dehors.send(d); }
    pub fn diagnostic(&self) { let _ = self.diagnostic.send(()); }
    pub fn calque(&self, doc: i64, page: u32) { let _ = self.calques.send((doc, page)); }
    pub fn figure(&self, f: Figure) { let _ = self.figures.send(f); }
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

fn document(s: &Store, o: &Ouvre) -> fouine_core::Result<(Doc, u32)> {
    let d = s.doc_row(o.doc)?.ok_or_else(|| FouineError::Usage(t!("This document is no longer in the index.").into()))?.record;
    let touches = match &o.requete { Some(q) => s.matched_pages(q, o.doc)?, None => vec![] };
    let page = o.page.or_else(|| touches.first().copied()).unwrap_or(1).max(1);
    let mut formes = worth_marking(o.mots.clone(), o.mots.last());
    if let Some(q) = &o.requete {
        // Quelques centaines de pages suffisent à connaître toutes les formes du mot.
        let mut lues: Vec<u32> = touches.iter().copied().take(300).collect();
        if !lues.contains(&page) { lues.push(page); }
        formes.extend(s.marked_forms(q, o.doc, &lues)?);
    }
    let chemin = Mounts::now().absolute(&d.vol_uuid, &d.rel_path).filter(|p| p.is_file());
    let dessine = crate::dessin::dessinable(&d.ext) && chemin.is_some() && !o.texte;
    let n = (d.n_pages.max(1)) as u32;
    let cles: Vec<(i64, u32)> = (1..=n).map(|p| (o.doc, p)).collect();
    // Les balises d'un enregistrement viennent avant la parole : la première page n'en dit rien.
    let sources = s.page_meta(&cles)?;
    let ecoutees: Vec<u32> = sources.iter().filter(|m| m.1.source == fouine_core::PageSource::Transcript).map(|m| (m.0 % fouine_core::schema::PAGES_PER_DOC) as u32).collect();
    let duree = Place::of(1, &d.ext, None).phrase().is_none() && !ecoutees.is_empty();
    let premiere = ecoutees.iter().copied().min().unwrap_or(1);
    let mut contenu = if dessine { Contenu::Attente } else {
        let pages = s.page_texts(o.doc, 1, 20_000)?.into_iter().map(|(p, t)| (p, Arc::from(t))).collect();
        Contenu::Texte { pages, mise: mise(&d.ext, duree) }
    };
    let mut chapitres = s.chapters(o.doc)?;
    let toile = match &mut contenu { Contenu::Texte { pages, mise: Mise::Toile } => Some(crate::toile::Toile::de(chemin.as_deref(), pages)), _ => None };
    if toile.is_some() { for c in &mut chapitres { c.title = crate::tex::sans_tex(&c.title); } }
    let tableaux = match &contenu {
        // Le texte lu dans une image du classeur n'a pas de colonnes.
        Contenu::Texte { pages, mise: Mise::Tableau } => { let base = o.doc * fouine_core::schema::PAGES_PER_DOC; crate::tableau::Feuille::toutes(pages, &chapitres, |p| sources.get(&(base + i64::from(p))).is_some_and(|m| m.source == fouine_core::PageSource::Ocr)) }
        _ => vec![],
    };
    Ok((Doc {
        cle: format!("{}:{}", d.vol_uuid, d.rel_path), sans_page: o.page.is_none() && touches.is_empty(),
        id: o.doc, titre: titre(&d.rel_path), ext: d.ext.clone(), n, chapitres, tableaux, toile, touches, formes: Formes::new(formes, Termes::new(&o.tape, o.requete.as_deref())),
        etiquettes: s.page_labels(&cles)?.into_iter().map(|(k, v)| (k.1, v)).collect(),
        reference: s.references(&[o.doc])?.into_iter().next().unwrap_or_default(), contenu, duree, premiere, pourquoi: pourquoi(s, o, page, &d.rel_path)?.map(|p| (page, p)),
        illisible: crate::resultats::etat(d.state, d.err.as_deref()), densite: HashMap::new(),
        dossier: d.rel_path.rsplit_once('/').map_or_else(String::new, |x| x.0.to_owned()), date: d.doc_date,
        anki: chemin.as_deref().and_then(|c| crate::systeme::ouvre_anki(c, &fouine_index::sources::directory(), crate::systeme::anki)),
        chemin,
    }, page))
}

/// Combien de fois chaque terme est sur une page : (terme, compte), dans l'ordre tapé.
pub type Parts = Vec<(usize, u32)>;
pub type Densite = HashMap<u32, Parts>;
/// Les mots surlignés de chaque page touchée, comptés comme la page les montre. Une page touchée
/// où aucune forme n'est retrouvée (un titre, une faute tolérée) compte pour un.
fn densite(s: &Store, doc: i64, touches: &[u32], formes: &Formes, toile: bool) -> fouine_core::Result<Densite> {
    let mut comptes: Densite = touches.iter().map(|p| (*p, vec![(0, 1)])).collect();
    let Some(derniere) = touches.last() else { return Ok(comptes) };
    for (p, texte) in s.page_texts(doc, touches[0], (derniere - touches[0] + 1) as usize)? {
        let Some(c) = comptes.get_mut(&p) else { continue };
        let termes: Vec<usize> = if toile { crate::tex::marques(formes, &texte) } else { formes.marques(&texte) }.into_iter().map(|m| m.1).collect();
        if !termes.is_empty() { *c = crate::occurrences::comptes(&termes, None).into_iter().map(|(t, n, _)| (t, n as u32)).collect(); }
    }
    Ok(comptes)
}
/// Sur le texte entier de la page : sur un extrait, l'absence d'un mot ne prouverait rien.
fn pourquoi(s: &Store, o: &Ouvre, page: u32, chemin: &str) -> fouine_core::Result<Option<String>> {
    if o.tape.trim().is_empty() || o.requete.is_none() { return Ok(None) }
    let mots = explain::words_of(&o.tape);
    let Some((_, texte)) = s.page_texts(o.doc, page, 1)?.into_iter().find(|p| p.0 == page) else { return Ok(None) };
    let Some(q) = o.requete.as_deref() else { return Ok(None) };
    Ok(explain::explain_in(q, &mots, &texte, o.distance, explain::Evidence::WholePage, None).and_then(|e| crate::aide::pourquoi(&e.with_name(chemin))))
}

const CODE: [&str; 32] = ["py", "rs", "c", "h", "cpp", "hpp", "js", "ts", "tsx", "jsx", "java", "kt", "swift", "go", "rb", "sh", "fish", "zsh", "bash", "lua", "r", "jl",
    "json", "toml", "yaml", "yml", "xml", "css", "scss", "sql", "ini", "conf"];
/// Comment se met en page un document qui n'est pas dessiné (le Swift : `PreviewRouting`).
fn mise(ext: &str, duree: bool) -> Mise {
    let e = ext.to_lowercase();
    let e = e.as_str();
    if duree { Mise::Transcription } else if MARKDOWN.contains(&e) { Mise::Markdown } else if TABLEAUX.contains(&e) { Mise::Tableau }
    else if CODE.contains(&e) || crate::code::Langage::de(e).is_some() { Mise::Code }
    else if TOILES.contains(&e) { Mise::Toile }
    else if PARAGRAPHES.contains(&e) { Mise::Paragraphes } else { Mise::Coupee }
}
/// Une page web : ses formules sont en TeX dans l'index.
pub fn toile(ext: &str) -> bool { TOILES.contains(&ext.to_lowercase().as_str()) }
pub fn markdown(ext: &str) -> bool { MARKDOWN.contains(&ext.to_lowercase().as_str()) }
const MARKDOWN: [&str; 4] = ["md", "markdown", "mkd", "mdx"];
const TOILES: [&str; 2] = ["html", "htm"];
const PARAGRAPHES: [&str; 9] = ["docx", "doc", "odt", "rtf", "epub", "pptx", "ppt", "odp", "ipynb"];
const TABLEAUX: [&str; 5] = ["xlsx", "xls", "ods", "csv", "tsv"];

/// Les mots tapés, pour surligner même ce que le moteur n'a pas marqué (titre, faute tolérée).
pub fn mots_tapes(texte: &str) -> Vec<String> { explain::words_of(texte).into_iter().map(|w| w.text).collect() }

#[cfg(test)]
mod tests {
    use super::{Mise, mise};

    #[test]
    fn chaque_document_a_sa_mise_en_page() {
        // Les fichiers techniques en chasse fixe, colorés s'ils ont un langage.
        for e in ["swift", "py", "yaml", "tex", "json", "sh", "RS"] { assert!(matches!(mise(e, false), Mise::Code), "{e}"); }
        for e in ["md", "MD", "markdown"] { assert!(matches!(mise(e, false), Mise::Markdown), "{e}"); }
        for e in ["xlsx", "CSV", "ods"] { assert!(matches!(mise(e, false), Mise::Tableau), "{e}"); }
        for e in ["html", "HTM"] { assert!(matches!(mise(e, false), Mise::Toile), "{e}"); }
        for e in ["epub", "docx"] { assert!(matches!(mise(e, false), Mise::Paragraphes), "{e}"); }
        assert!(matches!(mise("txt", false), Mise::Coupee));
        // Une parole mise par écrit, quelle que soit l'extension.
        assert!(matches!(mise("m4a", true), Mise::Transcription));
        assert!(matches!(mise("md", true), Mise::Transcription));
    }
}
