//! Les dossiers lus : le premier lancement, l'onglet « Dossiers », ce qu'on y laisse de côté, et un
//! dossier déposé sur la fenêtre.
use crate::dossiers::{self, Dossier, Ordre};
use crate::etat::{Etat, Panneau};
use crate::resultats::Genre;
use crate::reglages::{Onglet, aide, case, plein, titre};
use crate::sante::Souci;
use crate::textes::{nombre, texte};
use crate::planche;
use crate::theme::{self, Theme};
use rune::tok::TextStyle;
use crate::vue::{barre, bouton, lien, mot};
use fouine_crawl::{StoredRules, policy};
use rune::{Cursor, El, FileDialogOptions, ScrollSpec, TextEdit, Tx, col, row, text_input};
use std::path::{Path, PathBuf};

const JAMAIS: &str = cle!("Never read, even inside a chosen folder: hidden files, caches, project dependencies, keys and passwords.");

/// Ce que la règle laisse de côté, en mots.
pub fn phrase(regle: &str) -> String {
    let morceaux = |r: &str| r.trim_matches('/').split('/').collect::<Vec<_>>().join(" › ");
    if regle.ends_with('/') { return t!("The folder “{name}”", name = morceaux(regle)) }
    if regle.trim_start_matches('/').contains('/') { return t!("“{path}” in this folder", path = morceaux(regle)) }
    if let Some(ext) = regle.strip_prefix("*.").filter(|e| !e.contains(['*', '?', '['])) { return t!("Every .{ext} file", ext = ext) }
    if regle.contains(['*', '?', '[']) { return t!("Names like “{pattern}”", pattern = regle) }
    t!("Files named “{name}”", name = regle)
}

/// Pourquoi une exclusion est refusée.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refus { HorsDuDossier, ToutLeDossier, PasUnNom, PremierCaractere }

/// Un dossier choisi dans la racine devient « chemin/ ». La racine elle-même se retire, elle ne s'exclut pas.
pub fn regle_de_dossier(choisi: &Path, racine: &Path) -> Result<String, Refus> {
    let reel = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    let (choisi, racine) = (reel(choisi), reel(racine));
    if choisi == racine { return Err(Refus::ToutLeDossier) }
    let rel = choisi.strip_prefix(&racine).map_err(|_| Refus::HorsDuDossier)?;
    StoredRules::canonical(&format!("{}/", rel.to_str().ok_or(Refus::HorsDuDossier)?)).map_err(|_| Refus::HorsDuDossier)
}

/// Un nom tapé : un seul nom, sans dossier, qui ne commence ni par « ! » ni par « # ».
pub fn regle_de_nom(tape: &str) -> Result<String, Refus> {
    let nom = tape.trim();
    if nom.starts_with(['!', '#']) { return Err(Refus::PremierCaractere) }
    if nom.trim_end_matches('/').contains('/') && !nom.ends_with('/') { return Err(Refus::PasUnNom) }
    StoredRules::canonical(nom).map_err(|_| Refus::PasUnNom)
}

fn refus(r: Refus, racine: &str) -> String {
    match r {
        Refus::HorsDuDossier => t!("Choose a folder inside “{folder}”.", folder = racine),
        Refus::ToutLeDossier => t!("That is the whole folder. To stop reading it, remove it from the list.").into(),
        Refus::PasUnNom => t!("Type one file name, a kind of file (*.log) or a folder (Archives/).").into(),
        Refus::PremierCaractere => t!("A name to skip cannot start with “!” or “#”.").into(),
    }
}

/// Un dossier déposé : sous un dossier lu, on cherche dans celui-là ; ailleurs, on propose de l'ajouter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Depot { Cherche(String), Ajoute(PathBuf), Rien }

pub fn depot(p: &Path, dossiers: &[(String, PathBuf)]) -> Depot {
    if !p.is_dir() { return Depot::Rien }
    // Le dossier lu le plus profond l'emporte.
    match dossiers.iter().filter(|(_, r)| p.starts_with(r)).max_by_key(|(_, r)| r.components().count()) {
        Some((nom, _)) => Depot::Cherche(nom.clone()),
        None => Depot::Ajoute(p.to_path_buf()),
    }
}

impl Etat {
    pub fn commence(&mut self, tx: &mut Tx) {
        let v: Vec<PathBuf> = self.reg.proposes.iter().filter(|p| p.1).map(|p| p.0.clone()).collect();
        if v.is_empty() { return self.dire(t!("Tick at least one folder.").into(), tx) }
        self.lit_apres_accord(v, |s, bons| s.ordonne(Ordre::Ajoute(bons)), tx);
    }
    /// Les dossiers permis vont à `suite`, le refus des autres se dit. Sur un Mac, lire Documents, Bureau ou
    /// Téléchargements fait paraître la demande du système, et la lecture attend la réponse : pas dans le fil de
    /// la fenêtre.
    fn lit_apres_accord(&mut self, v: Vec<PathBuf>, suite: fn(&mut Self, Vec<PathBuf>), tx: &mut Tx) {
        let trie = move |s: &mut Self, v: Vec<Result<PathBuf, String>>, tx: &mut Tx| {
            let mut bons = vec![];
            for p in v { match p { Ok(p) => bons.push(p), Err(e) => s.dire(e, tx) } }
            if !bons.is_empty() { suite(s, bons) }
        };
        let juge = |v: &[PathBuf]| v.iter().map(|p| dossiers::permis(p)).collect::<Vec<_>>();
        match self.fen.moi.clone().filter(|_| cfg!(target_os = "macos")) {
            Some(h) => { std::thread::spawn(move || { let v = juge(&v); h.update(move |s, tx| trie(s, v, tx)); }); }
            None => trie(self, juge(&v), tx),
        }
    }
    /// Le sélecteur du bureau. Au premier lancement il coche, ensuite il ajoute.
    pub fn choisit_dossier(&mut self, tx: &mut Tx) {
        let o = FileDialogOptions { title: t!("Folders to read").into(), confirm_label: Some(t!("Choose").into()), ..Default::default() };
        tx.open_folders(o, |s: &mut Self, r, tx| match r {
            Ok(Some(v)) => s.ajoute(v, tx),
            Ok(None) => {}
            Err(e) => s.dire(t!("The folder chooser does not open: {error}", error = e), tx),
        });
    }
    fn ajoute(&mut self, v: Vec<PathBuf>, tx: &mut Tx) {
        self.lit_apres_accord(v, |s, bons| {
            if !s.accueil() { return s.ordonne(Ordre::Ajoute(bons)) }
            for p in bons {
                match s.reg.proposes.iter_mut().find(|x| x.0 == p) { Some(x) => x.1 = true, None => s.reg.proposes.insert(0, (p, true)) }
            }
        }, tx);
    }
    /// Des fichiers déposés sur la fenêtre : seuls les dossiers comptent.
    pub fn depose(&mut self, v: &[PathBuf], tx: &mut Tx) {
        let lus: Vec<(String, PathBuf)> = self.reg.dossiers.iter().flatten().map(|d| (d.nom.clone(), PathBuf::from(&d.reel))).collect();
        let mut nouveaux = vec![];
        for p in v {
            match depot(p, &lus) {
                Depot::Cherche(nom) => self.filtre((Genre::Dossier, nom), tx),
                Depot::Ajoute(p) => nouveaux.push(p),
                Depot::Rien => {}
            }
        }
        if nouveaux.is_empty() { return }
        // Sur la liste des dossiers, déposer c'est ajouter ; ailleurs, le même geste peut vouloir dire
        // « cherche là-dedans » : on demande, comme le Swift pour un dépôt sur l'icône du Dock.
        if self.accueil() || (self.panneau == Some(Panneau::Reglages) && self.reg.onglet == Onglet::Dossiers) { return self.ajoute(nouveaux, tx) }
        self.reg.deposes = nouveaux;
        self.reglages_sur(Onglet::Dossiers);
    }
    fn exclut(&mut self, tx: &mut Tx) {
        let Some(id) = self.reg.deplie else { return };
        let nom = self.reg.dossiers.iter().flatten().find(|d| d.id == id).map(|d| d.nom.clone()).unwrap_or_default();
        match regle_de_nom(self.reg.regle.text.as_ref()) {
            Ok(r) => { self.ordonne(Ordre::Exclus(id, r)); self.reg.regle = TextEdit::new(""); self.reg.regle.focused = true; }
            Err(_) if self.reg.regle.text.trim().is_empty() => {}
            Err(e) => self.dire(refus(e, &nom), tx),
        }
    }
    /// Un sous-dossier choisi dans le sélecteur, ouvert sur le dossier lu.
    fn exclut_dossier(&mut self, id: i64, tx: &mut Tx) {
        let Some(d) = self.reg.dossiers.iter().flatten().find(|d| d.id == id) else { return };
        let (racine, nom) = (PathBuf::from(&d.reel), d.nom.clone());
        let o = FileDialogOptions { title: t!("Folder to skip").into(), confirm_label: Some(t!("Skip").into()), directory: Some(racine.clone()), ..Default::default() };
        tx.open_folders(o, move |s: &mut Self, r, tx| if let Ok(Some(v)) = r {
            for p in v { match regle_de_dossier(&p, &racine) { Ok(r) => s.ordonne(Ordre::Exclus(id, r)), Err(e) => s.dire(refus(e, &nom), tx) } }
        });
    }
}

/// Le Finder traduit le nom de ces dossiers-là, que le disque garde en anglais.
fn nom_montre(n: &std::ffi::OsStr) -> String {
    match n.to_str() {
        Some("Desktop") if cfg!(target_os = "macos") => t!("Desktop").into(),
        Some("Downloads") if cfg!(target_os = "macos") => t!("Downloads").into(),
        _ => n.to_string_lossy().into_owned(),
    }
}

pub fn accueil(s: &Etat, t: &Theme, l: f32) -> El {
    let home = fouine_core::paths::home();
    let choix = s.reg.proposes.iter().enumerate().map(|(i, (p, oui))| {
        let nom = if *p == home { t!("Your whole home folder").into() } else { p.file_name().map_or_else(|| policy::display(p), nom_montre) };
        row().key(format!("propose-{i}")).role("checkbox").label(format!("{nom}, {}", policy::display(p))).checked(*oui).focusable(true).w_full().px(12.).py(9.).gap(12.).items_center().radius(7.).cursor(Cursor::Pointer)
            .hover(t.encre.alpha(0.05))
            .child(row().size(18., 18.).center().radius(4.).border(1.5, if *oui { t.encre } else { t.doux }).fill(if *oui { t.encre } else { t.papier })
                .children(oui.then(|| mot("✓", theme::PETIT_FORT, t.papier))))
            .child(col().grow(1.).min_w(0.).child(mot(nom, theme::FORT, t.encre).truncate()).child(mot(policy::display(p), theme::PETIT, t.doux).truncate_middle()))
            .on_press(move |s: &mut Etat| s.reg.proposes[i].1 ^= true)
    });
    let large = (l - 48.).min(620.);
    // Le bandeau de la Planche : elle bondit à gauche du nom, entre deux filets.
    let bandeau = col().w_full().gap(14.).child(planche::filet(true, t))
        .child(row().w_full().gap(22.).items_center().child(planche::BONDIT.vue((large * 0.36).min(210.), t))
            .child(col().grow(1.).min_w(0.).gap(6.).child(planche::nom(26., t).pl(0.)).child(mot(t!("searches every document on your disk"), TextStyle { italic: true, ..theme::LEGENDE }, t.doux).wrap().w_full())))
        .child(planche::filet(false, t));
    let page = col().w(large).fill(t.papier).radius(3.).shadow(1., 3., rune::Color::BLACK.alpha(0.16)).px(44.).py(38.).gap(18.)
        .child(bandeau)
        .child(mot(t!("Which folders should Fouine read?"), theme::TITRE, t.encre).wrap().w_full())
        .child(mot(t!("Fouine reads your documents once, then finds any word in them, at the right page. Everything stays on this machine, and none of your files is changed."), theme::CORPS, t.encre).wrap().w_full())
        .child(col().w_full().gap(2.).children(choix))
        .child(row().w_full().gap(10.).items_center().flex_wrap()
            .child(plein("commencer", t!("Read these folders"), t).on_press(|s: &mut Etat, tx: &mut Tx| s.commence(tx)))
            .child(bouton("autre", t!("Choose another folder…"), t).h(36.).on_press(|s: &mut Etat, tx: &mut Tx| s.choisit_dossier(tx))))
        .child(aide(t!("…or drop folders on this window."), t))
        .child(mot(texte(JAMAIS), theme::PETIT, t.doux).wrap().w_full());
    barre(col().key("accueil").scroll(ScrollSpec { stick_bottom: false }).w_full().grow(1.).min_h(0.).items_center().py(56.).child(page), t).w_full().grow(1.).min_h(0.)
        .on_drop_files(|s: &mut Etat, p: &[PathBuf], tx: &mut Tx| s.depose(p, tx))
}

pub fn onglet(s: &Etat, t: &Theme) -> El {
    let mut dossiers = col().w_full().gap(10.).children(demande(s, t));
    for d in s.reg.dossiers.iter().flatten() { dossiers = dossiers.child(dossier(s, d, t)); }
    col().w_full().gap(12.).child(titre(t!("Folders read"), t)).child(aide(t!("Fouine reads these folders without ever modifying them."), t))
        .child(dossiers)
        .child(row().w_full().gap(10.).items_center().flex_wrap().child(bouton("ajouter", t!("Add a folder…"), t).on_press(|s: &mut Etat, tx: &mut Tx| s.choisit_dossier(tx))))
        .child(aide(t!("…or drop folders on the window."), t))
        .child(mot(texte(JAMAIS), theme::PETIT, t.doux).wrap().w_full())
}

/// « Lire aussi “Thermo” ? » : la question posée après un dépôt hors des dossiers lus.
fn demande(s: &Etat, t: &Theme) -> Option<El> {
    let v = &s.reg.deposes;
    let premier = v.first()?;
    let nom = premier.file_name().map_or_else(|| policy::display(premier), |n| n.to_string_lossy().into_owned());
    let question = if v.len() == 1 { t!("Read “{name}” too?", name = nom) } else { t!("Read these {count} folders too?", count = nombre(v.len() as i64)) };
    Some(col().key("depose").w_full().px(14.).py(12.).gap(8.).radius(7.).border(1.5, t.encre)
        .child(mot(question, theme::FORT, t.encre).wrap().w_full())
        .children((v.len() == 1).then(|| mot(policy::display(premier), theme::PETIT, t.doux).truncate_middle()))
        .child(row().gap(10.).items_center()
            .child(plein("lire-depose", t!("Read"), t).h(32.).on_press(|s: &mut Etat, tx: &mut Tx| { let v = std::mem::take(&mut s.reg.deposes); s.ajoute(v, tx); }))
            .child(bouton("non-depose", t!("Cancel"), t).on_press(|s: &mut Etat| s.reg.deposes.clear()))))
}

fn souci(x: Souci) -> &'static str {
    match x {
        Souci::Debranche => t!("Its disk is not plugged in. What was read from it can still be searched."),
        Souci::Introuvable => t!("This folder is gone. What was read from it can still be searched."),
        Souci::Illisible if cfg!(target_os = "macos") => t!("macOS does not let Fouine read this folder. Allow it in System Settings › Privacy & Security › Files and Folders › Fouine. What was read from it can still be searched."),
        Souci::Illisible => t!("This folder cannot be read. What was read from it can still be searched."),
    }
}

/// Ce que dit un lecteur d'écran d'un dossier lu : son nom, et s'il se lit en ce moment.
pub fn dossier_dit(d: &Dossier) -> String {
    let etat = match d.souci {
        None => t!("read"),
        Some(Souci::Debranche) => t!("disk not plugged in"),
        Some(Souci::Introuvable) => t!("folder gone"),
        Some(Souci::Illisible) => t!("reading refused"),
    };
    crate::aide::a_voix_haute(&format!("{}, {etat}, {}", t!("Folder {name}", name = d.nom), tn!(d.docs, "{n} document", "{n} documents")))
}

fn dossier(s: &Etat, d: &Dossier, t: &Theme) -> El {
    let id = d.id;
    let mut etat = vec![tn!(d.docs, "{n} document", "{n} documents")];
    // Pendant une passe, c'est elle qui donne le compte exact.
    if d.attente > 0 && s.reg.avancement.is_none() { etat.push(tn!(d.attente, "{n} to read", "{n} to read")); }
    if d.refuses > 0 { etat.push(tn!(d.refuses, "{n} without readable text", "{n} without readable text")); }
    let nb = d.regles.len() as i64;
    let exclusions = if nb == 0 { t!("What Fouine skips…").into() } else { tn!(nb, "{n} exclusion", "{n} exclusions") };
    let epingle = s.reg.base.as_ref().is_some_and(|b| b.ids(&fouine_core::settings::PINNED_ROOTS).contains(&id));
    let reel = d.reel.clone();
    // Le nom est celui du filtre « dossier: » et des résultats : il se change ici.
    let (en_cours, ancien) = (s.reg.renomme == Some(id), d.nom.clone());
    let nom = if en_cours {
        row().h(30.).px(8.).items_center().radius(5.).fill(t.papier).border(1., t.trait_)
            .child(text_input(&s.reg.nom, theme::FORT).single_line().key("nouveau-nom").label(t!("New name")).grow(1.).min_w(0.).color(t.encre).caret(t.encre, t.surligneur.alpha(0.55))
                .on_edit(|s: &mut Etat| &mut s.reg.nom).on_submit(|s: &mut Etat, tx| s.renomme_dossier(tx)))
    } else { mot(d.nom.clone(), theme::FORT, t.encre).truncate() };
    let mut e = col().key(format!("dossier{id}")).role("group").label(dossier_dit(d)).w_full().px(14.).py(12.).gap(6.).radius(7.).border(1., t.trait_)
        .child(row().w_full().gap(14.).items_center()
            .child(col().grow(1.).min_w(0.).child(nom).child(mot(d.chemin.clone(), theme::PETIT, t.doux).truncate_middle()))
            .child(if en_cours { lien(format!("garde-nom{id}"), t!("Cancel"), t).on_press(|s: &mut Etat| s.reg.renomme = None) }
                   else { lien(format!("renomme{id}"), t!("Rename"), t).on_press(move |s: &mut Etat| s.commence_renommer(id, &ancien)) })
            .child(lien(format!("montre{id}"), t!("Show"), t).on_press(move |s: &mut Etat, tx: &mut Tx| { if rune::reveal_path(&reel).is_err() { s.dire(if cfg!(target_os = "macos") { t!("The Finder does not open.") } else { t!("The file manager does not open.") }.into(), tx); } }))
            .child(lien(format!("retire{id}"), t!("Remove"), t).on_press(move |s: &mut Etat| s.reg.a_retirer = Some(id))))
        .child(mot(etat.join(", "), theme::PETIT, t.doux));
    if let Some(x) = d.souci { e = e.child(mot(souci(x), theme::PETIT_FORT, t.encre).wrap().w_full()); }
    if cfg!(target_os = "macos") && d.souci == Some(Souci::Illisible) { e = e.child(row().child(crate::carte::autorise(&format!("autoriser{id}"), t))); }
    e = e.child(case(&format!("epingle{id}"), t!("Read its scanned pages first"), epingle, true, t).on_press(move |s: &mut Etat| s.epingle(id, !epingle)))
        .child(lien(format!("excl{id}"), exclusions, t).self_start().on_press(move |s: &mut Etat| { s.reg.deplie = if s.reg.deplie == Some(id) { None } else { Some(id) }; s.reg.regle.clear(); }));
    if s.reg.a_retirer == Some(id) {
        let cout = (d.scans > 0).then(|| mot(tn!(d.scans, "That includes {n} scanned page already recognised: reading it again takes a long time.",
            "That includes {n} scanned pages already recognised: reading them again takes a long time."), theme::CORPS, t.encre).key("cout").wrap().w_full());
        e = e.child(row().key("confirme").w_full().pt(6.).gap(10.).items_center().flex_wrap()
            .child(mot(t!("Fouine forgets this folder and what it read there; your files stay where they are."), theme::CORPS, t.encre).wrap())
            .children(cout)
            .child(plein("oui-retirer", t!("Remove"), t).h(32.).on_press(move |s: &mut Etat| { s.reg.a_retirer = None; s.ordonne(Ordre::Retire(id)); }))
            .child(bouton("non-retirer", t!("Keep"), t).on_press(|s: &mut Etat| s.reg.a_retirer = None)));
    }
    if s.reg.deplie == Some(id) { e = e.child(exclusions_de(s, d, t)); }
    e
}

/// Ce que Fouine laisse de côté dans ce dossier : les règles gardées par Fouine se retirent, celles du
/// `.fouineignore` du dossier non.
fn exclusions_de(s: &Etat, d: &Dossier, t: &Theme) -> El {
    let id = d.id;
    let regles = d.regles.iter().enumerate().map(|(i, (r, a_nous))| {
        let nom = r.clone();
        let p = row().key(format!("regle-{i}")).w_full().px(10.).py(5.).gap(10.).items_center().radius(5.).fill(t.bureau)
            .child(col().grow(1.).min_w(0.).child(mot(phrase(r), theme::PETIT, t.encre).wrap().w_full()).child(mot(nom.clone(), theme::PETIT_CODE, t.doux)));
        if !*a_nous { return p.child(mot(".fouineignore", theme::PETIT, t.doux)) }
        p.child(lien(format!("inclus-{i}"), t!("Stop skipping"), t).label(t!("Stop excluding {rule}", rule = nom)).on_press(move |s: &mut Etat| s.ordonne(Ordre::Inclus(id, nom.clone()))))
    });
    col().key("exclusions").w_full().pt(6.).gap(8.)
        .children(regles)
        .child(row().key("nouvelle").w_full().gap(8.)
            .child(row().grow(1.).min_w(0.).h(32.).px(10.).items_center().radius(6.).fill(t.papier).border(1., t.trait_)
                .child(text_input(&s.reg.regle, theme::CORPS).single_line().key("regle").label(t!("New exclusion")).grow(1.).min_w(0.).color(t.encre).caret(t.encre, t.surligneur.alpha(0.55))
                    .placeholder(t!("Archives/   *.log   draft.txt"), t.doux).on_edit(|s: &mut Etat| &mut s.reg.regle).on_submit(|s: &mut Etat, tx| s.exclut(tx))))
            .child(bouton("exclure", t!("Exclude"), t).on_press(|s: &mut Etat, tx: &mut Tx| s.exclut(tx))))
        .child(row().gap(10.).child(lien(format!("exclut-dossier{id}"), t!("Skip a folder inside it…"), t).on_press(move |s: &mut Etat, tx: &mut Tx| s.exclut_dossier(id, tx))))
        .child(aide(t!("A folder ends with “/”, and “*” stands for anything. What is excluded leaves the index, not your disk."), t).key("aide-regle"))
}

impl Etat {
    fn commence_renommer(&mut self, id: i64, ancien: &str) {
        self.reg.renomme = Some(id);
        self.reg.nom = TextEdit::new(ancien);
        self.reg.nom.focused = true;
    }
    fn renomme_dossier(&mut self, tx: &mut Tx) {
        let Some(id) = self.reg.renomme else { return };
        let nom = self.reg.nom.text.trim().to_owned();
        if nom.is_empty() { return self.dire(t!("A folder needs a name.").into(), tx) }
        self.reg.renomme = None;
        self.ordonne(Ordre::Renomme(id, nom));
    }
    /// Ses pages scannées passent devant celles des autres dossiers.
    fn epingle(&mut self, id: i64, oui: bool) {
        let spec = &fouine_core::settings::PINNED_ROOTS;
        let mut ids = self.reg.base.as_ref().map(|b| b.ids(spec)).unwrap_or_default();
        if oui { ids.insert(id); } else { ids.remove(&id); }
        self.regle_base(spec, ids.iter().map(i64::to_string).collect::<Vec<_>>().join(","));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chaque_regle_se_dit_en_mots() {
        assert_eq!(phrase("Archives/"), t!("The folder “{name}”", name = "Archives"));
        assert_eq!(phrase("Cours/vieux/"), t!("The folder “{name}”", name = "Cours › vieux"));
        assert_eq!(phrase("Cours/brouillon.txt"), t!("“{path}” in this folder", path = "Cours › brouillon.txt"));
        assert_eq!(phrase("*.log"), t!("Every .{ext} file", ext = "log"));
        assert_eq!(phrase("brouillon*"), t!("Names like “{pattern}”", pattern = "brouillon*"));
        assert_eq!(phrase("INDEX.md"), t!("Files named “{name}”", name = "INDEX.md"));
    }

    #[test]
    fn un_sous_dossier_devient_une_regle_la_racine_et_l_ailleurs_non() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("Cours/vieux")).unwrap();
        assert_eq!(regle_de_dossier(&d.path().join("Cours/vieux"), d.path()), Ok("Cours/vieux/".into()));
        assert_eq!(regle_de_dossier(d.path(), d.path()), Err(Refus::ToutLeDossier));
        assert_eq!(regle_de_dossier(Path::new("/usr"), d.path()), Err(Refus::HorsDuDossier));
    }

    #[test]
    fn un_nom_tape_est_verifie() {
        assert_eq!(regle_de_nom("  INDEX.md "), Ok("INDEX.md".into()));
        assert_eq!(regle_de_nom("*.log"), Ok("*.log".into()));
        assert_eq!(regle_de_nom("!garde"), Err(Refus::PremierCaractere));
        assert_eq!(regle_de_nom("#note"), Err(Refus::PremierCaractere));
    }

    #[test]
    fn un_dossier_se_dit_avec_son_etat() {
        let d = |souci| Dossier { id: 1, nom: "Thèse".into(), chemin: "~/Thèse".into(), reel: "/home/x/Thèse".into(), docs: 1_203, attente: 0, refuses: 0, scans: 0, souci, regles: vec![] };
        let dossier = t!("Folder {name}", name = "Thèse");
        assert_eq!(dossier_dit(&d(None)), format!("{dossier}, {}, {}", t!("read"), crate::aide::a_voix_haute(&tn!(1_203, "{n} document", "{n} documents"))));
        assert!(!dossier_dit(&d(None)).contains('\u{202f}'));
        for (souci, dit) in [(Souci::Debranche, t!("disk not plugged in")), (Souci::Introuvable, t!("folder gone")), (Souci::Illisible, t!("reading refused"))] {
            assert!(dossier_dit(&d(Some(souci))).starts_with(&format!("{dossier}, {dit},")));
        }
    }

    #[test]
    fn un_dossier_depose() {
        let d = tempfile::tempdir().unwrap();
        let (livres, cours) = (d.path().join("Livres"), d.path().join("Livres/Cours"));
        std::fs::create_dir_all(&cours).unwrap();
        std::fs::create_dir_all(d.path().join("Livresque")).unwrap();
        std::fs::write(d.path().join("note.txt"), "x").unwrap();
        let lus = vec![("Livres".to_owned(), livres.clone()), ("Cours".to_owned(), cours.clone())];
        // Le dossier lu lui-même, un sous-dossier : on cherche dans le plus profond qui le contient.
        assert_eq!(depot(&livres, &lus), Depot::Cherche("Livres".into()));
        assert_eq!(depot(&cours.join("."), &lus), Depot::Cherche("Cours".into()));
        // Un nom qui commence pareil n'est pas dessous ; un fichier n'ouvre rien.
        assert_eq!(depot(&d.path().join("Livresque"), &lus), Depot::Ajoute(d.path().join("Livresque")));
        assert_eq!(depot(&d.path().join("note.txt"), &lus), Depot::Rien);
    }
}
