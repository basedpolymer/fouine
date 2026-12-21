//! L'index tel que le serveur le voit : ouvert en lecture seule, tard, et restreint aux racines
//! servies (`--folders`).
//!
//! Trois barrières tiennent la lecture seule, et aucune ne suffit seule : SQLite ouvert en
//! `SQLITE_OPEN_READ_ONLY` (`Store::open_read_only`), ce type qui ne republie que des lectures,
//! et aucun outil d'écriture déclaré.
//!
//! Le périmètre s'applique ICI et nulle part ailleurs : posé dans chaque outil, il suffirait
//! d'un oubli pour rendre un document d'un dossier que l'utilisateur croyait hors de portée.
//! Hors périmètre, un document n'existe pas : même refus qu'un identifiant inconnu.
use fouine_core::query::folders;
use fouine_core::{DocRow, DocumentFilter, DocumentListing, DocumentOrder, FouineError, PageReading, Result, RootRecord, SearchQuery, Store};
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub struct Index {
    path: PathBuf,
    /// Délai entre deux tentatives d'ouverture ratées : l'index peut apparaître pendant que le
    /// serveur tourne, mais relire la même panne à chaque appel n'apprend rien.
    retry: Duration,
    /// Tels qu'écrits par l'utilisateur ; vide = tout l'index.
    asked: Vec<String>,
    store: OnceCell<Store>,
    /// Le fichier ouvert : disque et numéro. « Refaire l'index » en crée un autre au même chemin,
    /// et une base ouverte continuerait de servir l'ancien, effacé, pendant des heures.
    file: Cell<Option<(u64, u64)>>,
    failure: RefCell<Option<(FouineError, Instant)>>,
    /// Les mêmes, à leur écriture réelle, le temps d'un appel : un dossier se renomme.
    scope: OnceCell<Vec<String>>,
}

/// La phrase d'une erreur pour un client : sans le préfixe « database: » de la commande.
pub fn describe(e: &FouineError) -> String {
    match e {
        FouineError::Database(m) | FouineError::Usage(m) => m.clone(),
        FouineError::VolumeNotMounted { uuid } => format!("the volume {uuid} is not mounted — results from it are missing"),
        e => e.to_string(),
    }
}

fn identity(path: &Path) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(path).ok().map(|m| (m.dev(), m.ino()))
}

fn same(a: &str, b: &str) -> bool { a.to_lowercase() == b.to_lowercase() }

impl Index {
    /// N'ouvre rien : un index absent, d'un autre schéma ou à réparer doit se dire par une
    /// erreur d'outil sur une connexion qui tient, pas par un processus mort avant `initialize`.
    pub fn new(path: PathBuf, retry: Duration, asked: Vec<String>) -> Self {
        Self { path, retry, asked, store: OnceCell::new(), file: Cell::new(None), failure: RefCell::new(None), scope: OnceCell::new() }
    }

    pub fn path(&self) -> &Path { &self.path }

    /// À appeler avant chaque outil. Vrai si le fichier n'est plus celui qui est ouvert.
    pub fn refresh(&mut self) -> bool {
        self.scope.take();
        if self.store.get().is_none() || self.file.get() == identity(&self.path) { return false }
        self.store.take();
        self.failure.replace(None);
        true
    }

    pub fn store(&self) -> Result<&Store> {
        if let Some(s) = self.store.get() { return Ok(s) }
        if let Some((e, at)) = &*self.failure.borrow() && at.elapsed() < self.retry { return Err(e.clone()) }
        self.file.set(identity(&self.path));
        match Store::open_read_only(&self.path) {
            Ok(s) => { self.failure.replace(None); Ok(self.store.get_or_init(|| s)) }
            Err(e) => { self.failure.replace(Some((e.clone(), Instant::now()))); Err(e) }
        }
    }

    /// Les racines servies, à leur écriture réelle ; `None` = tout l'index. Une étiquette qui
    /// ne nomme rien est refusée en nommant celles qui existent.
    pub fn scope(&self) -> Result<Option<&[String]>> {
        if self.asked.is_empty() { return Ok(None) }
        if let Some(s) = self.scope.get() { return Ok(Some(s)) }
        let known: Vec<String> = self.store()?.roots()?.into_iter().map(|r| r.label).collect();
        let resolved = folders::resolve(&self.asked, &known)?;
        Ok(Some(self.scope.get_or_init(|| resolved)))
    }

    /// La phrase à opposer à tout appel quand `--folders` nomme une racine absente.
    pub fn scope_refusal(&self) -> Option<String> {
        match self.scope() { Err(FouineError::Usage(m)) => Some(m), _ => None }
    }

    fn in_scope(&self, folder: &str) -> Result<bool> {
        Ok(self.scope()?.is_none_or(|s| s.iter().any(|l| same(l, folder))))
    }

    /// Les racines demandées croisées avec le périmètre. Une intersection vide n'est jamais
    /// « aucun filtre » : ce serait servir tout l'index à qui demande le dossier protégé.
    fn intersect(&self, asked: &[String], scope: &[String]) -> Result<Vec<String>> {
        if asked.is_empty() { return Ok(scope.to_vec()) }
        let kept: Vec<String> = asked.iter().filter(|a| scope.iter().any(|s| same(s, a))).cloned().collect();
        if kept.is_empty() {
            let mut known = scope.to_vec();
            known.sort();
            return Err(fouine_core::QueryError::UnknownFolder { asked: asked[0].clone(), known }.into());
        }
        Ok(kept)
    }

    pub fn roots(&self) -> Result<Vec<RootRecord>> {
        let mut all = self.store()?.roots()?;
        if let Some(scope) = self.scope()? { all.retain(|r| scope.iter().any(|s| same(s, &r.label))); }
        Ok(all)
    }

    /// Celles du périmètre seulement : un refus ne doit rien apprendre de ce qu'il cache.
    pub fn known_languages(&self) -> Result<Vec<String>> {
        let scope = self.scope()?.map(<[String]>::to_vec).unwrap_or_default();
        self.store()?.known_languages(&scope)
    }

    pub fn known_extensions(&self) -> Result<Vec<String>> {
        let scope = self.scope()?.map(<[String]>::to_vec).unwrap_or_default();
        self.store()?.document_extensions(&scope, usize::MAX >> 1)
    }

    /// `None` hors périmètre, exactement comme un identifiant qui n'existe pas.
    pub fn doc_row(&self, id: i64) -> Result<Option<DocRow>> {
        let Some(row) = self.store()?.doc_row(id)? else { return Ok(None) };
        Ok(self.in_scope(&row.record.top_folder)?.then_some(row))
    }

    pub fn unknown_doc_ids(&self, ids: &[i64]) -> Result<Vec<i64>> {
        let mut unknown = self.store()?.unknown_doc_ids(ids)?;
        if self.scope()?.is_some() {
            for id in ids {
                if !unknown.contains(id) && self.doc_row(*id)?.is_none() { unknown.push(*id); }
            }
            unknown.sort();
        }
        Ok(unknown)
    }

    /// La requête restreinte au périmètre : pages, noms et facettes passent par elle.
    pub fn scoped(&self, mut q: SearchQuery) -> Result<SearchQuery> {
        if let Some(scope) = self.scope()? { q.folders = self.intersect(&q.folders, scope)?; }
        Ok(q)
    }

    /// Un périmètre de plusieurs racines se liste en une requête par racine, fusionnées dans
    /// l'ordre total de SQLite avant d'en couper la fenêtre : la fusion d'ordres totaux est
    /// exacte, et aucune ligne n'est sautée ni doublée d'une page à l'autre.
    pub fn list_documents(&self, f: &DocumentFilter, order: DocumentOrder, limit: usize, offset: usize) -> Result<Vec<DocumentListing>> {
        let store = self.store()?;
        let Some(scope) = self.scope()? else { return store.list_documents(f, order, limit, offset) };
        let one = |label: &String| DocumentFilter { folder: Some(label.clone()), ..f.clone() };
        let labels = self.intersect(f.folder.as_slice(), scope)?;
        if let [label] = labels.as_slice() { return store.list_documents(&one(label), order, limit, offset) }
        let mut rows = Vec::new();
        for label in &labels { rows.extend(store.list_documents(&one(label), order, limit + offset, 0)?); }
        rows.sort_by(|a, b| match order {
            DocumentOrder::Path => a.rel_path.cmp(&b.rel_path),
            DocumentOrder::Pages => b.n_pages.cmp(&a.n_pages),
            DocumentOrder::Recent => b.mtime.total_cmp(&a.mtime),
        }.then(a.id.cmp(&b.id)));
        Ok(rows.into_iter().skip(offset).take(limit).collect())
    }

    pub fn count_documents(&self, f: &DocumentFilter) -> Result<i64> {
        let store = self.store()?;
        let Some(scope) = self.scope()? else { return store.count_documents(f) };
        let mut total = 0;
        for label in self.intersect(f.folder.as_slice(), scope)? {
            total += store.count_documents(&DocumentFilter { folder: Some(label), ..f.clone() })?;
        }
        Ok(total)
    }

    pub fn ocr_page_counts(&self, ids: &[i64]) -> Result<HashMap<i64, i64>> { self.store()?.ocr_page_counts(ids) }

    /// Le périmètre est vérifié avant : hors de lui, le document est inconnu.
    pub fn read_page(&self, id: i64, page: u32, max_chars: usize, offset: usize, context: u32) -> Result<Option<PageReading>> {
        if self.doc_row(id)?.is_none() { return Ok(None) }
        self.store()?.read_page(id, page, max_chars, offset, context).map(Some)
    }

}
