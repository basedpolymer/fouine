//! Archives ZIP lues en mémoire, sous plafond ; les autres passent par `bsdtar`.
use crate::{guard::io_error, tool};
use fouine_core::{FouineError, Result};
use std::{collections::HashMap, fs::File, io::{BufReader, Read}, path::{Path, PathBuf}};

/// Total décompressé pour UN document : une archive piégée gonfle mille fois.
pub const MAX_BYTES: u64 = 128 << 20;
pub const MAX_ENTRIES: usize = 100_000;

pub struct Archive { inner: Inner, left: u64, cap: u64, names: Vec<String>, file: String }

enum Inner {
    Zip(Box<zip::ZipArchive<BufReader<File>>>, HashMap<String, usize>),
    /// RAR et 7z.
    Other(PathBuf),
}

/// La liste de `bsdtar` : des noms, pas du contenu, mais une archive piégée en aligne des millions.
pub const MAX_LISTING: usize = 16 << 20;

impl Archive {
    pub fn open(path: &Path) -> Result<Self> { Self::open_with(path, MAX_ENTRIES, MAX_LISTING) }

    /// Les plafonds du Swift (`Bsdtar.list`) : au-delà, l'archive est refusée.
    pub fn open_with(path: &Path, max_entries: usize, max_listing: usize) -> Result<Self> {
        let file = tool::name(path);
        let bad = |e: &dyn std::fmt::Display| FouineError::Extraction(format!("unreadable archive ({file}): {e}"));
        let refused = |n: usize| FouineError::Extraction(format!("archive refused ({file}): {n} entries listed, cap {max_entries}"));
        let mut handle = File::open(path).map_err(io_error)?;
        let mut head = [0; 4];
        let is_zip = handle.read_exact(&mut head).is_ok() && head.starts_with(b"PK");
        if !is_zip {
            let list = tool::run("bsdtar", &file, [std::ffi::OsStr::new("-tf"), path.as_os_str(), "--".as_ref()], max_listing)?;
            let names: Vec<String> = String::from_utf8_lossy(&list).lines().map(Into::into).collect();
            if names.len() > max_entries { return Err(refused(names.len())); }
            return Ok(Self { inner: Inner::Other(path.into()), left: MAX_BYTES, cap: MAX_BYTES, names, file });
        }
        let zip = zip::ZipArchive::new(BufReader::new(handle)).map_err(|e| bad(&e))?;
        if zip.len() > max_entries { return Err(refused(zip.len())); }
        let (mut names, mut index) = (Vec::with_capacity(zip.len()), HashMap::new());
        for i in 0..zip.len() {
            let Ok(entry) = zip.by_index_data(i) else { continue };
            // Des outils Windows écrivent des « \ » ; l'UTF-8 n'est pas toujours annoncé.
            let name = match std::str::from_utf8(entry.name_raw()) { Ok(n) => n.to_string(), Err(_) => entry.name().map(|n| n.into_owned()).unwrap_or_default() };
            let name = name.replace('\\', "/").trim_start_matches('/').to_string();
            index.insert(name.clone(), i);
            names.push(name);
        }
        // Ce que `bsdtar -tf` écrirait : le même plafond, que le ZIP soit lu ici ou non.
        let listing: usize = names.iter().map(|n| n.len() + 1).sum();
        if listing > max_listing { return Err(FouineError::Extraction(format!("output too large ({file}): the listing went past {} MiB", max_listing >> 20))); }
        Ok(Self { inner: Inner::Zip(Box::new(zip), index), left: MAX_BYTES, cap: MAX_BYTES, names, file })
    }

    pub fn names(&self) -> &[String] { &self.names }

    /// Un autre plafond de décompression que celui d'un document.
    #[cfg(test)]
    pub fn with_budget(mut self, bytes: u64) -> Self { (self.left, self.cap) = (bytes, bytes); self }
    pub fn has(&self, name: &str) -> bool { self.names.iter().any(|n| n == name) }

    pub fn read(&mut self, name: &str) -> Result<Vec<u8>> {
        let file = &self.file;
        let cap = self.cap;
        let too_large = |mib: u64| FouineError::Extraction(format!("uncompressed entry too large ({file}): {mib} MiB to read, cap {} MiB", cap >> 20));
        let mut out = Vec::new();
        match &mut self.inner {
            Inner::Zip(zip, index) => {
                let at = *index.get(name).ok_or_else(|| FouineError::Extraction(format!("unreadable archive ({file}): {name}: Not found in archive")))?;
                let entry = zip.by_index(at).map_err(|e| FouineError::Extraction(format!("unreadable archive ({file}!{name}): {e}")))?;
                // La taille annoncée d'abord ; elle peut mentir, la lecture reste plafonnée.
                if entry.size() > self.left { return Err(too_large(entry.size() >> 20)); }
                entry.take(self.left + 1).read_to_end(&mut out).map_err(|e| FouineError::Extraction(format!("unreadable archive ({file}!{name}): {e}")))?;
            }
            Inner::Other(path) => {
                let literal: String = name.chars().flat_map(|c| "*?[]\\".contains(c).then_some('\\').into_iter().chain([c])).collect();
                out = tool::run("bsdtar", &format!("{file}!{name}"), [std::ffi::OsStr::new("-xOf"), path.as_os_str(), "--".as_ref(), literal.as_ref()], self.left as usize)?;
            }
        }
        if out.len() as u64 > self.left { return Err(too_large(out.len() as u64 >> 20)); }
        self.left -= out.len() as u64;
        Ok(out)
    }

    /// `None` si l'entrée manque, ou ne se lit pas : pour ce qui n'est pas le corps du document.
    pub fn optional(&mut self, name: &str) -> Option<Vec<u8>> { if self.has(name) { self.read(name).ok() } else { None } }

    /// Le plafond vaut pour UNE lecture entière : qui feuillette l'archive le rend à chaque page.
    pub fn renew(&mut self) { self.left = self.cap; }

    /// Ce que `see` dit de chaque entrée, d'après son début. Un ZIP s'ouvre où l'on veut ; les autres
    /// se déroulent d'un trait, `bsdtar` rouvrant l'archive à chaque entrée demandée.
    pub fn measure<T>(&mut self, names: &[String], see: &dyn Fn(&[u8]) -> Option<T>) -> Result<Vec<Option<T>>> {
        if let Inner::Other(path) = &self.inner {
            let source: std::ffi::OsString = [std::ffi::OsStr::new("@"), path.as_os_str()].into_iter().collect();
            let stream = tool::run("bsdtar", &self.file, ["-cf".as_ref(), "-".as_ref(), "--format=newc".as_ref(), source.as_os_str()], MAX_STREAM)?;
            let found: HashMap<String, &[u8]> = cpio(&stream).collect();
            return Ok(names.iter().map(|n| found.get(n).and_then(|d| see(d))).collect());
        }
        Ok(names.iter().map(|n| {
            self.renew();
            // Un gros en-tête (vignette, profil de couleurs) repousse les dimensions plus loin.
            see(&self.start(n)?).or_else(|| see(&self.read(n).ok()?))
        }).collect())
    }
    fn start(&mut self, name: &str) -> Option<Vec<u8>> {
        let Inner::Zip(zip, index) = &mut self.inner else { return None };
        let mut out = Vec::new();
        zip.by_index(*index.get(name)?).ok()?.take(HEAD).read_to_end(&mut out).ok()?;
        Some(out)
    }

    /// Les images, dans l'ordre de lecture (page2 avant page10).
    pub fn images(&self, under: &[&str]) -> Vec<String> {
        let mut found: Vec<String> = self.names.iter().filter(|n| {
            let file = n.rsplit('/').next().unwrap_or("");
            (under.is_empty() || under.iter().any(|p| n.starts_with(p))) && !file.starts_with("._") && !n.starts_with("__MACOSX/")
                && matches!(extension(n).as_str(), "png" | "jpg" | "jpeg" | "gif" | "webp" | "tiff" | "tif" | "bmp")
        }).cloned().collect();
        found.sort_by(|a, b| natural(a, b));
        found
    }
}

/// Le début d'une image, où sont ses dimensions.
const HEAD: u64 = 64 << 10;
/// Une bande dessinée entière, déroulée.
const MAX_STREAM: usize = 1 << 30;

/// Les fichiers d'un flux cpio « newc » : treize nombres de huit chiffres après la marque, le nom,
/// les données, chacun complété à quatre octets.
fn cpio(stream: &[u8]) -> impl Iterator<Item = (String, &[u8])> {
    let mut rest = stream;
    std::iter::from_fn(move || {
        let head = rest.get(..110).filter(|h| h.starts_with(b"070701"))?;
        let field = |n: usize| usize::from_str_radix(std::str::from_utf8(&head[6 + 8 * n..14 + 8 * n]).ok()?, 16).ok();
        let (size, name) = (field(6)?, field(11)?);
        let at = (110 + name).next_multiple_of(4);
        let (title, data) = (rest.get(110..(110 + name).checked_sub(1)?)?, rest.get(at..at + size)?);
        rest = rest.get((at + size).next_multiple_of(4)..).unwrap_or_default();
        Some((String::from_utf8_lossy(title).into_owned(), data)).filter(|f| f.0 != "TRAILER!!!")
    })
}

/// Minuscules, sans point.
pub fn extension(name: &str) -> String {
    let file = name.rsplit('/').next().unwrap_or("");
    file.rsplit_once('.').filter(|(stem, _)| !stem.is_empty()).map(|(_, e)| e.to_lowercase()).unwrap_or_default()
}

/// Ordre où les nombres comptent pour leur valeur, sans casse : c'est l'ordre des pages.
pub fn natural(a: &str, b: &str) -> std::cmp::Ordering {
    let (x, y): (Vec<char>, Vec<char>) = (a.to_lowercase().chars().collect(), b.to_lowercase().chars().collect());
    let number = |s: &[char], from: usize| {
        let end = s[from..].iter().position(|c| !c.is_ascii_digit()).map_or(s.len(), |n| from + n);
        let digits: String = s[from..end].iter().skip_while(|c| **c == '0').collect();
        ((digits.len(), digits), end)
    };
    let (mut i, mut j) = (0, 0);
    while let (Some(c), Some(d)) = (x.get(i), y.get(j)) {
        let order = if c.is_ascii_digit() && d.is_ascii_digit() {
            let ((m, i_end), (n, j_end)) = (number(&x, i), number(&y, j));
            (i, j) = (i_end, j_end);
            m.cmp(&n)
        } else {
            (i, j) = (i + 1, j + 1);
            c.cmp(d)
        };
        if order.is_ne() { return order; }
    }
    (x.len() - i).cmp(&(y.len() - j)).then_with(|| a.cmp(b))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn page_deux_avant_page_dix() {
        let mut v = ["p10.png", "p2.png", "P1.png", "p.png", "p02b.png", "a/1.png"];
        v.sort_by(|a, b| natural(a, b));
        assert_eq!(v, ["a/1.png", "p.png", "P1.png", "p2.png", "p02b.png", "p10.png"]);
    }
}
