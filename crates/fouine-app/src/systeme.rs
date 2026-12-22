//! Ce qui relie Fouine au bureau : une seule fenêtre de Fouine à la fois, les liens `fouine://`, la
//! zone de notification et la recherche rapide, l'ouverture avec la session, les notifications.
use crate::dossiers::Ordre;
use crate::etat::Etat;
use crate::reglages::{aide, case, titre};
use crate::sante::{self, Famille, Statut};
use crate::theme::{self, Theme};
use crate::vue::mot;
use fouine_core::deeplink::{DeepLink, Target};
use fouine_daemon::protocol::Status;
use rune::{Cursor, Cx, El, LaunchArgs, Tray, TrayEvent, TrayIcon, TrayItem, TraySpec, Tx, col, row, text_input};
use std::path::{Path, PathBuf};
#[cfg(not(target_os = "macos"))]
use std::process::Command;

/// L'identifiant de l'application auprès du bureau, celui du paquet.
pub const ID: &str = "io.github.basedpolymer.fouine";

// Une seule instance

/// Anki installé : son application.
#[cfg(target_os = "macos")]
pub fn anki() -> Option<PathBuf> {
    [PathBuf::from("/Applications/Anki.app"), fouine_core::paths::home().join("Applications/Anki.app")].into_iter().find(|p| p.is_dir())
}
/// Anki installé : sa commande, ou celle de son paquet Flatpak.
#[cfg(not(target_os = "macos"))]
pub fn anki() -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let donnees = std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()).map_or_else(|| fouine_core::paths::home().join(".local/share"), PathBuf::from);
    let chemin = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&chemin).map(|d| d.join("anki"))
        .chain([PathBuf::from("/var/lib/flatpak/exports/bin/net.ankiweb.Anki"), donnees.join("flatpak/exports/bin/net.ankiweb.Anki")])
        .find(|p| std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0))
}

/// « Ouvrir dans Anki » : l'emplacement décide, pas l'en-tête du fichier. Seul un document du
/// dossier des copies d'Anki l'a, et seulement si Anki est installé. Anki n'a pas de lien vers un
/// paquet : c'est l'application qui s'ouvre. Notion n'a pas d'application sous Linux : pas de bouton.
pub fn ouvre_anki(chemin: &Path, copies: &Path, anki: impl FnOnce() -> Option<PathBuf>) -> Option<PathBuf> {
    let dossier = copies.join(fouine_index::sources::Source::Anki.label());
    let dedans = |d: &Path| chemin.starts_with(d) && chemin != d;
    let canonique = dossier.canonicalize().ok();
    if !dedans(&dossier) && !canonique.as_deref().is_some_and(dedans) { return None }
    anki()
}

/// L'identifiant de l'instance : un essai, qui a son propre index, ne parle pas à la Fouine de tous les jours.
pub fn identifiant() -> String {
    match std::env::var_os("FOUINE_DB").filter(|v| !v.is_empty()) {
        None => "fouine".into(),
        Some(db) => {
            let h = db.as_encoded_bytes().iter().fold(0xcbf29ce484222325u64, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x100000001b3));
            format!("fouine-{h:016x}")
        }
    }
}

/// Ce qu'une ligne de commande demande : une recherche, la recherche rapide, rien à montrer.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Demande { pub requete: String, pub rapide: bool, pub cachee: bool }
pub fn demande<'a>(args: impl IntoIterator<Item = &'a str>) -> Demande {
    let mut d = Demande::default();
    let mut mots = vec![];
    for a in args {
        match a {
            "--quick" => d.rapide = true,
            "--background" => d.cachee = true,
            a if a.starts_with('-') || DeepLink::parse(a).is_some() => {}
            a => mots.push(a),
        }
    }
    d.requete = mots.join(" ");
    d
}

impl Etat {
    /// Une autre `fouine-app` a été lancée : c'est cette fenêtre qui répond.
    pub fn relance_par(&mut self, l: LaunchArgs, tx: &mut Tx) {
        // `args()` commence après le nom du programme.
        let args: Vec<String> = l.args().iter().map(|a| a.to_string_lossy().into_owned()).collect();
        let d = demande(args.iter().map(String::as_str));
        if d.rapide { return self.rapide(tx) }
        if !d.requete.is_empty() { self.remplace(&d.requete); }
        if let Some(h) = crate::poignee() { h.open(); h.focus(); }
    }
}

/// Les crochets de l'application : liens, seconde instance, fenêtre fermée, départ caché.
pub fn branche(app: rune::App<Etat>, d: &Demande, ecran: bool) -> rune::App<Etat> {
    let mut app = app.on_open_url(|s, url, tx| s.lien(url, tx)).on_open_args(|s, l, tx| s.relance_par(l, tx));
    if !ecran { return app }
    let zone = crate::reglages::Preferences::lues().zone;
    // L'icône tient Fouine ouverte quand la fenêtre se ferme ; sans elle, fermer c'est quitter.
    app = app.keep_running().on_close(|s, tx| { s.tait(); s.ferme_autres(); if s.reg.zone.is_none() { tx.quit() } }).on_quit(|s, _| s.ecrit_pages(f64::MAX));
    // Lancé avec la session : rien à l'écran, l'icône suffit. La recherche rapide : sa petite fenêtre seule.
    if d.rapide || d.cachee && zone { app = app.windowless(); }
    let rapide = d.rapide;
    if let Some(h) = crate::poignee() { h.update(move |s, tx| {
        s.zone_change(tx);
        #[cfg(target_os = "macos")]
        { s.raccourci_change(); crate::macos::nomme_le_reste(); }
        if rapide { s.rapide(tx) }
    }); }
    #[cfg(target_os = "macos")]
    // Un dossier déposé sur l'icône du Dock : comme sur la fenêtre.
    { crate::macos::menus(app.on_open_files(|s, v, tx| { s.devant(); s.depose(v, tx) })) }
    #[cfg(not(target_os = "macos"))]
    app
}

// Les liens fouine://

/// Ce qu'un lien demande, une fois le document cherché dans l'index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Page { doc: i64, page: u32, /// La page demandée n'existe pas : la première à la place.
        manquante: Option<u32>,
        /// Le moment d'un enregistrement, que « Écouter » reprend. Il ne suit pas une page manquante :
        /// il ferait écouter un autre passage que celui annoncé.
        temps: Option<u32> },
    Document(i64), Cherche(String),
    /// Pas dans l'index. `ouvrable` : un document, dans un dossier lu, qui peut s'ouvrir tel quel.
    Inconnu { chemin: String, ouvrable: bool },
    Invalide,
}

/// Comme `DeepLinkRouter` : `trouve` cherche le document, `pages` en donne le nombre.
pub fn action(lien: &str, trouve: &dyn Fn(&Target) -> Option<i64>, pages: &dyn Fn(i64) -> Option<u32>, racines: &[PathBuf]) -> Action {
    let Some(l) = DeepLink::parse(lien) else { return Action::Invalide };
    match l {
        DeepLink::Search { query } => Action::Cherche(query),
        DeepLink::Open { target, page, time, .. } => {
            let Some(doc) = trouve(&target) else {
                let Target::Path(p) = target else { return Action::Inconnu { chemin: String::new(), ouvrable: false } };
                let ouvrable = ouvrable(Path::new(&p), racines);
                return Action::Inconnu { chemin: p, ouvrable }
            };
            match page {
                None => Action::Document(doc),
                Some(p) if pages(doc).is_some_and(|n| n > 0 && p > n) => Action::Page { doc, page: 1, manquante: Some(p), temps: None },
                Some(page) => Action::Page { doc, page, manquante: None, temps: time },
            }
        }
    }
}

/// Un fichier hors de l'index qu'un lien peut faire ouvrir : un fichier ordinaire, sous un dossier
/// lu (le vrai chemin, liens symboliques suivis), ni exécutable ni lanceur. Une page web qui appelle
/// `fouine://open?path=…` ne doit rien pouvoir lancer.
fn ouvrable(p: &Path, racines: &[PathBuf]) -> bool {
    use std::os::unix::fs::PermissionsExt;
    let Ok(vrai) = p.canonicalize() else { return false };
    let Ok(m) = std::fs::metadata(&vrai) else { return false };
    // Sur un Mac, ceux qui se lancent d'un double clic sans être exécutables.
    let lanceurs: &[&str] = if cfg!(target_os = "macos") { &["desktop", "webloc", "inetloc", "fileloc", "terminal", "workflow", "scpt", "scptd", "command", "tool", "pkg", "mpkg", "dmg", "mobileconfig", "shortcut"] } else { &["desktop"] };
    let lanceur = vrai.extension().is_some_and(|e| lanceurs.iter().any(|l| e.eq_ignore_ascii_case(l)));
    m.is_file() && m.permissions().mode() & 0o111 == 0 && !lanceur
        && racines.iter().any(|r| vrai.starts_with(r.canonicalize().as_ref().unwrap_or(r)))
}

impl Etat {
    /// Un lien `fouine://` reçu : le fil des dossiers cherche le document, puis `suit_lien` agit.
    pub fn lien(&mut self, url: &str, tx: &mut Tx) {
        if let Some(h) = crate::poignee() { h.open(); h.focus(); }
        // Ce que le lien montre passe devant : réglages et panneaux se ferment.
        if self.panneau.is_some() { self.ferme_reglages(tx); }
        let requete = match DeepLink::parse(url) { Some(DeepLink::Open { query, .. }) => query, _ => None };
        if let Some(q) = requete { self.remplace(&q); }
        self.ordonne(Ordre::Lien(url.to_owned()));
    }
    pub fn suit_lien(&mut self, a: Action, tx: &mut Tx) {
        match a {
            // Le lien dit toute la recherche : un filtre resté posé cacherait ce qu'elle trouve.
            Action::Cherche(q) => { (self.rech.filtres, self.rech.portee) = (vec![], crate::resultats::Portee::Tout); self.remplace(&q) }
            Action::Document(d) => { self.quitte(true); self.lect.lien = Some(self.rech.generation); self.ouvre(d, None) }
            Action::Page { doc, page, manquante, temps } => {
                self.quitte(true);
                self.lect.lien = Some(self.rech.generation);
                self.ouvre(doc, Some(page));
                self.lect.moment = temps.map(|t| (doc, page, t));
                if let Some(p) = manquante { self.dire(t!("This document has no page {page}: here is its first page.", page = p), tx); }
            }
            Action::Inconnu { chemin, ouvrable: true } => {
                let _ = fouine_core::open::launch(&fouine_core::open::command(Path::new(&chemin), None, None));
                self.dire(t!("This document is not in the index yet: it opens in its usual application.").into(), tx);
            }
            Action::Inconnu { .. } => self.dire(t!("This document is not in the index.").into(), tx),
            Action::Invalide => self.dire(t!("This link does not lead anywhere in Fouine.").into(), tx),
        }
    }
}

// La zone de notification et la recherche rapide

/// L'icône, par famille d'état : trois symboles, pas un de plus.
#[cfg_attr(target_os = "macos", allow(dead_code))]
fn icone(f: Famille) -> &'static str {
    match f { Famille::Calme => "system-search-symbolic", Famille::Travail => "view-refresh-symbolic", Famille::Attention => "dialog-warning-symbolic" }
}

#[cfg(target_os = "macos")]
fn dessinee(f: Famille) -> TrayIcon { crate::macos::icone(f) }
/// Une loupe dessinée, pour les barres qui ne connaissent pas les icônes du thème.
#[cfg(not(target_os = "macos"))]
fn dessinee(_: Famille) -> TrayIcon {
    let n = 22u32;
    let mut px = vec![0u8; (n * n * 4) as usize];
    for y in 0..n {
        for x in 0..n {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            let d = ((fx - 9.).powi(2) + (fy - 9.).powi(2)).sqrt();
            let manche = fx > 13. && fy > 13. && (fx - fy).abs() < 2.2 && fx < 20.5;
            if (5.5..=7.6).contains(&d) || manche {
                let i = ((y * n + x) * 4) as usize;
                px[i..i + 4].copy_from_slice(&[0xe0, 0xe0, 0xe0, 0xff]);
            }
        }
    }
    TrayIcon::rgba(n, n, px)
}

fn menu(statut: &Statut) -> Vec<TrayItem> {
    vec![TrayItem::action("etat", sante::titre(statut)).enabled(false), TrayItem::Separator,
         TrayItem::action("chercher", t!("Search…")), TrayItem::action("ouvrir", t!("Open Fouine")),
         TrayItem::Separator, TrayItem::action("quitter", t!("Quit Fouine"))]
}

/// L'icône posée, et ce qu'elle montre : on ne la touche que si cela change.
pub struct Zone { tray: Tray, vu: (Famille, String) }

impl Etat {
    /// Pose ou retire l'icône selon la préférence.
    pub fn zone_change(&mut self, _tx: &mut Tx) {
        if !self.reg.prefs.zone { self.reg.zone = None; return }
        if self.reg.zone.is_some() || !self.reg.bureau { return }
        let Some(h) = crate::poignee() else { return };
        let (_, _, statut) = self.statut();
        let spec = TraySpec::new(identifiant(), "Fouine", dessinee(statut.famille())).icon_name(icone(statut.famille())).tooltip(sante::titre(&statut)).menu(menu(&statut))
            // Un clic dans la barre des menus d'un Mac déroule un menu.
            .menu_on_primary_click(cfg!(target_os = "macos"));
        let r = Tray::new(spec, move |e| {
            let h = h.clone();
            match e {
                TrayEvent::Activate { .. } => { h.open(); h.focus(); }
                TrayEvent::Menu(m) if m == "ouvrir" => { h.open(); h.focus(); }
                TrayEvent::Menu(m) if m == "chercher" => h.update(|s, tx| s.rapide(tx)),
                TrayEvent::Menu(m) if m == "quitter" => h.quit(),
                _ => {}
            }
        });
        self.reg.zone = r.ok().map(|tray| Zone { tray, vu: (statut.famille(), sante::titre(&statut)) });
    }
    /// L'icône suit l'état de l'index.
    pub fn zone_suit(&mut self) {
        let Some(z) = &self.reg.zone else { return };
        let (_, _, statut) = self.statut();
        let vu = (statut.famille(), sante::titre(&statut));
        if vu == z.vu { return }
        #[cfg(target_os = "macos")]
        if vu.0 != z.vu.0 { let _ = z.tray.set_icon(dessinee(vu.0)); }
        #[cfg(not(target_os = "macos"))]
        z.tray.set_icon_name(icone(vu.0));
        z.tray.set_tooltip(vu.1.clone());
        z.tray.set_menu(menu(&statut));
        if let Some(z) = &mut self.reg.zone { z.vu = vu; }
    }
    /// Ctrl W : sans icône, c'est quitter ; avec, la fenêtre se cache et Fouine reste là.
    pub fn ferme_fenetre(&mut self, tx: &mut Tx) {
        self.tait();
        self.ferme_autres();
        if self.reg.zone.is_some() { if let Some(h) = crate::poignee() { h.hide(); } } else { tx.quit(); }
    }
    /// La petite fenêtre de recherche : la même recherche que la grande, en plus court.
    pub fn rapide(&mut self, _tx: &mut Tx) {
        let Some(h) = crate::poignee() else { return };
        // Une recherche neuve : le champ est celui de la grande fenêtre, qui la reprendra.
        self.remplace("");
        let spec = rune::SharedWindowSpec::new("rapide", "Fouine", TAILLE_RAPIDE, vue_rapide).chrome(crate::vue::TITREE)
            .on_key_capture(|s: &mut Etat, e, _| { let ferme = e.key == rune::Key::Escape || e.is_command('w'); if ferme { s.ferme_rapide() } ferme });
        if let Some(w) = self.reg.fenetre_rapide.take() { w.close(); }
        self.reg.fenetre_rapide = Some(h.open_shared_window(spec));
        // Le raccourci arrive pendant qu'une autre application est devant : sans cela, elle garde le clavier.
        #[cfg(target_os = "macos")]
        crate::macos::devant();
    }
    fn ferme_rapide(&mut self) { if let Some(w) = self.reg.fenetre_rapide.take() { w.close(); } }
    /// Entrée dans la petite fenêtre : la grande prend le relais, sur tous les résultats.
    fn tout_voir(&mut self, doc: Option<i64>) {
        self.ferme_rapide();
        // Sans recherche pendant la frappe, c'est ici qu'elle part.
        if *self.rech.saisie.text != *self.rech.faite() { self.relance(); }
        if let Some(d) = doc { self.montre(d); }
        if let Some(h) = crate::poignee() { h.open(); h.focus(); }
    }
}

/// Les lignes de la petite fenêtre : jamais plus, elle ne descend pas sous l'écran.
const RAPIDES: usize = 8;
pub(crate) const TAILLE_RAPIDE: (f32, f32) = (560., 556.);

pub(crate) fn vue_rapide(s: &Etat, cx: &mut Cx<Etat>) -> El {
    let t = Theme::de(s.reg.apparence, cx.system_dark(), s.reg.noctalia.as_ref(), s.reg.prefs.accent);
    let r = &s.rech.reponse;
    // Le Swift : MenuBarSearchModel. Huit lignes au plus, l'extrait sur une ligne ; une erreur, ou
    // rien de trouvé, se disent au lieu d'une liste muette.
    let lignes = r.groupes.iter().take(RAPIDES).map(|g| {
        let doc = g.doc;
        let extrait = g.extrait.split_whitespace().collect::<Vec<_>>().join(" ");
        col().key(format!("r{doc}")).role("button").label(crate::aide::ligne_dite(&g.titre, &g.lieu, None, g.distance)).focusable(true).w_full().px(10.).py(6.).radius(6.)
            .hover(t.choix.alpha(0.6)).cursor(Cursor::Pointer)
            .child(row().w_full().gap(8.).child(mot(g.titre.clone(), theme::FORT, t.encre).truncate().grow(1.).min_w(0.)).child(mot(g.lieu.clone(), theme::PETIT, t.doux).truncate().max_w(180.).min_w(0.)))
            .children((!extrait.is_empty()).then(|| mot(extrait, theme::PETIT, t.doux).truncate()))
            .on_press(move |s: &mut Etat| s.tout_voir(Some(doc)))
    });
    let etat = if let Some(e) = &r.erreur { Some(t!("The search failed: {error}", error = e)) }
        else if r.requete.is_some() && r.groupes.is_empty() { Some(t!("No result for “{query}”", query = s.rech.faite().trim())) }
        else if r.requete.is_some() { Some(format!("{}, {}", tn!(r.pages, "{n} page", "{n} pages"), tn!(r.docs, "{n} document", "{n} documents"))) }
        else { None };
    col().w_full().h_full().fill(t.panneau).padding(12.).gap(8.)
        .child(row().w_full().h(42.).px(12.).items_center().radius(8.).fill(t.papier).border(1., t.trait_)
            .child(text_input(&s.rech.saisie, theme::SAISIE).single_line().key("q-rapide").label(t!("Search your documents")).grow(1.).color(t.encre).caret(t.encre, t.surligneur.alpha(0.55))
                .placeholder(t!("Search your documents"), t.doux)
                .on_edit(|s: &mut Etat| &mut s.rech.saisie).on_input_change(|s: &mut Etat, _| s.saisie_changee())
                .on_submit(|s: &mut Etat, _| s.tout_voir(None))))
        .child(col().w_full().grow(1.).min_h(0.).children(lignes))
        .children(etat.map(|e| mot(e, theme::PETIT, t.doux).key("etat-rapide").role("status").wrap().w_full().px(10.)))
        .child(aide(t!("Type a few words. Return opens Fouine on all the results."), &t))
}

// L'ouverture avec la session

/// Sur un Mac, l'élément d'ouverture ordinaire ne porte pas d'argument : Fouine ouvrirait sa fenêtre à chaque
/// session. Le paquet contient donc un petit agent qui l'ouvre avec `--background` (`Packaging/macos`).
fn connexion() -> rune::LoginItemOptions {
    let o = rune::LoginItemOptions::new().app_id(ID).display_name("Fouine").arg("--background");
    if cfg!(target_os = "macos") { o.macos_agent_plist("fouine.ouverture.plist") } else { o }
}
/// `None` : le système ne sait pas le faire (sandbox, plateforme).
pub fn a_la_connexion() -> Option<bool> {
    let s = rune::login_item::status_with(&connexion());
    s.is_supported().then(|| s.is_enabled())
}
impl Etat {
    /// macOS met une à deux secondes à répondre : pas dans le fil de la fenêtre.
    pub fn ouvre_a_la_connexion(&mut self, _tx: &mut Tx) {
        let (voulu, Some(h)) = (!self.reg.a_la_connexion.unwrap_or(false), crate::poignee()) else { return };
        std::thread::spawn(move || {
            let r = rune::login_item::set_enabled_with(voulu, &connexion());
            h.update(move |s: &mut Etat, tx| match r {
                Ok(rune::LoginItemStatus::RequiresApproval) => {
                    s.reg.a_la_connexion = Some(false);
                    s.dire(t!("macOS holds this back: allow Fouine in System Settings › General › Login Items.").into(), tx);
                }
                Ok(e) => s.reg.a_la_connexion = Some(e.is_enabled()),
                Err(e) => s.dire(t!("Fouine could not change this setting: {error}", error = format!("{e:?}")), tx),
            });
        });
    }
}

// Les notifications

/// Le serveur de notifications du bureau : sans lui, la case ne peut pas rester cochée.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Notifications { pub serveur: Option<bool>, file_vue: Option<i64> }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Avis { Indisponible, /// macOS n'a pas encore dit oui, ou a dit non.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))] Interdit }

/// Comme `NotificationConsent` : la case suit ce que le bureau permet, pas le réglage seul.
pub fn consentement(voulu: bool, serveur: Option<bool>) -> (bool, Option<Avis>) {
    match (voulu, serveur) {
        (false, _) => (false, None),
        (true, Some(true)) => (true, None),
        #[cfg(target_os = "macos")]
        (true, Some(false)) => (false, Some(Avis::Interdit)),
        (true, _) => (false, Some(Avis::Indisponible)),
    }
}

#[cfg(target_os = "macos")]
impl Notifications {
    pub fn relis(&mut self) {}
    /// Hors d'un paquet, le système ne connaît pas l'application. Sinon : l'a-t-on autorisée ?
    pub fn serveur() -> Option<bool> { Self::repond(rune_notify::permission) }
    /// La demande paraît la première fois ; ensuite le système rend ce qu'on lui a répondu.
    pub fn demande() -> Option<bool> { Self::repond(rune_notify::request_permission) }
    fn repond(f: impl FnOnce(Box<dyn FnOnce(rune_notify::Permission) + Send>)) -> Option<bool> {
        let (tx, rx) = std::sync::mpsc::channel();
        f(Box::new(move |p| { let _ = tx.send(p); }));
        // La bannière peut rester sans réponse : au bout de deux minutes, c'est non.
        match rx.recv_timeout(std::time::Duration::from_secs(120)) { Ok(rune_notify::Permission::Unavailable) => None, Ok(p) => Some(p.is_allowed()), Err(_) => Some(false) }
    }
}
/// Une notification du système.
#[cfg(target_os = "macos")]
pub fn notifie(titre: String, corps: String) { rune_notify::post(&rune_notify::Notification::new("scans", titre).body(corps)); }

#[cfg(not(target_os = "macos"))]
fn gdbus(args: &[&str]) -> Option<String> {
    let o = Command::new("gdbus").args(["call", "--session"]).args(args).output().ok()?;
    o.status.success().then(|| String::from_utf8_lossy(&o.stdout).into_owned())
}

#[cfg(not(target_os = "macos"))]
impl Notifications {
    pub fn relis(&mut self) { self.serveur = Self::serveur(); }
    /// Un service de notifications répond-il ? `gdbus` met quelques dizaines de ms : hors du fil de la fenêtre.
    pub fn serveur() -> Option<bool> {
        gdbus(&["--dest", "org.freedesktop.DBus", "--object-path", "/org/freedesktop/DBus", "--method", "org.freedesktop.DBus.NameHasOwner", "org.freedesktop.Notifications"])
            .map(|s| s.contains("true"))
    }
}

/// Une notification du bureau, sans attendre sa réponse.
#[cfg(not(target_os = "macos"))]
pub fn notifie(titre: String, corps: String) {
    std::thread::spawn(move || gdbus(&["--dest", "org.freedesktop.Notifications", "--object-path", "/org/freedesktop/Notifications",
        "--method", "org.freedesktop.Notifications.Notify", "Fouine", "0", "system-search", &titre, &corps, "[]", "{}", "-1"]));
}

impl Etat {
    /// La dernière page scannée vient d'être lue : on le dit, si on l'a demandé.
    pub fn notifie_si_fini(&mut self, s: &Status) {
        let avant = self.reg.notifications.file_vue.replace(s.ocr_queue);
        let voulu = self.reg.base.as_ref().is_some_and(|b| b.bool(&fouine_core::settings::NOTIFY_QUEUE_DRAINED));
        if avant.is_some_and(|a| a > 0) && s.ocr_queue == 0 && voulu {
            notifie(t!("Fouine — text recognition finished").into(), t!("Every scanned page has been read: all your scanned documents are searchable now.").into());
        }
    }
}

pub fn reglage_notifications(s: &Etat, t: &Theme) -> El {
    let spec = &fouine_core::settings::NOTIFY_QUEUE_DRAINED;
    let voulu = s.reg.base.as_ref().is_some_and(|b| b.bool(spec));
    let (coche, avis) = consentement(voulu, s.reg.notifications.serveur);
    let libre = !crate::reglages::impose(s, spec);
    let mut k = case("notifier", t!("Notify when every scanned page is read"), coche, libre, t);
    if libre { k = k.on_press(move |s: &mut Etat| {
        // La case montre ce qui marche : cochée sans autorisation, un clic la redemande au lieu de l'éteindre.
        let voulu = if cfg!(target_os = "macos") { coche } else { voulu };
        s.reg.notifications.relis();
        s.regle_base(spec, (!voulu).to_string());
        #[cfg(target_os = "macos")]
        if !voulu && let Some(h) = crate::poignee() {
            std::thread::spawn(move || { let r = Notifications::demande(); h.update(move |s: &mut Etat, _| s.reg.notifications.serveur = r); });
        }
    }); }
    col().w_full().gap(6.).child(titre(t!("Notifications"), t)).child(k)
        .children(avis.map(|a| mot(match a {
            Avis::Interdit => t!("macOS does not allow Fouine’s notifications: allow them in System Settings › Notifications › Fouine."),
            Avis::Indisponible if cfg!(target_os = "macos") => t!("Notifications need the Fouine application, opened from the Applications folder."),
            Avis::Indisponible => t!("No notification service answers in this session."),
        }, theme::PETIT_FORT, t.encre).wrap().w_full()))
        .child(aide(t!("The message comes from Fouine itself: if Fouine is closed when the last page is read, there is none."), t))
}

/// Le raccourci global du Swift : ⌥⌘F, que macOS accorde sans autorisation s'il est libre.
#[cfg(target_os = "macos")]
const RACCOURCI: &str = "alt+cmd+f";
#[cfg(target_os = "macos")]
impl Etat {
    /// Pose ou rend le raccourci selon la préférence.
    pub fn raccourci_change(&mut self) {
        let Some(h) = crate::poignee().filter(|_| self.reg.bureau) else { return };
        if let Some(Ok(id)) = self.reg.raccourci.take() { let _ = h.unregister_shortcut(id); }
        if !self.reg.prefs.raccourci { return }
        let r = RACCOURCI.parse().and_then(|k| h.register_shortcut(k, |s: &mut Etat, tx| s.rapide(tx)));
        self.reg.raccourci = Some(r.map_err(|e| e.to_string()));
    }
}
#[cfg(target_os = "macos")]
pub fn reglage_raccourci(s: &Etat, t: &Theme) -> El {
    let pris = matches!(s.reg.raccourci, Some(Err(_)));
    col().w_full().gap(6.).child(titre(t!("Keyboard shortcut"), t))
        .child(case("raccourci", t!("Search from anywhere with ⌥⌘F"), s.reg.prefs.raccourci, true, t).on_press(|s: &mut Etat, tx: &mut Tx| { s.change(|p| p.raccourci ^= true, tx); s.raccourci_change() }))
        .children(pris.then(|| mot(t!("Another application already uses ⌥⌘F: quit it, then tick this box again."), theme::PETIT_FORT, t.encre).wrap().w_full()))
        .child(aide(t!("It opens the small search window, whatever the application in front."), t))
}

/// Le raccourci global : le portail du bureau n'est pas sollicité d'office, il ouvre un dialogue.
#[cfg(not(target_os = "macos"))]
pub fn reglage_raccourci(_: &Etat, t: &Theme) -> El {
    col().w_full().gap(6.).child(titre(t!("Keyboard shortcut"), t))
        .child(aide(t!("To search from anywhere, bind a key of your desktop to this command:"), t))
        .child(row().px(9.).py(4.).radius(5.).fill(t.bureau).child(mot("fouine-app --quick", theme::PETIT_CODE, t.encre).selectable(true)))
        .child(aide(t!("It opens the small search window of the Fouine already running, or starts Fouine with it."), t))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn la_ligne_de_commande() {
        assert_eq!(demande(["cours", "de", "chimie"]), Demande { requete: "cours de chimie".into(), rapide: false, cachee: false });
        assert_eq!(demande(["--quick"]), Demande { requete: String::new(), rapide: true, cachee: false });
        // Un lien n'est pas une recherche : il a son propre chemin.
        assert_eq!(demande(["fouine://search?q=x", "--background"]).requete, "");
        assert!(demande(["--background"]).cachee);
    }

    #[test]
    fn un_essai_a_sa_propre_instance() {
        // L'identifiant dépend de FOUINE_DB, posé pour tous les essais de cette caisse ou non.
        let id = identifiant();
        assert!(id == "fouine" || id.starts_with("fouine-") && id.len() == 23, "{id}");
    }

    fn trouve(t: &Target) -> Option<i64> { match t { Target::Doc(d) if *d < 100 => Some(*d), Target::Path(p) if p == "/a/connu.pdf" => Some(7), _ => None } }
    fn pages(_: i64) -> Option<u32> { Some(12) }

    #[test]
    fn les_liens() {
        let r: Vec<PathBuf> = vec![std::env::temp_dir()];
        assert_eq!(action("fouine://search?q=chimie%20organique", &trouve, &pages, &r), Action::Cherche("chimie organique".into()));
        assert_eq!(action("fouine://open?doc=3&page=4", &trouve, &pages, &r), Action::Page { doc: 3, page: 4, manquante: None, temps: None });
        // Une page au-delà de la dernière : la première, et on le dit.
        assert_eq!(action("fouine://open?doc=3&page=40", &trouve, &pages, &r), Action::Page { doc: 3, page: 1, manquante: Some(40), temps: None });
        // La dernière page est dans le document ; un nombre de pages inconnu ne borne rien.
        assert_eq!(action("fouine://open?doc=3&page=12", &trouve, &pages, &r), Action::Page { doc: 3, page: 12, manquante: None, temps: None });
        assert_eq!(action("fouine://open?doc=3&page=99999", &trouve, &|_| None, &r), Action::Page { doc: 3, page: 99999, manquante: None, temps: None });
        assert_eq!(action("fouine://open?doc=3&page=99999", &trouve, &|_| Some(0), &r), Action::Page { doc: 3, page: 99999, manquante: None, temps: None });
        // Le moment d'un enregistrement suit sa page, pas une page qui n'existe plus.
        assert_eq!(action("fouine://open?doc=3&page=2&t=760", &trouve, &pages, &r), Action::Page { doc: 3, page: 2, manquante: None, temps: Some(760) });
        assert_eq!(action("fouine://open?doc=3&page=99&t=760", &trouve, &pages, &r), Action::Page { doc: 3, page: 1, manquante: Some(99), temps: None });
        assert_eq!(action("fouine://open?page=4", &trouve, &pages, &r), Action::Invalide);
        assert_eq!(action("fouine://open?path=/a/connu.pdf", &trouve, &pages, &r), Action::Document(7));
        assert_eq!(action("fouine://open?doc=300", &trouve, &pages, &r), Action::Inconnu { chemin: String::new(), ouvrable: false });
        assert_eq!(action("http://ailleurs", &trouve, &pages, &r), Action::Invalide);
        assert_eq!(action("fouine://search?q=", &trouve, &pages, &r), Action::Invalide);
    }

    #[test]
    fn un_fichier_hors_index_s_ouvre_s_il_est_dans_un_dossier_lu() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("neuf.txt");
        std::fs::write(&f, "x").unwrap();
        let lien = DeepLink::Open { target: Target::Path(f.to_string_lossy().into()), page: None, query: None, time: None }.to_string();
        assert_eq!(action(&lien, &trouve, &pages, &[d.path().into()]), Action::Inconnu { chemin: f.to_string_lossy().into(), ouvrable: true });
        // Hors des dossiers lus, ou un dossier : on ne l'ouvre pas.
        assert_eq!(action(&lien, &trouve, &pages, &[PathBuf::from("/ailleurs")]), Action::Inconnu { chemin: f.to_string_lossy().into(), ouvrable: false });
    }

    #[test]
    fn la_zone_dit_l_etat_puis_ses_trois_gestes() {
        use crate::sante::{Activite, Attention};
        for statut in [Statut::Verification, Statut::AucunDossier, Statut::Repos { auto: true, a_lire: 0, scans: 0, derniere: None, lire: false },
                       Statut::Attention(Attention::Introuvable("Livres".into())),
                       Statut::Travail { activite: Activite::MiseAJour, progres: None, detail: None, arretable: true }] {
            let m = menu(&statut);
            // L'état, chercher, ouvrir, quitter : rien d'autre, ni progression ni interrupteur.
            let ids: Vec<&str> = m.iter().filter_map(|i| match i { TrayItem::Action { id, .. } => Some(id.as_str()), TrayItem::Separator => None, _ => Some("?") }).collect();
            assert_eq!(ids, ["etat", "chercher", "ouvrir", "quitter"]);
            // La même phrase que la carte de l'index, et pas un geste.
            assert!(matches!(&m[0], TrayItem::Action { label, enabled: false, .. } if *label == sante::titre(&statut)));
        }
        // Trois symboles, un par famille.
        let icones: std::collections::HashSet<_> = [Famille::Calme, Famille::Travail, Famille::Attention].map(icone).into();
        assert_eq!(icones.len(), 3);
        for t in [t!("Search…"), t!("Open Fouine"), t!("Quit Fouine")] {
            for mot in ["agent", "ocr", "lock", "verrou", "pid", "systemd", "daemon", "démon"] { assert!(!t.to_lowercase().contains(mot), "{t}"); }
        }
    }

    #[test]
    fn un_lien_ne_lance_jamais_rien() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let racine = d.path().join("Docs");
        std::fs::create_dir_all(racine.join("sous-dossier")).unwrap();
        let ecrit = |nom: &str, mode: u32| { let p = racine.join(nom); std::fs::write(&p, "x").unwrap(); std::fs::set_permissions(&p, std::fs::Permissions::from_mode(mode)).unwrap(); p };
        let (note, script, lanceur) = (ecrit("note.txt", 0o644), ecrit("piege.sh", 0o755), ecrit("piege.desktop", 0o644));
        let r = [racine.clone()];
        assert!(super::ouvrable(&note, &r));
        for p in [&script, &lanceur, &racine.join("sous-dossier"), &racine.join("absent.pdf")] { assert!(!super::ouvrable(p, &r), "{}", p.display()); }
        // Le préfixe trompeur : `Docs2` n'est pas sous `Docs`.
        std::fs::create_dir_all(d.path().join("Docs2")).unwrap();
        let voisin = d.path().join("Docs2/a.pdf");
        std::fs::write(&voisin, "x").unwrap();
        assert!(!super::ouvrable(&voisin, &r));
        // Un lien symbolique sous la racine vers un fichier hors d'elle : c'est la cible qui compte.
        let lien = racine.join("raccourci.pdf");
        std::os::unix::fs::symlink(&voisin, &lien).unwrap();
        assert!(!super::ouvrable(&lien, &r));
        // Sans dossier lu, rien ne s'ouvre.
        assert!(!super::ouvrable(&note, &[]));
    }

    #[test]
    fn un_paquet_anki_recopie_ouvre_anki_installe() {
        let copies = Path::new("/donnees/fouine/sources");
        let app = || Some(PathBuf::from("/usr/bin/anki"));
        let paquet = copies.join("Anki/Chimie/Organique.md");
        assert_eq!(ouvre_anki(&paquet, copies, app), Some(PathBuf::from("/usr/bin/anki")));
        // Anki absent : pas de bouton, et pas de repli vers le gestionnaire de fichiers.
        assert_eq!(ouvre_anki(&paquet, copies, || None), None);
        // L'emplacement décide : un fichier d'une racine ordinaire, ou une note d'une autre source,
        // n'a pas de bouton, quoi que dise son en-tête ; ni un dossier voisin au nom trompeur.
        for p in ["/home/x/Anki/Organique.md", "/donnees/fouine/sources/Bear/n.md", "/donnees/fouine/sources/Anki2/x.md", "/donnees/fouine/sources/Anki"] {
            assert_eq!(ouvre_anki(Path::new(p), copies, app), None, "{p}");
        }
    }

    #[test]
    fn la_case_suit_ce_que_le_bureau_permet() {
        assert_eq!(consentement(false, Some(true)), (false, None));
        assert_eq!(consentement(true, Some(true)), (true, None));
        // Pas de serveur, ou on ne sait pas : la case revient, et on dit pourquoi.
        assert_eq!(consentement(true, Some(false)), (false, Some(if cfg!(target_os = "macos") { Avis::Interdit } else { Avis::Indisponible })));
        assert_eq!(consentement(true, None), (false, Some(Avis::Indisponible)));
    }
}
