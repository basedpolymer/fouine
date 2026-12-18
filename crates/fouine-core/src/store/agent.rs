//! Ce que fait le service d'arrière-plan, écrit en base pour que les autres programmes le lisent.
use super::lock::{iso, pid_alive};
use super::{Store, now};
use crate::Result;
use jiff::Timestamp;
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentPhase { Idle, Crawl, Extract, Ocr, Waiting, Stopped }

impl AgentPhase {
    pub const ALL: [Self; 6] = [Self::Idle, Self::Crawl, Self::Extract, Self::Ocr, Self::Waiting, Self::Stopped];
    pub fn name(self) -> &'static str {
        match self {
            Self::Idle => "idle", Self::Crawl => "crawl", Self::Extract => "extract",
            Self::Ocr => "ocr", Self::Waiting => "waiting", Self::Stopped => "stopped",
        }
    }
    pub fn english(self) -> &'static str {
        match self {
            Self::Crawl => "walking the folders", Self::Extract => "extracting text",
            Self::Ocr => "text recognition (OCR)", p => p.name(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AgentStatus {
    pub phase: AgentPhase,
    /// Phrase anglaise libre ; les codes des index venus du Mac sont traduits par [`Self::detail_text`].
    pub detail: String,
    pub done: i64,
    pub total: i64,
    pub started_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
    pub pid: i32,
}

/// Un service qui n'a rien écrit depuis cinq minutes est tenu pour arrêté.
const STALE_AFTER: f64 = 300.0;

impl AgentStatus {
    pub fn new(phase: AgentPhase, detail: impl Into<String>) -> Self {
        Self { phase, detail: detail.into(), done: 0, total: 0, started_at: None, updated_at: None, pid: std::process::id() as i32 }
    }

    /// Faut-il encore le croire ?
    pub fn is_stale(&self) -> bool {
        self.phase == AgentPhase::Stopped || self.pid <= 0 || !pid_alive(self.pid) || self.age().is_none_or(|a| a > STALE_AFTER)
    }
    /// Secondes depuis la dernière nouvelle.
    pub fn age(&self) -> Option<f64> { self.updated_at.map(|t| now() - t.as_millisecond() as f64 / 1000.0) }

    /// Le processus nommé vit-il encore ?
    pub fn is_alive(&self) -> bool { self.pid > 0 && pid_alive(self.pid) }

    /// Le jeton en anglais ; un jeton inconnu (d'une autre version) passe tel quel.
    pub fn detail_text(&self) -> String {
        let (name, payload) = match self.detail.strip_suffix(')').and_then(|d| d.split_once('(')) {
            Some((n, p)) => (n, Some(p)),
            None => (self.detail.as_str(), None),
        };
        let count = payload.and_then(|p| p.parse::<i64>().ok());
        match (name, payload) {
            ("queue-drained", None) => "OCR queue empty".into(),
            ("starting", None) => "starting up".into(),
            ("signal-received", None | Some("")) => "shutdown signal received".into(),
            ("signal-received", Some(p)) => format!("{p} received"),
            ("pages-queued", _) if count.is_some() => format!("{} page(s) queued", count.unwrap_or(0)),
            ("pages-left", _) if count.is_some() => format!("{} page(s) left", count.unwrap_or(0)),
            ("document", Some(p)) => p.into(),
            _ => self.detail.clone(),
        }
    }
}

impl Store {
    pub fn agent_status(&self) -> Result<Option<AgentStatus>> {
        let rows: HashMap<String, String> = self.read(|c| Ok(c.prepare_cached("SELECT key, value FROM agent_status")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?))?;
        let get = |k: &str| rows.get(k).map_or("", String::as_str);
        Ok(AgentPhase::ALL.into_iter().find(|p| p.name() == get("phase")).map(|phase| AgentStatus {
            phase, detail: get("detail").into(), done: get("done").parse().unwrap_or(0), total: get("total").parse().unwrap_or(0),
            started_at: get("started_at").parse().ok(), updated_at: get("updated_at").parse().ok(), pid: get("pid").parse().unwrap_or(0),
        }))
    }

    /// Sans le verrou nommé : on écrit son état PENDANT qu'on indexe.
    pub fn write_agent_status(&self, s: &AgentStatus) -> Result<()> {
        self.write_unnamed(|c| {
            for (k, v) in [("phase", s.phase.name().to_owned()), ("detail", s.detail.clone()), ("done", s.done.to_string()),
                           ("total", s.total.to_string()), ("started_at", s.started_at.map(iso).unwrap_or_default()),
                           ("updated_at", iso(s.updated_at.unwrap_or_else(Timestamp::now))), ("pid", s.pid.to_string())] {
                c.prepare_cached("INSERT INTO agent_status(key, value) VALUES (?,?) ON CONFLICT(key) DO UPDATE SET value = excluded.value")?
                    .execute((k, v))?;
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::*;
    use super::*;
    #[test]
    fn etat_ecrit_et_relu() {
        let db = db();
        assert_eq!(db.agent_status().unwrap(), None);
        let mut s = AgentStatus { done: 3, total: 9, ..AgentStatus::new(AgentPhase::Ocr, "pages-left(6)") };
        db.write_agent_status(&s).unwrap();
        let r = db.agent_status().unwrap().unwrap();
        assert_eq!((r.phase, r.done, r.total, r.detail_text().as_str(), r.is_stale()), (AgentPhase::Ocr, 3, 9, "6 page(s) left", false));
        s.updated_at = Some("2026-01-01T00:00:00Z".parse().unwrap());
        assert!(s.is_stale());
        for (token, text) in [("reading a (copy)", "reading a (copy)"), ("pages-left(x)", "pages-left(x)"), ("queue-drained(1)", "queue-drained(1)"),
                              ("document()", ""), ("signal-received(SIGTERM)", "SIGTERM received"), ("signal-received", "shutdown signal received"),
                              ("pages-queued(20226)", "20226 page(s) queued"), ("starting", "starting up")] {
            s.detail = token.into();
            assert_eq!(s.detail_text(), text);
        }
        assert!(s.is_alive() && !AgentStatus { pid: 0, ..s.clone() }.is_alive());
    }
}
