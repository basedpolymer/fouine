//! L'état de l'index en une phrase et au plus un geste : la carte des réglages, la ligne du bas,
//! l'icône de la zone de notification. Pur : tout se calcule depuis ce que l'application a déjà lu,
//! et chaque cas se teste.
//!
//! Le public n'a pas à savoir qu'il existe un service, un verrou, une file : il veut savoir si
//! l'index est à jour, s'il travaille, et s'il attend un geste de lui.
use crate::dossiers::{Avancement, Etape};
use fouine_core::{LockRole, LockStatus};
use fouine_daemon::protocol::{Phase, Status};

/// Le service `fouined` vu par systemd ou launchd.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Service { /// Pas d'unité : jamais installé.
    Absent, /// Installé, pas lancé avec la session.
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    Desactive, Active, /// Pas de systemd, ou il ne répond pas.
    Inconnu }

/// La mise à jour automatique : le service, croisé avec ce qu'il fait vraiment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Automatique { Eteinte, /// Allumée il y a moins de cinq minutes, pas encore de réponse.
    Demarre, Marche, /// Allumée, mais personne ne répond.
    Muette, Inconnue }

/// Le délai au-delà duquel un service allumé qui ne répond pas est en panne.
pub const MUET_APRES: f64 = 5. * 60.;

/// `repond` : la prise de l'index répond. `allumee_il_y_a` : secondes depuis que l'application l'a allumée.
pub fn automatique(service: Service, repond: bool, allumee_il_y_a: Option<f64>) -> Automatique {
    // Un démon lancé à la main compte autant qu'un service.
    if repond { return Automatique::Marche }
    match service {
        Service::Absent | Service::Desactive => Automatique::Eteinte,
        Service::Inconnu => Automatique::Inconnue,
        Service::Active if allumee_il_y_a.is_some_and(|t| (0. ..MUET_APRES).contains(&t)) => Automatique::Demarre,
        Service::Active => Automatique::Muette,
    }
}

/// Pourquoi un dossier ne se lit pas en ce moment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Souci { Debranche, Introuvable, Illisible }

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Gravite { Vert, Orange }

/// Un geste proposé. Le libellé se tire du cas.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Geste { LireScans, MettreAJour, Arreter, AjouterDossier, Relancer, Reverifier }

/// Ce qu'une ligne de santé dit, en données : la phrase est l'affaire de `phrase`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Message {
    AutoMarche, AutoDemarre, AutoEteinte, AutoMuette, AutoInconnue,
    IndexLibre, /// `moi` : c'est cette application qui écrit.
    IndexEcrit { par: LockRole, moi: bool },
    AucunDossier, Debranche(String), Introuvable(String), Illisible(String), DossiersLisibles,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ligne { pub gravite: Gravite, pub message: Message, pub geste: Option<Geste> }
fn ligne(gravite: Gravite, message: Message, geste: Option<Geste>) -> Ligne { Ligne { gravite, message, geste } }

/// Trois lignes : la mise à jour automatique, l'index, les dossiers. Orange seulement si un geste
/// rend une fonction promise ; le reste est vert. Le rouge du Swift (données en danger) n'a plus de cas.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sante { pub auto: Ligne, pub index: Ligne, pub dossiers: Ligne }

impl Sante {
    pub fn lignes(&self) -> [&Ligne; 3] { [&self.auto, &self.index, &self.dossiers] }
    pub fn pire(&self) -> Gravite { self.lignes().iter().map(|l| l.gravite).max().unwrap_or(Gravite::Vert) }
    /// Tout vert ET aucun geste : « Aucun dossier » est vert, mais son geste doit se voir.
    pub fn tout_va_bien(&self) -> bool { self.lignes().iter().all(|l| l.gravite == Gravite::Vert && l.geste.is_none()) }
    /// Tout vert : seule la ligne qui propose un geste ; sinon les trois.
    pub fn a_montrer(&self) -> Vec<&Ligne> {
        let v = self.lignes();
        if self.pire() == Gravite::Vert { v.into_iter().filter(|l| l.geste.is_some()).collect() } else { v.to_vec() }
    }
}

/// `dossiers` : les dossiers ACTIFS, leur nom et leur souci. `pid` : celui de cette application.
pub fn sante(auto: Automatique, verrou: &LockStatus, dossiers: &[(String, Option<Souci>)], pid: i32) -> Sante {
    use {Gravite::*, Message::*};
    let auto = match auto {
        Automatique::Marche => ligne(Vert, AutoMarche, None),
        Automatique::Demarre => ligne(Vert, AutoDemarre, None),
        // Éteinte, c'est un choix.
        Automatique::Eteinte => ligne(Vert, AutoEteinte, None),
        // Rien n'est perdu : il faut le relancer.
        Automatique::Muette => ligne(Orange, AutoMuette, Some(Geste::Relancer)),
        // Aucun geste ne répare ce qu'on ne sait pas lire : le dire, sans alarmer.
        Automatique::Inconnue => ligne(Vert, AutoInconnue, None),
    };
    // Tenu, c'est une activité normale ; abandonné par un mort, il se reprend tout seul.
    let index = match verrou {
        LockStatus::Held(h) => ligne(Vert, IndexEcrit { par: h.role, moi: h.pid == pid }, None),
        LockStatus::Free | LockStatus::Stale(_) => ligne(Vert, IndexLibre, None),
    };
    let premier = |s: Souci| dossiers.iter().find(|d| d.1 == Some(s)).map(|d| d.0.clone());
    let dossiers = if dossiers.is_empty() { ligne(Vert, AucunDossier, Some(Geste::AjouterDossier)) }
        else if let Some(n) = premier(Souci::Debranche) { ligne(Orange, Debranche(n), Some(Geste::Reverifier)) }
        else if let Some(n) = premier(Souci::Introuvable) { ligne(Orange, Introuvable(n), Some(Geste::Reverifier)) }
        else if let Some(n) = premier(Souci::Illisible) { ligne(Orange, Illisible(n), Some(Geste::Reverifier)) }
        else { ligne(Vert, DossiersLisibles, None) };
    Sante { auto, index, dossiers }
}

// L'état de l'index

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Activite { MiseAJour, /// Un autre programme écrit (la commande).
    Ailleurs, /// Le service lit les scans parce qu'on l'a demandé ; le compte est en pages.
    Scans }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progres { pub fait: usize, pub total: usize }
impl Progres { pub fn part(self) -> f32 { if self.total == 0 { 0. } else { (self.fait as f32 / self.total as f32).min(1.) } } }

/// Ce qui réclame un geste, et le porte.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Attention { Debranche(String), Introuvable(String), Illisible(String), AutoMuette }
impl Attention {
    pub fn geste(&self) -> Geste { if *self == Self::AutoMuette { Geste::Relancer } else { Geste::Reverifier } }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Statut {
    /// Rien n'est encore lu : rien à dire, rien à proposer.
    Verification,
    AucunDossier,
    Attention(Attention),
    Travail { activite: Activite, progres: Option<Progres>, detail: Option<String>, arretable: bool },
    /// `a_lire` : les documents trouvés pas encore lus ; `derniere` : le dernier document rangé, en
    /// secondes depuis 1970 ; `lire` : les scans peuvent se lire tout de suite, le service répond et le
    /// modèle est là.
    Repos { auto: bool, a_lire: i64, scans: i64, derniere: Option<f64>, lire: bool },
}

impl Statut {
    pub fn geste(&self) -> Option<Geste> {
        match self {
            Self::Verification => None,
            Self::AucunDossier => Some(Geste::AjouterDossier),
            Self::Attention(a) => Some(a.geste()),
            Self::Travail { arretable, .. } => arretable.then_some(Geste::Arreter),
            Self::Repos { lire: true, .. } => Some(Geste::LireScans),
            Self::Repos { auto, .. } => (!auto).then_some(Geste::MettreAJour),
        }
    }
    pub fn travaille(&self) -> bool { matches!(self, Self::Travail { .. }) }
    /// L'icône de la zone de notification : trois familles, pas une de plus.
    pub fn famille(&self) -> Famille {
        match self { Self::Travail { .. } => Famille::Travail, Self::Attention(_) => Famille::Attention, _ => Famille::Calme }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Famille { Calme, Travail, Attention }

/// Tout ce que l'évaluation regarde.
pub struct Entree<'a> {
    /// Dossiers et service lus au moins une fois.
    pub lu: bool,
    pub dossiers: &'a [(String, Option<Souci>)],
    /// La liste des dossiers n'a pas pu se lire : on ne sait pas ce qu'il y a à indexer.
    pub erreur_dossiers: bool,
    /// La passe de cette application, et si son arrêt est demandé.
    pub passe: Option<(Avancement, bool)>,
    pub sante: &'a Sante,
    /// La mise à jour automatique est allumée (ou un démon répond).
    pub auto: bool,
    pub demon: Option<&'a Status>,
    /// Les documents trouvés pas encore lus : tant qu'il en reste, l'index n'est pas à jour.
    pub a_lire: i64,
    pub scans: i64,
    /// Le modèle qui lit les scans n'est pas installé.
    pub sans_lecteur: bool,
    pub derniere: Option<f64>,
}

pub fn statut(e: &Entree) -> Statut {
    if !e.lu { return Statut::Verification }
    if e.dossiers.is_empty() && !e.erreur_dossiers { return Statut::AucunDossier }
    // La passe de l'application d'abord : c'est l'utilisateur qui l'a demandée, et il peut l'arrêter.
    if let Some((a, arret)) = e.passe {
        let activite = if a.etape == Etape::Attente { Activite::Ailleurs } else { Activite::MiseAJour };
        let progres = (a.total > 0).then_some(Progres { fait: a.fait.min(a.total), total: a.total });
        return Statut::Travail { activite, progres, detail: None, arretable: !arret }
    }
    if e.erreur_dossiers { return Statut::Verification }
    if let Some(a) = attention(e) { return Statut::Attention(a) }
    // Un autre programme écrit : l'index se met à jour, sans qu'on puisse l'arrêter d'ici.
    if let Message::IndexEcrit { par, moi: false } = e.sante.index.message && par != LockRole::Daemon {
        return Statut::Travail { activite: Activite::Ailleurs, progres: None, detail: None, arretable: false }
    }
    if let Some(s) = e.demon {
        let detail = (!s.detail.is_empty()).then(|| s.detail.clone());
        let progres = (s.total > 0).then_some(Progres { fait: s.done.min(s.total), total: s.total });
        // Ses passes automatiques ne se montrent que lorsqu'elles ont quelque chose à lire :
        // elles reviennent trois secondes après chaque fichier enregistré.
        let travail = |activite| Statut::Travail { activite, progres, detail: detail.clone(), arretable: s.pass.is_some() };
        match s.phase {
            Phase::Crawl if s.pass.is_some() || s.total > 0 => return travail(Activite::MiseAJour),
            Phase::Extract if s.total > 0 => return travail(Activite::MiseAJour),
            Phase::Optimize => return travail(Activite::MiseAJour),
            // Une file de scans qui attend un ordinateur libre n'est pas une écriture : c'est le repos.
            Phase::Waiting if s.ocr_queue == 0 => return Statut::Travail { activite: Activite::Ailleurs, progres: None, detail: None, arretable: false },
            // Demandés maintenant : ils se montrent et s'arrêtent. D'eux-mêmes, ils se lisent en silence.
            _ if s.reading_now => return Statut::Travail { activite: Activite::Scans, progres: progres.filter(|_| s.phase == Phase::Ocr),
                detail: if s.phase == Phase::Waiting { Some(attente(&s.detail)) } else { detail.filter(|_| s.phase == Phase::Ocr) }, arretable: true },
            _ => {
                let scans = e.scans.max(s.ocr_queue);
                return Statut::Repos { auto: true, a_lire: e.a_lire, scans, derniere: e.derniere, lire: scans > 0 && e.a_lire == 0 && !e.sans_lecteur }
            }
        }
    }
    if let Message::IndexEcrit { par: LockRole::Daemon, .. } = e.sante.index.message {
        return Statut::Travail { activite: Activite::MiseAJour, progres: None, detail: None, arretable: false }
    }
    Statut::Repos { auto: e.auto, a_lire: e.a_lire, scans: e.scans, derniere: e.derniere, lire: false }
}

/// Pourquoi le service ne lit pas encore ce qu'on lui a demandé : ses mots sont en anglais, pour son journal.
fn attente(dit: &str) -> String {
    if dit.contains("thermal") || dit.contains("CPU speed") { t!("Waiting for the computer to cool down.") }
    else if dit.contains("unreadable root") { t!("Waiting for every folder to be readable.") }
    else { t!("Another program is writing to the index; searching still works.") }.into()
}

/// Les lignes orange, en un cas qui porte son geste. Les dossiers d'abord.
fn attention(e: &Entree) -> Option<Attention> {
    match &e.sante.dossiers.message {
        Message::Debranche(n) => return Some(Attention::Debranche(n.clone())),
        Message::Introuvable(n) => return Some(Attention::Introuvable(n.clone())),
        Message::Illisible(n) => return Some(Attention::Illisible(n.clone())),
        _ => {}
    }
    (e.sante.auto.message == Message::AutoMuette).then_some(Attention::AutoMuette)
}

// Les phrases

pub fn titre(s: &Statut) -> String {
    match s {
        Statut::Verification => t!("Checking…").into(),
        Statut::AucunDossier => t!("No folder to index").into(),
        Statut::Attention(a) => match a {
            Attention::Debranche(n) => t!("The disk holding “{folder}” is not plugged in", folder = n),
            Attention::Introuvable(n) => t!("Fouine cannot find “{folder}”", folder = n),
            Attention::Illisible(n) => t!("Fouine cannot open the files in “{folder}”", folder = n),
            Attention::AutoMuette => t!("Automatic index updates are not starting").into(),
        },
        Statut::Travail { activite: Activite::MiseAJour, .. } => t!("Updating the index").into(),
        Statut::Travail { activite: Activite::Ailleurs, .. } => t!("The index is being updated").into(),
        Statut::Travail { activite: Activite::Scans, .. } => t!("Reading the scans").into(),
        // Des documents trouvés attendent d'être lus (une passe arrêtée, le service qui démarre) : pas « à jour ».
        Statut::Repos { auto: true, a_lire: n @ 1.., .. } => tn!(*n, "{n} document to read", "{n} documents to read"),
        Statut::Repos { auto: false, a_lire: n @ 1.., .. } => tn!(*n, "Manual updates — {n} document to read", "Manual updates — {n} documents to read"),
        Statut::Repos { auto: true, scans: 0, .. } => t!("Up to date").into(),
        Statut::Repos { auto: true, scans, .. } => tn!(*scans, "Up to date — {n} scanned page to read", "Up to date — {n} scanned pages to read"),
        Statut::Repos { auto: false, scans: 0, .. } => t!("Manual updates").into(),
        Statut::Repos { auto: false, scans, .. } => tn!(*scans, "Manual updates — {n} scanned page to read", "Manual updates — {n} scanned pages to read"),
    }
}

/// La ligne sous le titre. `maintenant` en secondes depuis 1970.
pub fn detail(s: &Statut, maintenant: f64) -> Option<String> {
    match s {
        Statut::Verification | Statut::AucunDossier => None,
        Statut::Attention(a) => Some(match a {
            Attention::Debranche(_) => t!("Its documents stay searchable. Plug the disk in to keep them up to date."),
            Attention::Introuvable(_) => t!("Its documents stay searchable. If you moved or renamed it, remove it from your folders and add it again from its new place."),
            Attention::Illisible(_) if cfg!(target_os = "macos") => t!("Its documents stay searchable. Allow Fouine to read it in System Settings › Privacy & Security › Files and Folders › Fouine, then check again."),
            Attention::Illisible(_) => t!("Its documents stay searchable. Check that the folder still holds your documents and that its disk works, then check again."),
            Attention::AutoMuette if cfg!(target_os = "macos") => return Some(t!("Restarting them usually fixes it. If not, the file {path} says why.", path = fouine_crawl::policy::display(&fouine_core::paths::log()))),
            Attention::AutoMuette => t!("Restarting them usually fixes it. If not, “journalctl --user -u fouined” says why."),
        }.into()),
        Statut::Travail { detail: Some(d), .. } => Some(d.clone()),
        Statut::Travail { activite: Activite::Ailleurs, .. } => Some(t!("Another program is writing to the index; searching still works.").into()),
        Statut::Travail { .. } => None,
        Statut::Repos { auto: true, a_lire: 1.., .. } => Some(t!("Automatic index updates read them in a moment.").into()),
        // La passe de la fenêtre ne lit pas les scans : seuls le service et la commande le font.
        Statut::Repos { auto: false, a_lire: 0, scans, .. } if *scans > 0 => Some(t!("Automatic index updates read them while the computer is idle; without them, the command “fouine ocr” reads them.").into()),
        Statut::Repos { auto: false, .. } => Some(t!("Fouine only updates the index when you ask.").into()),
        Statut::Repos { scans, .. } if *scans > 0 => Some(t!("They are read automatically while the computer is idle.").into()),
        Statut::Repos { derniere: Some(d), .. } => Some(t!("Updated {age} ago", age = age(maintenant - d))),
        Statut::Repos { .. } => None,
    }
}

pub fn libelle(g: Geste) -> &'static str {
    match g {
        Geste::LireScans => t!("Read the scans now"),
        Geste::MettreAJour => t!("Update now"),
        Geste::Arreter => t!("Stop"),
        Geste::AjouterDossier => t!("Add a folder…"),
        Geste::Relancer => t!("Restart index updates"),
        Geste::Reverifier => t!("Check again"),
    }
}

/// Le temps qui reste, d'après le débit des dix dernières minutes (le Swift : IndexRateEstimator).
/// Un changement d'étape ou de total, ou un compte qui recule, repart de zéro.
#[derive(Debug, Default, Clone)]
pub struct Estimateur { points: Vec<(f64, usize)>, cle: Option<(String, usize)> }

impl Estimateur {
    const FENETRE: f64 = 600.;
    /// Moins d'un document à l'heure ne projette rien d'utile : des semaines.
    const DEBIT_MIN: f64 = 1. / 3_600.;

    pub fn observe(&mut self, etape: &str, fait: usize, total: usize, quand: f64) {
        if self.cle.as_ref().is_none_or(|c| c.0 != etape || c.1 != total) || self.points.last().is_some_and(|p| fait < p.1) {
            self.points.clear();
            self.cle = Some((etape.to_owned(), total));
        }
        if self.points.last().is_some_and(|p| p.0 == quand) { return }
        self.points.push((quand, fait));
        // Deux points au moins : le débit se mesure entre eux.
        while self.points.len() > 2 && self.points[0].0 < quand - Self::FENETRE { self.points.remove(0); }
    }
    pub fn oublie(&mut self) { *self = Self::default(); }
    /// Secondes restantes, ou `None` tant qu'on ne sait pas.
    pub fn reste(&self) -> Option<f64> {
        let (Some(&(t0, f0)), Some(&(t1, f1)), Some((_, total))) = (self.points.first(), self.points.last(), &self.cle) else { return None };
        if *total == 0 || t1 <= t0 || f1 <= f0 { return None }
        let debit = (f1 - f0) as f64 / (t1 - t0);
        (debit >= Self::DEBIT_MIN).then(|| total.saturating_sub(f1) as f64 / debit)
    }
}

/// « moins de deux minutes », « environ 25 min », « environ 2 h », « environ 3 jours » : en chiffres ronds.
pub fn reste(secondes: f64) -> String {
    let s = secondes.max(0.);
    if s < 120. { t!("less than two minutes left").into() }
    else if s < 5_400. { t!("about {min} min left", min = (s / 60.).round() as i64) }
    else if s < 172_800. { t!("about {h} h left", h = (s / 3_600.).round() as i64) }
    else { tn!((s / 86_400.).round() as i64, "about {n} day left", "about {n} days left") }
}

/// « un instant », « 10 min », « 2 h », « 3 jours » : jamais de secondes.
pub fn age(secondes: f64) -> String {
    let s = secondes.max(0.);
    if s < 90. { t!("a moment").into() }
    else if s < 5_400. { t!("{min} min", min = (s / 60.) as i64) }
    else if s < 172_800. { t!("{h} h", h = (s / 3_600.) as i64) }
    else { tn!((s / 86_400.) as i64, "{n} day", "{n} days") }
}

/// Ce que dit une ligne de santé.
pub fn phrase(m: &Message) -> String {
    match m {
        Message::AutoMarche => t!("Automatic index updates are on: the index follows your files, even when Fouine is closed.").into(),
        Message::AutoDemarre => t!("Automatic index updates are starting…").into(),
        Message::AutoEteinte => t!("Automatic index updates are off: the index is updated when you ask.").into(),
        Message::AutoMuette => t!("Automatic index updates are not starting").into(),
        Message::AutoInconnue => t!("Fouine cannot tell whether automatic index updates are on.").into(),
        Message::IndexLibre => t!("The index is available.").into(),
        Message::IndexEcrit { moi: true, .. } | Message::IndexEcrit { par: LockRole::App, .. } => t!("Fouine is updating the index…").into(),
        Message::IndexEcrit { par: LockRole::Daemon, .. } => t!("The index is updating itself…").into(),
        Message::IndexEcrit { .. } => t!("Another program is writing to the index; searching still works.").into(),
        Message::AucunDossier => t!("No folder to index").into(),
        Message::Debranche(n) => t!("The disk holding “{folder}” is not plugged in", folder = n),
        Message::Introuvable(n) => t!("Fouine cannot find “{folder}”", folder = n),
        Message::Illisible(n) => t!("Fouine cannot open the files in “{folder}”", folder = n),
        Message::DossiersLisibles => t!("Every folder can be read.").into(),
    }
}

// La place sur le disque

/// Ce qu'on dit de la place libre : le plus souvent, rien. Moins de 5 Go, on le dit sans alarme ;
/// moins de 1 Go, avec le geste. Un volume qui ne répond pas : rien, une phrase fausse vaut moins que rien.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place { Rien, Peu { libre: u64, index: u64 }, Juste { libre: u64, index: u64 } }

impl Place {
    pub fn de(libre: Option<u64>, index: u64) -> Self {
        let Some(libre) = libre else { return Self::Rien };
        match fouine_core::disk::level(libre) {
            fouine_core::disk::Level::Tight => Self::Juste { libre, index },
            fouine_core::disk::Level::Low => Self::Peu { libre, index },
            fouine_core::disk::Level::Ok => Self::Rien,
        }
    }
    pub fn phrase(self) -> Option<String> {
        use crate::textes::octets;
        match self {
            Self::Rien => None,
            Self::Peu { libre, index } => Some(t!("Your disk has {free} left; your index uses {index}.", free = octets(libre), index = octets(index))),
            Self::Juste { libre, index } => Some(t!("Your disk has only {free} left and your index uses {index}: Fouine may run out of room to finish it. Free up some space, or remove a folder you no longer need.", free = octets(libre), index = octets(index))),
        }
    }
}

/// Relire les comptes de l'index : au plus toutes les dix secondes pendant un travail, une fois à
/// sa fin, jamais au repos.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct Recompte { lu: Option<f64>, travaillait: bool }
impl Recompte {
    pub const INTERVALLE: f64 = 10.;
    pub fn faut_il(&mut self, travaille: bool, maintenant: f64) -> bool {
        let oui = if travaille { self.lu.is_none_or(|l| maintenant - l >= Self::INTERVALLE) } else { self.travaillait };
        self.travaillait = travaille;
        if oui { self.lu = Some(maintenant); }
        oui
    }
}

#[cfg(test)]
#[path = "sante_tests.rs"]
mod tests;
