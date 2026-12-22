//! Un second document à côté du premier, dans sa propre fenêtre : la page de la fenêtre principale, sans
//! la liste. Elle a son état, son fil de lecture et son dessinateur ; la mémoire des pages lues est la même.
use crate::dessin::File;
use crate::dossiers::Dossiers;
use crate::etat::Etat;
use crate::moteur::Nouvelle;
use crate::recherche::Recherche;
use crate::resultats::Groupe;
use crate::theme::{self, Theme};
use crate::{page, vue};
use rune::{App, AppHandle, AppSpec, Cx, El, Key, KeyEvent, PointerButton, Transition, Tx, WindowSpec, col, open_window};

type Poignee = AppHandle<Etat>;

/// Les fenêtres vues de celle-ci.
#[derive(Default)]
pub struct Fenetres {
    /// Elle-même : de quoi changer l'état depuis un rappel qui n'y a pas accès.
    pub moi: Option<Poignee>,
    /// Dans une seconde fenêtre : la principale, et le document montré ici.
    principale: Option<(Poignee, i64)>,
    /// Dans la principale, les documents ouverts à côté.
    autres: Vec<(i64, Poignee)>,
}

impl Fenetres {
    #[cfg(test)]
    pub fn ouverts(&self) -> Vec<i64> { self.autres.iter().map(|x| x.0).collect() }
}

impl Etat {
    pub fn seconde(&self) -> bool { self.fen.principale.is_some() }

    /// Montre ce document dans une seconde fenêtre, à cette page (`None` : la page trouvée, sinon la dernière
    /// lue). Déjà ouvert à côté, sa fenêtre revient devant.
    pub fn ouvre_fenetre(&mut self, doc: i64, page: Option<u32>, _tx: &mut Tx) {
        let Some(moi) = self.fen.moi.clone().filter(|_| !self.seconde()) else { return };
        self.valide();
        let r = &self.rech.reponse;
        let groupe = r.groupes.iter().find(|g| g.doc == doc).cloned();
        let page = page.or_else(|| groupe.as_ref().filter(|_| !r.vide).map(|g| g.page));
        let (tape, requete) = (self.rech.faite().to_owned(), r.requete.clone());
        if let Some((_, h)) = self.fen.autres.iter().find(|x| x.0 == doc) {
            h.update(move |s, _| { s.rech = Recherche::a_cote(&tape, requete, groupe); s.ouvre(doc, page); });
            h.open();
            return h.focus()
        }
        let app = App::new(AppSpec {
            fonts: theme::POLICES, families: theme::FAMILLES, min_size: Some((480., 420.)),
            poll: Some(|s: &mut Etat, t, tx| s.horloge(t) | s.suit_lecteur(t, tx)),
            ..AppSpec::new("Fouine", TAILLE, || unreachable!("App::init builds the state"), vue_seconde)
        }).chrome(vue::TITREE);
        let h = app.handle();
        let s = self.compagne(&h, moi, doc, page, groupe);
        self.fen.autres.push((doc, h));
        let app = app.init(move || s).on_key_capture(Etat::touche_seconde)
            .on_close(|s, _| s.part())
            .on_quit(|s, _| s.ecrit_pages(f64::MAX));
        open_window(WindowSpec::from_app(format!("document-{doc}"), app));
    }

    /// L'état d'une seconde fenêtre : les mots cherchés, les réglages et les pages lues de celle-ci.
    pub fn compagne(&self, h: &Poignee, moi: Poignee, doc: i64, page: Option<u32>, groupe: Option<Groupe>) -> Self {
        let (a, b, p) = (h.clone(), h.clone(), moi.clone());
        let dessins = File::default();
        dessins.demarre(move |r| a.update(move |s, tx| s.dessin(r, tx)));
        let moteur = self.moteur.a_cote(move |n| match n {
            // Le carnet est dans la liste de la principale.
            Nouvelle::Carnet(_) => p.update(move |s, tx| s.recoit(n, tx)),
            n => b.update(move |s, tx| { s.recoit(n, tx); if let Some(d) = &s.lect.doc { tx.set_title(d.titre.clone()); } }),
        });
        let mut s = Etat::avec(moteur, dessins, Dossiers::muet(), Recherche::a_cote(self.rech.faite(), self.rech.reponse.requete.clone(), groupe));
        (s.reg.prefs, s.reg.apparence, s.reg.noctalia) = (self.reg.prefs, self.reg.apparence, self.reg.noctalia);
        s.lect.pages = self.lect.pages.clone();
        s.fen = Fenetres { moi: Some(h.clone()), principale: Some((moi, doc)), autres: vec![] };
        s.ouvre(doc, page);
        s
    }

    /// Une seconde fenêtre se ferme : plus de son, plus de fil ni de dessinateur pour elle.
    fn part(&mut self) {
        self.tait();
        self.ecrit_pages(f64::MAX);
        self.moteur.finit();
        self.dessins.finit();
        if let Some((p, doc)) = &self.fen.principale { let doc = *doc; p.update(move |s, _| s.fen.autres.retain(|x| x.0 != doc)); }
    }
    /// La principale se ferme ou se cache : tout se ferme avec elle.
    pub fn ferme_autres(&mut self) { for (_, h) in self.fen.autres.drain(..) { h.close(); } }
    /// Un seul enregistrement joue à la fois, quelle que soit sa fenêtre.
    pub fn joue_seul(&self) {
        match &self.fen.principale {
            Some((p, doc)) => { let doc = *doc; p.update(move |s, _| { s.suspend(); s.suspend_autres(Some(doc)); }) }
            None => self.suspend_autres(None),
        }
    }
    fn suspend_autres(&self, sauf: Option<i64>) { for (_, h) in self.fen.autres.iter().filter(|x| Some(x.0) != sauf) { h.update(|s, _| s.suspend()); } }
    /// Les couleurs choisies dans les réglages, pour les secondes fenêtres aussi.
    pub fn habille_autres(&self) {
        for (_, h) in &self.fen.autres {
            let (prefs, apparence, noctalia) = (self.reg.prefs, self.reg.apparence, self.reg.noctalia);
            h.update(move |s, _| (s.reg.prefs, s.reg.apparence, s.reg.noctalia) = (prefs, apparence, noctalia));
        }
    }

    /// Les touches de la page, avant celles de la recherche.
    pub fn touche_page(&mut self, e: &KeyEvent, tx: &mut Tx) -> Option<bool> {
        match (&e.key, e.mods.cmd, e.mods.shift) {
            // Le document choisi dans la liste, ou celui qu'on lit : à la page qu'il montre.
            (Key::Enter, true, false) => { let doc = self.choisi()?; self.ouvre_a_cote(doc, tx); }
            (Key::Command('C' | 'c'), _, true) => self.copie_reference(tx),
            _ => return None,
        }
        Some(true)
    }
    /// Celui qu'on lit s'ouvre à la page qu'il montre.
    pub fn ouvre_a_cote(&mut self, doc: i64, tx: &mut Tx) {
        let page = self.lect.doc.as_ref().filter(|d| d.id == doc).map(|_| self.lect.page);
        self.ouvre_fenetre(doc, page, tx);
    }

    /// Sans liste ni champ : ce qui se lit, se cite et se garde, comme dans la principale.
    fn touche_seconde(&mut self, e: &KeyEvent, tx: &mut Tx) -> bool {
        match &e.key {
            Key::Escape if self.panneau.take().is_some() => {}
            Key::Escape | Key::Command('w') => if let Some(h) = &self.fen.moi { h.close(); },
            Key::Command('q') => tx.quit(),
            Key::Function(1) | Key::Command('?') => if let Some((p, _)) = &self.fen.principale { p.update(|s, tx| s.guide(tx)); },
            Key::Enter if !e.mods.cmd && tx.focused().is_none() => self.saute(if e.mods.shift { -1 } else { 1 }, tx),
            Key::Command('d' | 'g' | 'G' | 'i' | 'o' | '=' | '+' | '-' | '0' | '[' | ']') | Key::PageDown | Key::PageUp => return self.touche_recherche(e, tx),
            // Pas de liste à parcourir : les flèches et Espace font défiler.
            Key::Up | Key::Down => tx.scroll_to("defile", 0., (self.lect.haut + if e.key == Key::Up { -PAS } else { PAS }).max(0.)),
            Key::Text(x) if x == " " && tx.focused().is_none() => tx.scroll_page("defile", if e.mods.shift { -1 } else { 1 }),
            Key::Left | Key::Right if e.mods.alt => return self.touche_recherche(e, tx),
            _ => return self.touche_page(e, tx).unwrap_or(false),
        }
        true
    }
}

const TAILLE: (f32, f32) = (860., 1000.);
/// Une flèche : trois lignes environ.
const PAS: f32 = 90.;

/// La largeur d'une fenêtre à liste dont la page aurait cette place : la page y règle son en-tête.
fn avec_liste(place: f32) -> f32 { place + (place * 0.23 / 0.77).clamp(250., 400.) }

pub fn vue_seconde(s: &Etat, cx: &mut Cx<Etat>) -> El {
    let t = Theme::de(s.reg.apparence, cx.system_dark(), s.reg.noctalia.as_ref(), s.reg.prefs.accent);
    s.lect.echelle.set(cx.env().scale);
    let mut racine = col().w_full().h_full().fill(t.bureau).transition(Transition::none())
        .children(s.lect.doc.is_some().then(|| page::droite(s, &t, avec_liste(cx.window_size().0))))
        .on_button(|s: &mut Etat, b, tx: &mut Tx| match b {
            PointerButton::Back => { s.revient(false, tx); true }
            PointerButton::Forward => { s.revient(true, tx); true }
            _ => false,
        });
    if let Some(p) = s.panneau { racine = racine.child(vue::voile(p)).child(vue::panneau(s, p, &t, cx.window_size())); }
    vue::dit(s, &t, racine)
}
