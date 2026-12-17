//! `fouine status`, `fouine doctor`.
use crate::roots::{Report, yes};
use crate::search::state_word;
use crate::{open_reader, out, say};
use clap::Args;
use fouine_core::{DOUBTFUL_CONFIDENCE, DocState, DocumentListing, FouineError, LockStatus, Result, Store, volumes::Mounts};
use serde_json::{Value, json};

#[derive(Args)]
pub struct StatusArgs { /// JSON output
    #[arg(long)] json: bool, /// List the documents Fouine could not read, with the reason
    #[arg(long)] unreadable: bool }

const UNREADABLE_LIMIT: usize = 500;
const LOW: u64 = 5_000_000_000;
const TIGHT: u64 = 1_000_000_000;

/// Ce qu'un utilisateur ordinaire peut encore écrire à côté de l'index.
fn free_bytes(store: &Store) -> Option<u64> {
    let s = rustix::fs::statvfs(store.path()).ok()?;
    Some(s.f_bavail * s.f_frsize)
}

fn disk_json(free: Option<u64>) -> Value {
    free.map_or(Value::Null, |f| json!({"free_bytes": f, "level": if f < TIGHT { "tight" } else if f < LOW { "low" } else { "ok" }}))
}

fn disk_sentence(free: Option<u64>, index: u64) -> Option<String> {
    let (f, left, used) = (free?, out::human(free?), out::human(index));
    if f >= LOW { return None }
    Some(if f >= TIGHT { format!("{left} left on the index's disk; the index uses {used}") } else {
        format!("only {left} left on the index's disk and the index uses {used}: Fouine may run out of room. Free up some space, or remove \
                 folders you no longer need (`fouine maintain --vacuum` gives back the space the index no longer uses)")
    })
}

fn lock_json(s: &LockStatus) -> Value {
    let (status, holder) = match s { LockStatus::Free => ("free", None), LockStatus::Held(h) => ("held", Some(h)), LockStatus::Stale(h) => ("stale", Some(h)) };
    let mut out = json!({"status": status, "held": status == "held", "probe": if status == "free" { "free" } else { "held" }});
    if let Some(h) = holder {
        out["role"] = h.role.name().into();
        out["pid"] = h.pid.into();
        out["since"] = h.since.strftime("%Y-%m-%dT%H:%M:%SZ").to_string().into();
    }
    out
}

fn reason(d: &DocumentListing) -> String {
    d.err.clone().filter(|e| !e.is_empty()).unwrap_or_else(|| match d.state {
        DocState::Skipped => "skipped (no extractor for this format)".into(),
        _ => "failed (no reason recorded)".into(),
    })
}

pub fn status(a: StatusArgs) -> Result<()> {
    let store = open_reader()?;
    let s = store.stats()?;
    let reports = Report::all(&store)?;
    let free = free_bytes(&store);
    let per_page = if s.pages_indexed > 0 { s.db_bytes / s.pages_indexed } else { 0 };
    let unread = if a.unreadable { store.unreadable_documents(if a.json { usize::MAX >> 1 } else { UNREADABLE_LIMIT })? } else { vec![] };
    let unread_total = s.docs_failed + s.docs_skipped;
    if a.json {
        let mut out = serde_json::to_value(s).expect("des nombres");
        out["bytes_per_page"] = per_page.into();
        out["disk_space"] = disk_json(free);
        out["db_path"] = store.path().to_string_lossy().into();
        out["write_lock"] = lock_json(&store.lock_status());
        out["roots"] = reports.iter().map(Report::json).collect();
        if a.unreadable {
            out["unreadable"] = unread.iter().map(|d| json!({"doc_id": d.id, "path": d.rel_path, "ext": d.ext, "reason": reason(d),
                                                             "status": state_word(d.state)})).collect();
            out["unreadable_total"] = unread_total.into();
        }
        out::json(&out);
        return Ok(());
    }
    say!("documents   total {} · extracted {} · failed {} · skipped {} · waiting {}", s.docs_total, s.docs_extracted, s.docs_failed,
         s.docs_skipped, s.docs_discovered);
    say!("pages       indexed {} · native {} · ocr_accurate {} · transcript {}", s.pages_indexed, s.pages_native, s.pages_ocr, s.pages_transcript);
    say!("OCR pages   doubtful {} (0 < conf < {DOUBTFUL_CONFIDENCE}) · no recognised line {}", s.pages_ocr_low_conf, s.pages_ocr_no_lines);
    say!("OCR queue   {} page(s)", s.ocr_queue_len);
    let size = if per_page > 0 { format!(" ({} · {:.1} KiB/page)", out::human(s.db_bytes as u64), per_page as f64 / 1024.0) } else { String::new() };
    say!("database    {} bytes{size} — {}", s.db_bytes, store.path().display());
    if let Some(d) = disk_sentence(free, s.db_bytes as u64) { say!("disk        {d}"); }
    say!("roots:");
    for r in &reports {
        say!("  [{}] {}  {}", r.root.id, r.root.label, r.shown());
        say!("        enabled={} mounted={} readable={}{}", yes(r.root.enabled), yes(r.mounted), yes(r.reason.is_none()), r.why());
    }
    if a.unreadable {
        say!("documents not read ({unread_total}):");
        if unread.is_empty() { say!("  none"); }
        let mounts = Mounts::now();
        for d in &unread {
            let path = out::plain(&d.rel_path);
            let path = mounts.absolute(&d.vol_uuid, &d.rel_path).map_or(path.clone(), |p| out::link(&p, &path));
            say!("  {path} · {} · {}", d.ext, out::plain(&reason(d)));
        }
        let more = unread_total - unread.len() as i64;
        if more > 0 { say!("  … and {more} more (`fouine status --unreadable --json` lists them all)"); }
    }
    Ok(())
}

#[derive(Args)]
pub struct DoctorArgs { /// JSON output
    #[arg(long)] json: bool }

pub fn doctor(a: DoctorArgs) -> Result<()> {
    let store = open_reader()?;
    let s = store.stats()?;
    let reports = Report::all(&store)?;
    let (free, lock) = (free_bytes(&store), store.lock_status());
    let disk = disk_sentence(free, s.db_bytes as u64);
    let pdfium = fouine_extract::check_pdfium();
    // Une racine désactivée n'est pas une panne à réparer.
    let failing = reports.iter().find(|r| r.root.enabled && r.reason.is_some());
    if a.json {
        let mut out = json!({"ok": failing.is_none() && pdfium.is_ok(), "db_path": store.path().to_string_lossy(), "db_bytes": s.db_bytes,
            "ocr_queue_len": s.ocr_queue_len, "write_lock": lock_json(&lock), "disk_space": disk_json(free),
            "pdfium": pdfium.as_ref().map_or_else(|e| e.to_string(), |_| "available".into()),
            "roots": reports.iter().map(Report::json).collect::<Vec<_>>()});
        if let Some(d) = disk { out["disk_space_guidance"] = d.into(); }
        out::json(&out);
    } else {
        say!("database       : {} ({} bytes)", store.path().display(), s.db_bytes);
        if let Some(d) = disk { say!("disk space     : {d}"); }
        say!("write lock     : {}", match &lock {
            LockStatus::Free => "free".into(),
            LockStatus::Held(h) => format!("held by {} pid {} since {}", h.role.name(), h.pid, h.since),
            LockStatus::Stale(h) => format!("stale (held by {} pid {} since {})", h.role.name(), h.pid, h.since),
        });
        say!("OCR queue      : {} page(s)", s.ocr_queue_len);
        say!("PDF reader     : {}", pdfium.as_ref().map_or_else(|e| format!("MISSING — {e}"), |_| "available".into()));
        if reports.is_empty() { say!("no root registered"); }
        for r in &reports {
            say!("\nroot [{}] {}\n  path    {}\n  volume  {} — {}", r.root.id, r.root.label, r.shown(), r.root.vol_uuid,
                 if r.mounted { "mounted" } else { "NOT MOUNTED" });
            say!("  effective read of a file: {}", r.reason.as_ref().map_or("OK".into(), |w| format!("FAILED — {w}")));
        }
    }
    match failing {
        Some(r) => Err(FouineError::RootUnreadable { path: r.path.to_string_lossy().into(), reason: r.reason.clone().unwrap_or_default() }),
        None => Ok(()),
    }
}
