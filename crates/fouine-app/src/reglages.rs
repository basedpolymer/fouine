//! Les réglages : leur état, leurs gestes, leur cadre et ses onglets, et l'onglet « Général ».
//! Les autres onglets : `carte.rs` (l'index), `racines.rs` (le premier lancement et les dossiers),
//! `contenus.rs` (ce que Fouine lit), `apropos.rs` (l'assistant, à propos).
use crate::dossiers::{self, Annonce, Avancement, Comptes, Dossier, Dossiers, Ordre};
use crate::etat::{Etat, Panneau};
use crate::theme::{self, Choix, Theme};
use crate::textes::texte;
use crate::vue::{barre, bouton, mot};
use crate::{apropos, carte, contenus, racines, systeme};
use fouine_core::Settings;
use fouine_daemon::protocol::Status;
use rune::{Cursor, El, Key, KeyEvent, ScrollSpec, TextEdit, Tx, col, el, row};
use serde_json::{Value, json};
use std::path::PathBuf;

/// Ce que l'application retient pour elle, à côté de l'index (`fouine.app.json`) : un essai, qui a
/// son propre index, ne touche pas aux choix de tous les jours.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Preferences {
    pub apparence: Choix,
    /// Sans service, mettre l'index à jour à chaque lancement. Le Swift ne le faisait pas.
    pub au_lancement: bool,
    /// L'icône de la zone de notification ; tant qu'elle est là, fermer la fenêtre ne quitte pas.
    pub zone: bool,
    /// Surligner de l'accent de Noctalia plutôt qu’en or, quelles que soient les couleurs.
    pub accent: bool,
    /// Chercher pendant la frappe ; sinon, Entrée cherche. Absent : allumé, comme le Swift.
    pub frappe: bool,
    /// Le raccourci qui ouvre la recherche rapide de partout (Mac).
    pub raccourci: bool,
    /// Chercher aussi dans l'autre langue, français ou anglais, les termes que Fouine connaît.
    pub deux_langues: bool,
}

impl Default for Preferences {
    /// Sans service, la fenêtre met l'index à jour à son ouverture ; avec lui, c'est déjà fait.
    fn default() -> Self { Self { apparence: Choix::Systeme, au_lancement: true, zone: true, accent: false, frappe: true, raccourci: true, deux_langues: true } }
}

impl Preferences {
    fn fichier() -> PathBuf { crate::memoire::a_cote("app.json") }
    pub fn lues() -> Self { Self::de(&std::fs::read(Self::fichier()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(Value::Null)) }
    fn de(v: &Value) -> Self {
        let d = Self::default();
        let oui = |k: &str, defaut: bool| v[k].as_bool().unwrap_or(defaut);
        Self {
            apparence: Choix::TOUS.into_iter().find(|c| v["apparence"] == format!("{:?}", c.0)).map_or(d.apparence, |c| c.0),
            au_lancement: oui("au_lancement", d.au_lancement), zone: oui("zone", d.zone), accent: oui("accent", d.accent),
            frappe: oui("frappe", d.frappe), raccourci: oui("raccourci", d.raccourci), deux_langues: oui("deux_langues", d.deux_langues),
        }
    }
    fn json(&self) -> Value { json!({ "apparence": format!("{:?}", self.apparence), "au_lancement": self.au_lancement, "zone": self.zone, "accent": self.accent, "frappe": self.frappe, "raccourci": self.raccourci, "deux_langues": self.deux_langues }) }
    pub fn garde(&self) -> std::io::Result<()> { std::fs::write(Self::fichier(), self.json().to_string()) }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Onglet { General, Index, Dossiers, Contenus, Assistant, Apropos }
impl Onglet {
    const TOUS: [(Self, &'static str); 6] = [(Self::General, cle!("General")), (Self::Index, cle!("Index")), (Self::Dossiers, cle!("Folders")),
        (Self::Contenus, cle!("Reading")), (Self::Assistant, cle!("Assistant")), (Self::Apropos, cle!("About"))];
}

pub struct Reglages {
    pub prefs: Preferences, pub apparence: Choix, pub noctalia: Option<[Theme; 2]>,
    /// `None` tant que l'index n'a pas répondu ; vide : premier lancement.
    pub dossiers: Option<Vec<Dossier>>, pub avancement: Option<Avancement>, pub(crate) ecrit: Dossiers,
    pub proposes: Vec<(PathBuf, bool)>, pub demon: bool,
    /// Ce que publie le démon, s'il sert cet index.
    pub etat_demon: Option<Box<Status>>,
    pub comptes: Option<Box<Comptes>>,
    /// Les réglages écrits dans l'index, relus après chaque écriture.
    pub base: Option<Settings>,
    pub onglet: Onglet,
    /// Le dossier dont on montre les exclusions, celui qu'on s'apprête à retirer.
    pub deplie: Option<i64>, pub a_retirer: Option<i64>, pub regle: TextEdit,
    /// Des dossiers déposés sur la fenêtre, hors des dossiers lus : on demande avant de les lire.
    pub deposes: Vec<PathBuf>,
    /// Le dossier qu'on renomme, et son nouveau nom en cours.
    pub renomme: Option<i64>, pub nom: TextEdit,
    /// L'arrêt de la passe est demandé, elle finit son document.
    pub arret: bool,
    /// Quand l'application a allumé la mise à jour automatique, et ce qu'a répondu le dernier geste.
    pub allumee_a: Option<f64>, pub reponse_service: Option<Result<bool, String>>, pub service_en_cours: bool,
    /// L'ouverture avec la session, telle que le système la dit.
    pub a_la_connexion: Option<bool>,
    pub notifications: systeme::Notifications,
    pub modele: contenus::Installation,
    /// L'icône de la zone de notification, la petite fenêtre de recherche. `bureau` faux : sans
    /// écran (`--snap`), rien ne se pose chez l'utilisateur.
    #[cfg(target_os = "macos")]
    pub raccourci: Option<Result<rune::ShortcutId, String>>,
    pub zone: Option<systeme::Zone>, pub fenetre_rapide: Option<rune::WindowHandle>, pub fenetre_guide: Option<rune::WindowHandle>, pub bureau: bool,
    /// Le temps qui reste à la passe en cours.
    pub estime: crate::sante::Estimateur,
    /// Le texte de la licence est déplié.
    pub licence: bool,
}

impl Reglages {
    pub fn new(ecrit: Dossiers) -> Self {
        let prefs = Preferences::lues();
        Self { prefs, apparence: prefs.apparence, noctalia: theme::noctalia(), dossiers: None, avancement: None, ecrit,
               proposes: dossiers::proposes(), demon: false, etat_demon: None, comptes: None, base: None, onglet: Onglet::General,
               deplie: None, a_retirer: None, regle: TextEdit::new(""), deposes: vec![], renomme: None, nom: TextEdit::new(""), arret: false, allumee_a: None, reponse_service: None, service_en_cours: false,
               a_la_connexion: None, notifications: systeme::Notifications::default(), modele: contenus::Installation::default(),
               #[cfg(target_os = "macos")]
               raccourci: None,
               zone: None, fenetre_rapide: None, fenetre_guide: None, licence: false, estime: Default::default(), bureau: !std::env::args().any(|a| a.starts_with("--snap") || a.starts_with("--tree") || a.starts_with("--script")) }
    }
}

impl Etat {
    /// Ce que le fil des dossiers raconte.
    pub fn annonce(&mut self, n: Annonce, tx: &mut Tx) {
        tx.instant();
        match n {
            Annonce::Erreur(e) => self.dire(e, tx),
            Annonce::Dossiers(d, base) => {
                let premiers = self.accueil() && !d.is_empty();
                self.reg.dossiers = Some(d);
                self.reg.base = base;
                if premiers { self.focus_recherche(tx); self.relance(); }
            }
            Annonce::Demon(s) => {
                self.reg.demon = s.is_some();
                // Une lecture de scans n'est pas une passe : son arrêt se voit ici.
                if s.as_ref().is_none_or(|s| !s.reading_now && s.pass.is_none()) { self.reg.arret = false; }
                match &s {
                    Some(s) if s.total > 0 => self.reg.estime.observe(&format!("{:?}{:?}", s.phase, s.pass), s.done, s.total, maintenant()),
                    _ => if self.reg.avancement.is_none() { self.reg.estime.oublie() },
                }
                if let Some(s) = &s { self.notifie_si_fini(s); }
                self.reg.etat_demon = s;
            }
            Annonce::Grandi => self.index_grandit(true, tx),
            Annonce::Avancement(a) => {
                let fini = a.is_none() && self.reg.avancement.is_some();
                if a.is_none() { self.reg.arret = false; }
                match a {
                    Some(a) if a.total > 0 => self.reg.estime.observe(&format!("{:?}", a.etape), a.fait, a.total, maintenant()),
                    _ => if !self.reg.demon { self.reg.estime.oublie() },
                }
                self.reg.avancement = a;
                self.index_grandit(fini, tx);
            }
            Annonce::Index(c) => self.reg.comptes = Some(c),
            Annonce::Lien(a) => self.suit_lien(a, tx),
            Annonce::Service(r) => {
                self.reg.service_en_cours = false;
                if r == Ok(true) { self.reg.allumee_a = Some(maintenant()); }
                self.reg.reponse_service = Some(r);
            }
        }
        self.zone_suit();
    }

    pub fn accueil(&self) -> bool { self.reg.dossiers.as_ref().is_some_and(Vec::is_empty) }
    pub fn ordonne(&mut self, o: Ordre) {
        if matches!(o, Ordre::Arret) { self.reg.arret = true; }
        self.reg.ecrit.ordonne(o);
    }
    pub fn habille(&mut self, c: Choix, tx: &mut Tx) {
        self.reg.apparence = c;
        self.change(|p| p.apparence = c, tx);
    }
    /// Change une préférence et l'écrit.
    pub fn change(&mut self, f: impl FnOnce(&mut Preferences), tx: &mut Tx) {
        let avant = self.reg.prefs;
        f(&mut self.reg.prefs);
        if self.reg.prefs.zone != avant.zone { self.zone_change(tx); }
        self.habille_autres();
        if let Err(e) = self.reg.prefs.garde() { self.dire(t!("Choice not saved: {error}", error = e), tx); }
    }
    /// Un réglage de l'index : il s'écrit dans la base, où le démon et la commande le lisent aussi.
    pub fn regle_base(&mut self, spec: &'static fouine_core::settings::Spec, valeur: String) { self.ordonne(Ordre::Reglage(spec, valeur)); }

    /// Accueil et réglages : seules leurs propres touches comptent. `None` : ce n'est pas pour eux.
    pub fn touche_reglages(&mut self, e: &KeyEvent, tx: &mut Tx) -> Option<bool> {
        // Partout : Ctrl Q quitte, Ctrl W ferme la fenêtre (qui se cache si l'icône reste).
        match e.key {
            Key::Command('q') => { tx.quit(); return Some(true) }
            Key::Command('w') => { self.ferme_fenetre(tx); return Some(true) }
            Key::Function(1) | Key::Command('?') => { self.guide(tx); return Some(true) }
            _ => {}
        }
        if !(self.accueil() || self.panneau == Some(Panneau::Reglages)) {
            if e.key != Key::Command(',') { return None }
            self.bascule(Panneau::Reglages);
            return Some(true)
        }
        match (&e.key, e.mods.cmd) {
            (Key::Escape, _) if self.reg.renomme.is_some() => self.reg.renomme = None,
            (Key::Command(','), _) | (Key::Escape, _) if !self.accueil() => {
                if self.reg.a_retirer.take().is_none() { self.ferme_reglages(tx); }
            }
            _ => return Some(false),
        }
        Some(true)
    }
    /// La palette a pu changer depuis le lancement, l'ouverture avec la session aussi.
    pub fn ouvre_reglages(&mut self) {
        self.reg.noctalia = theme::noctalia();
        self.rech.saisie.focused = false;
        self.reg.reponse_service = None;
        // Le bureau répond en quelques dizaines de ms : la fenêtre s'ouvre sans l'attendre.
        if let Some(h) = crate::poignee() {
            std::thread::spawn(move || {
                let (connexion, serveur) = (systeme::a_la_connexion(), systeme::Notifications::serveur());
                h.update(move |s: &mut Etat, _| { s.reg.a_la_connexion = connexion; s.reg.notifications.serveur = serveur; });
            });
        }
        self.ordonne(Ordre::Recompte);
    }
    /// Ouvre les réglages sur un onglet.
    pub fn reglages_sur(&mut self, o: Onglet) {
        if self.panneau != Some(Panneau::Reglages) { self.bascule(Panneau::Reglages); }
        self.reg.onglet = o;
    }
    pub fn ferme_reglages(&mut self, tx: &mut Tx) {
        (self.panneau, self.reg.deplie, self.reg.a_retirer) = (None, None, None);
        self.reg.deposes.clear();
        self.reg.renomme = None;
        self.focus_recherche(tx);
    }
}

pub fn maintenant() -> f64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0., |d| d.as_secs_f64()) }

// Les pièces des réglages

/// Le geste principal d'un écran : plein, à l'encre.
pub fn plein(cle: &str, nom: &str, t: &Theme) -> El {
    row().key(cle).role("button").label(nom).focusable(true).h(36.).px(15.).center().radius(6.).fill(t.encre).cursor(Cursor::Pointer).child(mot(nom, theme::FORT, t.papier))
}
pub fn titre(nom: &str, t: &Theme) -> El { mot(nom, theme::FORT, t.encre) }
pub fn aide(texte: impl Into<String>, t: &Theme) -> El { mot(texte, theme::PETIT, t.doux).wrap().w_full() }
pub fn trait_(t: &Theme) -> El { el().w_full().h(1.).fill(t.trait_) }

/// Une case à cocher, son libellé et, dessous, ce qu'elle fait. `actif` faux : grisée.
pub fn case(cle: &str, nom: &str, oui: bool, actif: bool, t: &Theme) -> El {
    let encre = if actif { t.encre } else { t.doux };
    row().key(cle).role("checkbox").label(nom).checked(oui).aria_disabled(!actif).focusable(actif).w_full().py(4.).gap(10.).items_center().cursor(if actif { Cursor::Pointer } else { Cursor::Default })
        .child(row().size(18., 18.).center().radius(4.).border(1.5, if oui { encre } else { t.doux }).fill(if oui { encre } else { t.papier })
            .children(oui.then(|| mot("✓", theme::PETIT_FORT, t.papier))))
        .child(mot(nom, theme::CORPS, encre).wrap().grow(1.).min_w(0.))
}

/// Un choix parmi quelques-uns, en pastilles.
pub fn pastille(cle: String, nom: &str, ici: bool, t: &Theme) -> El {
    row().key(cle).role("radio").label(nom).checked(ici).focusable(true).h(32.).px(13.).center().radius(6.).cursor(Cursor::Pointer)
        .fill(if ici { t.encre } else { t.papier }).border(1., if ici { t.encre } else { t.trait_ })
        .child(mot(nom, theme::CORPS, if ici { t.papier } else { t.encre }))
}

/// Un réglage que l'environnement impose : la base ne compte pas, on le dit.
pub fn impose(s: &Etat, spec: &fouine_core::settings::Spec) -> bool {
    s.reg.base.as_ref().is_some_and(|b| b.get(spec).1 == fouine_core::settings::Origin::Environment)
}
pub fn note_imposee(spec: &fouine_core::settings::Spec, t: &Theme) -> El {
    aide(t!("Set by {variable}: remove the variable to change it here.", variable = spec.env), t)
}

// Le cadre

pub fn panneau(s: &Etat, t: &Theme, boite: El, (l, h): (f32, f32)) -> El {
    let large = (l - 40.).min(700.);
    let haut = (h - 60.).min(780.);
    let onglets = Onglet::TOUS.into_iter().map(|(o, nom)| {
        let ici = s.reg.onglet == o;
        col().key(format!("onglet-{nom}")).role("tab").label(texte(nom)).checked(ici).focusable(true).pb(6.).cursor(Cursor::Pointer)
            .border_sides([0., 0., 2., 0.], if ici { t.encre } else { t.encre.alpha(0.) })
            .child(mot(texte(nom), if ici { theme::FORT } else { theme::CORPS }, if ici { t.encre } else { t.doux }))
            .on_press(move |s: &mut Etat| s.reg.onglet = o)
    });
    let corps = match s.reg.onglet {
        Onglet::General => general(s, t),
        Onglet::Index => carte::onglet(s, t),
        Onglet::Dossiers => racines::onglet(s, t),
        Onglet::Contenus => contenus::onglet(s, t),
        Onglet::Assistant => apropos::assistant(s, t),
        Onglet::Apropos => apropos::onglet(s, t),
    };
    boite.absolute((l - large) / 2., ((h - haut) / 2.).max(20.)).w(large).max_h(haut)
        .child(row().w_full().px(26.).pt(20.).pb(10.).justify_between().items_center().child(mot(t!("Settings"), theme::TITRE, t.encre))
            .child(bouton("fermer", t!("Close"), t).on_press(|s: &mut Etat, tx: &mut Tx| s.ferme_reglages(tx))))
        .child(row().key("onglets").role("tablist").w_full().px(26.).gap(16.).flex_wrap().border_sides([0., 0., 1., 0.], t.trait_).children(onglets))
        .child(barre(col().key(format!("defile-{:?}", s.reg.onglet)).scroll(ScrollSpec { stick_bottom: false }).w_full().max_h(haut - 110.)
            .child(col().w_full().px(26.).pt(18.).pb(26.).gap(14.).child(corps)), t).w_full())
}

// Général

fn general(s: &Etat, t: &Theme) -> El {
    let p = s.reg.prefs;
    let habits = Choix::TOUS.into_iter().filter(|c| c.0 != Choix::Noctalia || s.reg.noctalia.is_some()).map(|(c, nom)| {
        pastille(format!("app-{nom}"), texte(nom), s.reg.apparence == c, t).on_press(move |s: &mut Etat, tx: &mut Tx| s.habille(c, tx))
    });
    let mut c = col().w_full().gap(10.)
        .child(titre(t!("Appearance"), t)).child(row().role("radiogroup").gap(8.).flex_wrap().children(habits));
    // L’or d’office ; l'accent de Noctalia sur demande, avec ses couleurs ou non.
    if s.reg.noctalia.is_some() {
        c = c.child(case("accent", t!("Highlight with the Noctalia accent instead of gold"), p.accent, true, t)
            .on_press(|s: &mut Etat, tx: &mut Tx| s.change(|p| p.accent ^= true, tx)));
    }
    c = c.child(trait_(t)).child(titre(t!("Search"), t))
        .child(case("frappe", t!("Search as I type"), p.frappe, true, t).on_press(|s: &mut Etat, tx: &mut Tx| s.change(|p| p.frappe ^= true, tx)))
        .child(aide(t!("Off, the search starts when you press Return."), t))
        .child(case("deux-langues", t!("Also search in the other language"), p.deux_langues, true, t).on_press(|s: &mut Etat, tx: &mut Tx| s.regle_deux_langues(tx)))
        .child(aide(t!("“transition vitreuse” also finds “glass transition”, and the other way round. Only French and English, and only the terms Fouine knows."), t));
    c = c.child(trait_(t)).child(titre(t!("Fouine on this computer"), t))
        .child(case("zone", if cfg!(target_os = "macos") { t!("Keep Fouine in the menu bar") } else { t!("Keep Fouine in the system tray") }, p.zone, true, t).on_press(|s: &mut Etat, tx: &mut Tx| s.change(|p| p.zone ^= true, tx)))
        .child(aide(t!("The small icon lets you search your documents and open Fouine. It also shows what the index is doing. While it is there, closing the window no longer quits Fouine."), t))
        .child(match s.reg.a_la_connexion {
            Some(oui) => case("connexion", t!("Open Fouine at login"), oui, true, t).on_press(|s: &mut Etat, tx: &mut Tx| s.ouvre_a_la_connexion(tx)),
            None => case("connexion", t!("Open Fouine at login"), false, false, t),
        })
        .child(aide(if cfg!(target_os = "macos") { t!("Fouine starts with your session and stays in the menu bar, without opening a window.") }
            else { t!("Fouine starts with your session and stays in the system tray, without opening a window.") }, t))
        .child(case("lancement", t!("Update the index each time Fouine opens"), p.au_lancement, true, t).on_press(|s: &mut Etat, tx: &mut Tx| s.change(|p| p.au_lancement ^= true, tx)))
        .child(aide(t!("Only while automatic index updates are off: otherwise the index is always up to date."), t))
        .child(trait_(t)).child(systeme::reglage_notifications(s, t))
        .child(trait_(t)).child(systeme::reglage_raccourci(s, t));
    c
}

#[cfg(test)]
mod tests {
    use super::Preferences;

    #[test]
    fn une_preference_jamais_ecrite_garde_sa_valeur_d_office() {
        // Une installation neuve cherche pendant la frappe ; une mise à jour n'éteint rien.
        let p = Preferences::de(&serde_json::json!({ "zone": false }));
        assert!(p.frappe && p.deux_langues && p.au_lancement && !p.zone && !p.accent);
        let p = Preferences::de(&serde_json::json!({ "frappe": false }));
        assert!(!p.frappe);
        assert!(!Preferences::de(&p.json()).frappe, "le choix survit à la fermeture");
    }
}
