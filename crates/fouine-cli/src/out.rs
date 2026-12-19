//! Ce qui s'écrit : texte pour un terminal, JSON pour un programme.
use serde_json::Value;
use std::io::{IsTerminal, Write};
use std::path::Path;
use std::sync::OnceLock;

/// `fouine list | head` ferme le tube avant la fin : ce n'est pas une panne.
pub fn write(bytes: &[u8]) {
    let mut o = std::io::stdout().lock();
    let _ = o.write_all(bytes).and_then(|()| o.flush());
}

#[macro_export]
macro_rules! say { ($($t:tt)*) => { $crate::out::write((format!($($t)*) + "\n").as_bytes()) } }

pub fn warn(message: &str) { eprintln!("fouine: warning — {message}"); }

/// Indenté dans un terminal, sur une ligne ailleurs : l'indentation pèse un tiers d'une réponse.
pub fn json(value: &Value) {
    let text = if std::io::stdout().is_terminal() { serde_json::to_string_pretty(value) } else { serde_json::to_string(value) };
    say!("{}", text.expect("du JSON"));
}

/// Couleurs, liens et signe : seulement dans un terminal qui les comprend, et si `NO_COLOR` est absent.
pub fn fancy() -> bool {
    static FANCY: OnceLock<bool> = OnceLock::new();
    *FANCY.get_or_init(|| std::io::stdout().is_terminal() && colors_wanted())
}

fn colors_wanted() -> bool {
    std::env::var_os("NO_COLOR").is_none_or(|v| v.is_empty()) && std::env::var_os("TERM").is_some_and(|t| t != "dumb")
}

/// L'encre de la Planche, en paramètres SGR : l'accent (signe, numéros entre crochets) et le
/// surligneur des mots trouvés.
pub struct Ink { pub accent: &'static str, pub mark: &'static str }

/// Or de la Planche (`INTEGRATION.md`) : accent #926c33 et surligneur #dabf97 sous l'encre #1b1616
/// sur fond clair, #cfae7a et #8a6b3b sous #dbdbdb sur fond sombre. En 24 bits si le terminal le
/// dit (`COLORTERM`), sinon la couleur la plus proche en teinte de la palette à 256, sinon le jaune.
fn the_ink() -> &'static Ink {
    static INK: OnceLock<Ink> = OnceLock::new();
    INK.get_or_init(|| {
        let var = |k: &str| std::env::var(k).unwrap_or_default();
        let depth = if ["truecolor", "24bit"].contains(&var("COLORTERM").as_str()) { 24 } else if var("TERM").contains("256") { 8 } else { 4 };
        match (depth, dark_background()) {
            (24, false) => Ink { accent: "38;2;146;108;51", mark: "48;2;218;191;151;38;2;27;22;22" },
            (24, true) => Ink { accent: "38;2;207;174;122", mark: "48;2;138;107;59;38;2;219;219;219" },
            (8, false) => Ink { accent: "38;5;94", mark: "48;5;180;38;5;16" },
            (8, true) => Ink { accent: "38;5;180", mark: "48;5;94;38;5;253" },
            _ => Ink { accent: "33", mark: "1;33" },
        }
    })
}

/// L'encre de la sortie standard ; `None` hors d'un terminal : ni couleur ni signe.
pub fn ink() -> Option<&'static Ink> { fancy().then(the_ink) }

/// Celle de la sortie d'erreur, où s'écrivent la progression et les erreurs.
pub fn ink_err() -> Option<&'static Ink> {
    static FANCY: OnceLock<bool> = OnceLock::new();
    FANCY.get_or_init(|| std::io::stderr().is_terminal() && colors_wanted()).then(the_ink)
}

/// `[12]` dans l'accent.
pub fn number(id: i64) -> String {
    match ink() { Some(i) => format!("\x1b[{}m[{id}]\x1b[0m", i.accent), None => format!("[{id}]") }
}

pub fn dim(text: &str) -> String { if fancy() { format!("\x1b[2m{text}\x1b[0m") } else { text.to_owned() } }

/// Les colonnes du terminal de la sortie standard.
pub fn columns() -> Option<usize> {
    terminal_size::terminal_size_of(std::io::stdout()).map(|(w, _)| w.0 as usize).filter(|w| *w >= 40)
}

/// `text` coupé aux blancs pour tenir en `width` colonnes ; des blancs répétés n'en font qu'un.
/// `pairs` : des marques de largeur nulle (ouvrante, fermante), refermées en bout de ligne et
/// rouvertes à la suivante, pour qu'une couleur ne déborde pas dans la marge.
pub fn wrap(text: &str, width: usize, pairs: &[(char, char)]) -> Vec<String> {
    use unicode_width::UnicodeWidthChar;
    let is_mark = |c: char| pairs.iter().any(|p| p.0 == c || p.1 == c);
    let (mut lines, mut line, mut used, mut open) = (Vec::new(), String::new(), 0, Vec::<(char, char)>::new());
    for word in text.split_whitespace() {
        let w: usize = word.chars().filter(|c| !is_mark(*c)).map(|c| c.width().unwrap_or(0)).sum();
        if used > 0 && used + 1 + w > width {
            line.extend(open.iter().rev().map(|p| p.1));
            lines.push(std::mem::take(&mut line));
            line.extend(open.iter().map(|p| p.0));
            used = 0;
        }
        if used > 0 { line.push(' '); used += 1; }
        line += word;
        used += w;
        for c in word.chars() {
            if let Some(p) = pairs.iter().find(|p| p.0 == c) { open.push(*p); }
            else if let Some(i) = open.iter().rposition(|p| p.1 == c) { open.remove(i); }
        }
    }
    if !line.is_empty() { lines.push(line); }
    lines
}

/// Le fond du terminal : `COLORFGBG` s'il est là, sinon la réponse du terminal lui-même ; sombre
/// faute de réponse.
fn dark_background() -> bool {
    let told = std::env::var("COLORFGBG").ok().and_then(|v| v.rsplit(';').next()?.parse::<u8>().ok()).map(|bg| bg < 7 || bg == 8);
    told.or_else(ask_background).unwrap_or(true)
}

/// Demande sa couleur de fond au terminal (OSC 11), puis ce qu'il est (DA1) : tous répondent à la
/// seconde question, si bien qu'un terminal qui ignore la première ne fait pas attendre.
fn ask_background() -> Option<bool> {
    use rustix::termios::{self, LocalModes, OptionalActions, SpecialCodeIndex};
    use std::io::Read;
    let mut tty = std::fs::OpenOptions::new().read(true).write(true).open("/dev/tty").ok()?;
    // À l'arrière-plan, lire le terminal arrêterait le programme (SIGTTIN).
    if termios::tcgetpgrp(&tty).ok()? != rustix::process::getpgrp() { return None }
    let saved = termios::tcgetattr(&tty).ok()?;
    let mut raw = saved.clone();
    raw.local_modes.remove(LocalModes::ICANON | LocalModes::ECHO);
    // Un dixième de seconde sans rien : le terminal ne répondra pas.
    (raw.special_codes[SpecialCodeIndex::VMIN], raw.special_codes[SpecialCodeIndex::VTIME]) = (0, 1);
    termios::tcsetattr(&tty, OptionalActions::Now, &raw).ok()?;
    let mut answer = Vec::new();
    if tty.write_all(b"\x1b]11;?\x1b\\\x1b[c").is_ok() {
        let mut buf = [0u8; 64];
        // La réponse à DA1 (`ESC [ ? … c`) vient en dernier.
        let done = |a: &[u8]| a.windows(2).rposition(|w| w == b"\x1b[").is_some_and(|i| a[i..].contains(&b'c'));
        while !done(&answer) && answer.len() < 256 {
            match tty.read(&mut buf) { Ok(n) if n > 0 => answer.extend_from_slice(&buf[..n]), _ => break }
        }
    }
    let _ = termios::tcsetattr(&tty, OptionalActions::Now, &saved);
    background_is_dark(&String::from_utf8_lossy(&answer))
}

/// `…rgb:1e1e/1e1e/2e2e…` : un à quatre chiffres par couleur.
fn background_is_dark(answer: &str) -> Option<bool> {
    let rgb = answer.split("rgb:").nth(1)?;
    let mut parts = rgb.split('/').map(|p| {
        let hex: String = p.chars().take_while(char::is_ascii_hexdigit).take(4).collect();
        let max = (1u32 << (4 * hex.len() as u32)) - 1;
        (!hex.is_empty()).then(|| f64::from(u32::from_str_radix(&hex, 16).unwrap_or(0)) / f64::from(max))
    });
    let (r, g, b) = (parts.next()??, parts.next()??, parts.next()??);
    Some(0.2126 * r + 0.7152 * g + 0.0722 * b < 0.5)
}

/// `text` cliquable (OSC 8), ou tel quel.
pub fn link(path: &Path, text: &str) -> String { if fancy() { hyperlink(path, text) } else { text.to_owned() } }

fn hyperlink(path: &Path, text: &str) -> String { format!("\x1b]8;;{}\x1b\\{text}\x1b]8;;\x1b\\", fouine_core::open::file_url(path)) }

/// Un nom de fichier peut porter des séquences de contrôle : elles piloteraient le terminal.
pub fn plain(text: &str) -> String {
    text.chars().map(|c| if c.is_control() && c != '\n' && c != '\t' { '\u{fffd}' } else { c }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn liens_et_controles() {
        assert_eq!(hyperlink(Path::new("/a b/é.pdf"), "x"), "\x1b]8;;file:///a%20b/%C3%A9.pdf\x1b\\x\x1b]8;;\x1b\\");
        assert_eq!(plain("a\x1b]0;b\x07.pdf"), "a\u{fffd}]0;b\u{fffd}.pdf");
    }
    #[test]
    fn un_extrait_se_coupe_aux_blancs() {
        let pairs = [('<', '>')];
        assert_eq!(wrap("un  deux\n trois", 8, &pairs), ["un deux", "trois"]);
        // La marque ne compte pas dans la largeur ; ouverte en bout de ligne, elle se referme et se rouvre.
        assert_eq!(wrap("a <gaz parfait> b", 5, &pairs), ["a <gaz>", "<parfait>", "b"]);
        assert_eq!(wrap("<ab> <cd>", 5, &pairs), ["<ab> <cd>"]);
        assert_eq!(wrap("motbientroplong x", 4, &pairs), ["motbientroplong", "x"]);
        assert!(wrap("", 10, &pairs).is_empty());
    }
    #[test]
    fn le_fond_du_terminal() {
        assert_eq!(background_is_dark("\x1b]11;rgb:1e1e/1e1e/2e2e\x1b\\\x1b[?62;4c"), Some(true));
        assert_eq!(background_is_dark("\x1b]11;rgb:ffff/ffff/ffff\x07\x1b[?1;2c"), Some(false));
        assert_eq!(background_is_dark("\x1b]11;rgb:f/e/d\x07"), Some(false));
        assert_eq!(background_is_dark("\x1b[?62;4c"), None);
    }
}
