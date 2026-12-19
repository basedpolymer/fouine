//! `fouine crawl`, `fouine extract`, `fouine index` : la passe, racontée ligne à ligne.
use crate::signe::{self, Signe};
use crate::{daemon, expand, open_writer, out, roots, say, usage};
use clap::Args;
use fouine_core::settings::{self, Kind};
use fouine_core::{CrawlSummary, FouineError, LockRole, RootRecord, Result, Store, paths};
use fouine_daemon::Request;
use fouine_extract::WorkerPool;
use fouine_index::{Event, Options, Pass, Reading};
use std::io::{IsTerminal, Write};
use std::path::Path;
use std::process::exit;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

#[derive(Args)]
pub struct CrawlArgs {
    /// One folder, by identifier or label (default: all of them)
    #[arg(long)] root: Option<String>,
    /// Same walk as --delta: deletions are always detected
    #[arg(long, conflicts_with = "delta")] full: bool,
    /// Only write what changed (default)
    #[arg(long)] delta: bool,
}

#[derive(Args)]
pub struct Limits {
    /// Documents read at the same time (default: the `extract.jobs` setting)
    #[arg(long)] jobs: Option<usize>,
    /// Stop cleanly after M minutes (exit 4; run again to resume)
    #[arg(long)] budget_minutes: Option<u64>,
}

#[derive(Args)]
pub struct ExtractArgs {
    #[command(flatten)] limits: Limits,
    /// A single document, by absolute path or by path relative to its volume; also retries a failed one
    #[arg(long)] only: Option<String>,
}

#[derive(Args)]
pub struct IndexArgs {
    #[command(flatten)] limits: Limits,
    /// Then read the scans and listen to the recordings, like `fouine ocr`
    #[arg(long)] with_ocr: bool,
}

pub fn crawl(a: CrawlArgs) -> Result<()> {
    let _ = (a.full, a.delta);
    let store = open_writer()?;
    let roots = match &a.root { Some(s) => vec![roots::find(&store, s)?], None => enabled(&store)? };
    pass(&store, &roots, &Limits { jobs: None, budget_minutes: None }, |o| o.extract = false)
}

pub fn index(a: IndexArgs) -> Result<()> {
    let store = open_writer()?;
    let roots = enabled(&store)?;
    pass(&store, &roots, &a.limits, |_| {})?;
    if a.with_ocr { crate::ocr::run(&store, None, a.limits.budget_minutes, None, None)?; }
    Ok(())
}

pub fn extract(a: ExtractArgs) -> Result<()> {
    let store = open_writer()?;
    let only = a.only.as_deref().map(|p| document(&store, p)).transpose()?;
    let roots: Vec<_> = store.roots()?.into_iter().filter(|r| r.enabled).collect();
    pass(&store, &roots, &a.limits, |o| { o.crawl = false; o.only = only; })
}

/// Sans aucune racine, « rien à extraire » se lirait comme un corpus vide.
fn enabled(store: &Store) -> Result<Vec<RootRecord>> {
    let all = store.roots()?;
    if all.is_empty() {
        signe::error("no root registered — add a folder to index with `fouine root add <folder>`");
        eprintln!("        database: {}", paths::database().display());
        exit(5);
    }
    Ok(all.into_iter().filter(|r| r.enabled).collect())
}

/// Une faute de frappe répondrait « rien à extraire », comme un corpus à jour.
pub fn document(store: &Store, asked: &str) -> Result<i64> {
    let path = expand(asked);
    if let Some(id) = store.doc_id_for_path(&path)? { return Ok(id) }
    let relative = path.to_string_lossy();
    for v in store.volumes()? {
        if let Some(id) = store.doc_id(&v.uuid, relative.trim_start_matches('/'))? { return Ok(id) }
    }
    usage(format!("no indexed document matches {asked} — `fouine crawl` discovers new files, `fouine why <path>` says why one is left out"))
}

pub fn reading(store: &Store) -> Reading {
    let r = Reading::load(store, &settings::EXTRACT_JOBS);
    for w in &r.warnings { out::warn(w); }
    r
}

/// `--jobs` ramené aux bornes du réglage, et dit.
pub fn jobs(asked: usize, setting: &settings::Spec) -> usize {
    let Kind::Int { min, max } = setting.kind else { unreachable!() };
    let kept = asked.clamp(min as usize, max as usize);
    if kept != asked { say!("--jobs {asked} is outside {min}–{max}: {kept} used"); }
    kept
}

fn pass(store: &Store, roots: &[RootRecord], limits: &Limits, adjust: impl FnOnce(&mut Options)) -> Result<()> {
    let deadline = limits.budget_minutes.map(|m| Instant::now() + Duration::from_secs(m.saturating_mul(60).min(1 << 32)));
    if roots.is_empty() { say!("no active root"); return Ok(()) }
    let reading = reading(store);
    let mut options = Options { crawl: true, extract: true, only: None, jobs: limits.jobs.map_or(reading.jobs, |n| jobs(n, &settings::EXTRACT_JOBS)), deadline, consolidate: true,
                                pinned_roots: reading.pinned, role: LockRole::Cli };
    adjust(&mut options);
    if let Some(end) = delegate(store, roots, limits, &options) { return end }

    let readers = WorkerPool::new(&this_program()?, options.jobs, reading.options)?;
    let stopped = stop_on_signal();
    let stop = || stopped.load(Ordering::Relaxed);
    let mut progress = Progress::new();
    let end = Pass { store, extensions: &reading.extensions, readers: &readers, stop: &stop }.run(roots, &options, &mut |e| {
        progress.clear();
        match e {
            Event::Crawled { root, summary: s } => say!("{}", crawled(&root.label, &s)),
            Event::RootFailed { root, error } => signe::error(&format!("[{}] left as it was: {error}", root.label)),
            Event::Warning(w) => out::warn(w),
            Event::ExtractionStarts { total: 0 } => say!("{}", up_to_date()),
            Event::Document { counters, .. } => progress.show(counters.done, counters.total, || format!("{}/{} documents · {} pages", counters.done, counters.total, counters.pages)),
            Event::Consolidating => progress.note("optimizing the index…"),
            Event::Note(n) => say!("{n}"),
            _ => {}
        }
    });
    progress.clear();
    let sum = end?;
    let c = sum.counters;
    if c.total > 0 {
        say!("{}", Signe::Fini.line(out::ink(), &format!("extracted {} · pages {} · queued for OCR {} · skipped {} · failed {}", c.extracted, c.pages, c.queued, c.skipped, c.failed)));
    }
    if sum.cancelled {
        signe::error(&format!("stopped — {} document(s) left, run again to resume", c.total - c.done));
        exit(130);
    }
    // Les autres racines sont à jour ; le code dit que celle-ci ne l'est pas.
    if let Some((_, e)) = sum.root_failures.first() { exit(e.exit_code()) }
    if c.left > 0 { return Err(FouineError::BudgetExhausted { remaining: c.left }) }
    Ok(())
}

/// Quand fouined tourne, lui seul écrit : il fait la passe, la commande la raconte.
fn delegate(store: &Store, roots: &[RootRecord], limits: &Limits, o: &Options) -> Option<Result<()>> {
    // Toutes : le démon revoit aussi les noms de la machine.
    let all = enabled(store).is_ok_and(|all| all.len() == roots.len());
    let roots = if all { vec![] } else { roots.iter().map(|r| r.id).collect() };
    let request = Request::Index { roots, crawl: o.crawl, extract: o.extract, only: o.only };
    let mut progress = Progress::new();
    let mut told = false;
    let r = daemon::pass(&request, |s| {
        if !std::mem::replace(&mut told, true) && (limits.jobs.is_some() || limits.budget_minutes.is_some()) {
            out::warn("fouined does this pass, with its own settings: --jobs and --budget-minutes are ignored");
        }
        progress.show(s.done, s.total, || format!("{}/{} documents", s.done, s.total));
    })?;
    progress.clear();
    for root in &r.roots {
        match &root.error {
            Some(e) => signe::error(&format!("[{}] left as it was: {}", root.label, e.message)),
            None => say!("{}", crawled(&root.label, &root.summary())),
        }
    }
    if let Some(e) = r.error { daemon::refused(e) }
    let d = r.documents;
    if d.total == 0 && o.extract { say!("{}", up_to_date()); }
    if d.total > 0 { say!("{}", Signe::Fini.line(out::ink(), &format!("extracted {} · pages {} · queued for OCR {} · skipped {} · failed {}", d.extracted, d.pages, d.queued, d.skipped, d.failed))); }
    if r.stopped {
        signe::error(&format!("stopped — {} document(s) left, run again to resume", d.total - d.done));
        exit(130);
    }
    if let Some(e) = r.roots.iter().find_map(|r| r.error.as_ref()) { exit(e.code) }
    Some(Ok(()))
}

/// Rien de neuf à lire : elle dort.
fn up_to_date() -> String { Signe::Dort.line(out::ink(), "no document to extract — the index is up to date") }

fn crawled(label: &str, s: &CrawlSummary) -> String {
    let moved = if s.moved > 0 { format!(" · moved {}", s.moved) } else { String::new() };
    format!("[{label}] seen {} · added {} · updated {} · removed {} · skipped {}{moved}", s.seen, s.added, s.updated, s.removed, s.skipped)
}

/// L'exécutable, même remplacé par une mise à jour pendant la passe.
pub fn this_program() -> Result<std::path::PathBuf> {
    let same = Path::new("/proc/self/exe");
    if same.is_file() { return Ok(same.into()) }
    std::env::current_exe().map_err(|e| FouineError::Extraction(format!("cannot find the fouine program: {e}")))
}

/// Le premier Ctrl-C arrête proprement, le second tue.
pub fn stop_on_signal() -> Arc<AtomicBool> {
    let flag = Arc::new(AtomicBool::new(false));
    for s in [signal_hook::consts::SIGINT, signal_hook::consts::SIGTERM, signal_hook::consts::SIGHUP] {
        let _ = signal_hook::flag::register_conditional_shutdown(s, 130, flag.clone());
        let _ = signal_hook::flag::register(s, flag.clone());
    }
    flag
}

/// Une ligne qui se réécrit, sur la sortie d'erreur d'un terminal seulement : le signe du travail,
/// la jauge quand le total est connu, puis le texte.
pub struct Progress { live: bool, shown: bool, last: Instant }

impl Progress {
    pub fn new() -> Self { Self { live: std::io::stderr().is_terminal(), shown: false, last: Instant::now() } }
    pub fn note(&mut self, text: &str) { self.write(None, text); }
    /// Dix fois par seconde au plus.
    pub fn show(&mut self, done: usize, total: usize, text: impl FnOnce() -> String) {
        if self.last.elapsed() < Duration::from_millis(100) && self.shown { return }
        self.last = Instant::now();
        self.write(Some((done, total)), &text());
    }
    fn write(&mut self, part: Option<(usize, usize)>, text: &str) {
        if !self.live { return }
        match out::ink_err() {
            Some(ink) => {
                let gauge = part.filter(|p| p.1 > 0).map(|(done, total)| signe::gauge(done, total, ink) + "  ").unwrap_or_default();
                eprint!("\r{}  {gauge}{text}\x1b[K", Signe::Travail.painted(ink));
            }
            None => eprint!("\r{text}\x1b[K"),
        }
        let _ = std::io::stderr().flush();
        self.shown = true;
    }
    pub fn clear(&mut self) { if std::mem::take(&mut self.shown) { eprint!("\r\x1b[K"); } }
}
