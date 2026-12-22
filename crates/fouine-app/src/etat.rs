//! Ce que l'application sait, une part par domaine : la recherche et la liste (`recherche.rs`), le
//! document ouvert (`lecture.rs`), les dossiers, l'index et les réglages (`reglages.rs`). Ici, seulement
//! ce qui les relie.
use crate::dossiers::Dossiers;
use crate::lecture::Lecture;
use crate::moteur::Moteur;
use crate::dessin::File;
use crate::fenetre::Fenetres;
use crate::recherche::Recherche;
use crate::reglages::Reglages;
use rune::{KeyEvent, Tx};

#[derive(Clone, Copy, PartialEq)]
pub enum Panneau { Filtres, Citer, Reglages, Recherches, Tri, Actions, Document }

pub struct Etat {
    pub moteur: Moteur, pub dessins: File,
    /// Ce qui s'ouvre par-dessus la page.
    pub panneau: Option<Panneau>,
    /// Le document du clic droit.
    pub cible: Option<crate::menu::Cible>,
    /// Ce que Fouine répond à un geste, et jusqu'à quand.
    pub dit: Option<(String, f64)>,
    /// Ce qui vient d'être dit accompagne une page emportée : une copie, un export.
    pub emporte: bool,
    pub rech: Recherche,
    pub lect: Lecture,
    pub reg: Reglages,
    pub fen: Fenetres,
}

impl Etat {
    pub fn new(moteur: Moteur, dessins: File, ecrit: Dossiers, depart: &str) -> Self {
        let rech = Recherche::new(&moteur, depart);
        Self::avec(moteur, dessins, ecrit, rech)
    }
    pub fn avec(moteur: Moteur, dessins: File, ecrit: Dossiers, rech: Recherche) -> Self {
        Self { moteur, dessins, panneau: None, cible: None, dit: None, emporte: false, rech, lect: Lecture::default(), reg: Reglages::new(ecrit), fen: Fenetres::default() }
    }

    pub fn copie(&mut self, texte: String, dit: &str, tx: &mut Tx) { tx.copy(texte); self.emporter(dit.into(), tx); }
    /// Une phrase longue reste le temps qu'on la lise.
    pub fn dire(&mut self, t: String, tx: &mut Tx) {
        let fin = tx.clock() + 2.5f64.max(t.chars().count() as f64 / 18.);
        self.dit = Some((t, fin));
        self.emporte = false;
        tx.wake_at(fin + 0.05);
    }
    /// Dit avec le signe de la page emportée.
    pub fn emporter(&mut self, t: String, tx: &mut Tx) { self.dire(t, tx); self.emporte = true; }
    /// Vrai si quelque chose a changé à l'écran.
    pub fn horloge(&mut self, t: f64) -> bool {
        self.ecrit_pages(t);
        if self.dit.as_ref().is_some_and(|d| t >= d.1) { self.dit = None; true } else { false }
    }

    pub fn touche(&mut self, e: &KeyEvent, tx: &mut Tx) -> bool {
        if let Some(pris) = self.touche_reglages(e, tx) { return pris }
        if let Some(pris) = self.touche_page(e, tx) { return pris }
        self.touche_recherche(e, tx)
    }
    pub fn bascule(&mut self, p: Panneau) {
        if p == Panneau::Reglages { self.ouvre_reglages(); }
        self.panneau = if self.panneau == Some(p) { None } else { Some(p) };
    }
}
