//! Une passe : parcourir, lire, ranger, consolider.
//!
//! Plusieurs fils attendent les processus lecteurs ; un seul, celui de l'appelant, écrit et
//! raconte. L'observateur n'a donc jamais à craindre deux appels à la fois.
mod recognize;
pub mod sources;
pub use recognize::{Recognition, RecognitionCounters, RecognitionEvent, RecognitionOptions, RecognitionSummary};

use fouine_core::settings::{self, Spec};
use fouine_core::{CrawlSummary, DocRecord, DocState, Extraction, FouineError, LockRole, Result, RootRecord, Settings, Store, relpath,
    volumes};
use fouine_crawl::{Crawler, exclusions, owner};
use fouine_extract::{ExtractOptions, WorkerPool, supported_extensions};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::sync_channel;
use std::time::Instant;

/// Documents sans langue rattrapés en fin de passe : une seconde au plus.
const LANGUAGES: usize = 300;
const LANGUAGE_SAMPLE: usize = 4_000;

/// Posé avant d'écrire des pages, levé après la consolidation : une passe interrompue laisse la
/// suivante consolider à sa place, une passe sans travail n'attend rien.
const PENDING: &str = "index.consolidation_pending";

#[derive(Debug, Clone)]
pub struct Options {
    pub crawl: bool,
    pub extract: bool,
    /// Ce seul document, même s'il avait échoué ou été sauté.
    pub only: Option<i64>,
    pub jobs: usize,
    /// Ne concerne que la lecture : un parcours se compte en secondes.
    pub deadline: Option<Instant>,
    /// Fusion des segments et vocabulaire de la recherche tolérante.
    pub consolidate: bool,
    /// Racines dont les pages passent devant les autres à la reconnaissance.
    pub pinned_roots: BTreeSet<i64>,
    pub role: LockRole,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counters {
    pub total: usize, pub done: usize, pub extracted: usize, pub failed: usize, pub skipped: usize,
    pub pages: usize, /// Pages mises en file de reconnaissance.
    pub queued: usize, /// Laissés en file par le budget.
    pub left: usize,
}

#[derive(Debug, Clone, Default)]
pub struct Summary {
    pub counters: Counters,
    pub crawl: CrawlSummary,
    pub cancelled: bool,
    /// Documents anciens dont la langue a été rattrapée en fin de passe.
    pub languages: usize,
    /// Racines qu'on n'a pas pu parcourir ou lire. Leurs documents restent dans l'index.
    pub root_failures: Vec<(String, FouineError)>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Outcome { Extracted { pages: usize, queued: usize }, Skipped(String), Failed(String) }

#[derive(Debug)]
pub enum Event<'a> {
    /// Le parcours de cette racine commence.
    Crawling { root: &'a RootRecord },
    Crawled { root: &'a RootRecord, summary: CrawlSummary },
    RootFailed { root: &'a RootRecord, error: &'a FouineError },
    /// Une règle d'exclusion illisible.
    Warning(&'a str),
    ExtractionStarts { total: usize },
    Reading { rel_path: &'a str },
    Document { id: i64, rel_path: &'a str, outcome: &'a Outcome, counters: &'a Counters },
    /// Lâché en pleine lecture par l'arrêt : il reste à faire, rien n'est écrit.
    Abandoned { rel_path: &'a str },
    Consolidating,
    /// Pour le journal : langues rattrapées, notes recopiées, réglage illisible.
    Note(&'a str),
}

pub struct Pass<'a> {
    pub store: &'a Store,
    pub extensions: &'a BTreeSet<&'static str>,
    pub readers: &'a WorkerPool,
    pub stop: &'a (dyn Fn() -> bool + Sync),
}

/// Les plus gros passent en dernier, puis les archives d'images, puis les enregistrements : chacun de
/// leurs morceaux coûte trente pages.
pub fn ocr_priority(ext: &str, pages: u32, pinned: bool) -> i64 {
    if pinned { 0 } else if fouine_extract::MEDIA_EXTENSIONS.contains(&ext) { 4 } else if matches!(ext, "cbz" | "cbr" | "cb7") { 3 } else if pages < 100 { 1 } else { 2 }
}

/// Ce que les réglages disent de la lecture.
pub struct Reading { pub options: ExtractOptions, pub extensions: BTreeSet<&'static str>, pub jobs: usize, pub pinned: BTreeSet<i64>,
                     /// Réglages illisibles, en anglais.
                     pub warnings: Vec<String> }

impl Reading {
    /// `jobs` : le réglage qui donne le nombre de lecteurs, celui de la commande ou celui du démon.
    pub fn load(store: &Store, jobs: &Spec) -> Self {
        let s = Settings::load(Some(store));
        let options = ExtractOptions { images: s.bool(&settings::EXTRACT_IMAGES), media: s.bool(&settings::EXTRACT_MEDIA),
            transcribe_minutes: if s.transcribes() { s.int(&settings::TRANSCRIBE_MAX_MINUTES) as u32 } else { 0 }, ..Default::default() };
        Self { extensions: supported_extensions(&options), options, jobs: s.int(jobs) as usize, pinned: s.ids(&settings::PINNED_ROOTS),
               warnings: s.warnings }
    }
}

struct Target { id: i64, record: DocRecord, mount: PathBuf, pinned: bool }

enum Message { Reading(usize), Read(usize, Box<Result<Extraction>>) }

impl Pass<'_> {
    /// `Err` : la base, le verrou, ou un volume débranché en cours de lecture. Ce qui ne concerne
    /// qu'un document est dans `docs.err`, ce qui ne concerne qu'une racine dans le bilan.
    pub fn run(&self, roots: &[RootRecord], options: &Options, observe: &mut dyn FnMut(Event)) -> Result<Summary> {
        let _guard = self.store.write_lock(options.role)?;
        let mut sum = Summary::default();
        let mut failed_roots = HashSet::new();
        if options.crawl {
            // Avant le parcours : les notes recopiées sont lues par CETTE passe.
            let places = sources::enabled(&Settings::load(Some(self.store)));
            if !places.is_empty() { sources::sync(self.store, &places, &sources::directory(), &mut |m| observe(Event::Note(m))); }
            let crawler = Crawler::new(self.store, self.extensions);
            let crawled = match crawler.crawl_telling(roots, self.stop, &mut |root| observe(Event::Crawling { root })) {
                Err(FouineError::Cancelled) => { sum.cancelled = true; return Ok(sum) }
                other => other?,
            };
            for c in crawled {
                for w in &c.warnings { observe(Event::Warning(w)); }
                match c.result {
                    Ok(s) => { sum.crawl += s; observe(Event::Crawled { root: &c.root, summary: s }); }
                    Err(e) => {
                        observe(Event::RootFailed { root: &c.root, error: &e });
                        failed_roots.insert(c.root.id);
                        sum.root_failures.push((c.root.label, e));
                    }
                }
            }
        }
        if options.extract && options.only.is_none() {
            self.store.refresh_transcription(fouine_extract::MEDIA_EXTENSIONS, self.readers.options().transcribe_minutes)?;
        }
        if options.extract {
            let roots: Vec<_> = roots.iter().filter(|r| !failed_roots.contains(&r.id)).collect();
            let targets = self.targets(&roots, options, &mut sum, observe)?;
            sum.counters.total = targets.len();
            observe(Event::ExtractionStarts { total: targets.len() });
            if !targets.is_empty() { self.read_all(&targets, options, &mut sum, observe)?; }
            if !sum.cancelled && sum.counters.left == 0 && !(self.stop)() { self.languages(&mut sum, observe); }
        }
        if options.consolidate && !sum.cancelled && self.store.settings_rows()?.contains_key(PENDING) {
            observe(Event::Consolidating);
            self.store.optimize()?;
            self.store.warm_vocabulary()?;
            self.store.remove_setting(PENDING)?;
        }
        Ok(sum)
    }

    /// La langue des documents qui n'en ont pas, lue dans le texte déjà rangé. Un confort : une
    /// erreur ne fait qu'une note.
    fn languages(&self, sum: &mut Summary, observe: &mut dyn FnMut(Event)) {
        match self.store.backfill_languages(LANGUAGES, LANGUAGE_SAMPLE, |pages| Some(fouine_extract::detect_language(pages))) {
            Ok(r) if r.scanned > 0 => {
                sum.languages = r.scanned;
                observe(Event::Note(&format!("language detected for {} document(s), {} left", r.scanned, r.remaining)));
            }
            Ok(_) => {}
            Err(e) => observe(Event::Note(&format!("language backfill skipped: {}", reason(&e)))),
        }
    }

    fn targets(&self, roots: &[&RootRecord], options: &Options, sum: &mut Summary, observe: &mut dyn FnMut(Event))
        -> Result<Vec<Target>> {
        let all = self.store.roots()?;
        let mut mounts: HashMap<String, Option<PathBuf>> = HashMap::new();
        let (mut seen, mut out) = (HashSet::new(), vec![]);
        for root in roots {
            let mount = mounts.entry(root.vol_uuid.clone()).or_insert_with(|| volumes::mount_point(&root.vol_uuid));
            let Some(mount) = mount else {
                let error = FouineError::VolumeNotMounted { uuid: root.vol_uuid.clone() };
                observe(Event::RootFailed { root, error: &error });
                sum.root_failures.push((root.label.clone(), error));
                continue;
            };
            for d in self.store.docs_under_root(root.id)? {
                let wanted = match options.only {
                    Some(id) => d.id == id && d.record.state != DocState::Extracted,
                    None => d.record.state == DocState::Discovered,
                };
                // Deux racines emboîtées montrent le même document.
                if !wanted || !seen.insert(d.id) { continue }
                let pinned = owner(&all, &d.record.vol_uuid, &d.record.rel_path)
                    .is_some_and(|r| options.pinned_roots.contains(&r.id));
                out.push(Target { id: d.id, record: d.record, mount: mount.clone(), pinned });
            }
        }
        // Les plus petits d'abord : les résultats arrivent tôt.
        out.sort_by_key(|t| (t.record.size, t.id));
        Ok(out)
    }

    fn read_all(&self, targets: &[Target], options: &Options, sum: &mut Summary, observe: &mut dyn FnMut(Event)) -> Result<()> {
        self.store.write_setting(PENDING, "1")?;
        let (next, left, cancelled, abort) = (AtomicUsize::new(0), AtomicUsize::new(0), AtomicBool::new(false), AtomicBool::new(false));
        let stop = || abort.load(Ordering::Relaxed) || (self.stop)();
        let jobs = options.jobs.clamp(1, targets.len());
        // Borné : un écrivain lent retient les lecteurs au lieu d'empiler des livres en mémoire.
        let (send, receive) = sync_channel(jobs);
        let mut fatal = None;
        std::thread::scope(|s| {
            for _ in 0..jobs {
                let (send, stop, next, left, cancelled) = (send.clone(), &stop, &next, &left, &cancelled);
                s.spawn(move || while let Some(t) = { let n = next.fetch_add(1, Ordering::Relaxed); targets.get(n).map(|t| (n, t)) } {
                    let (n, t) = t;
                    if stop() { cancelled.store(true, Ordering::Relaxed); return }
                    if options.deadline.is_some_and(|d| Instant::now() >= d) { left.fetch_add(1, Ordering::Relaxed); continue }
                    if send.send(Message::Reading(n)).is_err() { return }
                    let read = self.read(t, stop);
                    if send.send(Message::Read(n, Box::new(read))).is_err() { return }
                });
            }
            drop(send);
            for message in receive {
                // La passe est perdue : vider la file pour que les lecteurs s'arrêtent.
                if fatal.is_some() { continue }
                let (n, read) = match message {
                    Message::Reading(n) => { observe(Event::Reading { rel_path: &targets[n].record.rel_path }); continue }
                    Message::Read(n, read) => (n, *read),
                };
                let t = &targets[n];
                match self.file(t, read) {
                    Ok(None) => {
                        cancelled.store(true, Ordering::Relaxed);
                        observe(Event::Abandoned { rel_path: &t.record.rel_path });
                    }
                    Ok(Some(outcome)) => {
                        let c = &mut sum.counters;
                        c.done += 1;
                        match &outcome {
                            Outcome::Extracted { pages, queued } => { c.extracted += 1; c.pages += pages; c.queued += queued; }
                            Outcome::Skipped(_) => c.skipped += 1,
                            Outcome::Failed(_) => c.failed += 1,
                        }
                        observe(Event::Document { id: t.id, rel_path: &t.record.rel_path, outcome: &outcome, counters: c });
                    }
                    Err(e) => { abort.store(true, Ordering::Relaxed); fatal = Some(e); }
                }
            }
        });
        if let Some(e) = fatal { return Err(e) }
        sum.counters.left = left.into_inner();
        sum.cancelled = cancelled.into_inner();
        Ok(())
    }

    fn read(&self, t: &Target, stop: &(dyn Fn() -> bool + Sync)) -> Result<Extraction> {
        let ext = t.record.ext.as_str();
        if !self.extensions.contains(ext) { return Err(FouineError::Unsupported { ext: ext.into() }) }
        // Le parcours les a déjà écartés ; ceci vaut pour un index écrit par une autre version.
        let path = relpath::resolve(&t.mount, &t.record.rel_path);
        let read = allowed(&path).and_then(|()| self.readers.extract(&path, ext, stop));
        // Un câble débranché ferait échouer chaque document du volume, un par un.
        if matches!(read, Err(FouineError::Extraction(_))) && volumes::mount_point(&t.record.vol_uuid).is_none() {
            return Err(FouineError::VolumeNotMounted { uuid: t.record.vol_uuid.clone() });
        }
        read
    }

    /// Range une lecture. `None` : arrêtée en route, le document reste à faire.
    fn file(&self, t: &Target, read: Result<Extraction>) -> Result<Option<Outcome>> {
        let refused = match read {
            Ok(e) => match self.store.store_extraction(t.id, &e, ocr_priority(&t.record.ext, e.page_count, t.pinned)) {
                Ok(()) => return Ok(Some(Outcome::Extracted { pages: e.pages.len(), queued: e.ocr_candidates.len() })),
                Err(e) => e,
            },
            Err(e) => e,
        };
        if refused == FouineError::Cancelled { return Ok(None) }
        if refused.is_fatal() { return Err(refused) }
        let why = reason(&refused);
        let skipped = matches!(refused, FouineError::Skipped(_) | FouineError::Unsupported { .. } | FouineError::FileTooLarge { .. });
        self.store.set_doc_state(t.id, if skipped { DocState::Skipped } else { DocState::Failed }, Some(&why))?;
        Ok(Some(if skipped { Outcome::Skipped(why) } else { Outcome::Failed(why) }))
    }
}

/// La phrase de `docs.err`, au mot près celle du Swift : un refus garde son motif, un échec dit
/// sa famille.
pub fn reason(e: &FouineError) -> String {
    match e {
        FouineError::Extraction(m) => format!("extraction: {m}"),
        FouineError::Ocr(m) => format!("OCR: {m}"),
        FouineError::Unsupported { .. } => "unsupported format".into(),
        FouineError::FileTooLarge { bytes } => format!("file too large ({bytes} B)"),
        e => e.to_string(),
    }
}

const SECRET: &str = "private key or password file: never read";

/// Le dernier contrôle avant d'ouvrir un fichier.
fn allowed(path: &Path) -> Result<()> {
    if exclusions::is_secret_path(path, false) { return Err(FouineError::Skipped(SECRET.into())) }
    match head(path) {
        Ok(h) if exclusions::starts_like_private_key(&h) => Err(FouineError::Skipped(SECRET.into())),
        Ok(_) => Ok(()),
        Err(e) => Err(FouineError::Extraction(format!("cannot read the file: {e}"))),
    }
}

/// Le début d'un fichier ordinaire. Un lien posé là depuis le parcours ne se suit pas, un tube
/// nommé bloquerait.
fn head(path: &Path) -> std::io::Result<Vec<u8>> {
    let kind = path.symlink_metadata()?.file_type();
    if kind.is_dir() { return Ok(vec![]) }
    if !kind.is_file() { return Err(std::io::Error::other("not a regular file")) }
    let mut out = vec![];
    std::fs::File::open(path)?.take(256).read_to_end(&mut out)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn un_volume_debranche_arrete_le_lot_sans_rien_marquer() {
        let d = tempfile::tempdir().unwrap();
        let store = Store::open(&d.path().join("base.db")).unwrap();
        let targets: Vec<_> = (0..20).map(|n| {
            let record = DocRecord { vol_uuid: "PARTI".into(), rel_path: format!("a{n}.txt"), ext: "txt".into(), top_folder: "L".into(),
                size: n, mtime: 1.0, n_pages: 0, state: DocState::Discovered, ocr_state: fouine_core::OcrState::NotNeeded, lang: None,
                err: None, inode: 0, doc_date: None };
            Target { id: store.upsert_doc(&record).unwrap(), record, mount: d.path().join("parti"), pinned: false }
        }).collect();
        let readers = WorkerPool::new(&std::env::current_exe().unwrap(), 1, Default::default()).unwrap();
        let pass = Pass { store: &store, extensions: &BTreeSet::from(["txt"]), readers: &readers, stop: &|| false };
        let options = Options { crawl: false, extract: true, only: None, jobs: 4, deadline: None, consolidate: true,
                                pinned_roots: BTreeSet::new(), role: LockRole::Cli };
        let mut told = 0;
        let end = pass.read_all(&targets, &options, &mut Summary::default(), &mut |e| told += matches!(e, Event::Document { .. }) as usize);
        assert_eq!((end, told), (Err(FouineError::VolumeNotMounted { uuid: "PARTI".into() }), 0));
        assert!(targets.iter().all(|t| store.doc_row(t.id).unwrap().unwrap().record.state == DocState::Discovered));
    }

    #[test]
    fn priorites_de_reconnaissance() {
        assert_eq!([ocr_priority("pdf", 20, false), ocr_priority("pdf", 100, false), ocr_priority("cbz", 5, false),
                    ocr_priority("mp3", 2, false), ocr_priority("cbz", 5, true)], [1, 2, 3, 4, 0]);
        // Épinglé l'emporte sur tout le reste ; plus court, plus urgent ; l'extension seule compte, pas sa casse d'origine.
        assert!([("pdf", 5_000), ("mp3", 1), ("cbr", 1), ("cb7", 1)].iter().all(|(e, p)| ocr_priority(e, *p, true) == 0));
        assert!(ocr_priority("pdf", 99, false) < ocr_priority("pdf", 100, false));
        assert!(ocr_priority("pdf", 99_999, false) < ocr_priority("cbz", 1, false) && ocr_priority("cbz", 1, false) < ocr_priority("m4a", 1, false));
    }
}
