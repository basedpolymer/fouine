//! Le contrat de sortie, sous forme de séances : `> ` une ligne envoyée telle quelle, `< ` la
//! réponse attendue, une requête sans réponse est une notification. Comparaison structurelle ;
//! `"<any>"` couvre ce qui dépend de la machine (chemin de l'index jetable, taille, texte libre).
//! Ce sont les séances de la version Swift, rejouées sur le serveur Rust.
mod support;
use serde_json::Value;
use support::*;

const SESSIONS: [(&str, Fixture); 11] = [
    ("initialize", Fixture { documents: 2, pages: 3, page_chars: 0, failed: 0, skipped: 0 }),
    ("discover", Fixture { documents: 2, pages: 3, page_chars: 0, failed: 0, skipped: 0 }),
    ("tools-list", Fixture { documents: 2, pages: 3, page_chars: 0, failed: 0, skipped: 0 }),
    ("status", Fixture { documents: 2, pages: 3, page_chars: 0, failed: 0, skipped: 0 }),
    ("bad-json", Fixture { documents: 2, pages: 3, page_chars: 0, failed: 0, skipped: 0 }),
    ("bad-version", Fixture { documents: 2, pages: 3, page_chars: 0, failed: 0, skipped: 0 }),
    ("search-lexical", Fixture { documents: 2, pages: 3, page_chars: 0, failed: 0, skipped: 0 }),
    ("read-page", Fixture { documents: 2, pages: 3, page_chars: 0, failed: 0, skipped: 0 }),
    ("read-page-offset", Fixture { documents: 2, pages: 3, page_chars: 600, failed: 0, skipped: 0 }),
    ("list-documents", Fixture { documents: 2, pages: 3, page_chars: 0, failed: 0, skipped: 0 }),
    ("list-documents-failed", Fixture { documents: 2, pages: 3, page_chars: 0, failed: 1, skipped: 1 }),
];

fn dir() -> std::path::PathBuf { std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/transcripts") }

#[test]
fn chaque_seance_se_rejoue_a_l_identique() {
    let mut problems = vec![];
    for (name, fixture) in SESSIONS {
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
                (Some(e), Some(g)) => if let Some(p) = mismatch(&e, &serde_json::from_str(&g).unwrap(), "$") {
                    problems.push(format!("{name}:{n}: {p}\n  got {g}"));
                },
            }
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

/// Un fichier posé dans le dossier mais jamais rejoué serait pire qu'une absence.
#[test]
fn chaque_fichier_est_rejoue() {
    let mut on_disk: Vec<String> = std::fs::read_dir(dir()).unwrap().flatten()
        .filter_map(|e| e.file_name().to_str()?.strip_suffix(".jsonl").map(str::to_owned)).collect();
    on_disk.sort();
    let mut listed: Vec<_> = SESSIONS.iter().map(|s| s.0.to_owned()).collect();
    listed.sort();
    assert_eq!(on_disk, listed);
}
