//! `fouine status`, `fouine doctor`.
use crate::roots::Report;
use crate::search::state_word;
use crate::signe::Signe;
use crate::{config, daemon, names, open_reader, open_writer, out, say, service};
use clap::Args;
use fouine_engine::models;
use fouine_core::{AgentPhase, AgentStatus, DOUBTFUL_CONFIDENCE, DeepCheckReport, DocState, DocumentListing, FouineError, LockStatus, Result, Settings,
    Store, deep_check_seconds, disk, megabytes, settings, tool, volumes::Mounts};
use fouine_daemon::protocol::Phase;
use serde_json::{Value, json};

#[derive(Args)]
pub struct StatusArgs { /// JSON output
    #[arg(long)] json: bool, /// List the documents Fouine could not read, with the reason
    #[arg(long)] unreadable: bool }

const UNREADABLE_LIMIT: usize = 500;

fn agent_json(a: Option<&AgentStatus>) -> Value {
    let Some(a) = a else { return json!({"known": false, "report_published": false}) };
    let mut out = json!({"known": true, "report_published": true, "phase": a.phase.name(), "detail": a.detail, "detail_text": a.detail_text(),
                         "done": a.done, "total": a.total, "pid": a.pid, "alive": a.is_alive(), "stale": a.is_stale()});
    if let Some(age) = a.age() { out["age_seconds"] = (age as i64).into(); }
    out
}

fn agent_line(a: Option<&AgentStatus>) -> String {
    let Some(a) = a else { return "no report published yet — run `fouine doctor` to check background agent status".into() };
    let mut parts = vec![a.phase.english().to_owned()];
    if !a.detail.is_empty() { parts.push(out::plain(&a.detail_text())); }
    if a.total > 0 { parts.push(format!("{}/{}", a.done, a.total)); }
    if let Some(age) = a.age() { parts.push(format!("updated {age:.0} s ago")); }
    parts.push(format!("pid {}", a.pid));
    // Une barre figée depuis deux jours trompe plus qu'elle ne renseigne.
    if a.is_stale() { parts.push(if a.is_alive() { "STALE STATUS (no write for 5 min)" } else { "PROCESS GONE — agent stopped" }.into()); }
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
    Ok(Some(AgentStatus { done: s.done as i64, total: s.total as i64, pid: s.pid as i32, updated_at: Some(jiff::Timestamp::now()),
                          ..AgentStatus::new(agent_phase(s.phase), s.detail) }))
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
        out["disk_space"] = disk::json(free);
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
    if let Some(ink) = out::ink() { say!("{}", state_line(&s, agent.as_ref(), ink)); }
    say!("documents   total {} · extracted {} · failed {} · skipped {} · waiting {} · language unknown {unknown}", s.docs_total,
         s.docs_extracted, s.docs_failed, s.docs_skipped, s.docs_discovered);
    say!("pages       indexed {} · native {} · ocr {} · transcript {}", s.pages_indexed, s.pages_native, s.pages_ocr, s.pages_transcript);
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
        say!("  {} {}  {}{}", out::number(r.root.id), r.root.label, r.shown(), if pinned.contains(&r.root.id) { "  ★ first for OCR" } else { "" });
        say!("        enabled={} mounted={} readable={}{}", r.root.enabled, r.mounted, r.reason.is_none(), r.why());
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

/// L'état de l'index en un signe, en tête de `fouine status` dans un terminal : au travail (avec la
/// jauge quand l'agent dit où il en est), à jour, ou en attente d'une passe.
fn state_line(s: &fouine_core::Stats, agent: Option<&AgentStatus>, ink: &out::Ink) -> String {
    let working = agent.filter(|a| a.is_alive() && !a.is_stale() && matches!(a.phase, AgentPhase::Crawl | AgentPhase::Extract | AgentPhase::Ocr));
    if let Some(a) = working {
        let gauge = if a.total > 0 { crate::signe::gauge(a.done.max(0) as usize, a.total as usize, ink) + "  " } else { String::new() };
        return Signe::Travail.line(Some(ink), &format!("{gauge}{}", a.phase.english()))
    }
    let mut waiting = Vec::new();
    if s.docs_discovered > 0 { waiting.push(format!("{} document(s) waiting to be read", s.docs_discovered)); }
    if s.ocr_queue_len > 0 { waiting.push(format!("{} page(s) in the OCR queue", s.ocr_queue_len)); }
    if waiting.is_empty() { Signe::Dort.line(Some(ink), "the index is up to date") } else { Signe::Repos.line(Some(ink), &waiting.join(" · ")) }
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

const CONTEXT: &str = if cfg!(target_os = "macos") { "CLI — reads with the permissions of the terminal that runs it; fouined has its own" }
    else { "CLI — reads with the permissions of the user who runs it, like fouined" };
const TOOL_GUIDANCE: &str = if cfg!(target_os = "macos") { "Homebrew has it (`brew install ffmpeg`, `brew install djvulibre`); the FOUINE_<TOOL> variable (FOUINE_FFMPEG…) points at one installed elsewhere" }
    else { "install it with your package manager; the FOUINE_<TOOL> variable (FOUINE_FFMPEG…) points at one installed elsewhere" };

/// Le service d'arrière-plan : son fichier dit s'il est installé, la prise s'il tourne.
struct Background { state: Option<fouine_daemon::Status>, installed: bool, log: Option<String> }

impl Background {
    fn probe() -> Self {
        let installed = service::installed();
        Self { state: daemon::state(), installed, log: installed.then(service::last_log_line).flatten() }
    }
    fn status(&self) -> &'static str {
        match (&self.state, self.installed) { (Some(_), _) => "running", (None, true) => "not_running", (None, false) => "not_registered" }
    }
    fn guidance(&self) -> Option<String> {
        match self.status() {
            "not_running" => Some(format!("start it: `{}`", service::START)),
            "not_registered" => Some("`fouine daemon install` keeps the index up to date on its own".into()),
            _ => None,
        }
    }
    fn line(&self, stored: Option<&AgentStatus>) -> String {
        let Some(s) = &self.state else {
            let mut out = format!("{} — {}", if self.installed { "installed, not running" } else { "not installed" }, self.guidance().unwrap_or_default());
            if let Some((since, _, idle)) = self.idle(stored) { out += &format!(" — has not run since {since} ({idle})"); }
            return out
        };
        format!("running — {}", daemon::line(s))
    }
    /// Ce que la base sait et que le système ne dit pas : depuis quand l'index n'a rien avalé. Sous
    /// une heure, le silence ne veut rien dire.
    fn idle(&self, stored: Option<&AgentStatus>) -> Option<(String, i64, String)> {
        let at = stored?.updated_at.filter(|_| self.state.is_none())?;
        let seconds = (jiff::Timestamp::now().as_second() - at.as_second()).max(0);
        if seconds < 3600 { return None }
        let since = at.to_zoned(jiff::tz::TimeZone::system()).strftime("%Y-%m-%dT%H:%M:%S%:z").to_string();
        Some((since, seconds, duration(seconds)))
    }
    fn json(&self, stored: Option<&AgentStatus>) -> Value {
        let mut out = json!({"registered": self.installed, "status": self.status(), "log_last_line": self.log});
        if let Some(s) = &self.state {
            out["phase"] = agent_phase(s.phase).name().into();
            out["detail"] = s.detail.as_str().into();
            if let Some(w) = refused_to_fouined(s) { (out["unreadable_roots"], out["permission_guidance"]) = (json!(s.unreadable), w.into()); }
            (out["done"], out["total"], out["pid"]) = (s.done.into(), s.total.into(), s.pid.into());
        }
        if let Some(g) = self.guidance() { out["guidance"] = g.into(); }
        // Ce qu'un service a laissé en base : depuis quand il se tait.
        if let Some(age) = stored.and_then(AgentStatus::age) { out["last_report_seconds"] = (age as i64).into(); }
        if let Some((since, seconds, _)) = self.idle(stored) { (out["last_run"], out["idle_seconds"]) = (since.into(), seconds.into()); }
        out
    }
}

/// « 3 d 10 h », « 5 h 12 min », « 75 min » : deux unités au plus.
fn duration(seconds: i64) -> String {
    let (d, h, m) = (seconds / 86_400, seconds % 86_400 / 3_600, seconds % 3_600 / 60);
    if d > 0 { format!("{d} d {h} h") } else if h > 0 { format!("{h} h {m} min") } else { format!("{m} min") }
}

fn agent_phase(p: Phase) -> AgentPhase {
    match p {
        Phase::Idle => AgentPhase::Idle, Phase::Crawl => AgentPhase::Crawl, Phase::Extract | Phase::Optimize => AgentPhase::Extract,
        Phase::Ocr => AgentPhase::Ocr,
        Phase::Starting | Phase::Waiting => AgentPhase::Waiting, Phase::Stopped => AgentPhase::Stopped,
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
    let (background, stored) = (Background::probe(), store.agent_status()?);
    let pdfium = fouine_extract::check_pdfium();
    let tools: Vec<_> = tool::OPTIONAL.iter().map(|(name, purpose)| (*name, tool::find(name), *purpose)).collect();
    // Une racine désactivée n'est pas une panne à réparer.
    let failing = reports.iter().find(|r| r.root.enabled && r.reason.is_some());
    let denied = |r: &Report| r.reason.as_deref().is_some_and(fouine_core::is_permission_denial);
    let deep = if a.deep {
        let mb = megabytes(s.db_bytes as u64);
        if !a.json {
            say!("deep check: reading {mb} MB, this can take ~{} s (the FTS5 check holds the write lock: other writers see the database \
                  as locked)", deep_check_seconds(s.db_bytes as u64));
        }
        Some(store.deep_check(|step| if !a.json { say!("  {step}…") })?)
    } else { None };
    let sound = deep.as_ref().is_none_or(DeepCheckReport::sound);
    if a.json {
        let mut out = json!({"ok": failing.is_none() && pdfium.is_ok() && sound, "context": CONTEXT, "db_path": store.path().to_string_lossy(),
            "db_bytes": s.db_bytes, "ocr_queue_len": s.ocr_queue_len, "write_lock": lock_json(&lock), "disk_space": disk::json(free),
            "pdfium": pdfium.as_ref().map_or_else(|e| e.to_string(), |_| "available".into()),
            "external_tools": tools.iter().map(|(n, p, _)| (n.to_string(), json!(p))).collect::<serde_json::Map<_, _>>(),
            "recognition": {"ocr": recognizer("fouine-ocr", models::OCR.installed(&models::dir())), "speech": recognizer("fouine-speech", models::speech(&models::dir(), true).is_some())},
            "background_agent": background.json(stored.as_ref()),
            "roots": reports.iter().map(Report::json).collect::<Vec<_>>()});
        if let Some(d) = disk { out["disk_space_guidance"] = d.into(); }
        if tools.iter().any(|t| t.1.is_none()) { out["external_tools_guidance"] = TOOL_GUIDANCE.into(); }
        #[cfg(target_os = "macos")]
        { out["full_disk_access"] = full_disk_access().into(); }
        if reports.iter().any(denied) { out["permission_guidance"] = PERMISSION_GUIDANCE.into(); }
        if let Some(d) = &deep { out["database"] = serde_json::to_value(d).expect("un rapport"); }
        out::json(&out);
    } else {
        say!("context tested : {CONTEXT}");
        #[cfg(target_os = "macos")]
        say!("full disk access : {}", match full_disk_access() {
            Some(true) => "granted to this terminal",
            Some(false) => "not granted to this terminal (only needed for Apple Notes, and for folders macOS refuses below)",
            None => "unknown",
        });
        say!("database       : {} ({} bytes)", store.path().display(), s.db_bytes);
        if let Some(d) = disk { say!("disk space     : {d}"); }
        say!("write lock     : {}", match &lock {
            LockStatus::Free => "free".into(),
            LockStatus::Held(h) => format!("held by {} pid {} since {}", h.role.name(), h.pid, h.since),
            LockStatus::Stale(h) => format!("stale (held by {} pid {} since {})", h.role.name(), h.pid, h.since),
        });
        say!("OCR queue      : {} page(s)", s.ocr_queue_len);
        say!("PDF reader     : {}", pdfium.as_ref().map_or_else(|e| format!("MISSING — {e}"), |_| "available".into()));
        for (name, path, purpose) in &tools {
            say!("{name:15}: {}", path.as_ref().map_or_else(|| format!("MISSING — {purpose} stay “skipped”; {TOOL_GUIDANCE}"), |p| p.display().to_string()));
        }
        say!("scans          : {}", recognizer("fouine-ocr", models::OCR.installed(&models::dir())));
        say!("speech         : {}", recognizer("fouine-speech", models::speech(&models::dir(), true).is_some()));
        say!("background agent : {}", background.line(stored.as_ref()));
        if let Some(w) = background.state.as_ref().and_then(refused_to_fouined) { say!("  what to do: {w}"); }
        if let Some(l) = &background.log { say!("log            : {l}"); }
        if reports.is_empty() { say!("no root registered"); }
        for r in &reports {
            say!("\nroot [{}] {}\n  path    {}\n  volume  {} — {}", r.root.id, r.root.label, r.shown(), r.root.vol_uuid,
                 if r.mounted { "mounted" } else { "NOT MOUNTED" });
            say!("  effective read of a file: {}", r.reason.as_ref().map_or("OK".into(), |w| format!("FAILED — {w}")));
            if denied(r) { say!("  what to do: {PERMISSION_GUIDANCE}"); }
        }
        if let Some(d) = &deep {
            say!("\ndatabase integrity check (--deep):\n  PRAGMA quick_check : {}\n  FTS5 integrity     : {}", d.quick_check, d.fts_integrity);
            for (table, e) in d.fts_details.iter().filter(|x| x.1 != "ok") { say!("      {table}: {e}"); }
            say!("  page count / size  : {} pages ({} bytes/page)", d.page_count, d.page_size);
            say!("  freelist count     : {} pages ({:.1}% fragmentation, {:.2} MB)", d.freelist_count, d.fragmentation_pct,
                 d.fragmentation_bytes as f64 / f64::from(1 << 20));
            say!("  WAL size           : {} bytes\n  journal mode       : {}", d.wal_bytes, d.journal_mode);
            say!("  document names     : {} row(s) in docs_fts for {} document(s)", d.doc_names.names, d.doc_names.docs);
            if !d.doc_names.consistent { say!("      what to do: `fouine maintain --repair` rebuilds docs_fts from docs"); }
            for x in &d.steps { say!("  step {:14}: {:.1} ms", x.name, x.elapsed_ms); }
            say!("  check duration     : {:.1} ms", d.elapsed_ms);
        }
    }
    if let Some(r) = failing {
        return Err(FouineError::RootUnreadable { path: r.path.to_string_lossy().into(), reason: r.reason.clone().unwrap_or_default() })
    }
    match deep.filter(|d| !d.sound()) {
        Some(d) => Err(FouineError::Failed(format!("database integrity check failed: quick_check={}, fts={}", d.quick_check, d.fts_integrity))),
        None => Ok(()),
    }
}

const PERMISSION_GUIDANCE: &str = if cfg!(target_os = "macos") {
    "System Settings ▸ Privacy & Security ▸ Files and Folders: allow your terminal, then open it again (Full Disk Access covers every folder)"
} else { "give your user the right to read this folder (`ls -ld` on it shows who may)" };

/// Le démon a ses propres droits : il peut être refusé là où ce terminal lit.
fn refused_to_fouined(s: &fouine_daemon::Status) -> Option<String> {
    (!s.unreadable.is_empty()).then(|| format!("fouined cannot read {}: {}", s.unreadable.join(", "), if cfg!(target_os = "macos") {
        "System Settings ▸ Privacy & Security ▸ Files and Folders, or Full Disk Access: allow Fouine (or fouined), then restart it"
    } else { "check the permissions of the folder and of the service" }))
}

/// L'accès complet au disque de ce terminal. La base des autorisations n'est lisible qu'avec lui, et la
/// demander ne fait paraître aucune fenêtre. `None` : elle n'est pas là, on ne sait pas.
#[cfg(target_os = "macos")]
fn full_disk_access() -> Option<bool> {
    match std::fs::File::open(fouine_core::paths::home().join("Library/Application Support/com.apple.TCC/TCC.db")) {
        Ok(_) => Some(true),
        Err(e) => (e.kind() == std::io::ErrorKind::PermissionDenied).then_some(false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn silence_du_service() {
        assert_eq!([60, 75 * 60, 5 * 3600 + 12 * 60, 3 * 86_400 + 10 * 3600 + 59].map(duration), ["1 min", "1 h 15 min", "5 h 12 min", "3 d 10 h"]);
        let off = Background { state: None, installed: true, log: None };
        let old = AgentStatus { updated_at: Some(jiff::Timestamp::now() - jiff::SignedDuration::from_hours(80)), ..AgentStatus::new(AgentPhase::Stopped, "") };
        assert!(off.line(Some(&old)).contains("has not run since ") && off.line(Some(&old)).ends_with("(3 d 8 h)"));
        let recent = AgentStatus { updated_at: Some(jiff::Timestamp::now()), ..old.clone() };
        assert!(off.idle(Some(&recent)).is_none() && off.idle(None).is_none());
        let json = off.json(Some(&old));
        assert!(json["idle_seconds"].as_i64() > Some(80 * 3600 - 5) && json["last_run"].is_string() && json["log_last_line"].is_null());
    }
}
