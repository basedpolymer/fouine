//! FramingTests.swift : le cadrage stdio, une ligne par message.
use crate::support::*;
use fouine_mcp::wire::{Line, Lines};
use serde_json::Value;

/// Fait tourner la boucle sur `input` et rend les lignes écrites.
fn serve(input: &str) -> Vec<Value> {
    let b = Bench::new(Fixture::default());
    let mut out = Vec::new();
    b.server().serve(input.as_bytes(), &mut out);
    String::from_utf8(out).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect()
}

#[test]
fn a_two_mebibyte_line_is_accepted() {
    let line = format!(r#"{{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{{"name":"absent","arguments":{{"q":"{}"}}}}}}"#, "a".repeat(2 << 20));
    assert!(line.len() > 2 << 20);
    let r = serve(&format!("{line}\n"));
    assert_eq!(r.len(), 1, "une ligne, une réponse");
    assert_eq!(r[0]["error"]["code"], -32602);
}

#[test]
fn blank_lines_are_ignored() {
    let r = serve("\n   \n{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}\n\n");
    assert_eq!(r.len(), 1, "seul le ping répond");
    assert_eq!(r[0]["id"], 1);
}

#[test]
fn non_json_line_yields_parse_error_without_stopping() {
    let r = serve("ceci n'est pas du JSON\n{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"ping\"}\n");
    assert_eq!(r.len(), 2);
    assert!(r[0]["id"].is_null(), "un id introuvable se rend null");
    assert_eq!(r[0]["error"]["code"], -32700);
    assert_eq!(r[1]["id"], 2, "la session a survécu");
}

#[test]
fn end_of_input_stops_the_loop() { assert!(serve("").is_empty()); }

#[test]
fn a_batch_is_refused() {
    let r = serve(r#"[{"jsonrpc":"2.0","id":1,"method":"ping"}]"#);
    assert_eq!(r.len(), 1);
    assert_eq!(r[0]["error"]["code"], -32600);
    assert!(r[0]["error"]["data"]["reason"].as_str().unwrap().contains("batches"));
}

#[test]
fn an_oversized_line_is_refused_and_the_loop_survives() {
    let big = format!(r#"{{"jsonrpc":"2.0","id":1,"method":"ping","params":{{"x":"{}"}}}}"#, "b".repeat(4096));
    let ping = r#"{"jsonrpc":"2.0","id":2,"method":"ping"}"#;
    // Au plafond de la version Swift (1 024 octets) sur le lecteur de lignes…
    let input = format!("{big}\n{ping}\n");
    let mut lines = Lines::new(input.as_bytes(), 1024);
    assert!(matches!(lines.next_line(), Line::Oversized(_)));
    assert!(matches!(lines.next_line(), Line::Data(d) if d == ping.as_bytes()));
    assert!(matches!(lines.next_line(), Line::End));
    // … et au vrai plafond, par le serveur entier.
    let huge = format!(r#"{{"jsonrpc":"2.0","id":1,"method":"ping","params":{{"x":"{}"}}}}"#, "b".repeat(fouine_mcp::wire::MAX_LINE_BYTES));
    let r = serve(&format!("{huge}\n{ping}\n"));
    assert_eq!(r.len(), 2);
    assert_eq!(r[0]["error"]["code"], -32700);
    assert_eq!(r[1]["id"], 2);
}

#[test]
fn notifications_are_silent() {
    let input = concat!(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#, "\n",
                        r#"{"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":1}}"#, "\n",
                        r#"{"jsonrpc":"2.0","method":"une/methode/inconnue"}"#, "\n");
    assert!(serve(input).is_empty());
}

#[test]
fn writing_to_a_closed_pipe_does_not_crash() {
    let (reader, mut writer) = std::io::pipe().unwrap();
    drop(reader);
    fouine_mcp::wire::send(&mut writer, r#"{"jsonrpc":"2.0","id":1,"result":{}}"#);
}
