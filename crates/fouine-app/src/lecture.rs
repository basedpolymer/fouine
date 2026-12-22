//! Le document ouvert : ses pages, le défilement, les sauts d'un passage à l'autre, garder et citer.
use crate::etat::{Etat, Panneau};
use crate::moteur::{Carnet, Contenu, Dehors, Doc, Mise};
use crate::dessin::{Rendu, Texte, calque};
use crate::enregistrement::Lecteur;
use crate::occurrences::{Occurrence, ordre_de_lecture, pas, vers};
use crate::surligne::{Formes, Marque};
use crate::memoire::Pages;
use crate::export::lien_seul;
use fouine_core::deeplink::DeepLink;
use fouine_core::{OcrLine, cite};
use rune::{Pixels, PositionedText, Tx};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;

pub const ECART: f32 = 18.;
const LARGEUR: f32 = 860.;

#[derive(Default)]
pub struct Feuille { pub image: Pixels, pub texte: Option<PositionedText>, pub marques: Vec<Marque>,
    /// Les mots surlignés dans l'ordre où on les lit : leur rang dans `marques`, et leur haut.
    pub ordre: Vec<(usize, f32)>,
    /// L'octet où commence chaque caractère visible, et sa boîte en points depuis le haut à gauche.
    boites: Vec<(u32, [f32; 4])> }

impl Feuille {
    fn pose(&mut self, (s, boites): Texte, taille: (f32, f32), formes: &Formes) {
        if s.is_empty() { return }
        self.boites = s.char_indices().zip(&boites).filter(|(_, b)| b[3] > 0.).map(|((i, _), b)| (i as u32, *b)).collect();
        self.texte = Some(PositionedText::new(s, boites).view_box(taille.0, taille.1));
        self.marque(formes);
    }
    fn marque(&mut self, formes: &Formes) {
        self.marques = self.texte.as_ref().map_or_else(Vec::new, |t| formes.marques(t.text()));
        self.ordre = self.occurrences();
    }
    /// Les boîtes de la `k`-ième occurrence, une par ligne, en points depuis le haut à gauche de la page.
    pub fn cadres(&self, k: usize) -> Vec<[f32; 4]> {
        let Some((m, _)) = self.ordre.get(k).and_then(|o| self.marques.get(o.0)) else { return vec![] };
        let mut v: Vec<[f32; 4]> = vec![];
        for b in self.boites.iter().filter(|(i, _)| m.contains(&(*i as usize))).map(|x| x.1) {
            match v.last_mut() {
                // Même ligne : à droite du début, et le milieu dans sa hauteur.
                Some(l) if b[0] >= l[0] && (l[1]..l[1] + l[3]).contains(&(b[1] + b[3] / 2.)) => {
                    let (x1, y0, y1) = ((l[0] + l[2]).max(b[0] + b[2]), l[1].min(b[1]), (l[1] + l[3]).max(b[1] + b[3]));
                    *l = [l[0], y0, x1 - l[0], y1 - y0];
                }
                _ => v.push(b),
            }
        }
        v
    }
    fn occurrences(&self) -> Vec<(usize, f32)> {
        let v = self.marques.iter().enumerate().filter_map(|(n, (m, _))| {
            let b: Vec<&[f32; 4]> = self.boites.iter().filter(|(i, _)| m.contains(&(*i as usize))).map(|x| &x.1).collect();
            let (x0, y0) = (b.iter().map(|b| b[0]).reduce(f32::min)?, b.iter().map(|b| b[1]).reduce(f32::min)?);
            let (x1, y1) = (b.iter().map(|b| b[0] + b[2]).fold(x0, f32::max), b.iter().map(|b| b[1] + b[3]).fold(y0, f32::max));
            // Le curseur compte depuis le bas de la page, comme PDF.
            Some(Occurrence { rect: [x0 as f64, -y1 as f64, (x1 - x0) as f64, (y1 - y0) as f64], id: n })
        }).collect();
        ordre_de_lecture(v, 0).iter().map(|o| (o.id, -(o.rect[1] + o.rect[3]) as f32)).collect()
    }
}
/// Formats dont les pages sont celles de leur application.
const PAGINES: [&str; 6] = ["pdf", "ai", "djvu", "cbz", "cbr", "cb7"];
/// Son application sait l'ouvrir à une page : les nôtres, pour un texte, ne sont pas les siennes.
pub fn pagine(ext: &str) -> bool { PAGINES.contains(&ext.to_lowercase().as_str()) }
/// Sous ce nombre de caractères écrits, une page a pu être lue comme une image (`fouine-extract/pdf.rs`).
const SCAN: usize = 200;

pub struct Lecture {
    pub doc: Option<Doc>, pub feuilles: HashMap<u32, Feuille>, tour: u64, demandees: Vec<(u32, u32)>,
    /// Le moment d'un lien `fouine://…&t=` : document, page, secondes.
    pub moment: Option<(i64, u32, u32)>,
    pub page: u32, pub zoom: f32, pub haut: f32, pub zone: [f32; 2],
    /// La hauteur sous l'en-tête, vidéo comprise.
    pub corps: f32, pub echelle: Cell<f32>, vise: Option<(u32, f64)>,
    /// Page dont on attend le texte pour amener son passage à l'écran.
    attendu: Option<u32>,
    /// On n'a pas défilé depuis le dernier saut.
    immobile: bool,
    /// Ce saut visait un passage, pas le haut de la page.
    passage: bool,
    /// Le texte sélectionné dans la page.
    pub choisi: String,
    /// Documents qui ne se dessinent pas : leur texte les remplace.
    pub sans_image: HashSet<i64>,
    /// L'occurrence où mène Ctrl G : sa page, et son rang dans l'ordre de lecture.
    pub occurrence: Option<(u32, usize)>,
    /// D'où l'on vient (Alt ←) et d'où l'on est revenu (Alt →).
    pub retour: Vec<Lieu>, pub avance: Vec<Lieu>,
    /// Ce lieu a été choisi ou lu : une page que la frappe ou les flèches n'ont fait que montrer ne se retient pas.
    lu: bool,
    /// La recherche en cours quand un lien `fouine://` a mené ici : sa réponse ne prend pas la place.
    pub lien: Option<u64>,
    /// Le lieu où l'on revient, tant que son document n'est pas là.
    cible: Option<Lieu>,
    /// La dernière page lue de chaque document, la même pour toutes les fenêtres, et quand l'écrire.
    pub pages: Rc<RefCell<Pages>>, a_ecrire: Option<f64>,
    /// Les images des pages sorties de l'écran, à reprendre.
    reserve: Vec<Pixels>,
    /// Les dessins de la page web ouverte.
    pub figures: RefCell<crate::toile::Figures>,
    /// L'enregistrement qu'on écoute, et les formats que cet ordinateur ne lit pas dans Fouine.
    pub lecteur: Option<Lecteur>, pub sourds: HashSet<String>,
}

/// Un document et une page.
pub type Lieu = (i64, u32);
/// Au plus autant de lieux où revenir.
const RETOURS: usize = 50;
/// Une page lue s'écrit après ce répit : défiler un livre n'écrit pas à chaque page.
const REPIT: f64 = 3.;

/// Au plus autant d'images de côté : la page suivante de même taille reprend la place de l'une sur la
/// carte graphique au lieu d'en demander une neuve.
const RESERVE: usize = 8;

impl Lecture {
    /// Ce qui distingue le document ouvert de celui d'avant, même rouvert.
    pub fn tour(&self) -> u64 { self.tour }
    fn oublie(&mut self, garde: impl Fn(u32) -> bool) {
        let parties: Vec<u32> = self.feuilles.keys().copied().filter(|p| !garde(*p)).collect();
        for p in parties {
            if let Some(f) = self.feuilles.remove(&p) && self.reserve.len() < RESERVE { self.reserve.push(f.image); }
        }
    }
    /// Le défilement qui suit mène à cette page de lui-même.
    pub fn vise_ici(&mut self, page: u32, t: f64) { self.vise = Some((page, t)); }
    fn image(&mut self, l: u32, h: u32) -> Pixels {
        match self.reserve.iter().position(|p| p.size() == (l, h)) { Some(i) => self.reserve.swap_remove(i), None => self.reserve.pop().unwrap_or_default() }
    }
}

impl Default for Lecture {
    fn default() -> Self {
        Self { doc: None, feuilles: HashMap::new(), tour: 0, demandees: vec![], moment: None, page: 1, zoom: 1., haut: 0., zone: [800., 700.], corps: 700.,
               echelle: Cell::new(1.), vise: None, attendu: None, immobile: true, passage: true, choisi: String::new(), sans_image: HashSet::new(), occurrence: None, reserve: vec![],
               retour: vec![], avance: vec![], lu: false, lien: None, cible: None, pages: Rc::new(RefCell::new(Pages::lues())), a_ecrire: None, lecteur: None, sourds: HashSet::new(), figures: RefCell::default() }
    }
}

impl Etat {
    /// Plus de recherche : la page ouverte ne surligne plus rien, sa carte ne marque plus rien.
    pub fn sans_mots(&mut self) {
        let Some(d) = self.lect.doc.as_mut() else { return };
        d.formes = crate::surligne::Formes::default();
        (d.touches, d.densite, d.pourquoi) = (vec![], HashMap::new(), None);
        for f in self.lect.feuilles.values_mut() { f.marques.clear(); f.ordre.clear(); }
        self.lect.occurrence = None;
    }

    /// Où l'on est, ou va être.
    fn lieu(&self) -> Option<Lieu> { self.lect.cible.or_else(|| self.lect.doc.as_ref().map(|d| (d.id, self.lect.page))) }
    /// À appeler avant un saut (un résultat, un chapitre, la carte, un lien) : ce qu'on lisait se retrouve
    /// d'Alt ←. `choisi` : le lieu où l'on va est voulu, pas seulement montré.
    pub fn quitte(&mut self, choisi: bool) {
        let lu = self.lect.lu || !self.lect.immobile;
        if let Some(ici) = self.lieu().filter(|_| lu) {
            let l = &mut self.lect;
            l.avance.clear();
            if l.retour.last() != Some(&ici) { l.retour.push(ici); }
            if l.retour.len() > RETOURS { l.retour.remove(0); }
        }
        (self.lect.lu, self.lect.immobile, self.lect.cible) = (choisi, true, None);
    }
    /// Alt ← et Alt →.
    pub fn revient(&mut self, avant: bool, tx: &mut Tx) {
        let ici = self.lieu();
        let l = &mut self.lect;
        let (de, vers) = if avant { (&mut l.avance, &mut l.retour) } else { (&mut l.retour, &mut l.avance) };
        // Un saut vers la page où l'on était déjà ne mène nulle part.
        let Some(but) = std::iter::from_fn(|| de.pop()).find(|x| Some(*x) != ici) else { return };
        if let Some(ici) = ici { vers.push(ici); }
        (l.lu, l.immobile) = (true, true);
        if l.doc.as_ref().is_some_and(|d| d.id == but.0) && l.cible.is_none() { self.va(but.1, tx) } else {
            self.lect.cible = Some(but);
            self.ouvre(but.0, Some(but.1));
        }
    }
    /// Retient la page qu'on lit.
    fn note_page(&mut self, tx: &mut Tx) {
        let l = &mut self.lect;
        let Some(d) = l.doc.as_ref().filter(|_| l.lu || !l.immobile) else { return };
        if l.pages.borrow_mut().note(&d.cle, l.page) && l.a_ecrire.is_none() {
            l.a_ecrire = Some(tx.clock() + REPIT);
            tx.wake_at(tx.clock() + REPIT + 0.05);
        }
    }
    /// Écrit les pages lues, l'heure venue ou Fouine quittée.
    pub fn ecrit_pages(&mut self, t: f64) { if self.lect.a_ecrire.is_some_and(|q| t >= q) { self.lect.a_ecrire = None; self.lect.pages.borrow().garde(); } }

    pub fn pose_doc(&mut self, d: Doc, page: u32, tx: &mut Tx) {
        let page = if d.sans_page { self.lect.pages.borrow().de(&d.cle).unwrap_or(page) } else { page };
        self.lect.cible = None;
        let meme = self.lect.doc.as_ref().is_some_and(|a| a.id == d.id && matches!(a.contenu, Contenu::Dessin { .. }) && matches!(d.contenu, Contenu::Attente));
        self.panneau = self.panneau.filter(|p| *p != Panneau::Citer);
        self.lect.occurrence = None;
        self.lect.choisi.clear();
        if meme {
            // Une nouvelle requête sur le document déjà ouvert : seuls les mots changent.
            let Some(Doc { contenu, .. }) = self.lect.doc.take() else { return };
            for f in self.lect.feuilles.values_mut() { f.marque(&d.formes); }
            self.lect.doc = Some(Doc { contenu, ..d });
        } else {
            // Une nouvelle recherche dans l'enregistrement qu'on écoute ne le coupe pas.
            if self.lect.doc.as_ref().is_none_or(|a| a.id != d.id) { self.tait(); }
            self.lect.tour += 1;
            self.lect.oublie(|_| false);
            self.lect.demandees.clear();
            self.lect.figures.borrow_mut().oublie();
            match (&d.contenu, &d.chemin) { (Contenu::Attente, Some(c)) => self.dessins.ouvre(c.clone(), d.ext.clone(), self.lect.tour), _ => self.dessins.ferme(self.lect.tour) }
            self.lect.doc = Some(d);
            self.lect.haut = 0.;
        }
        self.va(page, tx);
    }

    pub fn ferme_doc(&mut self) {
        self.quitte(false);
        self.rech.vise = None;
        self.tait();
        if self.lect.doc.take().is_none() { return }
        self.lect.tour += 1;
        self.lect.oublie(|_| false);
        self.lect.demandees.clear();
        self.lect.figures.borrow_mut().oublie();
        self.dessins.ferme(self.lect.tour);
        self.panneau = self.panneau.filter(|p| *p != Panneau::Citer);
    }

    /// Les lignes reconnues d'une page scannée : le texte à surligner.
    pub fn calque(&mut self, doc: i64, page: u32, lignes: &[OcrLine], tx: &mut Tx) {
        let Some(Doc { id, contenu: Contenu::Dessin { tailles }, formes, .. }) = &self.lect.doc else { return };
        let (Some(f), Some(t)) = (self.lect.feuilles.get_mut(&page).filter(|_| *id == doc), tailles.get(page as usize - 1)) else { return };
        f.pose(calque(&crate::scan::recale(lignes, *t), *t), *t, formes);
        // Le saut attendait ce texte, le document n'en ayant pas.
        if self.lect.page == page && self.lect.vise.is_some_and(|v| v.0 == page && tx.clock() - v.1 < 3.) && self.lect.immobile && self.lect.passage { self.montre_passage(page, tx); }
    }

    pub fn dessin(&mut self, r: Rendu, tx: &mut Tx) {
        tx.instant();
        match r {
            Rendu::Ouvert { tour, tailles } if tour == self.lect.tour => {
                let Some(d) = &mut self.lect.doc else { return };
                d.n = tailles.len() as u32;
                d.contenu = Contenu::Dessin { tailles };
                self.va(self.lect.page, tx);
            }
            Rendu::Page { tour, page, largeur, hauteur, rgba, texte } if tour == self.lect.tour => {
                if !matches!(self.lect.doc.as_ref().map(|d| &d.contenu), Some(Contenu::Dessin { .. })) { return }
                if !self.lect.feuilles.contains_key(&page) {
                    let image = self.lect.image(largeur, hauteur);
                    self.lect.feuilles.insert(page, Feuille { image, ..Default::default() });
                }
                let (Some(Doc { contenu: Contenu::Dessin { tailles }, formes, .. }), Some(f)) = (&self.lect.doc, self.lect.feuilles.get_mut(&page)) else { return };
                f.image.set(largeur, hauteur, rgba);
                if let Some(t) = texte {
                    // Presque rien d'écrit : c'est sans doute un scan, dont l'index garde les lignes.
                    if t.0.trim().chars().count() < SCAN && let Some(d) = &self.lect.doc { self.moteur.calque(d.id, page); }
                    f.pose(t, tailles[page as usize - 1], formes);
                }
                if self.lect.attendu == Some(page) { self.montre_passage(page, tx); }
            }
            Rendu::Echec { tour, motif } if tour == self.lect.tour => {
                // Le fichier ne se dessine pas : son texte est dans l'index.
                let Some(id) = self.lect.doc.as_ref().map(|d| d.id) else { return };
                self.lect.sans_image.insert(id);
                self.ouvre(id, Some(self.lect.page));
                self.dire(if motif.contains("PDFium is missing") { t!("The PDFium library is missing: PDFs show as text only.").into() }
                    else if let Some(outil) = fouine_core::tool::missing_in(&motif) { t!("“{tool}” is not installed: here is the text of this document, without its pages.", tool = outil) }
                    else { t!("This document cannot be drawn: here is its text.").into() }, tx);
            }
            _ => {}
        }
    }

    /// Le plus haut que l'image d'une vidéo puisse être : la moitié, le reste à la transcription.
    pub fn haut_image(&self) -> f32 { (self.lect.corps * 0.5).clamp(80., 480.) }
    pub fn largeur(&self) -> f32 { ((self.lect.zone[0] - 48.).clamp(240., LARGEUR) * self.lect.zoom).round() }
    pub fn taille(&self, i: usize) -> [f32; 2] {
        let Some(Doc { contenu: Contenu::Dessin { tailles }, .. }) = &self.lect.doc else { return [0.; 2] };
        let l = self.largeur();
        tailles.get(i).map_or([l, l], |t| [l, (l * t.1 / t.0.max(1.)).round()])
    }
    pub fn rang(&self, page: u32) -> usize {
        match self.lect.doc.as_ref().map(|d| &d.contenu) { Some(Contenu::Texte { pages, .. }) => pages.partition_point(|p| p.0 < page).min(pages.len().saturating_sub(1)), _ => page as usize - 1 }
    }

    /// Les pages à l'écran partent au dessin, la page courante d'abord ; les autres rendent leur image.
    pub fn demande(&mut self) -> bool {
        let Some(Doc { contenu: Contenu::Dessin { tailles }, .. }) = &self.lect.doc else { return false };
        let (mut y, mut v, mut ici) = (0., vec![], 1);
        let milieu = self.lect.haut + self.lect.zone[1] * 0.4;
        for i in 0..tailles.len() {
            let [l, h] = self.taille(i);
            if y <= milieu { ici = i as u32 + 1; }
            if y > self.lect.haut + self.lect.zone[1] * 1.6 { break }
            if y + h > self.lect.haut - self.lect.zone[1] * 0.6 { v.push((i as u32 + 1, (l * self.lect.echelle.get()).round() as u32)); }
            y += h + ECART;
        }
        v.sort_by_key(|p| p.0.abs_diff(ici));
        self.lect.oublie(|p| v.iter().any(|(q, _)| *q == p));
        if v != self.lect.demandees { self.lect.demandees = v.clone(); self.dessins.pages(v); }
        ici != std::mem::replace(&mut self.lect.page, ici)
    }

    pub fn defile(&mut self, haut: f32, tx: &mut Tx) -> bool {
        // Une liste de pages qui vient d'apparaître s'annonce en haut, parfois après le saut demandé.
        let saut = self.lect.vise.is_some_and(|v| tx.clock() - v.1 < 0.4);
        if haut == 0. && self.lect.haut > 0. && saut && matches!(self.lect.doc.as_ref().map(|d| &d.contenu), Some(Contenu::Dessin { .. })) { tx.scroll_to_instant("defile", 0., self.lect.haut); return false }
        if haut == self.lect.haut { return false }
        self.lect.haut = haut;
        // Le défilement qu'un saut provoque n'est pas un geste.
        if !saut {
            (self.lect.attendu, self.lect.immobile) = (None, false);
            if let Some(l) = &mut self.lect.lecteur { l.suit = false; }
        }
        let change = self.demande();
        if change { self.note_page(tx); }
        change
    }

    pub fn redimensionne(&mut self, zone: [f32; 2], tx: &mut Tx) {
        if zone == self.lect.zone { return }
        let avant = self.largeur();
        self.lect.zone = zone;
        if avant == self.largeur() { self.demande(); } else { self.saut(self.lect.page, self.lect.passage && self.lect.immobile, tx); }
    }
    pub fn agrandit(&mut self, f: Option<f32>, tx: &mut Tx) {
        self.lect.zoom = f.map_or(1., |f| (self.lect.zoom * f).clamp(0.5, 4.));
        self.saut(self.lect.page, self.lect.passage && self.lect.immobile, tx);
    }

    /// Amène une page en haut, ou son premier passage surligné s'il est plus bas que l'écran.
    pub fn va(&mut self, page: u32, tx: &mut Tx) { self.saut(page, true, tx) }
    /// Le haut de la page, quoi qu'elle contienne : un chapitre, la page suivante.
    pub fn va_en_haut(&mut self, page: u32, tx: &mut Tx) { self.saut(page, false, tx) }
    /// Page suivante, page précédente : on lit.
    pub fn feuillette(&mut self, pas: i32, tx: &mut Tx) { self.lect.lu = true; self.va_en_haut(self.lect.page.saturating_add_signed(pas), tx) }
    fn saut(&mut self, page: u32, passage: bool, tx: &mut Tx) {
        self.lect.passage = passage;
        let Some(d) = &self.lect.doc else { return };
        self.lect.page = page.clamp(1, d.n.max(1));
        self.lect.vise = Some((self.lect.page, tx.clock()));
        // Agrandir ou aller au passage suivant ne fait pas oublier qu'on lisait.
        self.lect.lu |= !self.lect.immobile;
        self.lect.immobile = true;
        self.note_page(tx);
        let Some(d) = &self.lect.doc else { return };
        match &d.contenu {
            Contenu::Attente => {}
            Contenu::Dessin { .. } => {
                let i = self.lect.page as usize - 1;
                self.lect.haut = (0..i).map(|i| self.taille(i)[1] + ECART).sum();
                tx.scroll_to_instant("defile", 0., self.lect.haut);
                self.demande();
                self.lect.attendu = passage.then_some(self.lect.page);
                if passage { self.montre_passage(self.lect.page, tx); }
            }
            Contenu::Texte { pages, mise } => {
                let i = self.rang(self.lect.page);
                let dit = self.lect.moment.filter(|m| passage && *mise == Mise::Transcription && (m.0, m.1) == (d.id, self.lect.page))
                    .and_then(|m| crate::enregistrement::paragraphe(d, f64::from(m.2))).filter(|p| p.0 == self.lect.page && p.1 > 0);
                if let Some((_, j)) = dit { return tx.scroll_key_to(format!("p{i}/s{i}-{j}"), (self.lect.zone[1] * 0.3).round()) }
                let loin = passage && pages.get(i).is_some_and(|(_, t)| self.hauteur_avant(i, t, *mise, d) > self.lect.zone[1] * 0.75);
                if loin { tx.scroll_key_to(format!("p{i}/o{i}-0"), (self.lect.zone[1] * 0.3).round()) } else { tx.scroll_key_to(format!("p{i}"), 0.) }
                if passage { self.de_cote(i, 0, tx); }
            }
        }
    }
    /// Descend jusqu'au premier mot surligné quand le haut de la page ne le montre pas.
    fn montre_passage(&mut self, page: u32, tx: &mut Tx) {
        let Some(f) = self.lect.feuilles.get(&page) else { return };
        let Some(t) = &f.texte else { return };
        self.lect.attendu = None;
        let Some(m) = premiere(t.text(), f.marques.iter().map(|m| &m.0)) else { return };
        let Some(points) = f.boites.iter().find(|(i, _)| *i as usize >= m.start).map(|x| x.1[1]) else { return };
        let Some(Doc { contenu: Contenu::Dessin { tailles }, .. }) = &self.lect.doc else { return };
        let y = points * self.largeur() / tailles[page as usize - 1].0.max(1.);
        if y < self.lect.zone[1] * 0.75 { return }
        self.lect.haut = ((0..page as usize - 1).map(|i| self.taille(i)[1] + ECART).sum::<f32>() + y - self.lect.zone[1] * 0.3).round();
        tx.scroll_to_instant("defile", 0., self.lect.haut);
        self.demande();
    }
    /// Estimation : assez pour savoir si un mot est sous le bas de l'écran.
    fn hauteur_avant(&self, i: usize, texte: &str, mise: Mise, d: &Doc) -> f32 {
        let Some(m) = d.formes.dans(texte).into_iter().next() else { return 0. };
        if mise == Mise::Tableau { return texte[..m.start].matches('\n').count() as f32 * 27. * self.lect.zoom }
        let (ligne, car) = if mise == Mise::Code { (22., 8.8) } else { (30., 8.6) };
        let par_ligne = (self.largeur() * 0.8 / (car * self.lect.zoom)).max(10.);
        if let Some(blocs) = d.toile.as_ref().and_then(|t| t.pages.get(i)) { return crate::toile::hauteur_avant(texte, blocs, &d.formes, par_ligne, ligne * self.lect.zoom, self.lect.zoom) }
        texte[..m.start].split('\n').map(|l| (l.chars().count() as f32 / par_ligne).ceil().max(0.4) * ligne * self.lect.zoom).sum()
    }
    /// Une page de texte passe sous la ligne de lecture.
    pub fn lit(&mut self, page: u32, tx: &mut Tx) {
        // Le saut qu'on vient de demander fait foi tant que la mise en page se pose.
        if self.lect.vise.is_some_and(|v| tx.clock() - v.1 < 0.25) { return }
        self.lect.page = page;
        self.note_page(tx);
    }

    /// Un tableau plus large que la page va aussi de côté jusqu'au mot, ou revient au bord.
    fn de_cote(&self, i: usize, k: usize, tx: &mut Tx) {
        let Some(Doc { contenu: Contenu::Texte { pages, mise: Mise::Tableau }, formes, .. }) = &self.lect.doc else { return };
        let Some(f) = self.lect.doc.as_ref().and_then(|d| d.tableau(i)) else { return };
        let mot = pages.get(i).and_then(|p| f.cote(&p.1, formes, k, self.lect.zoom));
        tx.scroll_to_x("defile", match mot { Some((a, b)) if b + crate::tableau::MARGE > self.lect.zone[0] => a - self.lect.zone[0] * 0.4, _ => 0. });
    }

    /// Le terme de chaque occurrence d'une page, dans l'ordre de lecture, et laquelle est la courante.
    pub fn occurrences_page(&self, page: u32) -> (Vec<usize>, Option<usize>) {
        let Some(d) = &self.lect.doc else { return (vec![], None) };
        let termes = |t: &str| d.formes.marques(t).into_iter().map(|m| m.1).collect::<Vec<_>>();
        let v = match &d.contenu {
            Contenu::Dessin { .. } => self.lect.feuilles.get(&page).map_or_else(Vec::new, |f| f.ordre.iter().map(|o| f.marques[o.0].1).collect()),
            Contenu::Texte { pages, mise } => pages.get(self.rang(page)).filter(|p| p.0 == page).map_or_else(Vec::new, |p| match mise {
                // Compté comme c'est dessiné : sans les adresses des liens ni les marques.
                Mise::Markdown => crate::markdown::blocs(&p.1).iter().flat_map(|b| crate::markdown::morceaux(b).into_iter().flat_map(termes).collect::<Vec<_>>()).collect(),
                Mise::Tableau => crate::tableau::lignes(&p.1, &d.formes).iter().flat_map(|l| termes(l)).collect(),
                Mise::Toile => d.toile.as_ref().and_then(|t| t.pages.get(self.rang(page))).map_or_else(Vec::new, |b| crate::toile::termes(&p.1, b, &d.formes)),
                Mise::Transcription => crate::transcription::blocs(&p.1).iter().flat_map(|b| termes(&b.1)).collect(),
                _ => termes(&p.1),
            }),
            Contenu::Attente => vec![],
        };
        let n = v.len();
        (v, self.lect.occurrence.filter(|o| o.0 == page && o.1 < n).map(|o| o.1))
    }
    /// L'occurrence suivante de la page, dans l'ordre où on la lit ; après la dernière, la première.
    /// Changer de page reste le rôle des flèches de passage.
    pub fn occurrence(&mut self, sens: isize, tx: &mut Tx) {
        let page = self.lect.page;
        let (termes, ici) = self.occurrences_page(page);
        let Some(k) = pas(termes.len(), ici, sens) else { return self.dire(t!("No searched word on this page.").into(), tx) };
        self.montre_occurrence(k, tx);
    }
    /// La prochaine occurrence d'un seul des mots cherchés.
    pub fn occurrence_de(&mut self, terme: usize, tx: &mut Tx) {
        let (termes, ici) = self.occurrences_page(self.lect.page);
        if let Some(k) = vers(&termes, ici, terme) { self.montre_occurrence(k, tx); }
    }
    fn montre_occurrence(&mut self, k: usize, tx: &mut Tx) {
        let page = self.lect.page;
        self.lect.occurrence = Some((page, k));
        self.lect.vise = Some((page, tx.clock()));
        self.lect.immobile = true;
        let Some(d) = &self.lect.doc else { return };
        match &d.contenu {
            Contenu::Dessin { tailles } => {
                let Some(y) = self.lect.feuilles.get(&page).and_then(|f| f.ordre.get(k).map(|o| o.1)) else { return };
                let y = y * self.largeur() / tailles[page as usize - 1].0.max(1.);
                self.lect.haut = ((0..page as usize - 1).map(|i| self.taille(i)[1] + ECART).sum::<f32>() + y - self.lect.zone[1] * 0.3).max(0.).round();
                tx.scroll_to_instant("defile", 0., self.lect.haut);
                self.demande();
            }
            Contenu::Texte { .. } => { let i = self.rang(page); tx.scroll_key_to(format!("p{i}/o{i}-{k}"), (self.lect.zone[1] * 0.3).round()); self.de_cote(i, k, tx); }
            Contenu::Attente => {}
        }
    }

    pub fn saute(&mut self, pas: isize, tx: &mut Tx) {
        let Some(d) = &self.lect.doc else { return };
        let t = &d.touches;
        if t.is_empty() { return }
        let i = if pas > 0 { let i = t.partition_point(|p| *p <= self.lect.page); if i == t.len() { 0 } else { i } }
                else { t.partition_point(|p| *p < self.lect.page).checked_sub(1).unwrap_or(t.len() - 1) };
        let page = t[i];
        self.lect.lu = true;
        self.va(page, tx);
    }

    // Le carnet et les citations

    pub fn garde(&mut self, tx: &mut Tx) {
        let Some(d) = &self.lect.doc else { return };
        let mut texte = self.lect.choisi.split_whitespace().collect::<Vec<_>>().join(" ");
        if texte.is_empty() { texte = self.phrase_touchee().unwrap_or_default(); }
        if texte.is_empty() { return self.dire(t!("Select a passage in the page first.").into(), tx) }
        self.moteur.carnet(Carnet::Garde { doc: d.id, page: self.lect.page, texte });
        self.dire(t!("Kept in the notebook.").into(), tx);
    }
    /// La phrase du premier mot surligné de la page.
    fn phrase_touchee(&self) -> Option<String> {
        let d = self.lect.doc.as_ref()?;
        let (page, coupee): (&str, bool) = match &d.contenu {
            Contenu::Texte { pages, mise } => (&pages.get(self.rang(self.lect.page))?.1, *mise == Mise::Coupee),
            _ => (self.lect.feuilles.get(&self.lect.page)?.texte.as_ref()?.text(), true),
        };
        phrase(page, premiere(page, d.formes.dans(page).iter())?, coupee)
    }
    pub fn citation(&self) -> Option<String> {
        let d = self.lect.doc.as_ref()?;
        let r = &d.reference;
        let mut v: Vec<String> = r.author.iter().cloned().collect();
        v.push(r.display_title().to_owned());
        v.extend(r.doc_date.map(|t| fouine_core::query::dates::day(t).chars().take(4).collect()));
        if d.n > 1 { v.push(d.lieu(self.lect.page)); }
        Some(v.join(", ") + ".")
    }
    /// Le lien `fouine://` de cette page ; d'un enregistrement, au moment qu'on lit.
    pub fn lien_lu(&self) -> Option<String> {
        let d = self.lect.doc.as_ref()?;
        let mut l = DeepLink::open(d.chemin.as_deref(), d.id, Some(self.lect.page));
        if let DeepLink::Open { time, .. } = &mut l { *time = self.moment_lu(); }
        Some(lien_seul(&l.to_string()))
    }
    pub fn copie_lien(&mut self, tx: &mut Tx) { if let Some(l) = self.lien_lu() { self.copie(l, t!("Link copied."), tx); } }
    /// Le nom, la page et le lien : de quoi retrouver la page depuis ses notes.
    pub fn reference_lue(&self) -> Option<String> {
        let (d, l) = (self.lect.doc.as_ref()?, self.lien_lu()?);
        let nom = d.cle.rsplit(['/', ':']).next().unwrap_or(&d.titre);
        let lieu = match self.moment_lu() { Some(s) => t!("at {time}", time = crate::transcription::moment(s)), None => d.lieu(self.lect.page) };
        Some(crate::resultats::reference(nom, &lieu, &l))
    }
    pub fn copie_reference(&mut self, tx: &mut Tx) { if let Some(r) = self.reference_lue() { self.copie(r, t!("Reference and link copied."), tx); } }
    pub fn bibtex(&self) -> String { self.lect.doc.as_ref().map(|d| cite::bibtex(std::slice::from_ref(&d.reference))).unwrap_or_default() }

    /// Un enregistrement s'ouvre au moment de ce qu'on lit : le paragraphe du mot trouvé.
    pub fn moment_lu(&self) -> Option<u32> {
        let d = self.lect.doc.as_ref().filter(|d| d.duree)?;
        let page = self.lect.page;
        let debut = crate::transcription::debut(page, d.premiere);
        let Contenu::Texte { pages, .. } = &d.contenu else { return Some(debut) };
        let Some((_, texte)) = pages.get(self.rang(page)).filter(|p| p.0 == page) else { return Some(debut) };
        // Ce qu'on écoute, si c'est cette page.
        if let Some(t) = self.temps_ecoute(d.id).map(|t| t as u32).filter(|t| crate::transcription::couvre(texte, *t)) { return Some(t) }
        // Le moment d'un lien, s'il tombe dans cette page ; sinon le passage trouvé.
        if let Some((_, _, t)) = self.lect.moment.filter(|m| m.0 == d.id && m.1 == page && crate::transcription::couvre(texte, m.2)) { return Some(t) }
        Some(crate::transcription::tete(texte, d.formes.dans(texte).first().map(|r| r.start), debut))
    }
    pub fn ouvre_dehors(&mut self, tx: &mut Tx) {
        if let Some(s) = self.moment_lu() { return self.ecoute_dehors(s, tx) }
        match self.lect.doc.as_ref().map(|d| d.chemin.clone()) {
            Some(Some(c)) => {
                // Les pages d'un texte sont les nôtres : son application ne les connaît pas.
                let pages = c.extension().and_then(|e| e.to_str()).is_some_and(pagine);
                self.moteur.dehors(Dehors { page: pages.then_some(self.lect.page), chemin: c, dossier: false, programme: false, temps: None });
            }
            Some(None) => self.dire(t!("The file is not there: is its disk plugged in?").into(), tx),
            None => {}
        }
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
fn premiere<'a>(page: &str, marques: impl Iterator<Item = &'a Range<usize>> + Clone) -> Option<Range<usize>> {
    let fin = fin_entete(page);
    marques.clone().find(|m| m.start >= fin).or(marques.clone().next()).cloned()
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
    /// Le Swift : ExternalOpen. Seul un document paginé s'ouvre « à cette page » ; le chemin passe
    /// tel quel, un dièse dans le nom ne devient pas une ancre.
    #[test]
    fn seul_un_document_pagine_s_ouvre_a_la_page() {
        assert!(super::pagine("pdf") && super::pagine("PDF") && super::pagine("djvu"));
        assert!(!super::pagine("md") && !super::pagine("docx") && !super::pagine("m4a"));
        let url = fouine_core::open::file_url(std::path::Path::new("/d/Cours n°2 d'été #1.pdf"));
        assert_eq!(url, "file:///d/Cours%20n%C2%B02%20d%27%C3%A9t%C3%A9%20%231.pdf");
        assert!(!url.contains('#'));
    }

    #[test]
    fn la_phrase_du_mot() {
        let p = "Un début. La valeur 3.14 de la\ndiffusion est connue. La suite";
        let i = p.find("diffusion").unwrap();
        let mots = "Des homo-\ntopies en 2-\ndimension ici.";
        assert_eq!(super::phrase(mots, 0..3, true).unwrap(), "Des homotopies en 2-dimension ici.");
        let livre = "58 CHAPTER 2. DIFFUSION\nsuite de la diffusion. Fin";
        let m = super::premiere(livre, [14..23, 36..45].iter()).unwrap();
        assert_eq!(super::phrase(livre, m, true).unwrap(), "suite de la diffusion.");
        assert_eq!(super::phrase(p, i..i + 9, true).unwrap(), "La valeur 3.14 de la diffusion est connue.");
        assert_eq!(super::phrase(p, i..i + 9, false).unwrap(), "diffusion est connue.");
    }

    /// Un mot coupé entre deux lignes a deux cadres, pas un grand qui couvrirait les deux lignes.
    #[test]
    fn le_cadre_d_une_occurrence_suit_ses_lignes() {
        use super::{Feuille, Formes};
        let texte = "un module\nélastique ici";
        let boites = texte.char_indices().map(|(i, c)| { let l = i / 10; [((i - l * 10) * 5) as f32, l as f32 * 20., if c == '\n' { 0. } else { 5. }, if c == '\n' { 0. } else { 10. }] }).collect();
        let mut f = Feuille::default();
        f.pose((texte.into(), boites), (100., 100.), &Formes::new(["module élastique", "ici"], Default::default()));
        assert_eq!(f.ordre.iter().map(|o| o.0).collect::<Vec<_>>(), [0, 1]);
        let c = f.cadres(0);
        assert_eq!((c.len(), c[0][0], c[0][2], c[1][0], c[1][1]), (2, 15., 30., 0., 20.), "{c:?}");
        assert_eq!((f.cadres(1).len(), f.cadres(2).len()), (1, 0));
    }

    #[test]
    fn une_page_qui_arrive_reprend_l_image_d_une_page_partie() {
        use super::{Feuille, Lecture, RESERVE};
        let mut l = Lecture::default();
        for (p, taille) in [(1, (10, 20)), (2, (30, 40)), (3, (30, 40))] {
            let image = rune::Pixels::new();
            image.set(taille.0, taille.1, vec![255; (taille.0 * taille.1 * 4) as usize]);
            l.feuilles.insert(p, Feuille { image, ..Default::default() });
        }
        l.oublie(|p| p == 3);
        assert_eq!((l.feuilles.len(), l.reserve.len()), (1, 2));
        // La même taille d'abord : sa place sur la carte graphique sert telle quelle.
        assert_eq!(l.image(30, 40).size(), (30, 40));
        assert_eq!(l.image(30, 40).size(), (10, 20));
        assert_eq!(l.image(30, 40).size(), (0, 0));
        for p in 0..RESERVE as u32 * 2 { l.feuilles.insert(p, Feuille::default()); }
        l.oublie(|_| false);
        assert_eq!(l.reserve.len(), RESERVE);
    }
}
