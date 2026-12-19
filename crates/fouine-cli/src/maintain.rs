//! `fouine backup`, `fouine maintain`.
use crate::{expand, open_reader, open_writer, out, say};
use clap::Args;
use fouine_core::{MaintainOptions, Result};

#[derive(Args)]
pub struct BackupArgs { /// File to create, outside the folder of the index
    destination: String, /// Replace the file if it exists
    #[arg(long)] force: bool, /// JSON output
    #[arg(long)] json: bool }

pub fn backup(a: BackupArgs) -> Result<()> {
    let r = open_reader()?.backup(&expand(&a.destination), a.force)?;
    if a.json { out::json(&serde_json::to_value(&r).expect("un rapport")); return Ok(()) }
    say!("backup completed successfully:\n  destination   : {}\n  size          : {} bytes ({:.2} MB)\n  duration      : {:.1} ms\n  \
          quick_check   : {}\n  fts_integrity : {}", r.destination.display(), r.bytes, r.bytes as f64 / f64::from(1 << 20), r.elapsed_ms,
         r.quick_check, r.fts_integrity);
    if let Some(n) = &r.notebook { say!("  notebook      : {}", n.display()); }
    Ok(())
}

#[derive(Args)]
pub struct MaintainArgs {
    /// Give back to the disk the space the index no longer uses
    #[arg(long)] vacuum: bool,
    /// With --vacuum: even if there is nothing to give back
    #[arg(long)] force: bool,
    /// Rebuild the table of document names, clear groundless recognition failures
    #[arg(long)] repair: bool,
    /// Detect the language of the documents that have none
    #[arg(long)] detect_languages: bool,
    /// Detect the language of every document again
    #[arg(long)] redetect_languages: bool,
    /// JSON output
    #[arg(long)] json: bool,
}

/// Ce que la détection regarde d'un document.
const SAMPLE_CHARS: usize = 4_000;

pub fn maintain(a: MaintainArgs) -> Result<()> {
    let store = open_writer()?;
    let languages = if a.detect_languages || a.redetect_languages {
        if a.redetect_languages { store.reset_all_languages()?; }
        let r = store.backfill_languages(usize::MAX, SAMPLE_CHARS, |pages| Some(fouine_extract::detect_language(pages)))?;
        if !a.json {
            if a.redetect_languages {
                say!("language detection: {} document(s) read, {} with a language, {} undetermined, {} ms", r.scanned, r.determined,
                     r.scanned - r.determined, r.elapsed_ms);
            } else {
                say!("language detection: {} document(s) read, {} left", r.scanned, r.remaining);
            }
            if r.scanned > 0 { say!("  languages                 : {}", r.distribution()); }
        }
        Some(r)
    } else { None };
    let r = store.maintain(MaintainOptions { vacuum: a.vacuum, force: a.force, repair: a.repair }, |m| if !a.json { say!("{m}") })?;
    if a.json {
        let mut out = serde_json::to_value(&r).expect("un rapport");
        if let Some(l) = languages { out["language_backfill"] = serde_json::to_value(l).expect("un rapport"); }
        out::json(&out);
        return Ok(());
    }
    say!("{}", crate::signe::Signe::Fini.line(out::ink(), &format!("maintenance completed in {:.1} ms:", r.elapsed_ms)));
    for s in &r.steps { say!("  - {:26} : {:.1} ms", s.name, s.elapsed_ms); }
    if r.vacuum_executed {
        say!("  reclaimed                 : {} bytes ({:.2} MB)", r.bytes_reclaimed, r.bytes_reclaimed as f64 / f64::from(1 << 20));
        say!("  freelist pages            : {} -> {}", r.freelist_before, r.freelist_after);
    }
    if let Some(n) = r.ocr_failures_cleared { say!("  OCR failure marks cleared : {n}"); }
    say!("  database size             : {} -> {} bytes", r.bytes_before, r.bytes_after);
    Ok(())
}
