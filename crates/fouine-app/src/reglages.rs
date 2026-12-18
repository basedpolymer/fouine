//! Le premier lancement et les réglages : les dossiers, ce qu'on y laisse de côté, l'apparence.
use crate::dossiers::{self, Annonce, Avancement, Dossier, Dossiers, Etape, Ordre};
use crate::etat::{Etat, Panneau};
use crate::theme::{self, Choix, Theme};
use crate::textes::{nombre, texte};
use crate::vue::{barre, bouton, lien, mot};
use fouine_crawl::policy;
use rune::{Cursor, El, FileDialogOptions, Key, KeyEvent, ScrollSpec, TextEdit, Tx, col, el, row, text_input};
use std::path::PathBuf;

pub struct Reglages {
    pub apparence: Choix, pub noctalia: Option<[Theme; 2]>,
    /// `None` tant que l'index n'a pas répondu ; vide : premier lancement.
    pub dossiers: Option<Vec<Dossier>>, pub avancement: Option<Avancement>, ecrit: Dossiers,
    pub proposes: Vec<(PathBuf, bool)>, pub demon: bool,
    /// Le dossier dont on montre les exclusions, celui qu'on s'apprête à retirer.
    pub deplie: Option<i64>, pub a_retirer: Option<i64>, pub regle: TextEdit,
}

impl Reglages {
    pub fn new(ecrit: Dossiers) -> Self {
        Self { apparence: Choix::lu(), noctalia: theme::noctalia(), dossiers: None, avancement: None, ecrit, proposes: dossiers::proposes(),
               demon: false, deplie: None, a_retirer: None, regle: TextEdit::new("") }
    }
}

impl Etat {
    /// Ce que le fil des dossiers raconte.
    pub fn annonce(&mut self, n: Annonce, tx: &mut Tx) {
        tx.instant();
        match n {
            Annonce::Erreur(e) => self.dire(e, tx),
            Annonce::Dossiers(d) => {
                let premiers = self.accueil() && !d.is_empty();
                self.reg.dossiers = Some(d);
                if premiers { self.focus_recherche(tx); self.relance(); }
            }
            Annonce::Demon(oui) => self.reg.demon = oui,
            Annonce::Grandi => self.index_grandit(true, tx),
            Annonce::Avancement(a) => {
                let fini = a.is_none() && self.reg.avancement.is_some();
                self.reg.avancement = a;
                self.index_grandit(fini, tx);
            }
        }
    }

    pub fn accueil(&self) -> bool { self.reg.dossiers.as_ref().is_some_and(Vec::is_empty) }
    pub fn ordonne(&mut self, o: Ordre) { self.reg.ecrit.ordonne(o); }
    pub fn commence(&mut self, tx: &mut Tx) {
        let v: Vec<PathBuf> = self.reg.proposes.iter().filter(|p| p.1).map(|p| p.0.clone()).collect();
        if v.is_empty() { return self.dire(t!("Tick at least one folder.").into(), tx) }
        self.ordonne(Ordre::Ajoute(v));
    }
    /// Le sélecteur du bureau. Au premier lancement il coche, ensuite il ajoute.
    pub fn choisit_dossier(&mut self, tx: &mut Tx) {
        let o = FileDialogOptions { title: t!("Folders to read").into(), confirm_label: Some(t!("Choose").into()), ..Default::default() };
        tx.open_folders(o, |s: &mut Self, r, tx| match r {
            Ok(Some(v)) => {
                let mut bons = vec![];
                for p in v { match dossiers::permis(&p) { Ok(p) => bons.push(p), Err(e) => s.dire(e, tx) } }
                if bons.is_empty() { return }
                if !s.accueil() { return s.ordonne(Ordre::Ajoute(bons)) }
                for p in bons {
                    match s.reg.proposes.iter_mut().find(|x| x.0 == p) { Some(x) => x.1 = true, None => s.reg.proposes.insert(0, (p, true)) }
                }
            }
            Ok(None) => {}
            Err(e) => s.dire(t!("The folder chooser does not open: {error}", error = e), tx),
        });
    }
    pub fn exclut(&mut self, tx: &mut Tx) {
        let (Some(id), r) = (self.reg.deplie, self.reg.regle.text.trim().to_owned()) else { return };
        if r.is_empty() { return }
        if let Err(e) = fouine_crawl::StoredRules::canonical(&r) {
            let _ = e;
            return self.dire(t!("“{rule}” names neither a folder, nor a file, nor an ending.", rule = r), tx)
        }
        self.ordonne(Ordre::Exclus(id, r));
        self.reg.regle = TextEdit::new("");
        self.reg.regle.focused = true;
    }
    pub fn habille(&mut self, c: Choix, tx: &mut Tx) {
        self.reg.apparence = c;
        if let Err(e) = c.garde() { self.dire(t!("Choice not saved: {error}", error = e), tx); }
    }

    /// Accueil et réglages : seules leurs propres touches comptent. `None` : ce n'est pas pour eux.
    pub fn touche_reglages(&mut self, e: &KeyEvent, tx: &mut Tx) -> Option<bool> {
        if !(self.accueil() || self.panneau == Some(Panneau::Reglages)) {
            if e.key != Key::Command(',') { return None }
            self.bascule(Panneau::Reglages);
            return Some(true)
        }
        match (&e.key, e.mods.cmd) {
            (Key::Command('q' | 'w'), _) => tx.quit(),
            (Key::Command(','), _) | (Key::Escape, _) if !self.accueil() => {
                if self.reg.a_retirer.take().is_none() { self.ferme_reglages(tx); }
            }
            _ => return Some(false),
        }
        Some(true)
    }
    /// La palette a pu changer depuis le lancement.
    pub fn ouvre_reglages(&mut self) { self.reg.noctalia = theme::noctalia(); self.rech.saisie.focused = false; }
    pub fn ferme_reglages(&mut self, tx: &mut Tx) {
        (self.panneau, self.reg.deplie, self.reg.a_retirer) = (None, None, None);
        self.rech.saisie.focused = true;
        tx.focus("q", false);
    }
}


const JAMAIS: &str = cle!("Never read, even inside a chosen folder: hidden files, caches, project dependencies, keys and passwords.");

/// Le geste principal d'un écran : plein, à l'encre.
fn plein(cle: &str, nom: &str, t: &Theme) -> El {
    row().key(cle).role("button").label(nom).focusable(true).h(36.).px(15.).center().radius(6.).fill(t.encre).cursor(Cursor::Pointer).child(mot(nom, theme::FORT, t.papier))
}

pub fn accueil(s: &Etat, t: &Theme, l: f32) -> El {
    let home = fouine_core::paths::home();
    let choix = s.reg.proposes.iter().enumerate().map(|(i, (p, oui))| {
        let nom = if *p == home { t!("Your whole home folder").into() } else { p.file_name().map_or_else(|| policy::display(p), |n| n.to_string_lossy().into_owned()) };
        row().key(format!("propose-{i}")).role("checkbox").label(nom.clone()).focusable(true).w_full().px(12.).py(9.).gap(12.).items_center().radius(7.).cursor(Cursor::Pointer)
            .hover(t.encre.alpha(0.05))
            .child(row().size(18., 18.).center().radius(4.).border(1.5, if *oui { t.encre } else { t.doux }).fill(if *oui { t.encre } else { t.papier })
                .children(oui.then(|| mot("✓", theme::PETIT_FORT, t.papier))))
            .child(col().grow(1.).min_w(0.).child(mot(nom, theme::FORT, t.encre).truncate()).child(mot(policy::display(p), theme::PETIT, t.doux).truncate_middle()))
            .on_press(move |s: &mut Etat| s.reg.proposes[i].1 ^= true)
    });
    let page = col().w((l - 48.).min(620.)).fill(t.papier).radius(3.).shadow(1., 3., rune::Color::BLACK.alpha(0.16)).px(44.).py(38.).gap(18.)
        .child(mot(t!("Which folders should Fouine read?"), theme::TITRE, t.encre))
        .child(mot(t!("Fouine reads your documents once, then finds any word in them, at the right page. Everything stays on this machine, and none of your files is changed."), theme::CORPS, t.encre).wrap().w_full())
        .child(col().w_full().gap(2.).children(choix))
        .child(row().w_full().gap(10.).items_center().flex_wrap()
            .child(plein("commencer", t!("Read these folders"), t).on_press(|s: &mut Etat, tx: &mut Tx| s.commence(tx)))
            .child(bouton("autre", t!("Choose another folder…"), t).h(36.).on_press(|s: &mut Etat, tx: &mut Tx| s.choisit_dossier(tx))))
        .child(mot(texte(JAMAIS), theme::PETIT, t.doux).wrap().w_full());
    barre(col().key("accueil").scroll(ScrollSpec { stick_bottom: false }).w_full().grow(1.).min_h(0.).items_center().py(56.).child(page), t).w_full().grow(1.).min_h(0.)
}

pub fn panneau(s: &Etat, t: &Theme, boite: El, (l, h): (f32, f32)) -> El {
    let large = (l - 40.).min(680.);
    let haut = (h - 60.).min(760.);
    let titre = |nom: &str| mot(nom, theme::FORT, t.encre);
    let mut dossiers = col().w_full().gap(10.);
    for d in s.reg.dossiers.iter().flatten() { dossiers = dossiers.child(dossier(s, d, t)); }
    let mut gestes = row().w_full().gap(10.).items_center().flex_wrap().child(bouton("ajouter", t!("Add a folder…"), t).on_press(|s: &mut Etat, tx: &mut Tx| s.choisit_dossier(tx)));
    gestes = match avancement(s, t) {
        Some(a) => gestes.child(a),
        None => gestes.child(bouton("relire", t!("Update now"), t).on_press(|s: &mut Etat| s.ordonne(Ordre::Passe))),
    };
    let habits = Choix::TOUS.into_iter().filter(|c| c.0 != Choix::Noctalia || s.reg.noctalia.is_some()).map(|(c, nom)| {
        let nom = texte(nom);
        let ici = s.reg.apparence == c;
        row().key(format!("app-{nom}")).role("radio").label(nom).focusable(true).h(32.).px(13.).center().radius(6.).cursor(Cursor::Pointer)
            .fill(if ici { t.encre } else { t.papier }).border(1., if ici { t.encre } else { t.trait_ })
            .child(mot(nom, theme::CORPS, if ici { t.papier } else { t.encre })).on_press(move |s: &mut Etat, tx: &mut Tx| s.habille(c, tx))
    });
    let corps = col().w_full().px(26.).pb(26.).gap(14.)
        .child(titre(t!("Folders read"))).child(dossiers).child(gestes).child(demon(s, t))
        .child(mot(texte(JAMAIS), theme::PETIT, t.doux).wrap().w_full())
        .child(el().w_full().h(1.).fill(t.trait_))
        .child(titre(t!("Appearance"))).child(row().role("radiogroup").gap(8.).flex_wrap().children(habits));
    boite.absolute((l - large) / 2., ((h - haut) / 2.).max(20.)).w(large).max_h(haut)
        .child(row().w_full().px(26.).pt(20.).pb(14.).justify_between().items_center().child(mot(t!("Settings"), theme::TITRE, t.encre))
            .child(bouton("fermer", t!("Close"), t).on_press(|s: &mut Etat, tx: &mut Tx| s.ferme_reglages(tx))))
        .child(barre(col().key("defile-reglages").scroll(ScrollSpec { stick_bottom: false }).w_full().max_h(haut - 70.).child(corps), t).w_full())
}

/// Qui tient l'index à jour. L'application n'installe pas le démon : elle dit comment.
fn demon(s: &Etat, t: &Theme) -> El {
    if s.reg.demon { return mot(t!("Automatic updates are on: the index follows your files, even when Fouine is closed."), theme::PETIT, t.doux).wrap().w_full().key("demon") }
    col().key("demon").w_full().gap(6.)
        .child(mot(t!("Automatic updates are off: the index is updated when Fouine starts. To have it follow your files at all times:"), theme::PETIT, t.doux).wrap().w_full())
        .child(row().gap(10.).items_center().child(row().px(9.).py(4.).radius(5.).fill(t.bureau).child(mot(INSTALLE, theme::PETIT_CODE, t.encre).selectable(true)))
            .child(lien("copie-installe".into(), t!("Copy"), t).on_press(|s: &mut Etat, tx: &mut Tx| s.copie(INSTALLE.into(), t!("Command copied."), tx))))
}
const INSTALLE: &str = "fouine daemon install";

fn dossier(s: &Etat, d: &Dossier, t: &Theme) -> El {
    let id = d.id;
    let mut etat = vec![tn!(d.docs, "{n} document", "{n} documents")];
    // Pendant une passe, c'est elle qui donne le compte exact.
    if d.attente > 0 && s.reg.avancement.is_none() { etat.push(tn!(d.attente, "{n} to read", "{n} to read")); }
    if d.refuses > 0 { etat.push(tn!(d.refuses, "{n} without readable text", "{n} without readable text")); }
    let nb = d.regles.len() as i64;
    let exclusions = if nb == 0 { t!("Exclusions").into() } else { tn!(nb, "{n} exclusion", "{n} exclusions") };
    let mut e = col().key(format!("dossier{id}")).w_full().px(14.).py(12.).gap(6.).radius(7.).border(1., t.trait_)
        .child(row().w_full().gap(14.).items_center()
            .child(col().grow(1.).min_w(0.).child(mot(d.nom.clone(), theme::FORT, t.encre).truncate()).child(mot(d.chemin.clone(), theme::PETIT, t.doux).truncate_middle()))
            .child(lien(format!("excl{id}"), exclusions, t).on_press(move |s: &mut Etat| { s.reg.deplie = if s.reg.deplie == Some(id) { None } else { Some(id) }; s.reg.regle.clear(); }))
            .child(lien(format!("retire{id}"), t!("Remove"), t).on_press(move |s: &mut Etat| s.reg.a_retirer = Some(id))))
        .child(mot(etat.join(", "), theme::PETIT, t.doux));
    if let Some(x) = d.souci { e = e.child(mot(texte(x), theme::PETIT_FORT, t.encre).wrap().w_full()); }
    if s.reg.a_retirer == Some(id) {
        e = e.child(row().key("confirme").w_full().pt(6.).gap(10.).items_center().flex_wrap()
            .child(mot(t!("Fouine forgets this folder; your files stay where they are."), theme::CORPS, t.encre).wrap())
            .child(plein("oui-retirer", t!("Remove"), t).h(32.).on_press(move |s: &mut Etat| { s.reg.a_retirer = None; s.ordonne(Ordre::Retire(id)); }))
            .child(bouton("non-retirer", t!("Keep"), t).on_press(|s: &mut Etat| s.reg.a_retirer = None)));
    }
    if s.reg.deplie == Some(id) {
        let regles = d.regles.iter().enumerate().map(|(i, (r, a_nous))| {
            let nom = r.clone();
            let p = row().key(format!("regle-{i}")).h(28.).px(9.).gap(7.).center().radius(5.).fill(t.bureau).child(mot(nom.clone(), theme::PETIT_CODE, t.encre));
            if !*a_nous { return p.child(mot(".fouineignore", theme::PETIT, t.doux)) }
            p.child(mot("×", theme::PETIT, t.doux)).role("button").label(t!("Stop excluding {rule}", rule = nom)).focusable(true).cursor(Cursor::Pointer)
                .on_press(move |s: &mut Etat| s.ordonne(Ordre::Inclus(id, nom.clone())))
        });
        e = e.child(col().key("exclusions").w_full().pt(6.).gap(8.)
            .children((nb > 0).then(|| row().key("regles").w_full().gap(6.).flex_wrap().children(regles)))
            .child(row().key("nouvelle").w_full().gap(8.)
                .child(row().grow(1.).min_w(0.).h(32.).px(10.).items_center().radius(6.).fill(t.papier).border(1., t.trait_)
                    .child(text_input(&s.reg.regle, theme::CORPS).key("regle").label(t!("New exclusion")).grow(1.).min_w(0.).color(t.encre).caret(t.encre, t.surligneur.alpha(0.55))
                        .placeholder(t!("Archives/   *.log   draft.txt"), t.doux).on_edit(|s: &mut Etat| &mut s.reg.regle).on_submit(|s: &mut Etat, tx| s.exclut(tx))))
                .child(bouton("exclure", t!("Exclude"), t).on_press(|s: &mut Etat, tx: &mut Tx| s.exclut(tx))))
            .child(mot(t!("A folder ends with “/”, and “*” stands for anything. What is excluded leaves the index, not your disk."), theme::PETIT, t.doux).wrap().w_full().key("aide-regle")));
    }
    e
}

/// Où en est la passe, en toutes lettres et d'un trait.
pub fn avancement(s: &Etat, t: &Theme) -> Option<El> {
    let a = s.reg.avancement?;
    let dit = match a.etape {
        Etape::Parcours => t!("Looking through the folders…").into(),
        Etape::Lecture => t!("{done} / {total} read", done = nombre(a.fait as i64), total = nombre(a.total as i64)),
        Etape::Rangement => t!("Tidying up the index…").into(),
        Etape::Attente => t!("Another program is writing to the index…").into(),
    };
    let part = if a.total == 0 { 0. } else { a.fait as f32 / a.total as f32 };
    Some(row().key("avancement").role("status").gap(10.).items_center().child(mot(dit, theme::PETIT, t.encre))
        .children((a.etape == Etape::Lecture).then(|| el().w(96.).h(4.).radius(2.).fill(t.trait_).child(el().absolute(0., 0.).w(96. * part).h(4.).radius(2.).fill(t.encre)))))
}
