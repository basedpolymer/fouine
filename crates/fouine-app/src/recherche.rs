//! La recherche : le champ, ses filtres, la liste, les noms d'ailleurs.
use crate::etat::{Etat, Panneau};
use crate::moteur::{Ailleurs, Carnet, Contenu, Dehors, Doc, Filtre, Genre, Moteur, Nouvelle, Ouvre, Reponse, mots_tapes};
use fouine_core::Passage;
use rune::{Key, KeyEvent, TextEdit, Tx};
use std::collections::HashSet;

#[derive(Clone, Copy, PartialEq)]
pub enum Colonne { Resultats, Carnet }

pub struct Recherche {
    pub saisie: TextEdit, tape: String, pub filtres: Vec<Filtre>, pub reponse: Reponse,
    pub colonne: Colonne, pub copies: HashSet<i64>, pub passages: Vec<Passage>,
    /// Les fichiers que leur nom fait trouver hors des documents lus, et s'ils sont dépliés.
    pub ailleurs: Vec<Ailleurs>, pub ailleurs_deplie: bool,
    /// Dernière recherche relancée parce que l'index grandissait.
    rafraichi: f64,
}

impl Recherche {
    pub fn new(moteur: &Moteur, depart: &str) -> Self {
        moteur.cherche(depart, &[], false);
        moteur.noms(depart);
        moteur.carnet(Carnet::Relis);
        let mut saisie = TextEdit::new(depart);
        saisie.focused = true;
        Self { saisie, tape: depart.into(), filtres: vec![], reponse: Reponse::default(), colonne: Colonne::Resultats, copies: HashSet::new(),
               passages: vec![], ailleurs: vec![], ailleurs_deplie: false, rafraichi: 0. }
    }
}

impl Etat {
    pub fn relance(&mut self) {
        self.rech.tape = self.rech.saisie.text.to_string();
        self.rech.colonne = Colonne::Resultats;
        self.moteur.cherche(&self.rech.tape, &self.rech.filtres, false);
        // Les filtres ne disent rien d'un fichier qui n'a pas été lu.
        self.moteur.noms(if self.rech.filtres.is_empty() { &self.rech.tape } else { "" });
    }
    pub fn saisie_changee(&mut self) { if *self.rech.saisie.text != *self.rech.tape { self.relance(); } }
    pub fn remplace(&mut self, texte: &str) { self.rech.saisie = TextEdit::new(texte); self.rech.saisie.focused = true; self.relance(); }
    pub fn filtre(&mut self, f: Filtre, tx: &mut Tx) {
        let etait = self.rech.filtres.contains(&f);
        self.rech.filtres.retain(|x| x.0 != f.0);
        if !etait { self.rech.filtres.push(f); }
        self.panneau = None;
        self.relance();
        // La frappe continue là où elle en était.
        self.rech.saisie.focused = true;
        tx.focus("q", false);
    }
    pub fn sans_filtre(&mut self, g: Genre, tx: &mut Tx) {
        self.rech.filtres.retain(|x| x.0 != g);
        self.relance();
        self.rech.saisie.focused = true;
        tx.focus("q", false);
    }

    pub fn recoit(&mut self, n: Nouvelle, tx: &mut Tx) {
        tx.instant();
        match n {
            Nouvelle::Reponse(r) if r.suite => {
                // Une erreur passagère ne remplace pas une liste qu'on lit.
                if r.erreur.is_none() { self.rech.reponse = r; }
                // Ouvert avant d'être lu : son texte est peut-être arrivé.
                if let Some(Doc { id, contenu: Contenu::Texte { pages, .. }, .. }) = &self.lect.doc && pages.is_empty() { self.ouvre(*id, None); }
                if self.lect.doc.is_none() && let Some(g) = self.rech.reponse.groupes.first() { let id = g.doc; self.montre(id); }
            }
            Nouvelle::Reponse(r) => {
                self.rech.reponse = r;
                tx.scroll_to_instant("liste", 0., 0.);
                let garde = self.rech.reponse.erreur.is_some() || self.rech.reponse.vide && self.lect.doc.is_some();
                if !garde && let Some(g) = self.rech.reponse.groupes.first() { let id = g.doc; self.montre(id); }
            }
            Nouvelle::Doc(d, page) => self.pose_doc(*d, page, tx),
            Nouvelle::Carnet(p) => self.rech.passages = p,
            Nouvelle::Erreur(e) => self.dire(e, tx),
            Nouvelle::Calque { doc, page, lignes } => self.calque(doc, page, &lignes, tx),
            Nouvelle::Ailleurs(mots, v) => if mots == self.rech.tape || v.is_empty() { self.rech.ailleurs = v },
        }
    }

    /// L'index a grandi : ce qui vient d'être lu se cherche tout de suite, sans relancer à chaque document.
    pub fn index_grandit(&mut self, fini: bool, tx: &mut Tx) {
        let delai = if self.rech.reponse.groupes.is_empty() { 0.4 } else { 2. };
        if fini || tx.clock() - self.rech.rafraichi > delai {
            self.rech.rafraichi = tx.clock();
            self.moteur.cherche(&self.rech.tape, &self.rech.filtres, true);
        }
    }
    /// La frappe va au champ de recherche.
    pub fn focus_recherche(&mut self, tx: &mut Tx) { self.rech.saisie.focused = true; tx.focus("q", false); }

    pub fn montre(&mut self, doc: i64) {
        let page = self.rech.reponse.groupes.iter().find(|g| g.doc == doc).map(|g| g.page);
        self.ouvre(doc, page);
    }
    pub fn ouvre(&self, doc: i64, page: Option<u32>) {
        self.moteur.ouvre(Ouvre { doc, page, requete: self.rech.reponse.requete.clone(), mots: mots_tapes(&self.rech.tape), texte: self.lect.sans_image.contains(&doc) });
    }
    /// Le document voisin dans la liste.
    pub fn voisin(&mut self, pas: isize, tx: &mut Tx) {
        let g = &self.rech.reponse.groupes;
        let ici = self.lect.doc.as_ref().and_then(|d| g.iter().position(|x| x.doc == d.id));
        let n = ici.map_or(0, |i| i.saturating_add_signed(pas).min(g.len().saturating_sub(1)));
        if let Some(x) = g.get(n) { let id = x.doc; tx.scroll_into_view(format!("g{id}")); self.montre(id); }
    }

    // Les noms d'ailleurs

    /// Rien dans les pages : les noms se montrent d'eux-mêmes.
    pub fn rien_trouve(&self) -> bool { self.rech.reponse.requete.is_some() && self.rech.reponse.groupes.is_empty() && self.rech.reponse.noms.is_empty() }
    pub fn ouvre_ailleurs(&self, i: usize, dossier: bool) {
        if let Some(a) = self.rech.ailleurs.get(i) { self.moteur.dehors(Dehors { chemin: a.chemin.clone(), page: None, dossier }); }
    }

    // Le clavier

    pub fn touche_recherche(&mut self, e: &KeyEvent, tx: &mut Tx) -> bool {
        match (&e.key, e.mods.cmd, e.mods.shift) {
            (Key::Command('d'), ..) => self.garde(tx),
            (Key::Command('b'), ..) => self.rech.colonne = if self.rech.colonne == Colonne::Carnet { Colonne::Resultats } else { Colonne::Carnet },
            (Key::Command('f' | 'l' | 'k'), ..) => { self.rech.saisie.anchor = 0; self.rech.saisie.focused = true; tx.focus("q", false); }
            (Key::Command('i'), ..) => self.bascule(Panneau::Citer),
            (Key::Command('o'), ..) => self.ouvre_dehors(tx),
            (Key::Command('=' | '+'), ..) => self.agrandit(Some(1.15), tx),
            (Key::Command('-'), ..) => self.agrandit(Some(1. / 1.15), tx),
            (Key::Command('0'), ..) => self.agrandit(None, tx),
            (Key::Up, false, false) if self.rech.colonne == Colonne::Resultats => self.voisin(-1, tx),
            (Key::Down, false, false) if self.rech.colonne == Colonne::Resultats => self.voisin(1, tx),
            (Key::Enter, false, _) if tx.focused() == Some("q") && self.rien_trouve() && !self.rech.ailleurs.is_empty() => self.ouvre_ailleurs(0, false),
            (Key::Enter, false, s) if tx.focused() == Some("q") => self.saute(if s { -1 } else { 1 }, tx),
            (Key::PageDown, false, _) => self.va_en_haut(self.lect.page + 1, tx),
            (Key::PageUp, false, _) => self.va_en_haut(self.lect.page.saturating_sub(1), tx),
            (Key::Backspace, false, _) if self.rech.saisie.text.is_empty() && !self.rech.filtres.is_empty() => { self.rech.filtres.pop(); self.relance(); }
            (Key::Escape, ..) => if self.panneau.take().is_none() { self.remplace(""); tx.focus("q", false); },
            _ => return false,
        }
        true
    }
}
