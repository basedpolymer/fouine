//! Le conteneur OLE2 des formats Office d'avant 2007 : un petit système de fichiers. Aucune chaîne de
//! secteurs n'est crue sur parole, un fichier abîmé peut la faire tourner en rond.
use crate::{date, decode::codepage, guard};
use fouine_core::{DocMeta, FouineError, Result};
use std::path::Path;

pub const SIGNATURE: &[u8] = &[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
const MAX_FILE: usize = 512 << 20;
const NONE: u32 = 0xFFFF_FFFE;

pub fn u16_at(d: &[u8], at: usize) -> u16 { d.get(at..).and_then(|d| d.first_chunk()).map_or(0, |b| u16::from_le_bytes(*b)) }
pub fn u32_at(d: &[u8], at: usize) -> u32 { d.get(at..).and_then(|d| d.first_chunk()).map_or(0, |b| u32::from_le_bytes(*b)) }
pub fn u64_at(d: &[u8], at: usize) -> u64 { d.get(at..).and_then(|d| d.first_chunk()).map_or(0, |b| u64::from_le_bytes(*b)) }
pub fn utf16(d: &[u8]) -> String { String::from_utf16_lossy(&d.as_chunks::<2>().0.iter().map(|b| u16::from_le_bytes(*b)).collect::<Vec<_>>()) }

struct Entry { path: String, start: u32, size: u64 }
pub struct Ole { label: String, data: Vec<u8>, sector: usize, cutoff: u64, fat: Vec<u32>, mini_fat: Vec<u32>, mini: Vec<u8>, entries: Vec<Entry> }

/// La phrase du Swift, le nom du fichier compris.
fn bad(label: &str, what: &str) -> FouineError { FouineError::Extraction(format!("unreadable OLE container ({label}): {what}")) }

impl Ole {
    pub fn open(path: &Path) -> Result<Self> {
        let (data, more) = guard::read_up_to(path, MAX_FILE)?;
        if more { return Err(FouineError::FileTooLarge { bytes: std::fs::metadata(path).map_or(0, |m| m.len()) }); }
        Self::parse(data, &crate::tool::name(path))
    }

    fn parse(data: Vec<u8>, label: &str) -> Result<Self> {
        if !data.starts_with(SIGNATURE) { return Err(bad(label, "no OLE signature")); }
        if data.len() < 512 { return Err(FouineError::Extraction(format!("{label}: OLE container without a full header (truncated: {} bytes)", data.len()))); }
        let sector = match u16_at(&data, 30) { 9 => 512, 12 => 4096, n => return Err(bad(label, &format!("unexpected sector size (2^{n})"))) };
        let cutoff = match u32_at(&data, 56) { 0 => 4096, n => u64::from(n) };
        let mut ole = Self { label: label.into(), data, sector, cutoff, fat: vec![], mini_fat: vec![], mini: vec![], entries: vec![] };

        let mut tables: Vec<u32> = (0..109).map(|i| u32_at(&ole.data, 76 + i * 4)).collect();
        let (mut next, mut seen) = (u32_at(&ole.data, 68), 0);
        while let Some(block) = ole.block(next) {
            tables.extend(words(&block[..block.len().min(sector - 4) & !3]));
            next = u32_at(block, sector - 4);
            seen += 1;
            if seen > ole.data.len() / sector { return Err(bad(label, "looping DIFAT chain")); }
        }
        // (Un en-tête menteur ne fait pas lire deux fois le même secteur de table.)
        tables.retain(|t| *t < NONE);
        tables.truncate(ole.data.len() / sector + 1);
        ole.fat = tables.iter().filter_map(|t| ole.block(*t)).flat_map(words).collect();
        if ole.fat.is_empty() { return Err(bad(label, "empty FAT")); }

        ole.mini_fat = words(&ole.chain(u32_at(&ole.data, 60), u64::MAX)?).collect();
        let directory = ole.chain(u32_at(&ole.data, 48), u64::MAX)?;
        let Some(root) = directory.as_chunks::<128>().0.iter().find(|e| e[66] == 5) else { return Err(bad(label, "no root entry")) };
        ole.mini = ole.chain(u32_at(root, 116), u64_at(root, 120))?;
        ole.entries = tree(&directory);
        Ok(ole)
    }

    fn block(&self, n: u32) -> Option<&[u8]> {
        if n >= NONE { return None; }
        let at = (n as usize + 1).checked_mul(self.sector)?;
        let end = (at + self.sector).min(self.data.len());
        self.data.get(at..end).filter(|b| !b.is_empty())
    }

    /// Le contenu d'une chaîne, `size` octets au plus.
    fn chain(&self, start: u32, size: u64) -> Result<Vec<u8>> {
        let (mut out, mut at, mut steps) = (Vec::new(), start, 0);
        while let Some(block) = self.block(at).filter(|_| (out.len() as u64) < size) {
            out.extend_from_slice(block);
            at = self.fat.get(at as usize).copied().unwrap_or(NONE);
            steps += 1;
            if steps > self.fat.len() { return Err(bad(&self.label, &format!("looping sector chain at {at}"))); }
        }
        out.truncate(size.min(usize::MAX as u64) as usize);
        Ok(out)
    }

    fn contents(&self, e: &Entry) -> Result<Vec<u8>> {
        if e.size >= self.cutoff { return self.chain(e.start, e.size); }
        let (mut out, mut at) = (Vec::new(), e.start);
        while (out.len() as u64) < e.size && at < NONE {
            let from = at as usize * 64;
            let Some(block) = self.mini.get(from..(from + 64).min(self.mini.len())).filter(|b| !b.is_empty()) else { break };
            out.extend_from_slice(block);
            at = self.mini_fat.get(at as usize).copied().unwrap_or(NONE);
        }
        out.truncate(e.size as usize);
        Ok(out)
    }

    /// Un flux par son chemin, sans casse ; à défaut, le premier de ce nom où qu'il soit.
    pub fn stream(&self, path: &str) -> Option<Vec<u8>> {
        let path = path.to_lowercase();
        let found = self.entries.iter().find(|e| e.path == path).or_else(|| self.entries.iter().find(|e| e.path.rsplit('/').next() == Some(&path)))?;
        self.contents(found).ok()
    }

    /// Les chemins, en minuscules, séparés par « / ».
    pub fn paths(&self) -> impl Iterator<Item = &str> { self.entries.iter().map(|e| e.path.as_str()) }

    /// Titre, auteur et date de création.
    pub fn properties(&self) -> DocMeta {
        let mut meta = DocMeta::default();
        let Some(d) = self.stream("\u{5}SummaryInformation") else { return meta };
        let section = d.get(u32_at(&d, 44) as usize..).unwrap_or_default();
        let find = |id: u32| (0..u32_at(section, 4).min(256) as usize).find(|i| u32_at(section, 8 + i * 8) == id).map(|i| u32_at(section, 12 + i * 8) as usize);
        let encoding = codepage(find(1).map_or(1252, |at| u32::from(u16_at(section, at + 4))));
        let text = |id| {
            let at = find(id)?;
            let count = u32_at(section, at + 4) as usize;
            let bytes = |n: usize| section.get(at + 8..(at + 8).saturating_add(n).min(section.len()));
            let text = match u32_at(section, at) { 0x1E => encoding.decode_without_bom_handling(bytes(count)?).0.into_owned(), 0x1F => utf16(bytes(count.saturating_mul(2))?), _ => return None };
            Some(text.trim_matches(|c: char| c == '\0' || c.is_whitespace()).to_string()).filter(|t| !t.is_empty())
        };
        (meta.title, meta.author) = (text(2), text(4));
        meta.doc_date = find(12).filter(|at| u32_at(section, *at) == 0x40).and_then(|at| filetime(u64_at(section, at + 4)));
        meta
    }
}

/// Dixièmes de microseconde depuis 1601.
pub fn filetime(ticks: u64) -> Option<f64> { date::from_epoch((ticks / 10_000_000) as i64 - 11_644_473_600) }

fn words(block: &[u8]) -> impl Iterator<Item = u32> { block.as_chunks::<4>().0.iter().map(|b| u32::from_le_bytes(*b)) }

/// Les flux, avec leur chemin. Ceux que l'arbre ne relie pas (producteurs négligents) gardent leur nom seul.
fn tree(directory: &[u8]) -> Vec<Entry> {
    let items: Vec<&[u8]> = directory.as_chunks::<128>().0.iter().map(|e| &e[..]).collect();
    let name = |e: &[u8]| utf16(&e[..usize::from(u16_at(e, 64)).saturating_sub(2).min(64)]).to_lowercase();
    let (mut out, mut seen) = (Vec::new(), vec![false; items.len()]);
    let mut todo: Vec<(u32, String)> = items.iter().filter(|e| e[66] == 5).take(1).map(|e| (u32_at(e, 76), String::new())).collect();
    let mut add = |e: &[u8], path| if e[66] == 2 { out.push(Entry { path, start: u32_at(e, 116), size: u64_at(e, 120) & 0xFFFF_FFFF }); };
    while let Some((id, under)) = todo.pop() {
        let Some(e) = items.get(id as usize) else { continue };
        if std::mem::replace(&mut seen[id as usize], true) { continue; }
        let path = format!("{under}{}", name(e));
        todo.extend([(u32_at(e, 68), under.clone()), (u32_at(e, 72), under)]);
        // (Profondeur bornée : le chemin s'allonge à chaque dossier.)
        if e[66] == 1 && path.len() < 1024 { todo.push((u32_at(e, 76), format!("{path}/"))); }
        add(e, path);
    }
    for (e, seen) in items.iter().zip(&seen) { if !seen { add(e, name(e)); } }
    out
}

/// De quoi fabriquer un conteneur dans un test : des flux à la racine ou dans des dossiers.
#[cfg(test)]
pub mod build {
    pub fn ole(streams: &[(&str, Vec<u8>)]) -> Vec<u8> {
        // Tout passe par la FAT ordinaire : le seuil de la mini-FAT est mis à un.
        let pad = |mut v: Vec<u8>| { v.resize(v.len().next_multiple_of(512), 0); v };
        let mut names: Vec<(String, Option<usize>, usize)> = vec![("Root Entry".into(), None, usize::MAX)]; // nom, flux, parent
        for (i, (path, _)) in streams.iter().enumerate() {
            let mut parent = 0;
            let parts: Vec<&str> = path.split('/').collect();
            for (n, part) in parts.iter().enumerate() {
                let leaf = n + 1 == parts.len();
                parent = match names.iter().position(|e| e.0 == *part && e.2 == parent && !leaf) { Some(p) => p, None => { names.push((part.to_string(), leaf.then_some(i), parent)); names.len() - 1 } };
            }
        }
        let (mut body, mut fat, mut starts) = (Vec::new(), Vec::<u32>::new(), Vec::new());
        let mut add = |data: Vec<u8>| {
            let (start, count) = (fat.len() as u32, data.len() / 512);
            for i in 0..count { fat.push(if i + 1 == count { 0xFFFF_FFFE } else { start + i as u32 + 1 }); }
            body.extend(data);
            start
        };
        for (_, data) in streams { starts.push(add(pad(data.clone()))); }
        let mut directory = Vec::new();
        for (id, (name, stream, _)) in names.iter().enumerate() {
            let mut e = [0u8; 128];
            let units: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
            e[..units.len()].copy_from_slice(&units);
            e[64..66].copy_from_slice(&(units.len() as u16 + 2).to_le_bytes());
            e[66] = if id == 0 { 5 } else if stream.is_some() { 2 } else { 1 };
            let after = |from: usize, parent: usize| names.iter().enumerate().skip(from).find(|(_, n)| n.2 == parent).map_or(u32::MAX, |(i, _)| i as u32);
            e[68..72].copy_from_slice(&u32::MAX.to_le_bytes());
            e[72..76].copy_from_slice(&after(id + 1, names[id].2).to_le_bytes());
            e[76..80].copy_from_slice(&after(0, id).to_le_bytes());
            e[116..120].copy_from_slice(&stream.map_or(0xFFFF_FFFE, |s| starts[s]).to_le_bytes());
            e[120..124].copy_from_slice(&stream.map_or(0, |s| streams[s].1.len() as u32).to_le_bytes());
            directory.extend(e);
        }
        let directory = add(pad(directory));
        let tables = (fat.len() + 1).div_ceil(127);
        let first = fat.len() as u32;
        fat.extend(vec![0xFFFF_FFFD; tables]);
        fat.resize(tables * 128, u32::MAX);
        let mut head = vec![0u8; 512];
        head[..8].copy_from_slice(super::SIGNATURE);
        (head[30], head[32], head[56]) = (9, 6, 1);
        head[48..52].copy_from_slice(&directory.to_le_bytes());
        head[60..64].copy_from_slice(&0xFFFF_FFFEu32.to_le_bytes());
        head[68..72].copy_from_slice(&0xFFFF_FFFEu32.to_le_bytes());
        for i in 0..109 { head[76 + i * 4..80 + i * 4].copy_from_slice(&if i < tables { first + i as u32 } else { u32::MAX }.to_le_bytes()); }
        [head, body, fat.iter().flat_map(|n| n.to_le_bytes()).collect()].concat()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn flux_et_dossiers() {
        let file = build::ole(&[("Grand", vec![7; 5000]), ("a/b/c", b"profond".to_vec()), ("a/Petit", b"x".to_vec())]);
        let ole = Ole::parse(file.clone(), "essai").unwrap();
        assert_eq!(ole.stream("GRAND").unwrap(), vec![7; 5000]);
        assert_eq!(ole.stream("a/b/c").unwrap(), b"profond");
        assert_eq!(ole.stream("petit").unwrap(), b"x");
        assert!(ole.stream("absent").is_none());
        // Chaque octet de l'en-tête et des tables, faussé tour à tour : jamais de panique ni de boucle.
        let end = file.len();
        for at in (0..512).chain(end - 2048..end) {
            for value in [0, 1, 0xFF] {
                let mut broken = file.clone();
                broken[at] = value;
                if let Ok(ole) = Ole::parse(broken, "essai") { for path in ole.paths().map(str::to_string).collect::<Vec<_>>() { ole.stream(&path); } }
            }
        }
        for n in [0, 8, 511, 512, 600, 1024] { assert!(Ole::parse(file[..n].to_vec(), "essai").is_err()); }
    }
}
