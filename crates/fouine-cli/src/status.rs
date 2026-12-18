//! `fouine status`, `fouine doctor`.
use crate::roots::{Report, yes};
use crate::search::state_word;
use crate::{config, daemon, names, open_reader, open_writer, out, say};
use clap::Args;
use fouine_engine::models;
use fouine_core::{AgentPhase, AgentStatus, DOUBTFUL_CONFIDENCE, DocState, DocumentListing, FouineError, LockStatus, Result, Settings, Store, disk, settings,
    volumes::Mounts};
use fouine_daemon::protocol::Phase;
use serde_json::{Value, json};

#[derive(Args)]
pub struct StatusArgs { /// JSON output
    #[arg(long)] json: bool, /// List the documents Fouine could not read, with the reason
    #[arg(long)] unreadable: bool }

const UNREADABLE_LIMIT: usize = 500;
fn disk_json(free: Option<u64>) -> Value { free.map_or(Value::Null, |f| json!({"free_bytes": f, "level": disk::level(f)})) }

fn agent_json(a: Option<&AgentStatus>) -> Value {
    let Some(a) = a else { return json!({"known": false, "report_published": false}) };
    let mut out = json!({"known": true, "report_published": true, "phase": a.phase.name(), "detail": a.detail, "detail_text": a.detail_text(),
                         "done": a.done, "total": a.total, "pid": a.pid, "stale": a.is_stale()});
    if let Some(age) = a.age() { out["age_seconds"] = (age as i64).into(); }
    out
}

fn agent_line(a: Option<&AgentStatus>) -> String {
    let Some(a) = a else { return "no report published yet".into() };
    let mut parts = vec![a.phase.english().to_owned()];
    if !a.detail.is_empty() { parts.push(out::plain(&a.detail_text())); }
    if a.total > 0 { parts.push(format!("{}/{}", a.done, a.total)); }
    if let Some(age) = a.age() { parts.push(format!("updated {age:.0} s ago")); }
    parts.push(format!("pid {}", a.pid));
    // Une barre figée depuis deux jours trompe plus qu'elle ne renseigne.
    if a.is_stale() && a.phase != AgentPhase::Stopped { parts.push("STALE STATUS: the process is gone or silent".into()); }
    parts.join(" · ")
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

/// Le démon lui-même s'il répond ; sinon ce qu'il a laissé en base.
fn agent(store: &Store) -> Result<Option<AgentStatus>> {
    let Some(s) = daemon::state() else { return store.agent_status() };
    let phase = match s.phase {
        Phase::Idle => AgentPhase::Idle, Phase::Crawl => AgentPhase::Crawl, Phase::Extract | Phase::Optimize => AgentPhase::Extract, Phase::Ocr => AgentPhase::Ocr,
        Phase::Starting | Phase::Waiting => AgentPhase::Waiting, Phase::Stopped => AgentPhase::Stopped,
    };
    Ok(Some(AgentStatus { done: s.done as i64, total: s.total as i64, pid: s.pid as i32, updated_at: Some(jiff::Timestamp::now()),
                          ..AgentStatus::new(phase, s.detail) }))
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
    let free = disk::free_bytes(store.path());
    let (settings, agent, unknown) = (Settings::load(Some(&store)), agent(&store)?, store.documents_without_language()?);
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
        out["docs_without_language"] = unknown.into();
        out["agent"] = agent_json(agent.as_ref());
        out["names"] = names::state().map_or(Value::Null, |(n, day)| json!({"entries": n, "listed_on": day}));
        out["settings"] = config::table(&settings);
        if a.unreadable {
            out["unreadable"] = unread.iter().map(|d| json!({"doc_id": d.id, "path": d.rel_path, "ext": d.ext, "reason": reason(d),
                                                             "status": state_word(d.state)})).collect();
            out["unreadable_total"] = unread_total.into();
        }
        out::json(&out);
        return Ok(());
    }
    for w in &settings.warnings { out::warn(w); }
    say!("documents   total {} · extracted {} · failed {} · skipped {} · waiting {} · language unknown {unknown}", s.docs_total,
         s.docs_extracted, s.docs_failed, s.docs_skipped, s.docs_discovered);
    say!("pages       indexed {} · native {} · ocr_accurate {} · transcript {}", s.pages_indexed, s.pages_native, s.pages_ocr, s.pages_transcript);
    say!("OCR pages   doubtful {} (0 < conf < {DOUBTFUL_CONFIDENCE}) · no recognised line {}", s.pages_ocr_low_conf, s.pages_ocr_no_lines);
    say!("OCR queue   {} page(s)", s.ocr_queue_len);
    let size = if per_page > 0 { format!(" ({} · {:.1} KiB/page)", disk::human(s.db_bytes as u64), per_page as f64 / 1024.0) } else { String::new() };
    say!("database    {} bytes{size} — {}", s.db_bytes, store.path().display());
    if let Some(d) = free.and_then(|f| disk::warning(f, s.db_bytes as u64)) { say!("disk        {d}"); }
    say!("agent       {}", agent_line(agent.as_ref()));
    say!("names       {}", names::state().map_or("not listed — `fouine names --update`".into(), |(n, day)| format!("{n} · listed on {day}")));
    say!("roots:");
    let pinned = settings.ids(&settings::PINNED_ROOTS);
    for r in &reports {
        say!("  [{}] {}  {}{}", r.root.id, r.root.label, r.shown(), if pinned.contains(&r.root.id) { "  ★ first for OCR" } else { "" });
        say!("        enabled={} mounted={} readable={}{}", yes(r.root.enabled), yes(r.mounted), yes(r.reason.is_none()), r.why());
    }
    say!("effective settings (`fouine config list` for the details):");
    for spec in settings::ALL { say!("  {}", config::line(&settings, spec)); }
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
    #[arg(long)] json: bool, /// Read the whole index again and check it (minutes on a large one)
    #[arg(long)] deep: bool }

/// Rien de tout cela n'empêche de chercher : dit, sans faire échouer le diagnostic.
fn recognizer(name: &str, model: bool) -> &'static str {
    match (fouine_engine::program(name).is_ok(), model) {
        (true, true) => "available",
        (true, false) => "no model installed (see `fouine models`)",
        (false, _) => "missing from this installation",
    }
}

pub fn doctor(a: DoctorArgs) -> Result<()> {
    // Contrôler la recherche plein texte écrit ; mais un diagnostic ne crée pas ce qu'il diagnostique.
    let mut store = open_reader()?;
    if a.deep { store = open_writer()?; }
    let s = store.stats()?;
    let reports = Report::all(&store)?;
    let (free, lock) = (disk::free_bytes(store.path()), store.lock_status());
    let disk = free.and_then(|f| disk::warning(f, s.db_bytes as u64));
    let agent = agent(&store)?;
    let pdfium = fouine_extract::check_pdfium();
    // Une racine désactivée n'est pas une panne à réparer.
    let failing = reports.iter().find(|r| r.root.enabled && r.reason.is_some());
    let deep = if a.deep {
        if !a.json { say!("deep check: reading {} MB twice; other programs cannot write meanwhile", (s.db_bytes >> 20).max(1)); }
        Some(store.deep_check(|step| if !a.json { say!("  {step}…") })?)
    } else { None };
    let sound = deep.as_ref().is_none_or(|d| d.quick_check == "ok" && d.fts_integrity == "ok");
    if a.json {
        let mut out = json!({"ok": failing.is_none() && pdfium.is_ok() && sound, "background_agent": agent_json(agent.as_ref()), "db_path": store.path().to_string_lossy(), "db_bytes": s.db_bytes,
            "ocr_queue_len": s.ocr_queue_len, "write_lock": lock_json(&lock), "disk_space": disk_json(free),
            "pdfium": pdfium.as_ref().map_or_else(|e| e.to_string(), |_| "available".into()),
            "recognition": {"ocr": recognizer("fouine-ocr", models::OCR.installed(&models::dir())), "speech": recognizer("fouine-speech", models::speech(&models::dir(), true).is_some())},
            "roots": reports.iter().map(Report::json).collect::<Vec<_>>()});
        if let Some(d) = disk { out["disk_space_guidance"] = d.into(); }
        if let Some(d) = &deep { out["database"] = serde_json::to_value(d).expect("un rapport"); }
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
        say!("scans          : {}", recognizer("fouine-ocr", models::OCR.installed(&models::dir())));
        say!("speech         : {}", recognizer("fouine-speech", models::speech(&models::dir(), true).is_some()));
        say!("background agent : {}", agent_line(agent.as_ref()));
        if reports.is_empty() { say!("no root registered"); }
        for r in &reports {
            say!("\nroot [{}] {}\n  path    {}\n  volume  {} — {}", r.root.id, r.root.label, r.shown(), r.root.vol_uuid,
                 if r.mounted { "mounted" } else { "NOT MOUNTED" });
            say!("  effective read of a file: {}", r.reason.as_ref().map_or("OK".into(), |w| format!("FAILED — {w}")));
        }
        if let Some(d) = &deep {
            say!("\ndatabase integrity check (--deep):\n  PRAGMA quick_check : {}\n  FTS5 integrity     : {}", d.quick_check, d.fts_integrity);
            for (table, e) in d.fts_details.iter().filter(|x| x.1 != "ok") { say!("      {table}: {e}"); }
            say!("  page count / size  : {} pages ({} bytes/page)", d.page_count, d.page_size);
            say!("  freelist count     : {} pages ({:.1}% fragmentation)", d.freelist_count, d.fragmentation_pct);
            say!("  WAL size           : {} bytes\n  journal mode       : {}", d.wal_bytes, d.journal_mode);
            say!("  document names     : {} row(s) in docs_fts for {} document(s)", d.doc_names.names, d.doc_names.docs);
            if !d.doc_names.consistent { say!("      what to do: `fouine maintain --repair` rebuilds docs_fts from docs"); }
            for x in &d.steps { say!("  step {:14}: {} ms", x.name, x.elapsed_ms); }
            say!("  check duration     : {} ms", d.elapsed_ms);
        }
    }
    if !sound { return Err(FouineError::Database("integrity check failed — restore a backup, or delete the index and index again".into())) }
    match failing {
        Some(r) => Err(FouineError::RootUnreadable { path: r.path.to_string_lossy().into(), reason: r.reason.clone().unwrap_or_default() }),
        None => Ok(()),
    }
}
