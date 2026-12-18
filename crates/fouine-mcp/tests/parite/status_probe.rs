//! StatusProbeTests.swift : la sonde du démon, seulement si on la demande, et gardée le temps du
//! cache. Le Rust ne prend pas de sonde injectée : le cache se voit à ce qu'il rend.
use crate::support::*;
use fouine_core::{AgentPhase, AgentStatus};
use serde_json::json;
use std::time::Duration;

#[test]
fn include_agent_false_never_calls_probe() {
    let b = Bench::new(Fixture::default());
    let r = call(&mut b.server(), "fouine_status", json!({"include_agent": false}));
    assert!(structured(&r).get("agent").is_none(), "pas demandé, pas rendu");
}

#[test]
fn probe_is_cached_for_the_ttl() {
    let b = Bench::new(Fixture::default());
    let mut cached = b.server_with(|o| o.ttl = Duration::from_secs(60));
    let mut fresh = b.server_with(|o| o.ttl = quick());
    let agent = |s: &mut fouine_mcp::Server| structured(&call(s, "fouine_status", json!({})))["agent"]["summary"].as_str().unwrap().to_owned();
    assert_eq!(agent(&mut cached), "not registered");
    assert_eq!(agent(&mut fresh), "not registered");
    b.writer().write_agent_status(&AgentStatus { pid: 0, ..AgentStatus::new(AgentPhase::Stopped, "") }).unwrap();
    assert_eq!(agent(&mut cached), "not registered", "dans le délai, la réponse gardée");
    assert!(agent(&mut fresh).starts_with("not registered — last report"), "après le délai, la sonde est refaite");
}

#[test]
fn agent_report_detail_is_rendered_in_english() {
    let b = Bench::new(Fixture { agent: Some(AgentStatus { total: 20226, ..AgentStatus::new(AgentPhase::Ocr, "pages-queued(20226)") }),
                                 ..Default::default() });
    let summary = structured(&call(&mut b.server(), "fouine_status", json!({})))["agent"]["summary"].as_str().unwrap().to_owned();
    assert!(summary.contains("20226 page(s) queued") && summary.contains("text recognition (OCR)"), "{summary}");
}
