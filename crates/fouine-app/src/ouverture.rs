//! L'index ne s'ouvre pas : ce qui se passe, dit comme un geste, et de quoi le faire (le Swift :
//! OpenFailureView). Le message brut reste en petit, sélectionnable, pour un rapport de bogue.
use std::path::{Path, PathBuf};

use fouine_core::store::{LockHolder, LockRole, LockStatus, Store, inspect_lock};
use rune::*;

use crate::etat::Etat;
use crate::theme::{self, Theme};
use crate::vue::{bouton, mot};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Diagnostic { Abime, Occupe(String), PlusRecent, TropAncien, Plein, Inaccessible, Autre(String) }

/// L'ordre va du plus étroit au plus large : « malformed database schema » est une corruption,
/// pas un désaccord de version ; « full-text » n'est pas un disque plein. Les motifs sont ceux que
/// SQLite et le cœur écrivent vraiment. Qu'un autre programme écrive se sait par le verrou et par le
/// type d'erreur du cœur (`occupe` : `store::is_busy`), jamais par une phrase.
pub fn diagnostique(erreur: &str, verrou: &LockStatus, occupe: bool) -> Diagnostic {
    let e = erreur.to_lowercase();
    let un = |v: &[&str]| v.iter().any(|m| e.contains(m));
    if un(&["malformed", "not a database", "corrupt"]) { return Diagnostic::Abime }
    if let LockStatus::Held(h) = verrou { return Diagnostic::Occupe(qui(h)) }
    if occupe { return Diagnostic::Occupe(t!("another program").into()) }
    if e.contains("newer version") { return Diagnostic::PlusRecent }
    // Un index d'un autre schéma ne se met pas à jour : il se refait.
    if un(&["too old", "is schema v"]) { return Diagnostic::TropAncien }
    if un(&["database or disk is full", "no space left", "enospc"]) { return Diagnostic::Plein }
    if un(&["no such file", "permission denied", "operation not permitted", "read-only file system"]) { return Diagnostic::Inaccessible }
    Diagnostic::Autre(erreur.into())
}

/// Qui écrit, sans pid : il ne dit rien à qui lit.
pub fn qui(h: &LockHolder) -> String {
    let heure = h.since.to_zoned(jiff::tz::TimeZone::system()).strftime("%H:%M").to_string();
    let qui = match h.role {
        LockRole::Daemon => t!("automatic index updates"),
        LockRole::Cli => t!("the command line"),
        LockRole::App => t!("this application"),
        LockRole::Mcp => t!("the assistant’s server"),
    };
    t!("{who}, since {time}", who = qui, time = heure)
}

impl Diagnostic {
    pub fn message(&self) -> String {
        match self {
            Self::Abime => t!("The index file is damaged. Restore a backup if you have one; otherwise build the index again: Fouine will read your folders again (this can take a long time).").into(),
            Self::Occupe(qui) => t!("Try again in a moment: the index is being updated ({who}).", who = qui),
            Self::PlusRecent => t!("This index was created by a newer version of Fouine. Update Fouine.").into(),
            Self::TropAncien => t!("This index comes from an older version of Fouine and can no longer be used. Fouine has to build it again from your folders.").into(),
            Self::Plein => t!("The disk is full. Free up some disk space, then try again.").into(),
            Self::Inaccessible => t!("Fouine cannot read or create its index file. Check that the disk is not read-only and that Fouine is allowed to access its folder.").into(),
            Self::Autre(e) => e.clone(),
        }
    }
    /// Refaire l'index est le geste quand rien d'autre ne le rouvrira.
    fn a_refaire(&self) -> bool { matches!(self, Self::TropAncien | Self::Abime) }
}

/// « SQLite format 3\0 » : les seize premiers octets de toute base SQLite.
const ENTETE: &[u8; 16] = b"SQLite format 3\0";

fn nom_de_sauvegarde(nom: &str, base: &str) -> bool {
    if nom == base { return false }
    let n = nom.to_lowercase();
    // Les journaux et les bases écartées par une restauration portent le nom de la base.
    if n.ends_with("-wal") || n.ends_with("-shm") || n.ends_with("-journal") || n.contains(".corrupt-") { return false }
    let ext = Path::new(&n).extension().and_then(|e| e.to_str()).unwrap_or("");
    ["db", "sqlite", "sqlite3", "bak", "backup"].contains(&ext) || n.contains("backup") || n.contains("sauvegarde")
}

fn est_une_base(p: &Path) -> bool {
    use std::io::Read;
    let mut tete = [0u8; 16];
    std::fs::File::open(p).and_then(|mut f| f.read_exact(&mut tete)).is_ok() && &tete == ENTETE
}

/// La sauvegarde la plus récente à côté de l'index : un nom de sauvegarde ET un en-tête SQLite.
pub fn sauvegarde_voisine(base: &Path) -> Option<PathBuf> {
    let nom = base.file_name()?.to_string_lossy().into_owned();
    std::fs::read_dir(base.parent()?).ok()?.flatten()
        .filter(|e| nom_de_sauvegarde(&e.file_name().to_string_lossy(), &nom) && est_une_base(&e.path()))
        .max_by_key(|e| e.metadata().and_then(|m| m.modified()).ok())
        .map(|e| e.path())
}

fn journaux(base: &Path) -> [PathBuf; 2] {
    let avec = |s: &str| { let mut p = base.as_os_str().to_owned(); p.push(s); PathBuf::from(p) };
    [avec("-wal"), avec("-shm")]
}

/// Met `sauvegarde` à la place de l'index. L'ancien n'est pas détruit, il est écarté à côté
/// (son nom est rendu) ; si la copie échoue, il reprend sa place : sans cela, la réouverture
/// créerait un index vide et l'échec passerait pour une réussite.
pub fn restaure(base: &Path, sauvegarde: &Path) -> std::io::Result<Option<PathBuf>> {
    let tampon = jiff::Timestamp::now().strftime("%Y%m%d-%H%M%S").to_string();
    let ecarte = base.with_file_name(format!("{}.corrupt-{tampon}", base.file_name().map_or("fouine.db".into(), |n| n.to_string_lossy())));
    let avait = base.exists();
    if avait { std::fs::rename(base, &ecarte)?; }
    // Les journaux de l'ancienne base ne valent rien pour la nouvelle : SQLite les refuserait.
    for j in journaux(base) { let _ = std::fs::remove_file(j); }
    if let Err(e) = std::fs::copy(sauvegarde, base) {
        let _ = std::fs::remove_file(base);
        if avait { let _ = std::fs::rename(&ecarte, base); }
        return Err(e)
    }
    Ok(avait.then_some(ecarte))
}

/// Le seul chemin de l'application qui détruise l'index : la base ET ses journaux (un `-wal`
/// laissé ferait refuser la base suivante), puis une base neuve, vide, au schéma du jour.
pub fn refait(base: &Path) -> Result<(), String> {
    match std::fs::remove_file(base) { Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.to_string()), _ => {} }
    for j in journaux(base) { let _ = std::fs::remove_file(j); }
    Store::open(base).map(drop).map_err(|e| e.to_string())
}

/// Ce que l'écran de panne retient entre deux images.
#[derive(Default)]
pub struct Panne {
    pub confirme: Option<Confirme>,
    pub avis: Option<String>,
    pub diagnostic: Option<String>,
    pub en_cours: bool,
}
#[derive(Clone, PartialEq)]
pub enum Confirme { Restaure(PathBuf), Refait }

impl Etat {
    pub fn panne(&self) -> Option<&str> { self.rech.reponse.erreur.as_deref().filter(|_| self.rech.reponse.panne) }
    pub fn reessaie(&mut self) { self.rech.panne = Panne::default(); self.relance(); }
    /// Le fichier de l'index n'est plus le même : le service, qui tient l'ancien ouvert, y écrirait en vain.
    fn change_d_index(&mut self) {
        if fouine_daemon::is_running(&fouine_core::paths::database()) { self.ordonne(crate::dossiers::Ordre::Relance); }
        self.reessaie();
    }
    pub fn confirme(&mut self, tx: &mut Tx) {
        let base = fouine_core::paths::database();
        match self.rech.panne.confirme.take() {
            Some(Confirme::Restaure(p)) => match restaure(&base, &p) {
                Ok(ecarte) => {
                    let nom = nom(&p);
                    let dit = match ecarte {
                        Some(e) => t!("The backup “{backup}” is now in use. The previous index was kept next to it, as “{previous}”; you can delete it once everything works.", backup = nom, previous = self::nom(&e)),
                        None => t!("The backup “{backup}” is now in use.", backup = nom),
                    };
                    self.change_d_index();
                    self.dire(dit, tx);
                }
                Err(e) => self.rech.panne.avis = Some(t!("Backup not restored. The copy failed: {error}. The current index stayed in place. Check that there is room left on the disk, then try again.", error = e)),
            },
            Some(Confirme::Refait) => match refait(&base) {
                Ok(()) => self.change_d_index(),
                Err(e) => self.rech.panne.avis = Some(t!("Index not deleted. Fouine could not delete the old index: {error}. Choose “Show the file”, quit Fouine, move the index to the trash, then open Fouine again.", error = e)),
            },
            None => {}
        }
    }
    fn choisit_sauvegarde(&mut self, tx: &mut Tx) {
        let o = FileDialogOptions { title: t!("Restore a backup").into(), confirm_label: Some(t!("Restore").into()), ..Default::default() };
        tx.open_file(o, |s: &mut Etat, r, tx| match r {
            Ok(Some(p)) => s.rech.panne.confirme = Some(Confirme::Restaure(p)),
            Ok(None) => {}
            Err(e) => s.dire(e.to_string(), tx),
        });
    }
}

fn nom(p: &Path) -> String { p.file_name().map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().into_owned()) }

/// L'écran entier : la phrase qui dit le geste, puis les gestes.
pub fn vue(s: &Etat, t: &Theme, l: f32, brut: &str) -> El {
    let base = fouine_core::paths::database();
    let d = diagnostique(brut, &inspect_lock(&fouine_core::paths::lock(&base)), s.rech.reponse.occupe);
    let p = &s.rech.panne;
    let mut page = col().key("panne").role("alert").label(t!("Cannot open the index")).w((l - 48.).min(640.)).fill(t.papier).radius(3.)
        .shadow(1., 3., Color::BLACK.alpha(0.16)).px(44.).py(38.).gap(16.)
        .child(mot(t!("Cannot open the index"), theme::TITRE, t.encre))
        .child(mot(d.message(), theme::CORPS, t.encre).wrap().w_full().selectable(true))
        .child(col().w_full().gap(4.)
            .child(mot(t!("Index file: {path}", path = base.display()), theme::PETIT_CODE, t.doux).wrap().w_full().selectable(true))
            .children((d.message() != brut).then(|| mot(brut.to_owned(), theme::PETIT_CODE, t.doux).wrap().w_full().selectable(true).max_lines(2))));
    if let Some(c) = &p.confirme {
        let (titre, texte, oui) = match c {
            Confirme::Restaure(f) => (t!("Restore the backup “{backup}”?", backup = nom(f)), t!("It replaces the current index, which is kept next to it."), t!("Restore")),
            Confirme::Refait => (t!("Build the index again?").into(), t!("Everything Fouine read in your documents will be deleted, including the text recognised on scanned pages. Everything will have to be read again, which can take several hours. Your documents themselves are never touched."), t!("Build again")),
        };
        page = page.child(col().key("confirme").role("alertdialog").label(titre.clone()).w_full().gap(10.).padding(16.).radius(6.).border(1., t.trait_)
            .child(mot(titre, theme::FORT, t.encre).wrap().w_full())
            .child(mot(texte, theme::CORPS, t.doux).wrap().w_full())
            .child(row().gap(10.).pt(4.)
                .child(bouton("oui", oui, t).on_press(|s: &mut Etat, tx: &mut Tx| s.confirme(tx)))
                .child(bouton("non", t!("Cancel"), t).on_press(|s: &mut Etat| s.rech.panne.confirme = None))));
    } else {
        let mut gestes = row().key("gestes").w_full().flex_wrap().gap(10.).pt(6.);
        if d.a_refaire() { gestes = gestes.child(bouton("refaire", t!("Build the index again…"), t).on_press(|s: &mut Etat| s.rech.panne.confirme = Some(Confirme::Refait))); }
        gestes = gestes.child(bouton("reessayer", t!("Try again"), t).on_press(|s: &mut Etat| s.reessaie()))
            .child(bouton("montrer", t!("Show the file"), t).on_press(|s: &mut Etat| s.moteur.dehors(crate::moteur::Dehors { chemin: fouine_core::paths::database(), page: None, dossier: true, programme: false, temps: None })))
            .child(bouton("diagnostic", if p.en_cours { t!("Diagnostic in progress…") } else { t!("Diagnostic") }, t).on_press(|s: &mut Etat| if !s.rech.panne.en_cours { s.rech.panne.en_cours = true; s.moteur.diagnostic() }));
        gestes = match sauvegarde_voisine(&base) {
            Some(f) => gestes.child(bouton("restaurer", &t!("Restore the backup “{backup}”", backup = nom(&f)), t).on_press(move |s: &mut Etat| s.rech.panne.confirme = Some(Confirme::Restaure(f.clone())))),
            None => gestes.child(bouton("restaurer", t!("Restore a backup…"), t).on_press(|s: &mut Etat, tx: &mut Tx| s.choisit_sauvegarde(tx))),
        };
        page = page.child(gestes);
    }
    if let Some(a) = &p.avis { page = page.child(mot(a.clone(), theme::CORPS, t.encre).wrap().w_full().selectable(true)); }
    if let Some(sortie) = &p.diagnostic {
        let copie = sortie.clone();
        page = page.child(col().key("sortie").w_full().gap(8.)
            .child(mot(t!("This is what Fouine’s diagnostic tool reports. Copy it into a bug report if you need help."), theme::PETIT, t.doux).wrap().w_full())
            .child(col().w_full().max_h(260.).scroll(ScrollSpec { stick_bottom: false }).padding(10.).radius(6.).fill(t.bureau)
                .child(mot(sortie.clone(), theme::PETIT_CODE, t.encre).wrap().w_full().selectable(true)))
            .child(row().child(bouton("copier", t!("Copy"), t).on_press(move |s: &mut Etat, tx: &mut Tx| s.copie(copie.clone(), t!("Diagnostic copied."), tx)))));
    }
    let fond = col().w_full().h_full().fill(t.bureau).transition(Transition::none());
    fond.child(col().w_full().grow(1.).min_h(0.).scroll(ScrollSpec { stick_bottom: false }).items_center().py(40.).child(page))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(e: &str) -> Diagnostic { diagnostique(e, &LockStatus::Free, false) }

    #[test]
    fn la_corruption_passe_avant_le_schema() {
        assert_eq!(d("database disk image is malformed"), Diagnostic::Abime);
        assert_eq!(d("malformed database schema (page_fts) - near \"(\": syntax error"), Diagnostic::Abime);
        assert_eq!(d("file is not a database"), Diagnostic::Abime);
        assert_eq!(d("opening /x/fouine.db: corrupt index page"), Diagnostic::Abime);
    }

    #[test]
    fn un_verrou_tenu_dit_qui_sans_pid() {
        let h = LockHolder { pid: 4321, role: LockRole::Daemon, since: jiff::Timestamp::now() };
        let Diagnostic::Occupe(qui) = diagnostique("database is locked", &LockStatus::Held(h), false) else { panic!() };
        assert!(qui.starts_with(t!("automatic index updates")), "{qui}");
        assert!(!qui.contains("4321"));
        // Sans verrou visible, c'est le type d'erreur du cœur qui le dit, pas la phrase.
        let occupe = fouine_core::store::busy("the daemon");
        assert!(fouine_core::store::is_busy(&occupe));
        assert_eq!(diagnostique(&occupe.to_string(), &LockStatus::Free, true), Diagnostic::Occupe(t!("another program").into()));
        assert_eq!(d("the index is locked: the agent"), Diagnostic::Autre("the index is locked: the agent".into()));
    }

    #[test]
    fn plus_recent_ou_trop_ancien_avec_les_phrases_du_coeur() {
        assert_eq!(d("this Fouine index was written by a newer version — update the fouine binary"), Diagnostic::PlusRecent);
        assert_eq!(d("this Fouine index is too old (schema v8, this binary expects v11) — delete it and index again"), Diagnostic::TropAncien);
        // Ce que dit un lecteur devant un schéma voisin : même geste, l'index se refait.
        assert_eq!(d("this Fouine index is schema v7: `fouine maintain` (or fouined) brings it to v8"), Diagnostic::TropAncien);
        let m = Diagnostic::TropAncien.message().to_lowercase();
        for jargon in ["schema", "schéma", "migration", "v9"] { assert!(!m.contains(jargon), "{m}"); }
    }

    #[test]
    fn disque_plein_et_inaccessible() {
        assert_eq!(d("database or disk is full"), Diagnostic::Plein);
        assert_eq!(d("write failed: ENOSPC"), Diagnostic::Plein);
        // « full-text » n'est pas un disque plein.
        assert_eq!(d("FTS5 full-text index unavailable"), Diagnostic::Autre("FTS5 full-text index unavailable".into()));
        assert_eq!(d("cannot create /media/x/db: permission denied"), Diagnostic::Inaccessible);
        assert_eq!(d("unable to open database file: read-only file system"), Diagnostic::Inaccessible);
        for (brut, diag) in [("database disk image is malformed", Diagnostic::Abime), ("database or disk is full", Diagnostic::Plein)] {
            assert_eq!(d(brut), diag);
            assert_ne!(diag.message(), brut);
        }
        assert_eq!(d("something unexpected").message(), "something unexpected");
    }

    fn ecrit(dir: &Path, nom: &str, base: bool, age: u64) -> PathBuf {
        let p = dir.join(nom);
        let mut v = if base { ENTETE.to_vec() } else { b"not a database".to_vec() };
        v.extend([0; 100]);
        std::fs::write(&p, v).unwrap();
        let t = std::time::SystemTime::now() - std::time::Duration::from_secs(age);
        std::fs::File::options().write(true).open(&p).unwrap().set_modified(t).unwrap();
        p
    }

    #[test]
    fn une_sauvegarde_a_le_nom_et_l_entete() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().join("fouine.db");
        assert_eq!(sauvegarde_voisine(&base), None);
        ecrit(dir.path(), "fouine.db", true, 0);
        assert_eq!(sauvegarde_voisine(&base), None, "la base elle-même");
        ecrit(dir.path(), "fouine.db.bak", false, 0);
        assert_eq!(sauvegarde_voisine(&base), None, "un .bak sans en-tête");
        for n in ["notes.txt", "fouine.db-wal", "fouine.db.corrupt-ABCD"] { ecrit(dir.path(), n, true, 0); }
        assert_eq!(sauvegarde_voisine(&base), None, "journaux, bases écartées, noms quelconques");
        ecrit(dir.path(), "fouine-backup.db", true, 3600);
        assert_eq!(sauvegarde_voisine(&base).unwrap().file_name().unwrap(), "fouine-backup.db");
        ecrit(dir.path(), "sauvegarde du 3 septembre.sqlite", true, 0);
        assert_eq!(sauvegarde_voisine(&base).unwrap().file_name().unwrap(), "sauvegarde du 3 septembre.sqlite", "la plus récente");
    }

    #[test]
    fn restaurer_garde_l_ancien_et_un_echec_ne_touche_a_rien() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().join("fouine.db");
        std::fs::write(&base, "original").unwrap();
        assert!(restaure(&base, &dir.path().join("absent.db")).is_err());
        assert_eq!(std::fs::read(&base).unwrap(), b"original");
        let reste = |m: &str| std::fs::read_dir(dir.path()).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().contains(m)).count();
        assert_eq!(reste(".corrupt-"), 0);

        let bonne = ecrit(dir.path(), "copie.bak", true, 0);
        std::fs::write(dir.path().join("fouine.db-wal"), "wal").unwrap();
        let ecarte = restaure(&base, &bonne).unwrap().unwrap();
        assert_eq!(std::fs::read(&ecarte).unwrap(), b"original");
        assert!(est_une_base(&base));
        assert!(!dir.path().join("fouine.db-wal").exists());
    }

    #[test]
    fn refaire_efface_la_base_et_ses_journaux() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().join("fouine.db");
        std::fs::write(&base, "un index périmé").unwrap();
        std::fs::write(dir.path().join("fouine.db-wal"), "wal").unwrap();
        std::fs::write(dir.path().join("fouine.db-shm"), "shm").unwrap();
        assert!(Store::open_read_only(&base).is_err());
        refait(&base).unwrap();
        let s = Store::open_read_only(&base).unwrap();
        assert!(s.roots().unwrap().is_empty());
    }
}
