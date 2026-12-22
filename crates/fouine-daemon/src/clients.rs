//! Répondre sur la prise : un fil par client, une demande par ligne.
use crate::protocol::{Added, Failure, Queued, Request, same_user};
use crate::state::{Daemon, Job};
use fouine_core::query::{digest::DigestOptions, explain, folders};
use fouine_core::{FouineError, Result, parse};
use fouine_crawl::{StoredRules, policy};
use fouine_names::answer;
use rustix::event::{PollFd, PollFlags, poll};
use serde::Serialize;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

const MAX_CLIENTS: usize = 64;
const MAX_LINE: u64 = 1 << 20;
/// Entre deux états envoyés au même client : l'œil n'en lit pas plus.
const PACE: Duration = Duration::from_millis(150);

pub(crate) fn accept(d: &Arc<Daemon>, listener: &UnixListener) {
    static CLIENTS: AtomicUsize = AtomicUsize::new(0);
    crate::answer_first();
    for stream in listener.incoming() {
        let Ok(stream) = stream else { std::thread::sleep(Duration::from_millis(100)); continue };
        // Les droits du dossier le disent déjà ; un dossier partagé par erreur ne suffit pas.
        if !same_user(&stream) || CLIENTS.load(Ordering::Relaxed) >= MAX_CLIENTS { continue }
        CLIENTS.fetch_add(1, Ordering::Relaxed);
        let d = d.clone();
        let served = std::thread::Builder::new().name("client".into()).spawn(move || {
            crate::answer_first();
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| serve(&d, &stream)));
            CLIENTS.fetch_sub(1, Ordering::Relaxed);
        });
        if served.is_err() { CLIENTS.fetch_sub(1, Ordering::Relaxed); }
    }
}

fn send(mut out: &UnixStream, answer: Result<Value, Failure>) -> std::io::Result<()> {
    let line = match answer { Ok(v) => json!({"ok": v}), Err(e) => json!({"error": e}) };
    out.write_all((line.to_string() + "\n").as_bytes())
}

fn serve(d: &Daemon, stream: &UnixStream) -> std::io::Result<()> {
    stream.set_write_timeout(Some(Duration::from_secs(10)))?;
    let mut input = BufReader::new(stream);
    loop {
        let mut line = String::new();
        if (&mut input).take(MAX_LINE).read_line(&mut line)? == 0 { return Ok(()) }
        match serde_json::from_str::<Request>(&line) {
            Ok(Request::Follow) => return follow(d, stream),
            Ok(r) => send(stream, answer_to(d, r).map_err(Failure::from))?,
            Err(e) => send(stream, Err(Failure { message: format!("request not understood: {e}"), code: 64 }))?,
        }
    }
}

fn follow(d: &Daemon, stream: &UnixStream) -> std::io::Result<()> {
    let mut seen = u64::MAX;
    while !d.is_quitting() {
        if let Some((n, s)) = d.next_status(seen, Duration::from_secs(30)) {
            seen = n;
            send(stream, Ok(value(&s)))?;
            std::thread::sleep(PACE);
            continue;
        }
        // Rien à dire depuis un moment : le client est-il encore là ?
        // Hors de Linux, une prise raccrochée se lit : un abonné n'envoie plus rien.
        #[cfg(target_os = "linux")]
        const GONE: PollFlags = PollFlags::RDHUP;
        #[cfg(not(target_os = "linux"))]
        const GONE: PollFlags = PollFlags::IN;
        let mut end = [PollFd::new(stream, GONE)];
        if poll(&mut end, Some(&Duration::ZERO.try_into().expect("zéro")))? > 0 { return Ok(()) }
    }
    Ok(())
}

fn value(v: &impl Serialize) -> Value { serde_json::to_value(v).expect("une réponse") }

fn answer_to(d: &Daemon, request: Request) -> Result<Value> {
    Ok(match request {
        Request::Status => value(&d.status()),
        Request::Follow => unreachable!("traité par serve"),
        Request::Search { query, limit, offset, names } => search(d, &query, limit, offset, names)?,
        Request::Names { query, limit } => {
            let start = Instant::now();
            let names = d.names();
            let names = names.as_ref().ok_or_else(|| FouineError::Database("the names of this computer are not listed yet: try again in a moment".into()))?;
            answer(names, &names.search(&query, limit.min(1_000)), start.elapsed())
        }
        Request::AddRoot { path, label } => {
            let real = policy::check(&path).map_err(FouineError::Usage)?;
            let id = d.store.add_root(&real, label.as_deref())?;
            let label = d.store.roots()?.into_iter().find(|r| r.id == id).map(|r| r.label).unwrap_or_default();
            value(&Added { id, label, pass: d.ask(Job { roots: vec![id], crawl: true, extract: true, ..Default::default() }) })
        }
        Request::RemoveRoot { id, purge } => {
            if !d.store.roots()?.iter().any(|r| r.id == id) { return Err(unknown_root(id)) }
            // Une passe en cours écrirait des pages pour des documents effacés.
            d.between_passes(|| if purge { d.store.remove_root(id) } else { d.store.set_root_enabled(id, false) })?;
            d.wake(|t| t.reload = true);
            json!({})
        }
        Request::SetRules { id, rules } => {
            if !d.store.roots()?.iter().any(|r| r.id == id) { return Err(unknown_root(id)) }
            let (read, warnings) = StoredRules::decode(rules.as_deref());
            if let Some(w) = warnings.first() { return Err(FouineError::Usage(w.clone())) }
            d.store.set_ignore_rules_json(id, read.json().as_deref())?;
            d.wake(|t| t.reload = true);
            json!({})
        }
        Request::Index { roots, crawl, extract, only } => {
            let known = d.store.roots()?;
            if let Some(id) = roots.iter().find(|id| !known.iter().any(|r| r.id == **id)) { return Err(unknown_root(*id)) }
            value(&Queued { pass: d.ask(Job { roots, crawl, extract, only, ..Default::default() }) })
        }
        Request::Stop => { d.stop(); json!({}) }
        Request::ReadScans { now } => { d.read_now(now); json!({}) }
        Request::Reload => { d.wake(|t| t.reload = true); json!({}) }
    })
}

fn unknown_root(id: i64) -> FouineError { FouineError::Usage(format!("no root with id {id}")) }

fn search(d: &Daemon, query: &str, limit: usize, offset: usize, names: usize) -> Result<Value> {
    let mut q = parse(query)?.into_query();
    if !q.folders.is_empty() || !q.folder_excludes.is_empty() {
        let known: Vec<_> = d.store.roots()?.into_iter().map(|r| r.label).collect();
        q.folders = folders::resolve(&q.folders, &known)?;
        q.folder_excludes = folders::resolve(&q.folder_excludes, &known)?;
    }
    if !q.exts.is_empty() { folders::check_extensions(&q.exts, &d.store.document_extensions(&[], usize::MAX >> 1)?)?; }
    (q.limit, q.offset, q.bilingual) = (limit.min(1_000), offset, true);
    let mut out = d.store.digest(&q, &explain::words_of(query), DigestOptions::default())?.json();
    if names > 0 {
        let start = Instant::now();
        let held = d.names();
        out["files"] = held.as_ref().map_or(json!([]), |n| answer(n, &n.elsewhere(&d.store, query, names.min(1_000)), start.elapsed())["files"].take());
    }
    Ok(out)
}
