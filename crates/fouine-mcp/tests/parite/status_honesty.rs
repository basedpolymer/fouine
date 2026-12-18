//! StatusHonestyTests.swift : l'état dit ce qui manque, sans bruit. La place libre et la sonde
//! ne s'injectent pas en Rust : leurs phrases sont essayées dans `src/status.rs`.
use crate::support::*;
use fouine_core::{AgentPhase, AgentStatus};
use serde_json::json;

/// Décision 17 : un démon arrêté proprement, sans service installé, n'est pas une panne (le
/// Swift le tenait pour tombé dès qu'il avait tourné une fois).
#[test]
fn an_agent_that_stopped_without_a_service_says_so() {
    let report = AgentStatus { updated_at: Some(jiff::Timestamp::now() - jiff::SignedDuration::from_secs(93)), pid: 72_830,
                               ..AgentStatus::new(AgentPhase::Stopped, "signal-received(SIGTERM)") };
    let b = Bench::new(Fixture { agent: Some(report), ..Default::default() });
    let agent = structured(&call(&mut b.server(), "fouine_status", json!({})))["agent"].clone();
    let mut keys: Vec<_> = agent.as_object().unwrap().keys().cloned().collect();
    keys.sort();
    assert_eq!(keys, ["healthy", "summary"]);
    assert_eq!(agent["healthy"], true);
    assert_eq!(agent["summary"], "not registered — last report 1 min ago: stopped (SIGTERM received)");
}

#[test]
fn an_agent_that_never_ran_is_not_a_fault() {
    let b = Bench::new(Fixture::default());
    let agent = structured(&call(&mut b.server(), "fouine_status", json!({})))["agent"].clone();
    assert_eq!(agent, json!({"healthy": true, "summary": "not registered"}), "aucun rapport : rien à citer");
}

#[test]
fn plenty_of_room_says_nothing() {
    let b = Bench::new(Fixture::default());
    let r = call(&mut b.server(), "fouine_status", json!({}));
    let p = structured(&r);
    // Le disque des essais peut être plein : la clé n'est permise que si la place manque.
    assert!(p.get("disk_space").is_none_or(|d| d["level"] != "ok"));
    assert!(p.get("disk_budget").is_none() && p["database_bytes"].is_u64());
}

#[test]
fn each_declared_root_is_reported() {
    let b = Bench::new(Fixture { roots: vec!["Livres", "Archives"], ..Default::default() });
    let mut labels: Vec<_> = structured(&call(&mut b.server(), "fouine_status", json!({})))["roots"].as_array().unwrap().iter()
        .map(|r| r["label"].as_str().unwrap().to_owned()).collect();
    labels.sort();
    assert_eq!(labels, ["Archives", "Livres"]);
}

#[test]
fn include_roots_false_costs_nothing() {
    let b = Bench::new(Fixture { roots: vec!["Livres"], ..Default::default() });
    assert!(structured(&call(&mut b.server(), "fouine_status", json!({"include_roots": false}))).get("roots").is_none());
}
