//! Archives ZIP lues en mémoire, sous plafond ; les autres passent par `bsdtar`.
use crate::{guard::io_error, tool};
use fouine_core::{FouineError, Result};
use std::{collections::HashMap, fs::File, io::{BufReader, Read}, path::{Path, PathBuf}};

/// Total décompressé pour UN document : une archive piégée gonfle mille fois.
const MAX_BYTES: u64 = 128 << 20;
const MAX_ENTRIES: usize = 100_000;

pub struct Archive { inner: Inner, left: u64, names: Vec<String> }

enum Inner {
    Zip(Box<zip::ZipArchive<BufReader<File>>>, HashMap<String, usize>),
    /// RAR et 7z.
    Other(PathBuf),
}

fn bad(e: impl std::fmt::Display) -> FouineError { FouineError::Extraction(format!("unreadable archive: {e}")) }

impl Archive {
    pub fn open(path: &Path) -> Result<Self> {
        let mut file = File::open(path).map_err(io_error)?;
        let mut head = [0; 4];
        let is_zip = file.read_exact(&mut head).is_ok() && head.starts_with(b"PK");
        if !is_zip {
            let list = tool::run("bsdtar", [std::ffi::OsStr::new("-tf"), path.as_os_str()], 16 << 20)?;
            let names: Vec<String> = String::from_utf8_lossy(&list).lines().map(Into::into).collect();
            if names.len() > MAX_ENTRIES { return Err(bad(format!("{} entries, limit {MAX_ENTRIES}", names.len()))); }
            return Ok(Self { inner: Inner::Other(path.into()), left: MAX_BYTES, names });
        }
        let zip = zip::ZipArchive::new(BufReader::new(file)).map_err(bad)?;
        if zip.len() > MAX_ENTRIES { return Err(bad(format!("{} entries, limit {MAX_ENTRIES}", zip.len()))); }
        let (mut names, mut index) = (Vec::with_capacity(zip.len()), HashMap::new());
        for i in 0..zip.len() {
            let Ok(entry) = zip.by_index_data(i) else { continue };
            // Des outils Windows écrivent des « \ » ; l'UTF-8 n'est pas toujours annoncé.
            let name = match std::str::from_utf8(entry.name_raw()) { Ok(n) => n.to_string(), Err(_) => entry.name().map(|n| n.into_owned()).unwrap_or_default() };
            let name = name.replace('\\', "/").trim_start_matches('/').to_string();
            index.insert(name.clone(), i);
            names.push(name);
        }
        Ok(Self { inner: Inner::Zip(Box::new(zip), index), left: MAX_BYTES, names })
    }

    pub fn names(&self) -> &[String] { &self.names }
    pub fn has(&self, name: &str) -> bool { self.names.iter().any(|n| n == name) }

    pub fn read(&mut self, name: &str) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        match &mut self.inner {
            Inner::Zip(zip, index) => {
                let at = *index.get(name).ok_or_else(|| bad(format!("no {name}")))?;
                let entry = zip.by_index(at).map_err(bad)?;
                entry.take(self.left + 1).read_to_end(&mut out).map_err(bad)?;
            }
            Inner::Other(path) => {
                let literal: String = name.chars().flat_map(|c| "*?[]\\".contains(c).then_some('\\').into_iter().chain([c])).collect();
                out = tool::run("bsdtar", [std::ffi::OsStr::new("-xOf"), path.as_os_str(), "--".as_ref(), literal.as_ref()], self.left as usize)?;
            }
        }
        if out.len() as u64 > self.left { return Err(bad(format!("more than {} MiB once decompressed", MAX_BYTES >> 20))); }
        self.left -= out.len() as u64;
        Ok(out)
    }

    /// `None` si l'entrée manque, ou ne se lit pas : pour ce qui n'est pas le corps du document.
    pub fn optional(&mut self, name: &str) -> Option<Vec<u8>> { if self.has(name) { self.read(name).ok() } else { None } }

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
