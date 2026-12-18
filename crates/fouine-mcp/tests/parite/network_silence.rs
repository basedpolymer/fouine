//! NetworkSilenceMCPTests.swift : une séance complète, même aux arguments hostiles, n'ouvre aucune
//! connexion. Un écouteur sur 127.0.0.1 compte ce qui arrive.
use crate::support::*;
use serde_json::{Value, json};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};

const SILENCE: Duration = Duration::from_millis(300);

fn listener() -> TcpListener {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    l.set_nonblocking(true).unwrap();
    l
}
fn accepted(l: &TcpListener) -> usize { std::iter::from_fn(|| l.accept().ok()).count() }

#[test]
fn the_listener_sees_real_traffic() {
    let l = listener();
    let _c = TcpStream::connect(l.local_addr().unwrap()).unwrap();
    let start = Instant::now();
    let mut n = 0;
    while n == 0 && start.elapsed() < Duration::from_secs(2) { n = accepted(&l); std::thread::sleep(Duration::from_millis(5)); }
    assert_eq!(n, 1, "l'écouteur ne voit pas une connexion réelle : il ne prouve rien");
    assert!(start.elapsed() < SILENCE / 6, "la fenêtre de silence n'a plus de marge");
}

fn silent(b: &Bench, calls: &[Value], l: &TcpListener) {
    let mut s = b.server();
    ask(&mut s, r#"{"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{}}}"#);
    for c in calls {
        assert!(s.handle(json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": c}).to_string().as_bytes()).is_some(), "{c}");
    }
    std::thread::sleep(SILENCE);
    assert_eq!(accepted(l), 0, "une connexion a été ouverte");
}

#[test]
fn a_full_session_opens_no_connection() {
    let b = Bench::new(Fixture { documents: 3, pages: 4, failed: 1, ..Default::default() });
    silent(&b, &[json!({"name": "fouine_status", "arguments": {}}), json!({"name": "fouine_search", "arguments": {"query": "electrolyse"}}),
                 json!({"name": "fouine_read_page", "arguments": {"doc_id": 1, "page": 2, "context_pages": 2}}),
                 json!({"name": "fouine_list_documents", "arguments": {"state": "any"}})], &listener());
}

#[test]
fn hostile_arguments_open_no_connection() {
    let l = listener();
    let hostile = format!("http://127.0.0.1:{}/BALISE", l.local_addr().unwrap().port());
    silent(&Bench::new(Fixture::default()), &[json!({"name": "fouine_search", "arguments": {"query": hostile}}),
        json!({"name": "fouine_list_documents", "arguments": {"path_contains": hostile}}),
        json!({"name": "fouine_search", "arguments": {"query": "electrolyse", "folder": hostile}})], &l);
}
