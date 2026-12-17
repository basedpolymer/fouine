//! L'index SQLite. Signatures posées d'avance pour que le parcours et la passe compilent ;
//! `// À FAIRE (cœur)` : corps à écrire.
#![allow(unused_variables)]
use crate::{contracts::*, Result};
use std::collections::HashMap;
use std::path::Path;

/// Partageable entre fils (`Arc<Store>`) : une connexion d'écriture, des connexions de lecture.
pub struct Store { _private: () }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockRole { App, Cli, Daemon, Mcp }

impl Store {
    /// Ouvre en écriture, crée l'index s'il n'existe pas.
    pub fn open(path: &Path) -> Result<Self> { todo!() }
    /// Ne crée JAMAIS rien : erreur si l'index n'existe pas.
    pub fn open_read_only(path: &Path) -> Result<Self> { todo!() }

    /// Prend le verrou d'écriture ; il est rendu quand la garde est lâchée.
    pub fn write_lock(&self, role: LockRole) -> Result<WriteGuard> { todo!() }

    pub fn add_root(&self, path: &Path, label: Option<&str>) -> Result<i64> { todo!() }
    pub fn roots(&self) -> Result<Vec<RootRecord>> { todo!() }
    pub fn set_root_enabled(&self, id: i64, enabled: bool) -> Result<()> { todo!() }
    /// Retire la racine, ses documents et leurs pages.
    pub fn remove_root(&self, id: i64) -> Result<()> { todo!() }
    pub fn volumes(&self) -> Result<Vec<VolumeRecord>> { todo!() }
    pub fn register_volume(&self, uuid: &str, label: &str) -> Result<()> { todo!() }
    /// JSON `["Santé/","*.md"]` ou rien.
    pub fn ignore_rules_json(&self, root_id: i64) -> Result<Option<String>> { todo!() }
    pub fn set_ignore_rules_json(&self, root_id: i64, json: Option<&str>) -> Result<()> { todo!() }

    pub fn docs_under_root(&self, root_id: i64) -> Result<Vec<DocRow>> { todo!() }
    pub fn doc_row(&self, id: i64) -> Result<Option<DocRow>> { todo!() }
    pub fn doc_id(&self, vol_uuid: &str, rel_path: &str) -> Result<Option<i64>> { todo!() }
    /// Sans effet si (size, mtime) n'ont pas bougé.
    pub fn upsert_doc(&self, d: &DocRecord) -> Result<i64> { todo!() }
    /// Le même, pour un lot, en une transaction.
    pub fn upsert_docs(&self, d: &[DocRecord]) -> Result<Vec<i64>> { todo!() }
    pub fn relocate_docs(&self, moves: &[DocRelocation]) -> Result<()> { todo!() }
    pub fn remove_docs(&self, ids: &[i64]) -> Result<()> { todo!() }
    pub fn set_doc_state(&self, id: i64, state: DocState, err: Option<&str>) -> Result<()> { todo!() }

    /// Range une lecture réussie EN UNE TRANSACTION : pages, nombre de pages, langue, date,
    /// file d'OCR, état `Extracted`.
    pub fn store_extraction(&self, id: i64, e: &Extraction, ocr_priority: i64) -> Result<()> { todo!() }

    pub fn settings_rows(&self) -> Result<HashMap<String, String>> { todo!() }
    pub fn write_setting(&self, key: &str, value: &str) -> Result<()> { todo!() }
    pub fn remove_setting(&self, key: &str) -> Result<()> { todo!() }

    /// Fin de passe : fusionne les segments FTS.
    pub fn optimize(&self) -> Result<()> { todo!() }
    /// Fin de passe : alimente le vocabulaire de la recherche tolérante.
    pub fn warm_vocabulary(&self) -> Result<()> { todo!() }
}

pub struct WriteGuard { _private: () }
