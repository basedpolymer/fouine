//! `fouine_status` : ce que Fouine sait, au juste. Un modèle qui apprend qu'il reste des pages
//! à reconnaître, ou qu'un disque est débranché, ne lira pas le silence de l'index comme une
//! absence de documents.
//!
//! Aucun titre, extrait ou chemin de document : les chemins des RACINES seulement, que
//! l'utilisateur a déclarées lui-même. Le compte de pages vient de la table d'ombre de FTS5 ;
//! l'ensemble est gardé une minute, la sonde du démon aussi, et le verrou d'écriture est relu
//! à chaque appel : c'est sur lui qu'un agent décide de réessayer.
use crate::index::describe;
use crate::protocol::ToolResult;
use crate::server::Server;
use fouine_core::volumes::{self, Mounts};
use fouine_core::{AgentPhase, AgentStatus, LockHolder, Result, disk, paths};
use fouine_daemon::protocol::{Phase, Request, Status};
use serde_json::{Map, Value, json};
use std::time::Instant;

impl Server {
    pub(crate) fn status_tool(&mut self, a: &Map<String, Value>) -> ToolResult {
        let mut payload = match self.snapshot() {
            Ok(p) => p,
            Err(e) => return ToolResult::failure(format!("cannot read the Fouine index: {}", describe(&e))),
        };
        if a.get("include_roots") == Some(&Value::Bool(false)) { payload.remove("roots"); }
        if a.get("include_agent") != Some(&Value::Bool(false)) { payload.insert("agent".into(), self.agent()); }
        if let Some(lock) = self.write_lock() { payload.insert("write_lock".into(), lock); }
        let text = text(&payload);
        ToolResult::ok(Value::Object(payload), text)
    }

    fn snapshot(&mut self) -> Result<Map<String, Value>> {
        if let Some((p, at)) = &self.status && at.elapsed() < self.opts.ttl { return Ok(p.clone()) }
        let store = self.index.store()?;
        let stats = store.stats()?;
        let scope = self.index.scope()?.map(<[String]>::to_vec);
        // Dans un périmètre, `documents` compte ce qui est servi : annoncer tout l'index ferait
        // croire au modèle que sa recherche a manqué quelque chose. Les pages restent celles de
        // tout l'index, et `scope` le dit.
        let documents = if scope.is_some() { self.index.count_documents(&Default::default())? } else { stats.docs_total };
        let mounts = Mounts::now();
        let roots: Vec<Value> = self.index.roots()?.into_iter().map(|r| {
            let mut out = json!({"label": r.label, "path": mounts.absolute(&r.vol_uuid, &r.rel_path)
                .map_or_else(|| r.rel_path.clone(), |p| p.to_string_lossy().into_owned())});
            if volumes::mount_point(&r.vol_uuid).is_none() { out["unmounted"] = true.into(); }
            if !r.enabled { out["disabled"] = true.into(); }
            out
        }).collect();
        let mut p = json!({"database": self.index.path().to_string_lossy(), "documents": documents, "pages_indexed": stats.pages_indexed,
                           "ocr_queue": stats.ocr_queue_len, "roots": roots, "database_bytes": stats.db_bytes});
        // La place libre, publiée seulement quand elle manque : à lire avant de conseiller
        // d'ajouter des dossiers.
        let dir = self.index.path().parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(std::path::Path::new("."));
        if let Some(free) = disk::free_bytes(dir).filter(|f| disk::level(*f) != disk::Level::Ok) {
            p["disk_space"] = json!({"free_bytes": free, "level": disk::level(free)});
        }
        if let Some(s) = scope { p["scope"] = json!({"folders": s}); }
        let Value::Object(p) = p else { unreachable!() };
        self.status = Some((p.clone(), Instant::now()));
        Ok(p)
    }

    /// Lu dans le fichier, sans le prendre ni le toucher : vide veut dire libre, et un
    /// détenteur dont le processus a disparu n'est jamais nommé.
    fn write_lock(&self) -> Option<Value> {
        let text = std::fs::read(paths::lock(self.index.path())).ok()?;
        let h = LockHolder::parse(&String::from_utf8_lossy(&text)).filter(LockHolder::is_alive)?;
        Some(json!({"role": h.role.name(), "pid": h.pid, "since": h.since.strftime("%Y-%m-%dT%H:%M:%SZ").to_string()}))
    }

    /// Le démon `fouined` : sa prise s'il répond, son service systemd, son dernier rapport en base.
    fn agent(&mut self) -> Value {
        if let Some((v, at)) = &self.agent && at.elapsed() < self.opts.ttl { return v.clone() }
        let live = fouine_daemon::Client::probe(self.index.path()).and_then(|mut c| c.ask::<Status>(&Request::Status).ok());
        let installed = self.opts.service_unit.as_ref().is_some_and(|p| p.is_file());
        let report = self.index.store().ok().and_then(|s| s.agent_status().ok().flatten());
        let (healthy, summary) = agent_summary(live.as_ref(), installed, report.as_ref());
        let v = json!({"healthy": healthy, "summary": summary});
        self.agent = Some((v.clone(), Instant::now()));
        v
    }
}

fn phase(p: Phase) -> &'static str {
    match p {
        Phase::Starting => "starting up", Phase::Idle => "idle", Phase::Crawl => "walking the folders", Phase::Extract => "extracting text",
        Phase::Optimize => "optimizing the index", Phase::Ocr => "text recognition (OCR)", Phase::Waiting => "waiting", Phase::Stopped => "stopped",
    }
}

/// `40 s`, `15 min`, `3 h`.
fn age(seconds: f64) -> String {
    if seconds < 90.0 { format!("{} s", seconds.max(0.0) as i64) }
    else if seconds < 5_400.0 { format!("{} min", (seconds / 60.0) as i64) }
    else { format!("{} h", (seconds / 3_600.0) as i64) }
}

/// Le verdict et sa phrase. Un service jamais installé n'est pas une panne, c'est un réglage ;
/// un démon qui a laissé un rapport sans s'arrêter proprement, lui, est tombé.
pub(crate) fn agent_summary(live: Option<&Status>, installed: bool, report: Option<&AgentStatus>) -> (bool, String) {
    let last = |r: &AgentStatus| {
        let mut s = format!("last report {} ago: {}", r.age().map_or("0 s".into(), age), r.phase.english());
        let detail = r.detail_text();
        if !detail.is_empty() { s += &format!(" ({detail})"); }
        s
    };
    match (live, installed, report) {
        (Some(s), _, _) => {
            let mut out = format!("{}running (pid {}) — {}", if installed { "registered, " } else { "" }, s.pid, phase(s.phase));
            if !s.detail.is_empty() { out += &format!(": {}", s.detail); }
            (true, out)
        }
        (None, true, r) => (false, format!("registered but not running ({}) — start it: `systemctl --user start fouined`",
                                           r.map_or_else(|| "no report published yet".into(), last))),
        (None, false, None) => (true, "not registered".into()),
        (None, false, Some(r)) => (r.phase == AgentPhase::Stopped, format!("not registered — {}", last(r))),
    }
}

/// Cinq lignes au plus, pour un modèle.
fn text(p: &Map<String, Value>) -> String {
    let n = |k: &str| p.get(k).and_then(Value::as_i64).unwrap_or(0);
    let mut lines = vec![format!("{} documents · {} pages · {} pages waiting for OCR", n("documents"), n("pages_indexed"), n("ocr_queue"))];
    if let Some(f) = p.get("scope").and_then(|s| s["folders"].as_array()) {
        let f: Vec<_> = f.iter().filter_map(Value::as_str).collect();
        lines.push(format!("scope: only {} (documents counts them, pages the whole index)", f.join(", ")));
    }
    lines.push(format!("index {}: {}", p.get("database").and_then(Value::as_str).unwrap_or("?"), disk::human(n("database_bytes") as u64)));
    if let Some(free) = p.get("disk_space").and_then(|d| d["free_bytes"].as_u64()) {
        lines.extend(disk::warning(free, n("database_bytes") as u64));
    }
    if let Some(roots) = p.get("roots").and_then(Value::as_array).filter(|r| !r.is_empty()) {
        lines.push(format!("roots: {}", roots.iter().map(|r| {
            let mut out = format!("{} {}", r["label"].as_str().unwrap_or("?"), r["path"].as_str().unwrap_or(""));
            if r["unmounted"] == true { out += " (volume not mounted)"; }
            if r["disabled"] == true { out += " (disabled)"; }
            out
        }).collect::<Vec<_>>().join(" · ")));
    }
    if let Some(s) = p.get("agent").and_then(|a| a["summary"].as_str()) { lines.push(format!("agent: {s}")); }
    if let Some(l) = p.get("write_lock") {
        lines.push(format!("being written by {} (pid {}) since {}; reads still work", l["role"].as_str().unwrap_or("?"),
                           l["pid"].as_i64().unwrap_or(0), l["since"].as_str().unwrap_or("?")));
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn le_demon_en_une_phrase() {
        assert_eq!(agent_summary(None, false, None), (true, "not registered".into()));
        let live = Status { pid: 42, phase: Phase::Extract, detail: "a.pdf".into(), ..Default::default() };
        assert_eq!(agent_summary(Some(&live), true, None), (true, "registered, running (pid 42) — extracting text: a.pdf".into()));
        let (ok, s) = agent_summary(None, true, None);
        assert!(!ok && s.starts_with("registered but not running (no report published yet)"), "{s}");
        // Arrêté proprement : un réglage. Tombé en pleine passe : une panne.
        let mut r = AgentStatus { updated_at: Some(jiff::Timestamp::now()), ..AgentStatus::new(AgentPhase::Stopped, "") };
        assert!(agent_summary(None, false, Some(&r)).0);
        r.phase = AgentPhase::Extract;
        let (ok, s) = agent_summary(None, false, Some(&r));
        assert!(!ok && s.starts_with("not registered — last report 0 s ago: extracting text"), "{s}");
        assert_eq!([age(40.0), age(900.0), age(20_000.0)], ["40 s", "15 min", "5 h"]);
    }
}
