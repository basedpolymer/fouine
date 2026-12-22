//! GoldenTranscriptTests.swift : les onze séances de la version Swift, rejouées sur le serveur Rust. Une
//! seule réponse en diffère : dans `search-lexical`, deux pages au texte presque identique ne valent plus
//! autant l'une que l'autre (`query/rerank.rs`).
//! `> ` une ligne envoyée telle quelle, `< ` la réponse attendue, une requête sans réponse est une
//! notification. Comparaison structurelle ; `"<any>"` couvre ce qui dépend de la machine.
use crate::support::*;
use fouine_core::{OcrEngineId, OcrLine, OcrPage};
use serde_json::{Value, json};

/// Chaque séance avec la base qu'elle demande.
fn sessions() -> [(&'static str, Fixture); 11] {
    let plain = Fixture::default;
    [("initialize", plain()), ("discover", plain()), ("tools-list", plain()), ("status", plain()), ("bad-json", plain()),
     ("bad-version", plain()), ("search-lexical", plain()), ("read-page", plain()),
     ("read-page-offset", Fixture { page_chars: 600, ..plain() }), ("list-documents", plain()),
     ("list-documents-failed", Fixture { failed: 1, skipped: 1, ..plain() })]
}

fn dir() -> std::path::PathBuf { std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/transcripts") }

#[test]
fn every_transcript_replays_exactly() {
    let mut problems = vec![];
    for (name, fixture) in sessions() {
        let bench = Bench::new(fixture);
        let mut server = bench.server();
        let text = std::fs::read_to_string(dir().join(format!("{name}.jsonl"))).unwrap();
        let mut pending: Option<(usize, String)> = None;
        let mut steps: Vec<(usize, String, Option<Value>)> = vec![];
        for (n, line) in text.lines().enumerate() {
            if let Some(req) = line.strip_prefix("> ") {
                if let Some((m, r)) = pending.take() { steps.push((m, r, None)); }
                pending = Some((n + 1, req.to_owned()));
            } else if let Some(resp) = line.strip_prefix("< ") {
                let (m, r) = pending.take().expect("une réponse sans requête");
                steps.push((m, r, Some(serde_json::from_str(resp).unwrap())));
            } else {
                assert!(line.starts_with('#') || line.trim().is_empty(), "{name}:{}: {line}", n + 1);
            }
        }
        if let Some((m, r)) = pending.take() { steps.push((m, r, None)); }
        assert!(!steps.is_empty(), "{name}");
        for (n, request, expected) in steps {
            let got = server.handle(request.as_bytes());
            match (expected, got) {
                (None, None) => {}
                (None, Some(g)) => problems.push(format!("{name}:{n}: notification answered: {g}")),
                (Some(_), None) => problems.push(format!("{name}:{n}: no answer")),
                (Some(e), Some(g)) => if let Some(p) = mismatch(&e, &one_language(serde_json::from_str(&g).unwrap()), "$") {
                    problems.push(format!("{name}:{n}: {p}\n  got {g}"));
                },
            }
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

/// Le Swift ne cherchait que dans la langue tapée : ce que le Rust en dit de plus sort de la comparaison.
fn one_language(mut got: Value) -> Value {
    if let Some(r) = got.pointer_mut("/result/structuredContent").and_then(Value::as_object_mut) { r.shift_remove("also_searched"); }
    if let Some(Value::String(t)) = got.pointer_mut("/result/content/0/text") {
        *t = t.lines().filter(|l| !l.starts_with("also searched: ")).collect::<Vec<_>>().join("\n");
    }
    got
}

/// Un fichier posé dans le dossier mais jamais rejoué serait pire qu'une absence.
#[test]
fn every_transcript_file_exists() {
    let mut on_disk: Vec<String> = std::fs::read_dir(dir()).unwrap().flatten()
        .filter_map(|e| e.file_name().to_str()?.strip_suffix(".jsonl").map(str::to_owned)).collect();
    on_disk.sort();
    let mut listed: Vec<_> = sessions().iter().map(|s| s.0.to_owned()).collect();
    listed.sort();
    assert_eq!(on_disk, listed);
}

#[test]
fn a_decimal_is_written_as_a_readable_number() {
    let b = Bench::new(Fixture::default());
    let mut s = b.server();
    let line = s.handle(br#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"fouine_status","arguments":{"include_agent":false}}}"#).unwrap();
    assert!(!line.contains("9999999"), "dix-sept chiffres significatifs : {line}");
    // Le dernier décimal publié, `ocr_confidence`, sort court et reste un nombre JSON.
    let w = b.writer();
    let line_of = |text: &str| OcrLine { text: text.into(), x: 0.1, y: 0.8, w: 0.6, h: 0.02, confidence: 0.1663, words: vec![] };
    w.complete_ocr(1, 2, &OcrPage { text: "electrolyse lue sur un scan, plus longue que ce qui y est écrit".into(), lines: vec![line_of("electrolyse lue sur un scan")], engine: OcrEngineId::PaddleOcr,
                                     engine_rev: "ppocr-v6".into(), mean_confidence: 0.1663 }).unwrap();
    let line = s.handle(json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call",
                               "params": {"name": "fouine_read_page", "arguments": {"doc_id": 1, "page": 2}}}).to_string().as_bytes()).unwrap();
    assert!(line.contains(r#""ocr_confidence":0.17"#), "{line}");
}
