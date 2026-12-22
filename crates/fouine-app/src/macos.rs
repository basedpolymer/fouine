//! Ce qui n'existe que sur un Mac : le format des nombres réglé dans le système, le refus de ses protections
//! (TCC), les volets de ses réglages, la barre de menus et l'icône à côté de l'horloge.
use crate::etat::{Etat, Panneau};
use crate::sante::Famille;
use rune::{App, Key, KeyEvent, Label, MenuItem, Mods, TrayIcon, Tx};
use rune_objc::{AnyObject, NSString, autoreleasepool, foundation::NSLocale, msg_send};
use std::path::Path;

/// Le séparateur des milliers et la virgule choisis dans Réglages Système › Général › Langue et région.
pub fn separateurs() -> (char, char) {
    autoreleasepool(|| {
        let l = NSLocale::current_locale();
        // SAFETY: deux propriétés de `NSLocale` qui rendent un `NSString` non nul, lu avant la fin du bassin.
        let (m, d): (*const AnyObject, *const AnyObject) = unsafe { (msg_send![l.as_objc_ptr(), groupingSeparator], msg_send![l.as_objc_ptr(), decimalSeparator]) };
        let lu = |p: *const AnyObject, defaut| if p.is_null() { defaut } else {
            // SAFETY: `p` n'est pas nul et vient d'être rendu par `NSLocale`.
            unsafe { NSString::read_ptr(p) }.chars().next().unwrap_or(defaut)
        };
        (lu(m, ','), lu(d, '.'))
    })
}

/// macOS refuse-t-il ce dossier à Fouine ? Ses protections répondent EPERM, des droits de fichier ordinaires EACCES.
/// Un refus peut laisser lister le dossier et n'en refuser que les fichiers : le premier s'ouvre aussi.
pub fn refuse(p: &Path) -> bool {
    let non = |e: &std::io::Error| e.raw_os_error() == Some(1);
    match std::fs::read_dir(p) {
        Err(e) => non(&e),
        Ok(d) => d.flatten().find(|e| e.file_type().is_ok_and(|t| t.is_file())).is_some_and(|e| std::fs::File::open(e.path()).err().is_some_and(|e| non(&e))),
    }
}

/// Fouine prend le clavier.
pub fn devant() {
    if !rune_objc::foundation::NSThread::is_main_thread() { return }
    // SAFETY: le fil principal, vérifié.
    unsafe { rune_objc::app_kit::NSApplication::shared_application() }.activate_ignoring_other_apps(true);
}

/// Confidentialité et sécurité › Fichiers et dossiers.
pub const VOLET_DOSSIERS: &str = "x-apple.systempreferences:com.apple.preference.security?Privacy_FilesAndFolders";
pub fn ouvre_volet(url: &str) { let _ = std::process::Command::new("/usr/bin/open").arg(url).status(); }

/// L'image modèle de la barre des menus : macOS n'en prend que l'opacité, et la teinte selon le fond.
pub fn icone(f: Famille) -> TrayIcon {
    macro_rules! dessin { ($n:literal) => { [include_bytes!(concat!("../icones/barre-", $n, ".png")).as_slice(), include_bytes!(concat!("../icones/barre-", $n, "@2x.png")).as_slice()] } }
    let [petite, grande] = match f { Famille::Calme => dessin!("calme"), Famille::Travail => dessin!("travail"), Famille::Attention => dessin!("attention") }
        .map(|b| TrayIcon::from_png(b).expect("PNG"));
    petite.with_representation(grande).point_size(18., 18.).template(true)
}

/// Les mots de Rune (menus Édition et Fenêtre, menu de l'application, menu d'un champ), dans la langue de Fouine.
pub fn nomme_les_menus() {
    rune::set_labels(|l| Some(match l {
        Label::Cut => t!("Cut").into(), Label::Copy => t!("Copy").into(), Label::Paste => t!("Paste").into(), Label::SelectAll => t!("Select All").into(),
        Label::Undo => t!("Undo").into(), Label::Redo => t!("Redo").into(), Label::Minimize => t!("Minimize").into(), Label::Zoom => t!("Zoom").into(),
        Label::Close => t!("Close").into(), Label::BringAllToFront => t!("Bring All to Front").into(), Label::StartDictation => t!("Start Dictation…").into(),
        Label::EmojiAndSymbols => t!("Emoji & Symbols").into(), Label::Services => t!("Services").into(), Label::HideOthers => t!("Hide Others").into(),
        Label::ShowAll => t!("Show All").into(), Label::About(_) => t!("About Fouine").into(), Label::Hide(_) => t!("Hide Fouine").into(), Label::Quit(_) => t!("Quit Fouine").into(),
        Label::SpellingAndGrammar => t!("Spelling and Grammar").into(), Label::CheckSpellingWhileTyping => t!("Check Spelling While Typing").into(),
        Label::Substitutions => t!("Substitutions").into(), Label::SmartQuotes => t!("Smart Quotes").into(), Label::SmartDashes => t!("Smart Dashes").into(),
        Label::TextReplacement => t!("Text Replacement").into(), Label::LearnSpelling => t!("Learn Spelling").into(), Label::NoGuesses => t!("No Guesses Found").into(),
        Label::Menu(m) => match m { "File" => t!("File"), "Edit" => t!("Edit"), "View" => t!("View"), "Go" => t!("Go"), "Window" => t!("Window"), "Help" => t!("Help"), _ => return None }.into(),
        _ => return None,
    }));
}

/// Deux lignes que `set_labels` n'atteint pas dans cette version de Rune.
pub fn nomme_le_reste() {
    if !rune_objc::foundation::NSThread::is_main_thread() { return }
    // SAFETY: le fil principal, vérifié.
    let app = unsafe { rune_objc::app_kit::NSApplication::shared_application() };
    let Some(menu) = app.main_menu().and_then(|m| m.item_at_index(0)).and_then(|m| m.submenu()) else { return };
    for i in (0..menu.number_of_items()).filter_map(|i| menu.item_at_index(i)) {
        let nom = match i.title().to_string().as_str() { "Hide Others" => t!("Hide Others"), "Show All" => t!("Show All"), _ => continue };
        i.set_title(&NSString::from_str(nom));
    }
}

/// La barre de menus. Chaque ligne rejoue la touche qu'elle montre : un seul chemin pour les deux. `keys_first` :
/// la fenêtre devant reçoit la touche d'abord, un document à côté y répond donc pour lui.
pub fn menus(app: App<Etat>) -> App<Etat> {
    let c = |k: char| Key::Command(k);
    let rejoue = |menu: &str, nom: &'static str, touche: &str, key: Key| {
        let raccourci: rune::Shortcut = touche.parse().expect("accelerator");
        let mods: Mods = raccourci.modifiers();
        let e = KeyEvent { key, mods };
        MenuItem::with_action(nom, move |s: &mut Etat, tx: &mut Tx| s.du_menu_mac(&e, tx)).id(touche).menu(menu).key_equivalent(raccourci).keys_first()
    };
    let filet = |menu: &str| MenuItem::separator().menu(menu);
    [
        MenuItem::about(t!("About Fouine"), |s: &mut Etat, _| { s.devant(); s.reglages_sur(crate::reglages::Onglet::Apropos) }),
        MenuItem::separator(),
        MenuItem::with_action(t!("Settings…"), |s: &mut Etat, _| { s.devant(); if s.panneau != Some(Panneau::Reglages) { s.bascule(Panneau::Reglages) } }).id("reglages").key_equivalent("cmd+,".parse().expect("accelerator")).keys_first(),
        rejoue("File", t!("Open in its application"), "cmd+o", c('o')),
        rejoue("File", t!("Open in another window"), "cmd+enter", Key::Enter),
        filet("File"),
        rejoue("File", t!("Export…"), "cmd+e", c('e')),
        filet("Edit"),
        rejoue("Edit", t!("Find…"), "cmd+f", c('f')),
        rejoue("Edit", t!("Find in this document"), "cmd+shift+f", c('f')),
        rejoue("Edit", t!("Next word found"), "cmd+g", c('g')),
        rejoue("Edit", t!("Previous word found"), "cmd+shift+g", c('g')),
        filet("Edit"),
        rejoue("Edit", t!("Keep this passage"), "cmd+d", c('d')),
        rejoue("Edit", t!("Copy the name, page and link"), "cmd+shift+c", c('c')),
        rejoue("Edit", t!("Cite this page"), "cmd+i", c('i')),
        rejoue("View", t!("Notebook"), "cmd+b", c('b')),
        filet("View"),
        rejoue("View", t!("Larger text"), "cmd+plus", c('+')),
        rejoue("View", t!("Smaller text"), "cmd+minus", c('-')),
        rejoue("View", t!("Normal size"), "cmd+0", c('0')),
        rejoue("Go", t!("Back"), "cmd+bracketleft", c('[')),
        rejoue("Go", t!("Forward"), "cmd+bracketright", c(']')),
        rejoue("Help", t!("Fouine Guide"), "cmd+shift+slash", c('?')),
    ].into_iter().fold(app, App::menu_item)
}

impl Etat {
    /// La fenêtre principale, devant.
    pub fn devant(&self) { if let Some(h) = crate::poignee() { h.open(); h.focus(); } }
    fn du_menu_mac(&mut self, e: &KeyEvent, tx: &mut Tx) {
        self.devant();
        self.touche(e, tx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn un_dossier_lisible_n_est_pas_refuse() {
        let d = tempfile::tempdir().unwrap();
        assert!(!refuse(d.path()));
        std::fs::write(d.path().join("a.txt"), "x").unwrap();
        assert!(!refuse(d.path()));
        // Des droits de fichier ordinaires (EACCES) ne sont pas un refus de macOS : ses réglages n'y changeraient rien.
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(d.path(), std::fs::Permissions::from_mode(0o000)).unwrap();
        assert!(!refuse(d.path()));
        std::fs::set_permissions(d.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(!refuse(&d.path().join("absent")));
    }

    #[test]
    fn les_icones_de_la_barre_se_lisent() { for f in [Famille::Calme, Famille::Travail, Famille::Attention] { icone(f); } }

    #[test]
    fn le_systeme_donne_ses_separateurs() { let (m, d) = separateurs(); assert!(m != d && !m.is_ascii_digit() && !d.is_ascii_digit()); }
}
