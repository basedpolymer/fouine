//! Le fichier des noms : des colonnes, puis deux blocs de texte (les noms, et leur forme repliée).
//! Les parents précèdent leurs enfants.
use crate::Class;
use fouine_core::{FouineError, Result};
use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasher, BuildHasherDefault, DefaultHasher};
use std::ffi::OsStr;
use std::fs::OpenOptions;
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

/// Change avec le format ou les règles d'exclusion : un fichier d'une autre version est refait.
const MAGIC: u32 = 0xF0_01_4E_03;
const HEADER: usize = 8;
pub(crate) const NO_PARENT: u32 = u32::MAX;

enum Data { Owned(Vec<u32>), Mapped(memmap2::Mmap) }

/// Par entrée : parent, date, numéro du nom, drapeaux. Par nom DIFFÉRENT (un sur trois) : le nom et
/// sa forme repliée. Et les mots de ces noms, pour les fautes de frappe.
pub struct Index { data: Data, n: usize, names: usize, raw_len: usize, fold_len: usize, vocab_len: usize, pub built_at: u64 }

/// Les noms déjà vus et les mots du vocabulaire se reconnaissent à leur empreinte : deux millions de
/// petites allocations coûtaient une centaine de mégaoctets au parcours, et la mémoire restait
/// morcelée après lui. Deux noms de même empreinte ne se partagent pas (le second est recopié) ;
/// deux mots de même empreinte, l'un se perd : une chance sur des milliards de milliards.
#[derive(Default)]
pub(crate) struct Builder {
    pub parent: Vec<u32>, mtime: Vec<u32>, flags: Vec<u8>, name: Vec<u32>,
    raw_at: Vec<u32>, fold_at: Vec<u32>, raw: Vec<u8>, fold: Vec<u8>,
    known: HashMap<u64, u32, Same>, vocab_seen: HashSet<u64, Same>,
    /// Les mots, chacun suivi d'un zéro.
    vocab: Vec<u8>,
}

/// Une empreinte fixe : la même d'un parcours à l'autre, sans graine au hasard à tirer.
type Same = BuildHasherDefault<DefaultHasher>;
fn print(bytes: &[u8]) -> u64 { Same::default().hash_one(bytes) }

/// Dossier (1), classe (2 bits), profondeur (5 bits).
pub(crate) fn flags(is_dir: bool, class: Class, depth: u32) -> u8 { is_dir as u8 | (class as u8) << 1 | (depth.min(31) as u8) << 3 }

pub(crate) fn is_letter(b: u8) -> bool { b.is_ascii_alphanumeric() || b >= 0x80 }

impl Builder {
    /// `fold` ne sert qu'à un nom pas encore vu : un sur trois.
    pub fn push(&mut self, parent: u32, name: &[u8], fold: impl FnOnce() -> String, mtime: u32, flags: u8) -> u32 {
        let id = self.parent.len() as u32;
        self.parent.push(parent);
        self.mtime.push(mtime);
        self.flags.push(flags);
        // La racine d'un parcours porte tout un chemin : son nom ne se partage pas.
        let print = print(name);
        let known = if parent == NO_PARENT { None } else { self.known.get(&print).copied().filter(|&k| self.raw_name(k) == name) };
        let name_id = known.unwrap_or_else(|| {
            let k = self.raw_at.len() as u32;
            self.raw_at.push(self.raw.len() as u32);
            self.fold_at.push(self.fold.len() as u32);
            let fold = fold();
            let fold = fold.as_bytes();
            self.raw.extend_from_slice(name);
            self.fold.extend_from_slice(fold);
            // Un mot ne peut pas enjamber deux noms.
            self.fold.push(0);
            if parent != NO_PARENT { self.known.entry(print).or_insert(k); }
            for w in fold.split(|b| !is_letter(*b)) {
                // Un nombre ou une empreinte ne se tape pas à une faute près.
                if (4..=40).contains(&w.len()) && !w.iter().any(u8::is_ascii_digit) && self.vocab_seen.insert(self::print(w)) {
                    self.vocab.extend_from_slice(w);
                    self.vocab.push(0);
                }
            }
            k
        });
        self.name.push(name_id);
        id
    }

    fn raw_name(&self, k: u32) -> &[u8] {
        let k = k as usize;
        &self.raw[self.raw_at[k] as usize..self.raw_at.get(k + 1).map_or(self.raw.len(), |&e| e as usize)]
    }

    /// Chaque colonne s'en va dès qu'elle est recopiée : le fichier ne double pas la mémoire.
    pub fn finish(mut self, built_at: u64) -> Index {
        drop(std::mem::take(&mut self.known));
        drop(std::mem::take(&mut self.vocab_seen));
        let (n, names) = (self.parent.len(), self.raw_at.len());
        self.raw_at.push(self.raw.len() as u32);
        self.fold_at.push(self.fold.len() as u32);
        self.vocab.insert(0, 0);
        let (raw_len, fold_len, vocab_len) = (self.raw.len(), self.fold.len(), self.vocab.len());
        let mut d: Vec<u32> = Vec::with_capacity(HEADER + 3 * n + 2 * names + 2 + [n, raw_len, fold_len, vocab_len].map(|b| b.div_ceil(4)).iter().sum::<usize>());
        d.extend([MAGIC, n as u32, names as u32, raw_len as u32, fold_len as u32, vocab_len as u32, built_at as u32, (built_at >> 32) as u32]);
        for column in [&mut self.parent, &mut self.mtime, &mut self.name, &mut self.raw_at, &mut self.fold_at] { d.extend_from_slice(&std::mem::take(column)); }
        for bytes in [&mut self.flags, &mut self.raw, &mut self.fold, &mut self.vocab] {
            d.extend(std::mem::take(bytes).chunks(4).map(|c| { let mut w = [0; 4]; w[..c.len()].copy_from_slice(c); u32::from_ne_bytes(w) }));
        }
        Index { data: Data::Owned(d), n, names, raw_len, fold_len, vocab_len, built_at }
    }
}

impl Index {
    /// `None` : pas de fichier, ou d'une autre version, ou abîmé. Il se refait.
    pub fn open(path: &Path) -> Option<Self> {
        let f = std::fs::File::open(path).ok()?;
        // SAFETY: le fichier est à nous (0600) et n'est jamais modifié sur place, seulement remplacé.
        let map = unsafe { memmap2::Mmap::map(&f) }.ok()?;
        let words: &[u32] = bytemuck::try_cast_slice(&map).ok()?;
        let &[magic, n, names, raw_len, fold_len, vocab_len, lo, hi, ..] = words else { return None };
        let [n, names, raw_len, fold_len, vocab_len] = [n, names, raw_len, fold_len, vocab_len].map(|x| x as usize);
        let expected = HEADER + 3 * n + 2 * names + 2 + [n, raw_len, fold_len, vocab_len].map(|b| b.div_ceil(4)).iter().sum::<usize>();
        if magic != MAGIC || words.len() != expected { return None }
        let i = Self { data: Data::Mapped(map), n, names, raw_len, fold_len, vocab_len, built_at: lo as u64 | (hi as u64) << 32 };
        let v = i.view();
        let sound = |at: &[u32], len: usize| at.last() == Some(&(len as u32)) && at.is_sorted();
        let sound = sound(v.raw_at, raw_len) && sound(v.fold_at, fold_len) && v.fold_at.windows(2).all(|w| w[0] < w[1])
            && v.name.iter().all(|k| (*k as usize) < names)
            && v.parent.iter().enumerate().all(|(k, p)| *p == NO_PARENT || (*p as usize) < k);
        sound.then_some(i)
    }

    /// Remplace le fichier d'un coup : qui lit l'ancien continue de le lire.
    pub fn save(&self, path: &Path) -> Result<()> {
        let fail = |e: std::io::Error| FouineError::Database(format!("names index {}: {e}", path.display()));
        let partial = path.with_extension(format!("partial-{}", std::process::id()));
        let write = || {
            let mut f = OpenOptions::new().create(true).write(true).truncate(true).mode(0o600).open(&partial)?;
            f.write_all(bytemuck::cast_slice(self.words()))?;
            std::fs::rename(&partial, path)
        };
        write().map_err(|e| { let _ = std::fs::remove_file(&partial); fail(e) })
    }

    fn words(&self) -> &[u32] {
        match &self.data { Data::Owned(v) => v, Data::Mapped(m) => bytemuck::cast_slice(m) }
    }

    /// Toutes les colonnes d'un coup, pour une recherche.
    pub(crate) fn view(&self) -> View<'_> {
        let mut rest = &self.words()[HEADER..];
        let mut take = |len: usize| { let (a, b) = rest.split_at(len); rest = b; a };
        let [parent, mtime, name] = [self.n; 3].map(&mut take);
        let [raw_at, fold_at] = [self.names + 1; 2].map(&mut take);
        let [flags, raw, fold, vocab] = [self.n, self.raw_len, self.fold_len, self.vocab_len]
            .map(|len| &bytemuck::cast_slice::<u32, u8>(take(len.div_ceil(4)))[..len]);
        View { parent, mtime, name, raw_at, fold_at, flags, raw, fold, vocab }
    }

    pub fn len(&self) -> usize { self.n }
    pub fn is_empty(&self) -> bool { self.n == 0 }
    pub fn bytes(&self) -> usize { self.words().len() * 4 }
}

#[derive(Clone, Copy)]
pub(crate) struct View<'a> {
    pub parent: &'a [u32], pub mtime: &'a [u32], pub name: &'a [u32], pub raw_at: &'a [u32], pub fold_at: &'a [u32],
    pub flags: &'a [u8], pub raw: &'a [u8], pub fold: &'a [u8], /// Mots différents, chacun entre deux zéros.
    pub vocab: &'a [u8],
}

impl<'a> View<'a> {
    /// Nom d'une ENTRÉE.
    fn raw_name(&self, i: usize) -> &'a [u8] {
        let k = self.name[i] as usize;
        &self.raw[self.raw_at[k] as usize..self.raw_at[k + 1] as usize]
    }
    /// Forme repliée du nom numéro `k`.
    pub fn folded(&self, k: usize) -> &'a [u8] { &self.fold[self.fold_at[k] as usize..self.fold_at[k + 1] as usize - 1] }
    pub fn path(&self, i: usize) -> PathBuf {
        let (mut chain, mut at) = (vec![self.raw_name(i)], self.parent[i]);
        while at != NO_PARENT { chain.push(self.raw_name(at as usize)); at = self.parent[at as usize]; }
        chain.iter().rev().map(|n| OsStr::from_bytes(n)).collect()
    }
}
