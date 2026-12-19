//! `SettingsTests.swift` : défauts, priorité des trois sources, validation, aller-retour en base,
//! schéma, état de l'agent.
//!
//! Les réglages Rust sont un instantané (`Settings::load`), sans cache à durée de vie : le relire
//! est le geste de `invalidate()`, que le démon fait à chaque `agent.pollSeconds`. `reload()` et
//! `load(from:)` du Swift sont donc un seul essai.
use super::*;
use crate::settings::{self as s, ALL, Origin, Settings};
use crate::{AgentPhase, AgentStatus};
use std::collections::HashSet;

fn snapshot(rows: &[(&str, &str)], env: &[(&'static str, &str)]) -> Settings {
    Settings::new(rows.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(), env.iter().map(|(k, v)| (*k, v.to_string())).collect())
}
fn refusal(spec: &s::Spec, raw: &str) -> String { spec.normalize(raw).unwrap_err().to_string() }

#[test]
fn defaults_match_the_previous_hard_coded_values() {
    let d = snapshot(&[], &[]);
    assert_eq!(d.list(&s::OCR_LANGUAGES), ["fr-FR", "en-US"]);
    assert_eq!((d.int(&s::OCR_JOBS), d.int(&s::EXTRACT_JOBS), d.int(&s::AGENT_EXTRACT_JOBS)), (4, 4, 2));
    assert_eq!((d.int(&s::AGENT_OCR_BUDGET_MINUTES), d.int(&s::AGENT_POLL_SECONDS)), (10, 60));
    assert!(d.bool(&s::AGENT_REQUIRE_AC) && d.bool(&s::AGENT_PAUSE_LOW_POWER) && d.bool(&s::AGENT_PAUSE_THERMAL));
    assert!(d.ids(&s::PINNED_ROOTS).is_empty());
    assert!(!d.bool(&s::NOTIFY_QUEUE_DRAINED));
    for spec in ALL { assert_eq!(d.get(spec).1, Origin::Default, "{}", spec.key); }
}

/// `AppSourceSettingsTests.swift` : allumer une source recopie les données d'une autre application,
/// donc éteintes d'office ; la base les allume, la variable l'emporte. Le dossier des copies, à côté
/// de la base, est essayé dans `fouine-index`.
#[test]
fn app_sources_are_off_until_the_database_or_the_environment_says_otherwise() {
    let d = snapshot(&[], &[]);
    assert!(!d.bool(&s::SOURCES_NOTES) && !d.bool(&s::SOURCES_BEAR) && !d.bool(&s::SOURCES_ANKI));
    let from_db = snapshot(&[("sources.notes", "true")], &[]);
    assert!(from_db.bool(&s::SOURCES_NOTES) && !from_db.bool(&s::SOURCES_BEAR));
    let forced = snapshot(&[("sources.bear", "false")], &[("FOUINE_SOURCE_BEAR", "1")]);
    assert_eq!(forced.get(&s::SOURCES_BEAR), ("true".into(), Origin::Environment));
    assert!(snapshot(&[], &[("FOUINE_SOURCE_ANKI", "1")]).bool(&s::SOURCES_ANKI));
}

#[test]
fn every_fallback_is_its_own_normal_form() {
    for spec in ALL { assert_eq!(spec.normalize(spec.default).unwrap(), spec.default, "{}", spec.key); }
}

#[test]
fn catalogue_has_no_duplicates() {
    assert_eq!(ALL.iter().map(|s| s.key).collect::<HashSet<_>>().len(), ALL.len(), "clé en double");
    assert_eq!(ALL.iter().map(|s| s.env).collect::<HashSet<_>>().len(), ALL.len(), "variable en double");
}

#[test]
fn environment_beats_database_which_beats_fallback() {
    let rows = [("agent.pollSeconds", "120"), ("ocr.jobs", "2")];
    let base = snapshot(&rows, &[]);
    assert_eq!(base.get(&s::AGENT_POLL_SECONDS), ("120".into(), Origin::Database));
    assert_eq!(base.int(&s::OCR_JOBS), 2);
    let forced = snapshot(&rows, &[("FOUINE_AGENT_POLL_SECONDS", "30")]);
    assert_eq!(forced.get(&s::AGENT_POLL_SECONDS), ("30".into(), Origin::Environment));
    assert_eq!(forced.int(&s::OCR_JOBS), 2, "la variable n'affecte que sa clé");
}

#[test]
fn empty_environment_variable_is_ignored() {
    let snap = snapshot(&[("agent.extractJobs", "3")], &[("FOUINE_AGENT_JOBS", "")]);
    assert_eq!(snap.get(&s::AGENT_EXTRACT_JOBS), ("3".into(), Origin::Database));
    assert!(snap.warnings.is_empty());
}

#[test]
fn integers_are_clamped_never_refused() {
    for (spec, raw, kept) in [(&s::OCR_JOBS, "99", "4"), (&s::OCR_JOBS, "0", "1"), (&s::AGENT_POLL_SECONDS, "1", "5"), (&s::AGENT_POLL_SECONDS, "99999", "3600")] {
        assert_eq!(spec.normalize(raw).unwrap(), kept, "{} {raw}", spec.key);
    }
}

#[test]
fn non_numeric_integer_is_refused_with_an_actionable_message() {
    let e = s::OCR_JOBS.normalize("beaucoup").unwrap_err();
    assert_eq!(e.exit_code(), 64);
    let m = e.to_string();
    assert!(m.contains("is not an integer") && m.contains("ocr.jobs") && m.contains("between 1 and 4"), "{m}");
}

#[test]
fn booleans_accept_the_usual_spellings() {
    for raw in ["true", "1", "YES", "on"] { assert_eq!(s::AGENT_REQUIRE_AC.normalize(raw).unwrap(), "true", "{raw}"); }
    for raw in ["false", "0", "No", "off"] { assert_eq!(s::AGENT_REQUIRE_AC.normalize(raw).unwrap(), "false", "{raw}"); }
    // Écart voulu : les mots français que le Swift gardait pour d'anciennes bases ne sont plus lus.
    for raw in ["peut-être", "oui", "faux"] { assert!(s::AGENT_REQUIRE_AC.normalize(raw).is_err(), "{raw}"); }
}

#[test]
fn lists_are_trimmed_and_identifiers_sorted_and_deduplicated() {
    assert_eq!(s::OCR_LANGUAGES.normalize(" fr-FR ,  en-US , ").unwrap(), "fr-FR,en-US");
    assert_eq!(s::PINNED_ROOTS.normalize("3, 1, 3").unwrap(), "1,3");
    assert_eq!(s::PINNED_ROOTS.normalize("").unwrap(), "");
    assert!(refusal(&s::PINNED_ROOTS, "Livres").contains("is not a root identifier"));
    assert!(s::PINNED_ROOTS.normalize("0").is_err());
}

#[test]
fn unreadable_stored_value_falls_back_and_warns() {
    let snap = snapshot(&[("ocr.jobs", "beaucoup")], &[]);
    assert_eq!(snap.get(&s::OCR_JOBS), ("4".into(), Origin::Default));
    assert_eq!(snap.warnings.len(), 1);
    assert!(snap.warnings[0].contains("ocr.jobs"), "{}", snap.warnings[0]);
}

#[test]
fn unreadable_environment_value_falls_back_and_warns() {
    let snap = snapshot(&[], &[("FOUINE_AGENT_REQUIRE_AC", "parfois")]);
    assert!(snap.bool(&s::AGENT_REQUIRE_AC));
    assert_eq!(snap.warnings.len(), 1);
    assert!(snap.warnings[0].contains("FOUINE_AGENT_REQUIRE_AC"), "{}", snap.warnings[0]);
}

#[test]
fn write_read_reset_through_the_store() {
    let db = db();
    let budget = |db: &Store| Settings::load(Some(db)).get(&s::AGENT_OCR_BUDGET_MINUTES);
    assert_eq!(budget(&db).0, "10");
    assert_eq!(db.set_setting("agent.ocrBudgetMinutes", "45").unwrap(), "45");
    assert_eq!(budget(&db), ("45".into(), Origin::Database));
    assert_eq!(db.set_setting("agent.ocrBudgetMinutes", "999").unwrap(), "120");
    assert_eq!(db.settings_rows().unwrap()["agent.ocrBudgetMinutes"], "120", "normalisé à l'écriture");
    db.reset_setting("agent.ocrBudgetMinutes").unwrap();
    assert!(!db.settings_rows().unwrap().contains_key("agent.ocrBudgetMinutes"));
    assert_eq!(budget(&db).0, "10");
}

#[test]
fn unknown_key_is_refused_with_the_list_of_valid_ones() {
    let m = db().set_setting("ocr.langue", "fr").unwrap_err().to_string();
    assert!(m.contains("unknown setting") && m.contains("ocr.languages"), "{m}");
}

#[test]
fn a_snapshot_holds_until_it_is_read_again() {
    let db = db();
    let reader = Settings::load(Some(&db));
    assert_eq!(reader.int(&s::OCR_JOBS), 4);
    db.set_setting("ocr.jobs", "1").unwrap();
    assert_eq!(reader.int(&s::OCR_JOBS), 4, "l'instantané tient");
    assert_eq!(Settings::load(Some(&db)).int(&s::OCR_JOBS), 1);
}

#[test]
fn schema_version_and_tables_exist_on_a_fresh_database() {
    let db = db();
    assert_eq!(schema::VERSION, 11);
    assert_eq!(strings(&db, "SELECT v FROM meta WHERE k = 'schema_version'"), ["11"]);
    for table in ["settings", "agent_status"] {
        assert_eq!(ints(&db, &format!("SELECT count(*) FROM sqlite_master WHERE type='table' AND name='{table}'")), [1], "{table}");
    }
    assert_eq!(strings(&db, "PRAGMA integrity_check"), ["ok"]);
}

#[test]
fn agent_status_round_trip() {
    let db = db();
    assert_eq!(db.agent_status().unwrap(), None, "aucun agent n'a écrit : pas de statut inventé");
    let started = jiff::Timestamp::from_second(1_700_000_000).unwrap();
    let published = AgentStatus { done: 12, total: 340, started_at: Some(started), updated_at: Some(jiff::Timestamp::now()),
                                  ..AgentStatus::new(AgentPhase::Ocr, "Clayden.pdf") };
    db.write_agent_status(&published).unwrap();
    let read = db.agent_status().unwrap().unwrap();
    assert_eq!((read.phase, read.detail.as_str(), read.done, read.total, read.pid), (AgentPhase::Ocr, "Clayden.pdf", 12, 340, std::process::id() as i32));
    assert_eq!(read.started_at, Some(started));
    assert!(!read.is_stale());
    assert_eq!(ints(&db, "SELECT count(*) FROM agent_status"), [7]);
}

#[test]
fn stale_status_is_detected_three_ways() {
    let now = jiff::Timestamp::now();
    let at = |phase, updated: jiff::Timestamp, pid| AgentStatus { updated_at: Some(updated), pid, ..AgentStatus::new(phase, "") };
    let me = std::process::id() as i32;
    let dead = at(AgentPhase::Ocr, now, 0);
    assert!(dead.is_stale() && !dead.is_alive());
    let silent = at(AgentPhase::Extract, now - jiff::SignedDuration::from_secs(301), me);
    assert!(silent.is_alive() && silent.is_stale());
    assert!(at(AgentPhase::Stopped, now, me).is_stale());
    assert!(!at(AgentPhase::Ocr, now, me).is_stale());
}

#[test]
fn malformed_agent_status_is_rejected() {
    let db = db();
    let put = |rows: &[(&str, &str)]| db.write(|c| {
        c.execute("DELETE FROM agent_status", [])?;
        for (k, v) in rows { c.execute("INSERT INTO agent_status(key, value) VALUES (?, ?)", (k, v))?; }
        Ok(())
    }).unwrap();
    put(&[]);
    assert_eq!(db.agent_status().unwrap(), None);
    put(&[("phase", "dansant")]);
    assert_eq!(db.agent_status().unwrap(), None);
    put(&[("phase", "idle")]);
    assert!(db.agent_status().unwrap().is_some());
}

// Les trois suivants lisent l'environnement du processus, comme `Settings::load` : sans variable
// `FOUINE_*` de réglage, comme sous `cargo test`.
#[test]
fn settings_load_without_a_store() {
    let snap = Settings::load(None);
    assert!(snap.warnings.is_empty());
    assert_eq!(snap.int(&s::OCR_JOBS), 4);
}

#[test]
fn settings_load_success() {
    let db = db();
    db.write_setting("ocr.jobs", "1").unwrap();
    let snap = Settings::load(Some(&db));
    assert!(snap.warnings.is_empty());
    assert_eq!(snap.get(&s::OCR_JOBS), ("1".into(), Origin::Database));
}

#[test]
fn settings_load_failure_yields_warning_and_fallback() {
    let db = db();
    db.write(|c| Ok(c.execute_batch("DROP TABLE settings")?)).unwrap();
    let snap = Settings::load(Some(&db));
    let warning = snap.warnings.iter().find(|w| w.contains("cannot read settings from the database")).expect("le motif est dit");
    assert!(warning.contains("no such table"), "{warning}");
    assert_eq!(snap.get(&s::OCR_JOBS), ("4".into(), Origin::Default));
}
