//! L'onglet « Index » des réglages et la ligne du bas : ce que fait l'index, en une phrase et au plus
//! un geste, puis la mise à jour automatique, la santé, ce que l'index contient et sa place.
use crate::dossiers::Ordre;
use crate::etat::Etat;
use crate::planche::{self, Signe};
use crate::reglages::{Onglet, aide, case, maintenant, plein, titre, trait_};
use crate::sante::{self, Activite, Automatique, Entree, Geste, Gravite, Place, Sante, Service, Statut};
use crate::textes::nombre;
use crate::theme::{self, Theme};
use crate::vue::{bouton, lien, mot};
use fouine_core::LockStatus;
use rune::{Cursor, El, Tx, col, row};

impl Etat {
    /// La santé et l'état de l'index, depuis ce que l'application sait déjà.
    pub fn statut(&self) -> (Automatique, Sante, Statut) {
        let r = &self.reg;
        let c = r.comptes.as_deref();
        let dossiers: Vec<_> = r.dossiers.iter().flatten().map(|d| (d.nom.clone(), d.souci)).collect();
        let auto = sante::automatique(c.map_or(Service::Inconnu, |c| c.service), r.demon, r.allumee_a.map(|a| maintenant() - a));
        let sante = sante::sante(auto, c.map_or(&LockStatus::Free, |c| &c.verrou), &dossiers, std::process::id() as i32);
        let stats = c.and_then(|c| c.stats);
        let statut = sante::statut(&Entree {
            lu: r.dossiers.is_some() && c.is_some(), dossiers: &dossiers, erreur_dossiers: false,
            // Avec le démon, l'avancement est le sien : il se lit dans son état.
            passe: if r.demon { None } else { r.avancement.map(|a| (a, r.arret)) },
            sante: &sante, auto: matches!(auto, Automatique::Marche | Automatique::Demarre), demon: r.etat_demon.as_deref(),
            a_lire: stats.map_or(0, |s| s.docs_discovered), scans: stats.map_or(0, |s| s.ocr_queue_len), sans_lecteur: c.is_some_and(|c| c.sans_lecteur), derniere: c.and_then(|c| c.derniere),
        });
        (auto, sante, statut)
    }

    pub fn geste(&mut self, g: Geste, tx: &mut Tx) {
        match g {
            Geste::LireScans => self.ordonne(Ordre::LireScans),
            Geste::MettreAJour => self.ordonne(Ordre::Passe),
            Geste::Arreter => self.ordonne(Ordre::Arret),
            Geste::AjouterDossier => self.choisit_dossier(tx),
            Geste::Relancer => { self.reg.service_en_cours = true; self.ordonne(Ordre::Relance) }
            Geste::Reverifier => self.ordonne(Ordre::Recompte),
        }
    }
    fn automatique(&mut self, oui: bool) {
        (self.reg.service_en_cours, self.reg.reponse_service) = (true, None);
        if !oui { self.reg.allumee_a = None; }
        self.ordonne(Ordre::Automatique(oui));
    }
}

/// Le signe qui dit l'état de l'index : elle bondit, elle dort, elle vient de finir, quelque chose cloche.
pub fn signe(statut: &Statut, maintenant: f64) -> Signe {
    match statut {
        Statut::Travail { .. } | Statut::Verification => Signe::Travail,
        Statut::Attention(_) => Signe::Erreur,
        Statut::AucunDossier => Signe::Repos,
        // Deux minutes après le dernier document rangé, elle est encore contente.
        Statut::Repos { derniere: Some(d), .. } if maintenant - d < 120. => Signe::Fini,
        Statut::Repos { .. } => Signe::Dort,
    }
}

fn bouton_geste(g: Geste, arret_demande: bool, t: &Theme) -> El {
    let b = plein(&format!("geste-{g:?}"), sante::libelle(g), t).h(32.);
    // L'arrêt demandé : le bouton reste, mais ne répond plus.
    if arret_demande && g == Geste::Arreter { return b.fill(t.doux) }
    b.on_press(move |s: &mut Etat, tx: &mut Tx| s.geste(g, tx))
}

/// La ligne du bas : le signe, toujours ; une phrase quand l'index travaille ou attend un geste (vrai
/// en second). Un clic mène à l'onglet.
pub fn ligne(s: &Etat, t: &Theme) -> (El, bool) {
    let (_, _, statut) = s.statut();
    let attention = matches!(statut, Statut::Attention(_));
    let parle = statut.travaille() || attention;
    let dit = match &statut {
        Statut::Travail { progres: Some(p), .. } => t!("{done} / {total} read", done = nombre(p.fait as i64), total = nombre(p.total as i64)),
        _ => sante::titre(&statut),
    };
    let mut bouton = row().key("etat-index").role("button").label(dit.clone()).focusable(true).gap(10.).items_center().min_w(0.).shrink().radius(4.).cursor(Cursor::Pointer).hover(t.encre.alpha(0.06))
        .child(signe(&statut, maintenant()).vue(theme::PETIT_CODE, t)).on_press(|s: &mut Etat| s.reglages_sur(Onglet::Index));
    if parle {
        bouton = bouton.child(mot(dit, if attention { theme::PETIT_FORT } else { theme::PETIT }, t.encre).truncate().min_w(0.).shrink())
            .children(match &statut { Statut::Travail { progres, .. } => Some(planche::jauge_vue(progres.map(|p| p.part()), 12, false, theme::PETIT_CODE, t)), _ => None });
    }
    // Elle cède la place avant le compte et « Réglages » : son texte se coupe.
    let mut r = row().key("avancement").role("status").gap(10.).items_center().min_w(0.).shrink().child(bouton);
    if let Some(g) = statut.geste().filter(|_| parle && !s.reg.arret) {
        r = r.child(lien(format!("bas-{g:?}"), sante::libelle(g), t).on_press(move |s: &mut Etat, tx: &mut Tx| s.geste(g, tx)));
    }
    (r, parle)
}

pub fn onglet(s: &Etat, t: &Theme) -> El {
    let (auto, sante, statut) = s.statut();
    let mut c = col().w_full().gap(10.).child(titre(t!("What Fouine is doing"), t))
        .child(row().w_full().gap(12.).items_center().child(signe(&statut, maintenant()).vue(theme::CODE, t))
            .child(mot(sante::titre(&statut), theme::FORT, t.encre).wrap().grow(1.).min_w(0.).key("etat")));
    // Le Swift lisait les scans sans rien installer ; ici, sans modèle, la file attend pour rien.
    let sans_lecteur = matches!(statut, Statut::Repos { a_lire: 0, scans: 1.., .. }) && s.reg.comptes.as_ref().is_some_and(|c| c.sans_lecteur);
    if sans_lecteur {
        c = c.child(mot(t!("They wait for the model that reads scans: install it in the Reading tab."), theme::CORPS, t.doux).wrap().w_full().key("detail"))
            .child(lien("vers-lecture".into(), t!("Go to Reading"), t).self_start().on_press(|s: &mut Etat| s.reg.onglet = Onglet::Contenus));
    } else if let Some(d) = sante::detail(&statut, maintenant()) {
        let d = if s.reg.arret && statut.travaille() { if matches!(statut, Statut::Travail { activite: Activite::Scans, .. }) { t!("Stopping: the page being read finishes first.") } else { t!("Stopping: the document being read finishes first.") }.into() }
            // Sans service, la fenêtre met l'index à jour à son ouverture, si on ne l'a pas décoché.
            else if s.reg.prefs.au_lancement && matches!(statut, Statut::Repos { auto: false, a_lire: 0, scans: 0, .. }) { t!("Fouine updates the index each time it opens, and when you ask.").into() }
            else { d };
        c = c.child(mot(d, theme::CORPS, t.doux).wrap().w_full().key("detail"));
    }
    if let Statut::Travail { progres, .. } = &statut {
        c = c.child(planche::jauge_vue(progres.map(|p| p.part()), 30, false, theme::CODE, t));
        if let Some(p) = progres {
            let (fait, total) = (nombre(p.fait as i64), nombre(p.total as i64));
            let mut l = if matches!(statut, Statut::Travail { activite: Activite::Scans, .. }) { t!("{done} / {total} pages", done = fait, total = total) } else { t!("{done} / {total} documents", done = fait, total = total) };
            if let Some(r) = s.reg.estime.reste() { l = format!("{l} · {}", sante::reste(r)); }
            c = c.child(mot(l, theme::PETIT, t.doux).key("progres"));
        }
    }
    if let Some(g) = statut.geste() {
        c = c.child(row().pt(2.).gap(10.).items_center().child(bouton_geste(g, s.reg.arret, t))
            .children((cfg!(target_os = "macos") && matches!(statut, Statut::Attention(sante::Attention::Illisible(_)))).then(|| autorise("autoriser", t))));
    }
    c.child(trait_(t)).child(automatique(s, auto, t)).children(sante_vue(&sante, statut.geste(), t)).child(trait_(t)).child(contenu(s, t))
}

/// Le volet des Réglages Système où un dossier refusé s'autorise.
pub fn autorise(cle: &str, t: &Theme) -> El {
    bouton(cle, t!("Open System Settings"), t).on_press(|_: &mut Etat| {
        #[cfg(target_os = "macos")]
        std::thread::spawn(|| crate::macos::ouvre_volet(crate::macos::VOLET_DOSSIERS));
    })
}

/// L'interrupteur, ce qu'il fait, et ce qu'a répondu le dernier geste.
fn automatique(s: &Etat, auto: Automatique, t: &Theme) -> El {
    let r = &s.reg;
    let service = r.comptes.as_ref().map_or(Service::Inconnu, |c| c.service);
    let allume = matches!(auto, Automatique::Marche | Automatique::Demarre | Automatique::Muette);
    let vide = r.dossiers.as_ref().is_none_or(Vec::is_empty);
    // Sans systemd, ou sans dossier : rien à allumer.
    let possible = !r.service_en_cours && !vide && service != Service::Inconnu;
    let mut c = col().w_full().gap(6.).child(titre(t!("Automatic index updates"), t));
    let mut k = case("automatique", t!("Keep the index up to date automatically"), allume, possible, t);
    if possible { k = k.on_press(move |s: &mut Etat| s.automatique(!allume)); }
    c = c.child(k).child(aide(match (service, vide) {
        (_, true) => t!("Add a folder first: there would be nothing to keep up to date."),
        (Service::Inconnu, _) if !s.reg.demon && cfg!(target_os = "macos") => t!("Fouine’s own command does not answer: install the application again."),
        (Service::Inconnu, _) if !s.reg.demon => t!("This session has no systemd: run “fouined” yourself to keep the index up to date."),
        _ => t!("The index follows your files, even when Fouine is closed. The work runs at the lowest priority and gives way to everything else."),
    }, t));
    let reponse = match &r.reponse_service {
        _ if r.service_en_cours => Some(t!("One moment…").into()),
        Some(Ok(true)) => Some(t!("Automatic index updates are on.").into()),
        Some(Ok(false)) => Some(t!("Automatic index updates are off. You can still update the index whenever you like.").into()),
        Some(Err(e)) => Some(t!("Fouine could not change this: {error}", error = e)),
        None => None,
    };
    c.children(reponse.map(|m| mot(m, theme::PETIT_FORT, t.encre).wrap().w_full().key("reponse-service")))
}

/// Les lignes de santé qui ont quelque chose à dire : rien quand tout va bien, ni ce que l'état, plus
/// haut, dit déjà avec son geste.
fn sante_vue(s: &Sante, deja: Option<Geste>, t: &Theme) -> Option<El> {
    let neuve = |l: &sante::Ligne| !(l.gravite == Gravite::Orange && l.geste.is_some() && l.geste == deja);
    if s.tout_va_bien() || !s.lignes().into_iter().any(|l| neuve(l) && l.gravite == Gravite::Orange) { return None }
    Some(col().key("sante").w_full().gap(6.).pt(4.).children(s.a_montrer().into_iter().filter(|l| neuve(l)).map(|l| {
        let marque = if l.gravite == Gravite::Vert { "·" } else { "!" };
        row().w_full().gap(8.).items_center().child(mot(marque, theme::FORT, t.encre)).child(mot(sante::phrase(&l.message), theme::PETIT, t.encre).wrap().grow(1.).min_w(0.))
            .children(l.geste.map(|g| lien(format!("sante-{g:?}"), sante::libelle(g), t).on_press(move |s: &mut Etat, tx: &mut Tx| s.geste(g, tx))))
    })))
}

/// Ce que l'index contient, et la place qu'il prend quand elle vient à manquer.
fn contenu(s: &Etat, t: &Theme) -> El {
    let mut c = col().w_full().gap(6.).child(titre(t!("What the index holds"), t));
    let Some(k) = s.reg.comptes.as_deref() else { return c.child(aide(t!("Statistics unavailable"), t)) };
    let Some(st) = k.stats else { return c.child(aide(t!("Statistics unavailable"), t)) };
    c = c.child(mot(format!("{}, {}", tn!(st.docs_total, "{n} document", "{n} documents"), tn!(st.pages_indexed, "{n} page", "{n} pages")), theme::CORPS, t.encre).key("comptes"));
    let illisibles = st.docs_unreadable();
    if illisibles > 0 {
        c = c.child(mot(tn!(illisibles, "{n} unreadable document", "{n} unreadable documents"), theme::CORPS, t.encre))
            .child(aide(t!("These files are in your folders, but Fouine could not read them. Your files are untouched."), t));
    }
    if st.docs_nothing_to_read > 0 {
        c = c.child(mot(tn!(st.docs_nothing_to_read, "{n} file with nothing to read", "{n} files with nothing to read"), theme::CORPS, t.encre))
            .child(aide(t!("Pictures too small to hold text, empty files, raw data."), t));
    }
    if st.pages_ocr_no_lines > 0 {
        c = c.child(mot(tn!(st.pages_ocr_no_lines, "{n} scanned page with no text Fouine could recognise", "{n} scanned pages with no text Fouine could recognise"), theme::CORPS, t.encre))
            .child(aide(t!("Usually blank pages, pictures or drawings."), t));
    }
    if st.pages_ocr_low_conf > 0 {
        c = c.child(mot(tn!(st.pages_ocr_low_conf, "{n} scanned page read with uncertain letters", "{n} scanned pages read with uncertain letters"), theme::CORPS, t.encre))
            .child(aide(t!("Faint or skewed scans, handwriting, unusual fonts: a search may miss some of their words."), t));
    }
    c = c.children(Place::de(k.libre, st.db_bytes.max(0) as u64).phrase().map(|p| mot(p, theme::CORPS, t.encre).wrap().w_full().key("place")));
    c.child(aide(t!("It takes {size} on disk. Your documents are not copied there: Fouine only keeps their text.", size = crate::textes::octets(st.db_bytes.max(0) as u64)), t))
        .child(row().gap(8.).pt(4.).child(bouton("montrer-index", if cfg!(target_os = "macos") { t!("Show in Finder") } else { t!("Show in the file manager") }, t).on_press(|s: &mut Etat| s.montre_index())))
}
