//! L'identité de Fouine dans un terminal, en texte pur : le signe selon l'état en tête des lignes
//! de bilan, la jauge en caractères, le cartouche de `--version`. Mêmes dessins que l'application
//! (`fouine-app/src/planche.rs`). Rien de tout cela hors d'un terminal : voir `out::fancy`.
use crate::out::{self, Ink};

/// Ce que fait Fouine, en un signe d'une ligne.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Signe { Repos, Trouve, Travail, Fini, Dort, Rien, Erreur }

impl Signe {
    /// Entre accolades : ce qui s'écrit dans l'accent ; le reste est atténué.
    const fn source(self) -> &'static str {
        match self {
            Self::Repos => "~~(__{°}>", Self::Trouve => "~~(__{°}>{___}", Self::Travail => "~~/\\_{°}>", Self::Fini => "~~(__{^}>",
            Self::Dort => "~~(__{-}> {z z}", Self::Rien => "~~(__{°}>{?}", Self::Erreur => "~~(__{x}>",
        }
    }

    pub fn text(self) -> String { self.source().replace(['{', '}'], "") }

    /// Le signe peint : atténué, l'accent là où il change de sens.
    pub fn painted(self, ink: &Ink) -> String {
        let mut out = String::from("\x1b[2m");
        for c in self.source().chars() {
            match c { '{' => out += &format!("\x1b[22;{}m", ink.accent), '}' => out += "\x1b[39;2m", c => out.push(c) }
        }
        out + "\x1b[0m"
    }

    /// La ligne de bilan : le signe, deux espaces, le texte ; le texte seul hors d'un terminal.
    pub fn line(self, ink: Option<&Ink>, text: &str) -> String {
        match ink { Some(ink) => format!("{}  {text}", self.painted(ink)), None => text.to_owned() }
    }
}

const GAUGE_CELLS: usize = 14;

/// `[######::::....] 41 %` : les cases faites dans l'accent, quatre au plus pour ce qui se lit
/// en ce moment, le reste en points.
pub fn gauge(done: usize, total: usize, ink: &Ink) -> String {
    let part = if total == 0 { 0.0 } else { (done as f64 / total as f64).clamp(0.0, 1.0) };
    let full = ((part * GAUGE_CELLS as f64).floor() as usize).min(GAUGE_CELLS);
    let front = if part < 1.0 { (GAUGE_CELLS - full).min(4) } else { 0 };
    format!("\x1b[2m[\x1b[22;{}m{}\x1b[39;2m{}{}]\x1b[0m {:>3.0} %", ink.accent, "#".repeat(full), ":".repeat(front),
            ".".repeat(GAUGE_CELLS - full - front), (part * 100.0).floor())
}

/// Le cartouche de `fouine --version`, à la largeur de la version.
pub fn cartouche(version: &str, ink: Option<&Ink>) -> String {
    const NAME: &str = "F O U I N E";
    let latin = format!("Martes foina, version {version}");
    let width = latin.chars().count().max(28);
    let sign = ink.map_or_else(|| Signe::Repos.text(), |i| Signe::Repos.painted(i));
    let pad = " ".repeat(width - NAME.len() - 6 - Signe::Repos.text().chars().count());
    let (bold, plain) = if ink.is_some() { ("\x1b[1m", "\x1b[0m") } else { ("", "") };
    format!(".{0}.\n|  {bold}{NAME}{plain}      {sign}{pad}  |\n|  {1}  |\n|  {latin:width$}  |\n'{0}'",
            "-".repeat(width + 4), "-".repeat(width))
}

/// Le signe d'erreur devant le message, sur la sortie d'erreur d'un terminal ; « fouine: » ailleurs.
pub fn error(message: &str) {
    match out::ink_err() {
        Some(ink) => eprintln!("{}  {message}", Signe::Erreur.painted(ink)),
        None => eprintln!("fouine: {message}"),
    }
}

/// Une faute d'argument dite par clap : le même signe, puis son message et l'usage.
pub fn usage_error(e: &clap::Error) {
    let Some(ink) = out::ink_err() else { let _ = e.print(); return };
    let text = e.render().to_string();
    eprint!("{}  {}", Signe::Erreur.painted(ink), text.strip_prefix("error: ").unwrap_or(&text));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bare(s: &str) -> String {
        let mut out = String::new();
        let mut chars = s.chars();
        while let Some(c) = chars.next() {
            if c == '\x1b' { for d in chars.by_ref() { if d == 'm' { break } } } else { out.push(c) }
        }
        out
    }

    const INK: Ink = Ink { accent: "33", mark: "1;33" };

    #[test]
    fn le_signe_selon_l_etat() {
        let all = [(Signe::Repos, "~~(__°>"), (Signe::Trouve, "~~(__°>___"), (Signe::Travail, "~~/\\_°>"), (Signe::Fini, "~~(__^>"),
                   (Signe::Dort, "~~(__-> z z"), (Signe::Rien, "~~(__°>?"), (Signe::Erreur, "~~(__x>")];
        for (s, text) in all { assert_eq!((bare(&s.painted(&INK)), s.text()), (text.to_owned(), text.to_owned())); }
        assert_eq!(Signe::Trouve.painted(&INK), "\x1b[2m~~(__\x1b[22;33m°\x1b[39;2m>\x1b[22;33m___\x1b[39;2m\x1b[0m");
        assert_eq!(Signe::Trouve.line(None, "58 pages"), "58 pages");
        assert_eq!(bare(&Signe::Trouve.line(Some(&INK), "58 pages, 7 documents, 50 ms")), "~~(__°>___  58 pages, 7 documents, 50 ms");
    }

    #[test]
    fn la_jauge() {
        assert_eq!(bare(&gauge(41, 100, &INK)), "[#####::::.....]  41 %");
        assert_eq!(bare(&gauge(0, 0, &INK)), "[::::..........]   0 %");
        assert_eq!(bare(&gauge(13, 14, &INK)), "[#############:]  92 %");
        assert_eq!(bare(&gauge(7, 7, &INK)), "[##############] 100 %");
    }

    #[test]
    fn le_cartouche_suit_la_version() {
        let short = cartouche("2.0", None);
        assert_eq!(short, "\
.--------------------------------.
|  F O U I N E      ~~(__°>      |
|  ----------------------------  |
|  Martes foina, version 2.0     |
'--------------------------------'");
        for v in ["2.0", "2.0.0-dev", "12.34.56-beta.7"] {
            let (plain, inked) = (cartouche(v, None), bare(&cartouche(v, Some(&INK))));
            assert_eq!(plain, inked);
            let widths: Vec<usize> = plain.lines().map(|l| l.chars().count()).collect();
            assert!(widths.iter().all(|w| *w == widths[0]), "{plain}");
            assert!(plain.contains(v));
        }
    }
}
