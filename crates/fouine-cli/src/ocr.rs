//! `fouine ocr` : lire les scans, écouter les enregistrements, et les échanges avec un autre moteur.
use crate::index::{Progress, reading, document, jobs, stop_on_signal};
use fouine_core::paths::this_program;
use crate::signe::Signe;
use crate::{expand, open_reader, open_writer, out, roots, say};
use clap::{Args, Subcommand};
use fouine_core::{FouineError, LockRole, OcrEngineId, OcrFilter, OcrLine, OcrPage, OcrPopulation, Result, Settings, Store, paths, schema,
    settings, volumes::Mounts};
use fouine_engine::assemble;
use fouine_extract::WorkerPool;
use fouine_index::{Recognition, RecognitionEvent, RecognitionOptions};
use serde::Deserialize;
use serde_json::json;
use std::fs;
use std::process::exit;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

#[derive(Args)]
#[command(args_conflicts_with_subcommands = true)]
pub struct OcrArgs {
    #[command(subcommand)] command: Option<OcrCommand>,
    /// Pages prepared at the same time (default: the `ocr.jobs` setting)
    #[arg(long)] jobs: Option<usize>,
    /// Stop cleanly after M minutes (exit 4; run again to resume)
    #[arg(long)] budget_minutes: Option<u64>,
    /// Start with one folder, by identifier or label
    #[arg(long)] prio_folder: Option<String>,
    /// A single document, by absolute path or by path relative to its volume; also retries the
    /// pages given up earlier
    #[arg(long)] only: Option<String>,
}

#[derive(Subcommand)]
enum OcrCommand {
    /// Write the pages to recognise as JSONL, for another engine
    Export(ExportArgs),
    /// Read the JSONL of another engine, under the same confidence rules
    Import { file: String },
    /// Put scanned pages already read back in the queue
    Requeue(RequeueArgs),
}

#[derive(Args)]
struct ExportArgs { /// File to write
    #[arg(long)] out: String, /// The pages waiting in the queue
    #[arg(long)] pending: bool, /// The scanned pages where no line was recognised, rather than the doubtful ones
    #[arg(long, conflicts_with = "pending")] no_lines: bool, /// Maximum number of pages
    #[arg(long, default_value_t = 100_000, value_parser = clap::value_parser!(u32).range(1..))] limit: u32, /// Also draw the pages as PNG files in this folder
    #[arg(long)] render_png: Option<String> }

#[derive(Args)]
struct RequeueArgs { /// Pages of low confidence (default)
    #[arg(long, conflicts_with = "no_lines")] doubtful: bool, /// Pages where no line was recognised
    #[arg(long)] no_lines: bool, /// Maximum number of pages
    #[arg(long, default_value_t = 100_000, value_parser = clap::value_parser!(u32).range(1..))] limit: u32, /// JSON output
    #[arg(long)] json: bool }

pub fn ocr(a: OcrArgs) -> Result<()> {
    match a.command {
        Some(OcrCommand::Export(e)) => export(e),
        Some(OcrCommand::Import { file }) => import(&file),
        Some(OcrCommand::Requeue(r)) => requeue(&r),
        None => {
            // Sans index il n'y a pas de file : ne pas en créer un pour le dire.
            drop(open_reader()?);
            let store = Store::open(&paths::database())?;
            store.on_lock_log(out::warn);
            let only = a.only.as_deref().map(|p| document(&store, p)).transpose()?;
            if let Some(n) = only.map(|id| store.retry_given_up(id)).transpose()?.filter(|n| *n > 0) { say!("{n} page(s) given up earlier, tried again"); }
            let first = a.prio_folder.as_deref().map(|f| roots::find(&store, f)).transpose()?.map(|r| r.label);
            run(&store, a.jobs, a.budget_minutes, first, only)
        }
    }
}

pub fn run(store: &Store, asked: Option<usize>, budget_minutes: Option<u64>, first: Option<String>, only: Option<i64>) -> Result<()> {
    let (s, reading) = (Settings::load(Some(store)), reading(store));
    let options = RecognitionOptions {
        only, first, jobs: asked.map_or(s.int(&settings::OCR_JOBS) as usize, |n| jobs(n, &settings::OCR_JOBS)),
        // Les cœurs, pas les fils : deux calculs sur un même cœur se gênent.
        threads: std::thread::available_parallelism().map_or(4, |n| n.get().div_ceil(2)),
        deadline: budget_minutes.map(|m| Instant::now() + Duration::from_secs(m.saturating_mul(60).min(1 << 32))),
        languages: s.list(&settings::OCR_LANGUAGES), transcribe: s.transcribes(), role: LockRole::Cli,
    };
    let readers = WorkerPool::new(&this_program(), options.jobs, reading.options)?;
    let stopped = stop_on_signal();
    let stop = || stopped.load(Ordering::Relaxed);
    let (mut progress, total) = (Progress::new(), store.ocr_queue_length()?);
    let end = Recognition { store, readers: &readers, stop: &stop }.run(&options, &mut |e| match e {
        RecognitionEvent::Ready { what, device } => { progress.clear(); say!("{what} on the {device}"); }
        RecognitionEvent::Warning(w) => { progress.clear(); out::warn(w); }
        RecognitionEvent::Thermal(t) => { progress.clear(); say!("{t}"); }
        RecognitionEvent::Waiting(w) => { progress.clear(); out::warn(w); }
        RecognitionEvent::Done { counters: c, .. } => progress.show(c.pages + c.recordings, total as usize, || format!("{} of {total} page(s)", c.pages + c.recordings)),
        RecognitionEvent::Failed { page, why, .. } => {
            progress.clear();
            out::warn(&format!("page {} of {}: {}", page.page, out::plain(&page.rel_path), out::plain(why)));
        }
    });
    progress.clear();
    let sum = end?;
    let c = sum.counters;
    if c.pages > 0 {
        say!("{} page(s) read in {:.0} s ({:.2} s each)", c.pages, c.reading.as_secs_f64(), c.reading.as_secs_f64() / c.pages as f64);
    }
    if c.recordings > 0 {
        say!("{:.0} min of recordings written down in {:.0} s ({:.0} times faster than real time)", c.sound / 60.0, c.listening.as_secs_f64(),
             c.sound / c.listening.as_secs_f64().max(0.001));
    }
    if c.pages + c.recordings + c.failed > 0 {
        say!("{}", Signe::Fini.line(out::ink(), &format!("{} characters · {} failure(s) · {} page(s) left", c.characters, c.failed, sum.left)));
    }
    if sum.paused >= Duration::from_secs(1) { say!("thermal pause: {:.0} s", sum.paused.as_secs_f64()); }
    if sum.cancelled {
        crate::signe::error(&format!("stopped — {} page(s) left, run again to resume", sum.left));
        exit(130);
    }
    let nothing = c.pages + c.recordings == 0;
    // Dans un terminal seulement : fouined et l'application rappellent la passe en boucle, sans rien lire.
    if nothing && sum.left == 0 && sum.blocked.is_empty() && sum.absent_volumes.is_empty() && let Some(ink) = out::ink() {
        say!("{}", Signe::Dort.line(Some(ink), "nothing is waiting to be read"));
    }
    // Une partie de la file seulement était empêchée : le dire, sans faire échouer le reste.
    let mut why: Vec<_> = sum.blocked;
    why.extend(sum.absent_volumes.into_iter().map(|uuid| FouineError::VolumeNotMounted { uuid }));
    if nothing && !why.is_empty() {
        for e in &why[1..] { out::warn(&e.to_string()); }
        return Err(why.swap_remove(0))
    }
    for e in &why { out::warn(&format!("{e} — its pages stay in the queue")); }
    if sum.out_of_time && sum.left > 0 { return Err(FouineError::BudgetExhausted { remaining: sum.left }) }
    Ok(())
}

fn requeue(a: &RequeueArgs) -> Result<()> {
    let _ = a.doubtful;
    let r = open_writer()?.requeue_ocr(if a.no_lines { OcrPopulation::NoLines } else { OcrPopulation::Doubtful }, None, a.limit as usize)?;
    if a.json {
        out::json(&json!({"population": if a.no_lines { "no_lines" } else { "doubtful" }, "requeued": r.requeued, "already_queued": r.already_queued,
                          "total_candidates": r.total_candidates, "limit": a.limit}));
        return Ok(())
    }
    say!("{} page(s) requeued for OCR ({} already queued, ignored) [population: {}]", r.requeued, r.already_queued, if a.no_lines { "no-lines" } else { "doubtful" });
    Ok(())
}

fn export(a: ExportArgs) -> Result<()> {
    let store = open_reader()?;
    let media = fouine_extract::MEDIA_EXTENSIONS.iter().map(|e| (*e).to_owned()).collect();
    let pages = if a.pending { store.pending_ocr_pages(&OcrFilter { not_ext: media, ..Default::default() }, a.limit as usize)? } else {
        store.ocr_pages_to_revisit(if a.no_lines { OcrPopulation::NoLines } else { OcrPopulation::Doubtful }, None, a.limit as usize)?
    };
    let mut lines = String::new();
    for p in &pages {
        // Clés dans l'ordre alphabétique : un script peut comparer deux exports.
        let mut o = serde_json::Map::new();
        if let (false, Some(c)) = (a.pending, p.conf) { o.insert("conf".into(), c.into()); }
        o.insert("doc_id".into(), p.doc_id.into());
        o.insert("page".into(), p.page.into());
        if a.pending { o.insert("prio".into(), p.priority.into()); }
        o.insert("rel_path".into(), p.rel_path.clone().into());
        o.insert("vol_uuid".into(), p.vol_uuid.clone().into());
        lines += &format!("{}\n", serde_json::Value::Object(o));
    }
    let cannot = |path: &std::path::Path, e: std::io::Error| FouineError::Ocr(format!("cannot write {}: {e}", path.display()));
    let target = expand(&a.out);
    fs::write(&target, lines).map_err(|e| cannot(&target, e))?;
    say!("{} page(s) exported to {} ({})", pages.len(), target.display(),
         if a.pending { "OCR queue" } else if a.no_lines { "pages with no recognised line" } else { "doubtful pages" });
    let Some(dir) = a.render_png.as_deref().map(expand) else { return Ok(()) };
    fs::create_dir_all(&dir).map_err(|e| cannot(&dir, e))?;
    let (readers, mounts) = (WorkerPool::new(&this_program(), 1, reading(&store).options)?, Mounts::now());
    let (stopped, mut written) = (stop_on_signal(), 0);
    let stop = || stopped.load(Ordering::Relaxed);
    for p in &pages {
        let path = mounts.absolute(&p.vol_uuid, &p.rel_path).ok_or_else(|| FouineError::VolumeNotMounted { uuid: p.vol_uuid.clone() });
        match path.and_then(|path| readers.render(&path, &p.ext, p.page, &stop)).and_then(|image| image.png()) {
            Ok(png) => {
                let file = dir.join(format!("{}_{}.png", p.doc_id, p.page));
                fs::write(&file, png).map_err(|e| cannot(&file, e))?;
                written += 1;
            }
            Err(FouineError::Cancelled) => exit(130),
            Err(e) => out::warn(&format!("page {} of document {} was not drawn: {e}", p.page, p.doc_id)),
        }
    }
    say!("{written} PNG render(s) in {}", dir.display());
    Ok(())
}

#[derive(Deserialize)]
struct Foreign { rel_path: String, vol_uuid: String, page: u32, engine: Option<String>, engine_rev: Option<String>,
                 #[serde(default)] lines: Vec<serde_json::Value>, text: Option<String> }
#[derive(Deserialize)]
struct ForeignLine { t: String, x: f64, y: f64, w: f64, h: f64, #[serde(default)] c: f64 }

fn import(file: &str) -> Result<()> {
    let path = expand(file);
    let content = fs::read_to_string(&path).map_err(|e| FouineError::Usage(format!("cannot read {}: {e}", path.display())))?;
    drop(open_reader()?);
    let store = open_writer()?;
    let (mut imported, mut invalid, mut unknown) = (0, 0, 0);
    for line in content.lines().map(str::trim).filter(|l| !l.is_empty()) {
        // Le numéro vient d'un fichier : hors bornes, il écrirait dans le document suivant.
        let Some(f) = serde_json::from_str::<Foreign>(line).ok().filter(|f| (1..=schema::MAX_PAGE).contains(&f.page)) else { invalid += 1; continue };
        let Some(id) = store.doc_id(&f.vol_uuid, &f.rel_path)? else { unknown += 1; continue };
        let lines: Vec<OcrLine> = f.lines.into_iter().filter_map(|l| match serde_json::from_value::<ForeignLine>(l) {
            Ok(l) => Some(OcrLine { text: l.t, x: l.x, y: l.y, w: l.w, h: l.h, confidence: l.c, words: vec![] }),
            Err(_) => { invalid += 1; None }
        }).collect();
        let bare = lines.is_empty();
        let mut page: OcrPage = assemble(lines);
        if bare { page.text = f.text.unwrap_or_default(); }
        page.engine = OcrEngineId::External;
        page.engine_rev = format!("{}-{}", f.engine.as_deref().unwrap_or("external"), f.engine_rev.as_deref().unwrap_or("?"));
        store.complete_ocr(id, f.page, &page)?;
        imported += 1;
    }
    say!("{imported} page(s) imported");
    if unknown > 0 { out::warn(&format!("{unknown} line(s) ignored: unknown document (no match for vol_uuid + rel_path)")); }
    if invalid > 0 { out::warn(&format!("{invalid} invalid line(s) ignored")); }
    Ok(())
}
