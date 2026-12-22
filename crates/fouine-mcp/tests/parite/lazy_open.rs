//! LazyOpenTests.swift : la connexion tient même sans index lisible, et un index qui apparaît est
//! servi sans relancer.
use crate::support::*;

const HELLO: &str = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{}}}"#;
const LIST: &str = r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#;
const STATUS: &str = r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"fouine_status","arguments":{"include_agent":false}}}"#;

/// Délai à zéro : l'ouverture est réessayée à chaque appel.
fn server(b: &Bench) -> fouine_mcp::Server { b.server_with(|o| o.ttl = quick()) }

/// Poignée de main et catalogue répondent quoi qu'il arrive ; l'appel porte le motif.
fn expect_handshake_then_refusal(s: &mut fouine_mcp::Server, motif: &str) {
    assert_eq!(ask(s, HELLO)["result"]["protocolVersion"], "2025-06-18", "initialize doit répondre");
    assert_eq!(ask(s, LIST)["result"]["tools"].as_array().unwrap().len(), 6, "tools/list doit répondre");
    let r = ask(s, STATUS);
    assert!(r.get("error").is_none(), "{r}");
    assert!(refusal(&r["result"]).contains(motif), "{r}");
}

#[test]
fn a_missing_index_still_answers_the_handshake() {
    let b = Bench::empty();
    expect_handshake_then_refusal(&mut server(&b), "no Fouine index at ");
    assert!(std::fs::read_dir(b.dir.path()).unwrap().next().is_none(), "rien n'est créé");
}

#[test]
fn a_newer_schema_still_answers_the_handshake() {
    let b = Bench::new(Fixture::default());
    b.bump_schema(99);
    expect_handshake_then_refusal(&mut server(&b), "written by a newer version — update the fouine binary");
}

#[test]
fn a_file_that_is_not_a_database_still_answers_the_handshake() {
    let b = Bench::empty();
    std::fs::write(b.db(), "pas une base").unwrap();
    let mut s = server(&b);
    expect_handshake_then_refusal(&mut s, "");
    assert!(!refusal(&ask(&mut s, STATUS)["result"]).is_empty(), "un refus muet ne vaut pas mieux qu'un crash");
}

#[test]
fn an_index_that_appears_is_served_without_restarting() {
    let b = Bench::empty();
    let mut s = server(&b);
    expect_handshake_then_refusal(&mut s, "no Fouine index at ");
    // Créé comme l'application le ferait, par un écrivain qui rend son verrou tout de suite.
    drop(b.writer());
    let r = ask(&mut s, STATUS);
    assert_eq!(structured(&r["result"])["documents"], 0, "{r}");
}

#[test]
fn a_failed_open_is_not_retried_more_than_once_per_ttl() {
    let b = Bench::empty();
    let mut s = b.server();
    expect_handshake_then_refusal(&mut s, "no Fouine index at ");
    drop(b.writer());
    // L'index existe ; l'échec en cache tient encore.
    assert!(refusal(&ask(&mut s, STATUS)["result"]).contains("no Fouine index at "));
}
