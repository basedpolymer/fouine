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

/// Couleurs et liens : seulement dans un terminal qui les comprend, et si `NO_COLOR` est absent.
pub fn fancy() -> bool {
    static FANCY: OnceLock<bool> = OnceLock::new();
    *FANCY.get_or_init(|| std::io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none_or(|v| v.is_empty())
        && std::env::var_os("TERM").is_some_and(|t| t != "dumb"))
}

/// `text` cliquable (OSC 8), ou tel quel.
pub fn link(path: &Path, text: &str) -> String { if fancy() { hyperlink(path, text) } else { text.to_owned() } }

fn hyperlink(path: &Path, text: &str) -> String {
    let mut url = String::from("file://");
    for b in path.as_os_str().as_encoded_bytes() {
        if b.is_ascii_alphanumeric() || b"/-_.~".contains(b) { url.push(*b as char) } else { url += &format!("%{b:02X}") }
    }
    format!("\x1b]8;;{url}\x1b\\{text}\x1b]8;;\x1b\\")
}

/// Un nom de fichier peut porter des séquences de contrôle : elles piloteraient le terminal.
pub fn plain(text: &str) -> String {
    text.chars().map(|c| if c.is_control() && c != '\n' && c != '\t' { '\u{fffd}' } else { c }).collect()
}

/// Comme les gestionnaires de fichiers comptent : 2.83 GB.
pub fn human(bytes: u64) -> String {
    let v = bytes as f64;
    let trimmed = |s: String| s.trim_end_matches('0').trim_end_matches('.').to_owned();
    if v < 1e6 { format!("{:.0} kB", v / 1e3) } else if v < 1e9 { trimmed(format!("{:.1}", v / 1e6)) + " MB" }
    else { trimmed(format!("{:.2}", v / 1e9)) + " GB" }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn liens_et_tailles() {
        assert_eq!(hyperlink(Path::new("/a b/é.pdf"), "x"), "\x1b]8;;file:///a%20b/%C3%A9.pdf\x1b\\x\x1b]8;;\x1b\\");
        assert_eq!([human(274_992), human(2_833_777_480), human(800_000_000)], ["275 kB", "2.83 GB", "800 MB"]);
        assert_eq!(plain("a\x1b]0;b\x07.pdf"), "a\u{fffd}]0;b\u{fffd}.pdf");
    }
}
