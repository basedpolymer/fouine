//! Ce que l'application sait, et ce que font les gestes.
use crate::dossiers::{self, Avancement, Dossier, Dossiers, Ordre};
use crate::moteur::{Ailleurs, Dehors, Mise, Carnet, Contenu, Doc, Filtre, Genre, Moteur, Nouvelle, Ouvre, Reponse, mots_tapes};
use crate::pdf::{File, Rendu, Texte, calque};
use crate::surligne::Formes;
use crate::theme::{Choix, Theme};
use fouine_core::{Passage, cite};
use rune::{FileDialogOptions, Key, KeyEvent, Pixels, PositionedText, TextEdit, Tx};
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::PathBuf;

pub const ECART: f32 = 18.;
const LARGEUR: f32 = 860.;

#[derive(Clone, Copy, PartialEq)]
pub enum Colonne { Resultats, Carnet }
#[derive(Clone, Copy, PartialEq)]
pub enum Panneau { Filtres, Citer, Reglages }

pub struct Feuille { pub image: Pixels, pub texte: Option<PositionedText>, pub marques: Vec<Range<usize>>,
    /// Haut de chaque octet du texte, en points depuis le haut de la page.
    hauts: Vec<(u32, f32)> }

impl Feuille {
    fn pose(&mut self, (s, boites): Texte, taille: (f32, f32), formes: &Formes) {
        if s.is_empty() { return }
        self.marques = formes.dans(&s);
        self.hauts = s.char_indices().zip(&boites).filter(|(_, b)| b[3] > 0.).map(|((i, _), b)| (i as u32, b[1])).collect();
        self.texte = Some(PositionedText::new(s, boites).view_box(taille.0, taille.1));
    }
}
/// Formats dont les pages sont celles de leur application.
const PAGINES: [&str; 6] = ["pdf", "ai", "djvu", "cbz", "cbr", "cb7"];
/// Le seuil de caractères sous lequel la lecture envoie une page à la reconnaissance.
const SCAN: usize = 100;

pub struct Etat {
    pub moteur: Moteur, pub pdf: File,
    pub saisie: TextEdit, tape: String, pub filtres: Vec<Filtre>, pub reponse: Reponse,
    pub colonne: Colonne, pub panneau: Option<Panneau>, pub copies: HashSet<i64>,
    pub doc: Option<Doc>, pub feuilles: HashMap<u32, Feuille>, tour: u64, demandees: Vec<(u32, u32)>,
    pub page: u32, pub zoom: f32, pub haut: f32, pub zone: [f32; 2], pub echelle: Cell<f32>, vise: Option<(u32, f64)>,
    /// Page dont on attend le texte pour amener son passage à l'écran.
    attendu: Option<u32>,
    /// On n'a pas défilé depuis le dernier saut.
    immobile: bool,
    /// Ce saut visait un passage, pas le haut de la page.
    passage: bool,
    pub passages: Vec<Passage>, pub choisi: String, pub dit: Option<(String, f64)>,
    pub apparence: Choix, pub noctalia: Option<[Theme; 2]>,
    /// PDF qui ne se dessinent pas : leur texte les remplace.
    sans_image: HashSet<i64>,
    /// `None` tant que l'index n'a pas répondu ; vide : premier lancement.
    pub dossiers: Option<Vec<Dossier>>, pub avancement: Option<Avancement>, ecrit: Dossiers, rafraichi: f64,
    pub proposes: Vec<(PathBuf, bool)>, pub demon: bool,
    /// Les fichiers que leur nom fait trouver hors des documents lus, et s'ils sont dépliés.
    pub ailleurs: Vec<Ailleurs>, pub ailleurs_deplie: bool,
    /// Le dossier dont on montre les exclusions, celui qu'on s'apprête à retirer.
    pub deplie: Option<i64>, pub a_retirer: Option<i64>, pub regle: TextEdit,
}

impl Etat {
    pub fn new(moteur: Moteur, pdf: File, ecrit: Dossiers, depart: &str) -> Self {
        moteur.cherche(depart, &[], false);
        moteur.noms(depart);
        moteur.carnet(Carnet::Relis);
        let mut saisie = TextEdit::new(depart);
        saisie.focused = true;
        Self {
            moteur, pdf, saisie, tape: depart.into(), filtres: vec![], reponse: Reponse::default(), colonne: Colonne::Resultats, panneau: None,
            copies: HashSet::new(), doc: None, feuilles: HashMap::new(), tour: 0, demandees: vec![], page: 1, zoom: 1., haut: 0., zone: [800., 700.],
            echelle: Cell::new(1.), vise: None, attendu: None, immobile: true, passage: true, passages: vec![], choisi: String::new(), dit: None, apparence: Choix::lu(), noctalia: crate::theme::noctalia(),
            demon: false, ailleurs: vec![], ailleurs_deplie: false, sans_image: HashSet::new(), dossiers: None, avancement: None, ecrit, rafraichi: 0., proposes: dossiers::proposes(), deplie: None, a_retirer: None, regle: TextEdit::new(""),
        }
    }

    // La recherche

    pub fn relance(&mut self) {
        self.tape = self.saisie.text.to_string();
        self.colonne = Colonne::Resultats;
        self.moteur.cherche(&self.tape, &self.filtres, false);
        // Les filtres ne disent rien d'un fichier qui n'a pas été lu.
        self.moteur.noms(if self.filtres.is_empty() { &self.tape } else { "" });
    }
    pub fn saisie_changee(&mut self) { if *self.saisie.text != *self.tape { self.relance(); } }
    pub fn remplace(&mut self, texte: &str) { self.saisie = TextEdit::new(texte); self.saisie.focused = true; self.relance(); }
    pub fn filtre(&mut self, f: Filtre, tx: &mut Tx) {
        let etait = self.filtres.contains(&f);
        self.filtres.retain(|x| x.0 != f.0);
        if !etait { self.filtres.push(f); }
        self.panneau = None;
        self.relance();
        // La frappe continue là où elle en était.
        self.saisie.focused = true;
        tx.focus("q", false);
    }
    pub fn sans_filtre(&mut self, g: Genre, tx: &mut Tx) {
        self.filtres.retain(|x| x.0 != g);
        self.relance();
        self.saisie.focused = true;
        tx.focus("q", false);
    }

    pub fn recoit(&mut self, n: Nouvelle, tx: &mut Tx) {
        tx.instant();
        match n {
            Nouvelle::Reponse(r) if r.suite => {
                // Une erreur passagère ne remplace pas une liste qu'on lit.
                if r.erreur.is_none() { self.reponse = r; }
                // Ouvert avant d'être lu : son texte est peut-être arrivé.
                if let Some(Doc { id, contenu: Contenu::Texte { pages, .. }, .. }) = &self.doc && pages.is_empty() { self.ouvre(*id, None); }
                if self.doc.is_none() && let Some(g) = self.reponse.groupes.first() { let id = g.doc; self.montre(id); }
            }
            Nouvelle::Reponse(r) => {
                self.reponse = r;
                tx.scroll_to_instant("liste", 0., 0.);
                let garde = self.reponse.erreur.is_some() || self.reponse.vide && self.doc.is_some();
                if !garde && let Some(g) = self.reponse.groupes.first() { let id = g.doc; self.montre(id); }
            }
            Nouvelle::Doc(d, page) => self.pose_doc(*d, page, tx),
            Nouvelle::Carnet(p) => self.passages = p,
            Nouvelle::Erreur(e) => self.dire(e, tx),
            Nouvelle::Calque { doc, page, lignes } => {
                let Some(Doc { id, contenu: Contenu::Pdf { tailles }, formes, .. }) = &self.doc else { return };
                let (Some(f), Some(t)) = (self.feuilles.get_mut(&page).filter(|_| *id == doc), tailles.get(page as usize - 1)) else { return };
                f.pose(calque(&lignes, *t), *t, formes);
                // Le saut attendait ce texte, celui du PDF étant vide.
                if self.page == page && self.vise.is_some_and(|v| v.0 == page && tx.clock() - v.1 < 3.) && self.immobile && self.passage { self.montre_passage(page, tx); }
            }
            Nouvelle::Dossiers(d) => {
                let premiers = self.accueil() && !d.is_empty();
                self.dossiers = Some(d);
                if premiers { self.saisie.focused = true; tx.focus("q", false); self.relance(); }
            }
            Nouvelle::Demon(oui) => self.demon = oui,
            Nouvelle::Grandi => self.moteur.cherche(&self.tape, &self.filtres, true),
            Nouvelle::Ailleurs(mots, v) => if mots == self.tape || v.is_empty() { self.ailleurs = v },
            Nouvelle::Avancement(a) => {
                let fini = a.is_none() && self.avancement.is_some();
                self.avancement = a;
                // Ce qui vient d'être lu se cherche tout de suite, sans relancer à chaque document.
                let delai = if self.reponse.groupes.is_empty() { 0.4 } else { 2. };
                if fini || tx.clock() - self.rafraichi > delai {
                    self.rafraichi = tx.clock();
                    self.moteur.cherche(&self.tape, &self.filtres, true);
                }
            }
        }
    }

    pub fn montre(&mut self, doc: i64) {
        let page = self.reponse.groupes.iter().find(|g| g.doc == doc).map(|g| g.page);
        self.ouvre(doc, page);
    }
    pub fn ouvre(&self, doc: i64, page: Option<u32>) {
        self.moteur.ouvre(Ouvre { doc, page, requete: self.reponse.requete.clone(), mots: mots_tapes(&self.tape), texte: self.sans_image.contains(&doc) });
    }
    /// Le document voisin dans la liste.
    pub fn voisin(&mut self, pas: isize, tx: &mut Tx) {
        let g = &self.reponse.groupes;
        let ici = self.doc.as_ref().and_then(|d| g.iter().position(|x| x.doc == d.id));
        let n = ici.map_or(0, |i| i.saturating_add_signed(pas).min(g.len().saturating_sub(1)));
        if let Some(x) = g.get(n) { let id = x.doc; tx.scroll_into_view(format!("g{id}")); self.montre(id); }
    }

    // Les noms d'ailleurs

    /// Rien dans les pages : les noms se montrent d'eux-mêmes.
    pub fn rien_trouve(&self) -> bool { self.reponse.requete.is_some() && self.reponse.groupes.is_empty() && self.reponse.noms.is_empty() }
    pub fn ouvre_ailleurs(&self, i: usize, dossier: bool) {
        if let Some(a) = self.ailleurs.get(i) { self.moteur.dehors(Dehors { chemin: a.chemin.clone(), page: None, dossier }); }
    }

    // Les dossiers

    pub fn accueil(&self) -> bool { self.dossiers.as_ref().is_some_and(Vec::is_empty) }
    pub fn ordonne(&mut self, o: Ordre) { self.ecrit.ordonne(o); }
    pub fn commence(&mut self, tx: &mut Tx) {
        let v: Vec<PathBuf> = self.proposes.iter().filter(|p| p.1).map(|p| p.0.clone()).collect();
        if v.is_empty() { return self.dire("Coche au moins un dossier.".into(), tx) }
        self.ordonne(Ordre::Ajoute(v));
    }
    /// Le sélecteur du bureau. Au premier lancement il coche, ensuite il ajoute.
    pub fn choisit_dossier(&mut self, tx: &mut Tx) {
        let o = FileDialogOptions { title: "Dossiers à lire".into(), confirm_label: Some("Choisir".into()), ..Default::default() };
        tx.open_folders(o, |s: &mut Self, r, tx| match r {
            Ok(Some(v)) => {
                let mut bons = vec![];
                for p in v { match dossiers::permis(&p) { Ok(p) => bons.push(p), Err(e) => s.dire(e, tx) } }
                if bons.is_empty() { return }
                if !s.accueil() { return s.ordonne(Ordre::Ajoute(bons)) }
                for p in bons {
                    match s.proposes.iter_mut().find(|x| x.0 == p) { Some(x) => x.1 = true, None => s.proposes.insert(0, (p, true)) }
                }
            }
            Ok(None) => {}
            Err(e) => s.dire(format!("Le sélecteur de dossiers ne s’ouvre pas : {e}"), tx),
        });
    }
    pub fn exclut(&mut self, tx: &mut Tx) {
        let (Some(id), r) = (self.deplie, self.regle.text.trim().to_owned()) else { return };
        if r.is_empty() { return }
        if let Err(e) = fouine_crawl::StoredRules::canonical(&r) {
            let _ = e;
            return self.dire(format!("« {r} » ne désigne ni un dossier, ni un fichier, ni une terminaison."), tx)
        }
        self.ordonne(Ordre::Exclus(id, r));
        self.regle = TextEdit::new("");
        self.regle.focused = true;
    }
    pub fn habille(&mut self, c: Choix, tx: &mut Tx) {
        self.apparence = c;
        if let Err(e) = c.garde() { self.dire(format!("Choix non enregistré : {e}"), tx); }
    }

    // Le document

    fn pose_doc(&mut self, d: Doc, page: u32, tx: &mut Tx) {
        let meme = self.doc.as_ref().is_some_and(|a| a.id == d.id && matches!(a.contenu, Contenu::Pdf { .. }) && matches!(d.contenu, Contenu::Attente));
        self.panneau = self.panneau.filter(|p| *p != Panneau::Citer);
        self.choisi.clear();
        if meme {
            // Une nouvelle requête sur le document déjà ouvert : seuls les mots changent.
            let Some(Doc { contenu, .. }) = self.doc.take() else { return };
            for f in self.feuilles.values_mut() { if let Some(t) = &f.texte { f.marques = d.formes.dans(t.text()); } }
            self.doc = Some(Doc { contenu, ..d });
        } else {
            self.tour += 1;
            self.feuilles.clear();
            self.demandees.clear();
            match (&d.contenu, &d.chemin) { (Contenu::Attente, Some(c)) => self.pdf.ouvre(c.clone(), self.tour), _ => self.pdf.ferme(self.tour) }
            self.doc = Some(d);
            self.haut = 0.;
        }
        self.va(page, tx);
    }

    pub fn dessin(&mut self, r: Rendu, tx: &mut Tx) {
        tx.instant();
        match r {
            Rendu::Ouvert { tour, tailles } if tour == self.tour => {
                let Some(d) = &mut self.doc else { return };
                d.n = tailles.len() as u32;
                d.contenu = Contenu::Pdf { tailles };
                self.va(self.page, tx);
            }
            Rendu::Page { tour, page, largeur, hauteur, rgba, texte } if tour == self.tour => {
                let Some(Doc { contenu: Contenu::Pdf { tailles }, formes, .. }) = &self.doc else { return };
                let f = self.feuilles.entry(page).or_insert_with(|| Feuille { image: Pixels::new(), texte: None, marques: vec![], hauts: vec![] });
                f.image.set(largeur, hauteur, rgba);
                if let Some(t) = texte {
                    // Presque rien d'écrit : c'est sans doute un scan, dont l'index garde les lignes.
                    if t.0.trim().chars().count() < SCAN && let Some(d) = &self.doc { self.moteur.calque(d.id, page); }
                    f.pose(t, tailles[page as usize - 1], formes);
                }
                if self.attendu == Some(page) { self.montre_passage(page, tx); }
            }
            Rendu::Echec { tour, motif } if tour == self.tour => {
                // Le fichier ne se dessine pas : son texte est dans l'index.
                let Some(id) = self.doc.as_ref().map(|d| d.id) else { return };
                self.sans_image.insert(id);
                self.ouvre(id, Some(self.page));
                self.dire(if motif.contains("PDFium is missing") { "La bibliothèque PDFium manque : les PDF s’affichent en texte seul." } else { "Ce PDF ne se dessine pas : voici son texte." }.into(), tx);
            }
            _ => {}
        }
    }

    pub fn largeur(&self) -> f32 { ((self.zone[0] - 48.).clamp(240., LARGEUR) * self.zoom).round() }
    pub fn taille(&self, i: usize) -> [f32; 2] {
        let Some(Doc { contenu: Contenu::Pdf { tailles }, .. }) = &self.doc else { return [0.; 2] };
        let l = self.largeur();
        tailles.get(i).map_or([l, l], |t| [l, (l * t.1 / t.0.max(1.)).round()])
    }
    pub fn rang(&self, page: u32) -> usize {
        match self.doc.as_ref().map(|d| &d.contenu) { Some(Contenu::Texte { pages, .. }) => pages.partition_point(|p| p.0 < page).min(pages.len().saturating_sub(1)), _ => page as usize - 1 }
    }

    /// Les pages à l'écran partent au dessin, la page courante d'abord ; les autres rendent leur image.
    pub fn demande(&mut self) -> bool {
        let Some(Doc { contenu: Contenu::Pdf { tailles }, .. }) = &self.doc else { return false };
        let (mut y, mut v, mut ici) = (0., vec![], 1);
        let milieu = self.haut + self.zone[1] * 0.4;
        for i in 0..tailles.len() {
            let [l, h] = self.taille(i);
            if y <= milieu { ici = i as u32 + 1; }
            if y > self.haut + self.zone[1] * 1.6 { break }
            if y + h > self.haut - self.zone[1] * 0.6 { v.push((i as u32 + 1, (l * self.echelle.get()).round() as u32)); }
            y += h + ECART;
        }
        v.sort_by_key(|p| p.0.abs_diff(ici));
        self.feuilles.retain(|p, _| v.iter().any(|(q, _)| q == p));
        if v != self.demandees { self.demandees = v.clone(); self.pdf.pages(v); }
        ici != std::mem::replace(&mut self.page, ici)
    }

    pub fn defile(&mut self, haut: f32, tx: &mut Tx) -> bool {
        // Une liste de pages qui vient d'apparaître s'annonce en haut, parfois après le saut demandé.
        let saut = self.vise.is_some_and(|v| tx.clock() - v.1 < 0.4);
        if haut == 0. && self.haut > 0. && saut && matches!(self.doc.as_ref().map(|d| &d.contenu), Some(Contenu::Pdf { .. })) { tx.scroll_to_instant("defile", 0., self.haut); return false }
        if haut == self.haut { return false }
        self.haut = haut;
        // Le défilement qu'un saut provoque n'est pas un geste.
        if !saut { (self.attendu, self.immobile) = (None, false); }
        self.demande()
    }

    pub fn redimensionne(&mut self, zone: [f32; 2], tx: &mut Tx) {
        if zone == self.zone { return }
        let avant = self.largeur();
        self.zone = zone;
        if avant == self.largeur() { self.demande(); } else { self.saut(self.page, self.passage && self.immobile, tx); }
    }
    pub fn agrandit(&mut self, f: Option<f32>, tx: &mut Tx) {
        self.zoom = f.map_or(1., |f| (self.zoom * f).clamp(0.5, 4.));
        self.saut(self.page, self.passage && self.immobile, tx);
    }

    /// Amène une page en haut, ou son premier passage surligné s'il est plus bas que l'écran.
    pub fn va(&mut self, page: u32, tx: &mut Tx) { self.saut(page, true, tx) }
    /// Le haut de la page, quoi qu'elle contienne : un chapitre, la page suivante.
    pub fn va_en_haut(&mut self, page: u32, tx: &mut Tx) { self.saut(page, false, tx) }
    fn saut(&mut self, page: u32, passage: bool, tx: &mut Tx) {
        self.passage = passage;
        let Some(d) = &self.doc else { return };
        self.page = page.clamp(1, d.n.max(1));
        self.vise = Some((self.page, tx.clock()));
        self.immobile = true;
        match &d.contenu {
            Contenu::Attente => {}
            Contenu::Pdf { .. } => {
                let i = self.page as usize - 1;
                self.haut = (0..i).map(|i| self.taille(i)[1] + ECART).sum();
                tx.scroll_to_instant("defile", 0., self.haut);
                self.demande();
                self.attendu = passage.then_some(self.page);
                if passage { self.montre_passage(self.page, tx); }
            }
            Contenu::Texte { pages, mise } => {
                let i = self.rang(self.page);
                let loin = passage && pages.get(i).is_some_and(|(_, t)| self.hauteur_avant(t, *mise, &d.formes) > self.zone[1] * 0.75);
                if loin { tx.scroll_key_to(format!("p{i}/m{i}"), (self.zone[1] * 0.3).round()) } else { tx.scroll_key_to(format!("p{i}"), 0.) }
            }
        }
    }
    /// Descend jusqu'au premier mot surligné quand le haut de la page ne le montre pas.
    fn montre_passage(&mut self, page: u32, tx: &mut Tx) {
        let Some(f) = self.feuilles.get(&page) else { return };
        let Some(t) = &f.texte else { return };
        self.attendu = None;
        let Some(m) = premiere(t.text(), &f.marques) else { return };
        let Some(points) = f.hauts.iter().find(|(i, _)| *i as usize >= m.start).map(|x| x.1) else { return };
        let Some(Doc { contenu: Contenu::Pdf { tailles }, .. }) = &self.doc else { return };
        let y = points * self.largeur() / tailles[page as usize - 1].0.max(1.);
        if y < self.zone[1] * 0.75 { return }
        self.haut = ((0..page as usize - 1).map(|i| self.taille(i)[1] + ECART).sum::<f32>() + y - self.zone[1] * 0.3).round();
        tx.scroll_to_instant("defile", 0., self.haut);
        self.demande();
    }
    /// Estimation : assez pour savoir si un mot est sous le bas de l'écran.
    fn hauteur_avant(&self, texte: &str, mise: Mise, formes: &Formes) -> f32 {
        let Some(m) = formes.dans(texte).into_iter().next() else { return 0. };
        let (ligne, car) = if mise == Mise::Code { (22., 8.8) } else { (30., 8.6) };
        let par_ligne = (self.largeur() * 0.8 / (car * self.zoom)).max(10.);
        texte[..m.start].split('\n').map(|l| (l.chars().count() as f32 / par_ligne).ceil().max(0.4) * ligne * self.zoom).sum()
    }
    /// Une page de texte passe sous la ligne de lecture.
    pub fn lit(&mut self, page: u32, quand: f64) {
        // Le saut qu'on vient de demander fait foi tant que la mise en page se pose.
        if self.vise.is_some_and(|v| quand - v.1 < 0.25) { return }
        self.page = page;
    }

    pub fn saute(&mut self, pas: isize, tx: &mut Tx) {
        let Some(d) = &self.doc else { return };
        let t = &d.touches;
        if t.is_empty() { return }
        let i = if pas > 0 { let i = t.partition_point(|p| *p <= self.page); if i == t.len() { 0 } else { i } }
                else { t.partition_point(|p| *p < self.page).checked_sub(1).unwrap_or(t.len() - 1) };
        self.va(t[i], tx);
    }

    // Le carnet et les citations

    pub fn garde(&mut self, tx: &mut Tx) {
        let Some(d) = &self.doc else { return };
        let mut texte = self.choisi.split_whitespace().collect::<Vec<_>>().join(" ");
        if texte.is_empty() { texte = self.phrase_touchee().unwrap_or_default(); }
        if texte.is_empty() { return self.dire("Sélectionne d’abord un passage dans la page.".into(), tx) }
        self.moteur.carnet(Carnet::Garde { doc: d.id, page: self.page, texte });
        self.dire("Gardé dans le carnet.".into(), tx);
    }
    /// La phrase du premier mot surligné de la page.
    fn phrase_touchee(&self) -> Option<String> {
        let d = self.doc.as_ref()?;
        let (page, coupee): (&str, bool) = match &d.contenu {
            Contenu::Texte { pages, mise } => (&pages.get(self.rang(self.page))?.1, *mise == Mise::Coupee),
            _ => (self.feuilles.get(&self.page)?.texte.as_ref()?.text(), true),
        };
        phrase(page, premiere(page, &d.formes.dans(page))?, coupee)
    }
    pub fn citation(&self) -> Option<String> {
        let d = self.doc.as_ref()?;
        let r = &d.reference;
        let mut v: Vec<String> = r.author.iter().cloned().collect();
        v.push(r.display_title().to_owned());
        v.extend(r.doc_date.map(|t| fouine_core::query::dates::day(t).chars().take(4).collect()));
        if d.n > 1 { v.push(d.lieu(self.page)); }
        Some(v.join(", ") + ".")
    }
    pub fn bibtex(&self) -> String { self.doc.as_ref().map(|d| cite::bibtex(std::slice::from_ref(&d.reference))).unwrap_or_default() }
    pub fn copie(&mut self, texte: String, dit: &str, tx: &mut Tx) { tx.copy(texte); self.dire(dit.into(), tx); }

    pub fn ouvre_dehors(&mut self, tx: &mut Tx) {
        match self.doc.as_ref().map(|d| d.chemin.clone()) {
            Some(Some(c)) => {
                // Les pages d'un texte sont les nôtres : son application ne les connaît pas.
                let pages = c.extension().and_then(|e| e.to_str()).is_some_and(|e| PAGINES.contains(&e.to_lowercase().as_str()));
                self.moteur.dehors(Dehors { page: pages.then_some(self.page), chemin: c, dossier: false });
            }
            Some(None) => self.dire("Le fichier n’est pas là : son disque est-il branché ?".into(), tx),
            None => {}
        }
    }

    pub fn dire(&mut self, t: String, tx: &mut Tx) { self.dit = Some((t, tx.clock() + 2.5)); tx.wake_at(tx.clock() + 2.55); }
    /// Vrai si quelque chose a changé à l'écran.
    pub fn horloge(&mut self, t: f64) -> bool { if self.dit.as_ref().is_some_and(|d| t >= d.1) { self.dit = None; true } else { false } }

    // Le clavier

    pub fn touche(&mut self, e: &KeyEvent, tx: &mut Tx) -> bool {
        // Accueil et réglages : seules leurs propres touches comptent.
        if self.accueil() || self.panneau == Some(Panneau::Reglages) {
            match (&e.key, e.mods.cmd) {
                (Key::Command('q' | 'w'), _) => tx.quit(),
                (Key::Command(','), _) | (Key::Escape, _) if !self.accueil() => {
                    if self.a_retirer.take().is_none() { self.ferme_reglages(tx); }
                }
                _ => return false,
            }
            return true;
        }
        match (&e.key, e.mods.cmd, e.mods.shift) {
            (Key::Command('d'), ..) => self.garde(tx),
            (Key::Command('b'), ..) => self.colonne = if self.colonne == Colonne::Carnet { Colonne::Resultats } else { Colonne::Carnet },
            (Key::Command('f' | 'l' | 'k'), ..) => { self.saisie.anchor = 0; self.saisie.focused = true; tx.focus("q", false); }
            (Key::Command('i'), ..) => self.bascule(Panneau::Citer),
            (Key::Command(','), ..) => self.bascule(Panneau::Reglages),
            (Key::Command('o'), ..) => self.ouvre_dehors(tx),
            (Key::Command('=' | '+'), ..) => self.agrandit(Some(1.15), tx),
            (Key::Command('-'), ..) => self.agrandit(Some(1. / 1.15), tx),
            (Key::Command('0'), ..) => self.agrandit(None, tx),
            (Key::Command('q' | 'w'), ..) => tx.quit(),
            (Key::Up, false, false) if self.colonne == Colonne::Resultats => self.voisin(-1, tx),
            (Key::Down, false, false) if self.colonne == Colonne::Resultats => self.voisin(1, tx),
            (Key::Enter, false, _) if tx.focused() == Some("q") && self.rien_trouve() && !self.ailleurs.is_empty() => self.ouvre_ailleurs(0, false),
            (Key::Enter, false, s) if tx.focused() == Some("q") => self.saute(if s { -1 } else { 1 }, tx),
            (Key::PageDown, false, _) => self.va_en_haut(self.page + 1, tx),
            (Key::PageUp, false, _) => self.va_en_haut(self.page.saturating_sub(1), tx),
            (Key::Backspace, false, _) if self.saisie.text.is_empty() && !self.filtres.is_empty() => { self.filtres.pop(); self.relance(); }
            (Key::Escape, ..) => if self.panneau.take().is_none() { self.remplace(""); tx.focus("q", false); },
            _ => return false,
        }
        true
    }
    pub fn ferme_reglages(&mut self, tx: &mut Tx) {
        (self.panneau, self.deplie, self.a_retirer) = (None, None, None);
        self.saisie.focused = true;
        tx.focus("q", false);
    }
    pub fn bascule(&mut self, p: Panneau) {
        // La palette a pu changer depuis le lancement.
        if p == Panneau::Reglages { self.noctalia = crate::theme::noctalia(); self.saisie.focused = false; }
        self.panneau = if self.panneau == Some(p) { None } else { Some(p) };
    }
}

/// Où finit l'en-tête courant d'une page imprimée (« 58 CHAPTER 2 »), 0 s'il n'y en a pas.
fn fin_entete(page: &str) -> usize {
    let debut = page.len() - page.trim_start().len();
    let fin = page[debut..].find('\n').map_or(page.len(), |i| debut + i);
    let l = page[debut..fin].trim();
    let chiffre = |m: Option<&str>| m.is_some_and(|m| m.chars().all(|c| c.is_ascii_digit() || "ivxlc".contains(c)));
    let mots = l.split_whitespace().count();
    let majuscules = l.chars().any(char::is_alphabetic) && !l.chars().any(char::is_lowercase);
    if mots > 0 && mots < 14 && (majuscules || chiffre(l.split_whitespace().next()) || chiffre(l.split_whitespace().last())) { fin } else { 0 }
}
/// Le premier mot touché, celui de l'en-tête courant en dernier recours.
fn premiere(page: &str, marques: &[Range<usize>]) -> Option<Range<usize>> {
    let fin = fin_entete(page);
    marques.iter().find(|m| m.start >= fin).or(marques.first()).cloned()
}

/// La phrase qui contient `r`, sur une ligne, 400 caractères au plus. `coupee` : les retours à la
/// ligne tombent au hasard ; sinon chacun finit un paragraphe.
fn phrase(page: &str, r: Range<usize>, coupee: bool) -> Option<String> {
    let entete = fin_entete(page);
    let bord = if coupee && r.start >= entete { entete } else if coupee { 0 } else { page[..r.start].rfind('\n').map_or(0, |i| i + 1) };
    let arret = if coupee { page.len() } else { page[r.end..].find('\n').map_or(page.len(), |i| r.end + i) };
    let (page, r) = (&page[bord..arret], r.start - bord..r.end - bord);
    let fin = |c: char| matches!(c, '.' | '!' | '?' | '…');
    let blanc = |s: &str| s.starts_with(char::is_whitespace);
    let debut = page[..r.start].char_indices().rev().find(|(i, c)| fin(*c) && blanc(&page[i + c.len_utf8()..])).map_or(0, |(i, c)| i + c.len_utf8());
    let bout = page[r.end..].char_indices().find(|(i, c)| fin(*c) && (blanc(&page[r.end + i + c.len_utf8()..]) || r.end + i + c.len_utf8() == page.len()))
        .map_or(page.len(), |(i, c)| r.end + i + c.len_utf8());
    // Un mot coupé en fin de ligne se recolle ; « 2-\ndimensional » garde son trait.
    let mut recolle = String::new();
    for l in page[debut..bout].split_inclusive('\n') {
        let coupe = recolle.trim_end().strip_suffix('-').filter(|a| coupee && a.ends_with(char::is_lowercase) && l.trim_start().starts_with(char::is_lowercase)).map(str::len);
        match coupe { Some(n) => recolle.truncate(n), None if recolle.trim_end().ends_with('-') => recolle.truncate(recolle.trim_end().len()), None => {} }
        recolle.push_str(if recolle.ends_with('-') || coupe.is_some() { l.trim_start() } else { l });
    }
    let s: String = recolle.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(400).collect();
    (!s.is_empty()).then_some(s)
}

#[cfg(test)]
mod tests {
    #[test]
    fn la_phrase_du_mot() {
        let p = "Un début. La valeur 3.14 de la\ndiffusion est connue. La suite";
        let i = p.find("diffusion").unwrap();
        let mots = "Des homo-\ntopies en 2-\ndimension ici.";
        assert_eq!(super::phrase(mots, 0..3, true).unwrap(), "Des homotopies en 2-dimension ici.");
        let livre = "58 CHAPTER 2. DIFFUSION\nsuite de la diffusion. Fin";
        let m = super::premiere(livre, &[14..23, 36..45]).unwrap();
        assert_eq!(super::phrase(livre, m, true).unwrap(), "suite de la diffusion.");
        assert_eq!(super::phrase(p, i..i + 9, true).unwrap(), "La valeur 3.14 de la diffusion est connue.");
        assert_eq!(super::phrase(p, i..i + 9, false).unwrap(), "diffusion est connue.");
    }
}
