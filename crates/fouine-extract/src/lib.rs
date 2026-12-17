//! Lire un document : du fichier aux pages de texte.
//!
//! Chaque lecture tourne dans un processus à part ([`WorkerPool`]) : PDFium n'est pas
//! réentrant, et un fichier piégé ne doit emporter ni bloquer la passe.
#![allow(unused_variables)]
use fouine_core::{ExtractLimits, Extraction, Result};
use std::path::Path;

/// Ce que les réglages allument.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct ExtractOptions { pub images: bool, pub media: bool, pub limits: ExtractLimits }

/// Extensions prises en charge avec ces options (minuscules, sans point).
pub fn supported_extensions(options: &ExtractOptions) -> std::collections::BTreeSet<&'static str> { todo!() }

/// Lit `path` dans CE processus. `ext` vient de la base, pas du nom : minuscule, sans point.
pub fn extract(path: &Path, ext: &str, options: &ExtractOptions) -> Result<Extraction> { todo!() }

/// Argument caché qui fait de l'exécutable un lecteur : `fouine __read`.
pub const WORKER_ARG: &str = "__read";
/// Boucle du lecteur : demandes sur l'entrée standard, réponses sur la sortie standard.
pub fn worker_main() -> ! { todo!() }

/// Des lecteurs réutilisés, relancés s'ils tombent, tués à l'échéance.
pub struct WorkerPool { _private: () }
impl WorkerPool {
    /// `program` : l'exécutable qui comprend [`WORKER_ARG`] ; d'ordinaire `std::env::current_exe()`.
    pub fn new(program: &Path, workers: usize, options: ExtractOptions) -> Result<Self> { todo!() }
    /// Bloquant, appelable de plusieurs fils à la fois. `stop` est sondé pendant l'attente ;
    /// vrai rend `Cancelled`.
    pub fn extract(&self, path: &Path, ext: &str, stop: &(dyn Fn() -> bool + Sync)) -> Result<Extraction> { todo!() }
}
