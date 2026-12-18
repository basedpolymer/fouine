//! Le fil : des lignes lues en octets, un journal sur stderr qui ne dit rien du contenu, et
//! une sortie standard que rien d'autre que le protocole ne peut atteindre.
use std::fs::File;
use std::io::{self, Read, Write};

/// Une ligne de 2 Mio doit passer ; une ligne sans fin ne doit pas remplir la mémoire.
pub const MAX_LINE_BYTES: usize = 16 << 20;

pub enum Line { Data(Vec<u8>), Oversized(usize), End }

/// Octets découpés sur `\n` : décoder plus tôt ferait d'un octet invalide un caractère de
/// remplacement au lieu d'une erreur d'analyse.
pub struct Lines<R> { input: R, pending: Vec<u8>, scanned: usize, at_end: bool, max: usize }

impl<R: Read> Lines<R> {
    pub fn new(input: R, max: usize) -> Self { Self { input, pending: Vec::new(), scanned: 0, at_end: false, max } }

    pub fn next_line(&mut self) -> Line {
        loop {
            if let Some(i) = self.pending[self.scanned..].iter().position(|b| *b == b'\n').map(|i| i + self.scanned) {
                let line: Vec<u8> = self.pending.drain(..=i).take(i).collect();
                self.scanned = 0;
                return if line.len() > self.max { Line::Oversized(line.len()) } else { Line::Data(line) };
            }
            self.scanned = self.pending.len();
            if self.at_end {
                // Une dernière ligne sans `\n` : un `printf` sans fin de ligne, un client qui ferme.
                if self.pending.is_empty() { return Line::End }
                let line = std::mem::take(&mut self.pending);
                self.scanned = 0;
                return if line.len() > self.max { Line::Oversized(line.len()) } else { Line::Data(line) };
            }
            if self.pending.len() > self.max {
                let n = self.pending.len();
                self.pending = Vec::new();
                self.scanned = 0;
                self.drain_to_newline();
                return Line::Oversized(n);
            }
            if !self.fill() { self.at_end = true; }
        }
    }

    /// `false` : fin de l'entrée. « Servers SHOULD exit promptly when their standard input is closed. »
    fn fill(&mut self) -> bool {
        let mut chunk = [0u8; 64 << 10];
        loop {
            match self.input.read(&mut chunk) {
                Ok(0) => return false,
                Ok(n) => { self.pending.extend_from_slice(&chunk[..n]); return true }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => return false,
            }
        }
    }

    /// La queue d'un message refusé ne doit pas être lue comme un message.
    fn drain_to_newline(&mut self) {
        while !self.at_end {
            if let Some(i) = self.pending.iter().position(|b| *b == b'\n') { self.pending.drain(..=i); return }
            self.pending.clear();
            if !self.fill() { self.at_end = true; }
        }
    }
}

/// Un message et sa fin de ligne, d'un seul tenant. Un tube fermé veut dire que le client est
/// parti : la lecture le verra.
pub fn send(out: &mut impl Write, message: &str) {
    let mut bytes = Vec::with_capacity(message.len() + 1);
    bytes.extend_from_slice(message.as_bytes());
    bytes.push(b'\n');
    let _ = out.write_all(&bytes).and_then(|()| out.flush());
}

/// Met la sortie standard à l'abri : le descripteur 1 pointe désormais sur /dev/null, et le
/// protocole écrit sur la copie rendue. Un `println!` oublié, ici ou dans une bibliothèque,
/// partirait sinon au milieu du flux et casserait la session sans nommer le coupable.
pub fn guard_stdout() -> io::Result<File> {
    let _ = io::stdout().flush();
    let saved = rustix::io::fcntl_dupfd_cloexec(io::stdout(), 3)?;
    let null = File::options().write(true).open("/dev/null")?;
    rustix::stdio::dup2_stdout(&null)?;
    Ok(File::from(saved))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level { Quiet, Info, Debug }

impl Level {
    /// Une valeur inconnue retombe sur `info` : refuser de démarrer pour une variable mal
    /// écrite donnerait un serveur qui « n'apparaît pas », sans dire pourquoi.
    pub fn from_env() -> Self {
        match std::env::var("FOUINE_MCP_LOG").unwrap_or_default().trim().to_lowercase().as_str() {
            "quiet" => Self::Quiet,
            "debug" => Self::Debug,
            _ => Self::Info,
        }
    }
    fn name(self) -> &'static str { match self { Self::Quiet => "quiet", Self::Info => "info", Self::Debug => "debug" } }
}

/// `horodatage niveau méthode outil durée_ms octets`, et pas un mot de plus : jamais une
/// requête, un extrait ou un chemin de document. Claude Desktop archive ce flux, et y écrire
/// les recherches en tiendrait l'historique à l'insu de l'utilisateur.
#[derive(Debug, Clone, Copy)]
pub struct Log { pub level: Level }

impl Log {
    pub fn request(&self, method: &str, tool: Option<&str>, ms: f64, bytes: usize) {
        self.note(Level::Info, &[method, tool.unwrap_or("-"), &format!("{ms:.1}"), &bytes.to_string()]);
    }

    pub fn note(&self, level: Level, fields: &[&str]) {
        if self.level == Level::Quiet || self.level < level { return }
        let stamp = jiff::Timestamp::now().strftime("%Y-%m-%dT%H:%M:%SZ").to_string();
        let mut line = [stamp.as_str(), level.name()].into_iter().chain(fields.iter().copied()).map(field).collect::<Vec<_>>().join(" ");
        line.push('\n');
        let _ = io::stderr().lock().write_all(line.as_bytes());
    }
}

/// Un champ ne coupe ni la ligne ni la colonne ; celui qui porte une espace (le chemin de
/// l'index) est mis entre guillemets plutôt que déformé.
fn field(s: &str) -> String {
    let cleaned: String = s.chars().map(|c| if matches!(c, '\n' | '\r' | '\t') { ' ' } else { c }).take(200).collect();
    if cleaned.is_empty() { return "-".into() }
    if cleaned.contains([' ', '"']) { format!("\"{}\"", cleaned.replace('"', "'")) } else { cleaned }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(input: &[u8], max: usize) -> Vec<String> {
        let mut l = Lines::new(input, max);
        let mut out = vec![];
        loop {
            match l.next_line() {
                Line::Data(d) => out.push(String::from_utf8(d).unwrap()),
                Line::Oversized(n) => out.push(format!("<{n}>")),
                Line::End => return out,
            }
        }
    }

    #[test]
    fn decoupage() {
        assert_eq!(all(b"a\n\nbc\nd", 100), ["a", "", "bc", "d"]);
        assert_eq!(all(b"court\nbeaucoup trop long\nok\n", 6), ["court", "<18>", "ok"]);
        assert_eq!(all(&[b'x'; 50], 10), ["<50>"]);
        let big = format!("{}\nsuite\n", "é".repeat(1 << 20));
        assert_eq!(all(big.as_bytes(), MAX_LINE_BYTES)[1], "suite");
    }

    #[test]
    fn champs_du_journal() {
        assert_eq!(field("Application Support/a\"b"), "\"Application Support/a'b\"");
        assert_eq!((field(""), field("a\nb").as_str() == "\"a b\"", field(&"x".repeat(300)).len()), ("-".into(), true, 200));
    }
}
