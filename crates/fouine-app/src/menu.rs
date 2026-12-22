//! Le clic droit sur un document trouvé, ou sur la page ouverte (le Swift : ResultContextMenu) : l'ouvrir,
//! le montrer dans son dossier, chercher dedans, emporter son lien ou son chemin.
use crate::etat::{Etat, Panneau};
use crate::moteur::Dehors;
use crate::theme::Theme;
use crate::vue::entree;
use rune::{Align, DragItem, El, PointerPress, Side, Tx, el};
use std::path::PathBuf;

/// Le document visé, et où le menu s'ouvre.
#[derive(Debug, Clone)]
pub struct Cible {
    pub doc: i64, pub page: Option<u32>, pub titre: String, pub chemin: Option<PathBuf>, pub point: PointerPress,
    /// Ce qui reprend le focus quand le menu se ferme.
    pub ligne: String,
}

impl Etat {
    pub fn menu(&mut self, c: Cible, tx: &mut Tx) {
        (self.cible, self.panneau) = (Some(c), Some(Panneau::Document));
        self.rech.saisie.focused = false;
        tx.focus_next_in("panneau", false);
    }
    /// Le clic droit sur la page ouverte : le même menu, pour elle.
    pub fn menu_page(&mut self, point: PointerPress, tx: &mut Tx) {
        let Some(d) = &self.lect.doc else { return };
        let ligne = self.rech.reponse.groupes.iter().find(|g| g.doc == d.id).map_or_else(|| "q".into(), crate::recherche::cle_ligne);
        let c = Cible { doc: d.id, page: Some(self.lect.page), titre: d.titre.clone(), chemin: d.chemin.clone().filter(|p| p.exists()), point, ligne };
        self.menu(c, tx);
    }
    fn du_menu(&mut self) -> Option<Cible> { self.panneau = None; self.cible.take() }
    fn dehors(&mut self, dossier: bool, tx: &mut Tx) {
        let Some(c) = self.du_menu() else { return };
        // Le document ouvert s'ouvre là où on le lit : la page, ou le moment d'un enregistrement.
        if !dossier && self.lect.doc.as_ref().is_some_and(|d| d.id == c.doc) { return self.ouvre_dehors(tx) }
        let Some(chemin) = c.chemin else { return };
        let page = c.page.filter(|_| !dossier && chemin.extension().and_then(|e| e.to_str()).is_some_and(crate::lecture::pagine));
        self.moteur.dehors(Dehors { chemin, page, dossier, programme: false, temps: None });
    }
}

/// Le fichier d'un document de la liste, à glisser vers une autre application.
pub fn glisse(e: El, doc: i64) -> El {
    e.drag_out(move |s: &Etat| s.rech.reponse.infos.get(&doc)?.absolu.as_ref().map(|p| DragItem::new().file(p)))
}

pub fn vue(s: &Etat, t: &Theme, boite: El) -> El {
    let Some(c) = &s.cible else { return el() };
    let trait_ = || el().w_full().h(1.).my(4.).fill(t.trait_.alpha(0.6));
    // Une seconde fenêtre n'a ni liste ni champ, et n'en ouvre pas d'autre.
    let (ici, liste) = (c.chemin.is_some(), !s.seconde());
    boite.w(340.).padding(8.).gap(2.).anchored_rect([c.point.x, c.point.y, 0., 0.], Side::Bottom, Align::Start, 2.).role("menu").label(c.titre.clone())
        .children(ici.then(|| entree("m-ouvrir", t!("Open in its application"), None, t).on_press(|s: &mut Etat, tx: &mut Tx| s.dehors(false, tx))))
        .children(liste.then(|| entree("m-fenetre", t!("Open in another window"), Some(t!("Ctrl Return")), t)
            .on_press(|s: &mut Etat, tx: &mut Tx| if let Some(c) = s.du_menu() { s.ouvre_fenetre(c.doc, c.page, tx) })))
        .children(ici.then(|| entree("m-dossier", if cfg!(target_os = "macos") { t!("Show in Finder") } else { t!("Show in its folder") }, None, t).on_press(|s: &mut Etat, tx: &mut Tx| s.dehors(true, tx))))
        .children(ici.then(trait_))
        .children(liste.then(|| entree("m-dedans", t!("Search in this document"), Some(t!("Shift Ctrl F")), t)
            .on_press(|s: &mut Etat, tx: &mut Tx| if let Some(c) = s.du_menu() { s.dans_document(c.doc, c.titre, tx) })))
        .children(liste.then(trait_))
        .child(entree("m-lien", if c.page.is_some() { t!("Copy the link to this page") } else { t!("Copy the link") }, None, t)
            .on_press(|s: &mut Etat, tx: &mut Tx| if let Some(c) = s.du_menu() {
                let l = crate::resultats::lien(c.chemin.as_deref(), c.doc, c.page.unwrap_or(1));
                s.copie(l, t!("Link copied."), tx);
            }))
        .children(ici.then(|| entree("m-chemin", t!("Copy the path"), None, t)
            .on_press(|s: &mut Etat, tx: &mut Tx| if let Some(p) = s.du_menu().and_then(|c| c.chemin) { s.copie(p.display().to_string(), t!("Path copied."), tx) })))
}
