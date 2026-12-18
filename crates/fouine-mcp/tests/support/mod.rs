//! Index jetables et appels par le vrai chemin (une ligne JSON-RPC, une réponse). Aucun essai
//! ne touche l'index réel ni ne sonde le démon de la machine.
#![allow(dead_code)]
use fouine_core::{DocRecord, DocState, OcrState, PageSource, PageText, Store};
use fouine_mcp::{Options, Server};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// La base jetable de `MCPTestSupport.swift` (`TempIndex`), aux mêmes valeurs par défaut.
pub struct Fixture {
    pub documents: usize, pub pages: usize, pub page_chars: usize, pub failed: usize, pub skipped: usize,
    /// Étiquettes de racine posées par SQL, comme le Swift : pas de dossier réel derrière.
    pub roots: Vec<&'static str>,
    /// La langue du n-ième document.
    pub languages: Vec<&'static str>,
    pub agent: Option<fouine_core::AgentStatus>,
}

impl Default for Fixture {
    fn default() -> Self {
        Self { documents: 2, pages: 3, page_chars: 0, failed: 0, skipped: 0, roots: vec![], languages: vec![], agent: None }
    }
}

pub struct Bench { pub dir: tempfile::TempDir }

pub fn record(rel_path: &str, folder: &str, size: i64, pages: i64, state: DocState, err: Option<&str>) -> DocRecord {
    DocRecord { vol_uuid: "TEST-VOL".into(), rel_path: rel_path.into(), ext: rel_path.rsplit_once('.').map_or("", |x| x.1).into(),
                top_folder: folder.into(), size,
                mtime: 1_700_000_000.0 + match state { DocState::Failed => 100.0, DocState::Skipped => 200.0, _ => 0.0 },
                n_pages: pages, state, ocr_state: OcrState::NotNeeded, lang: None, err: err.map(str::to_owned), inode: 0, doc_date: None }
}

impl Bench {
    pub fn empty() -> Self { Self { dir: tempfile::tempdir().unwrap() } }

    /// Deux documents de trois pages par défaut, comme les transcriptions de la version Swift.
    pub fn new(f: Fixture) -> Self {
        let b = Self::empty();
        let store = b.writer();
        for n in 1..=f.documents {
            let id = store.upsert_doc(&record(&format!("Users/essai/Livres/document-{n}.pdf"), "Livres", 1_000 * n as i64,
                                              f.pages as i64, DocState::Extracted, None)).unwrap();
            let pages: Vec<_> = (1..=f.pages as u32).map(|p| {
                let mut text = format!("electrolyse enthalpie page {p} du document {n}");
                while text.chars().count() < f.page_chars { text += &format!(" enthalpie libre et potentiel chimique, page {p}."); }
                PageText { page: p, text, source: PageSource::Native }
            }).collect();
            store.replace_pages(id, &pages).unwrap();
            if let Some(lang) = f.languages.get(n - 1) { store.set_doc_language(id, Some(lang)).unwrap(); }
        }
        for n in 1..=f.failed {
            store.upsert_doc(&record(&format!("Users/essai/Livres/casse-{n}.pdf"), "Livres", 4_096, 0, DocState::Failed,
                                     Some("extraction: the file is encrypted"))).unwrap();
        }
        for n in 1..=f.skipped {
            store.upsert_doc(&record(&format!("Users/essai/Cours/enorme-{n}.zip"), "Cours", 3 << 30, 0, DocState::Skipped,
                                     Some("file too large (3.0 GiB)"))).unwrap();
        }
        if let Some(a) = &f.agent { store.write_agent_status(a).unwrap(); }
        drop(store);
        if !f.roots.is_empty() {
            let c = rusqlite::Connection::open(b.db()).unwrap();
            c.execute("INSERT INTO volumes(uuid, label, last_seen, fsevent_id) VALUES ('TEST-VOL', 'Test', 0, 0) ON CONFLICT(uuid) DO NOTHING", []).unwrap();
            for label in &f.roots {
                c.execute("INSERT INTO roots(vol_uuid, rel_path, label, enabled) VALUES ('TEST-VOL', ?1, ?2, 1)",
                          (format!("Users/essai/{label}"), label)).unwrap();
            }
        }
        b
    }

    pub fn db(&self) -> PathBuf { self.dir.path().join("fouine.db") }
    /// Un écrivain à part, comme l'application ou le démon pendant que le serveur lit.
    pub fn writer(&self) -> Store { Store::open(&self.db()).unwrap() }

    pub fn options(&self) -> Options {
        Options { log: fouine_mcp::wire::Level::Quiet, version: "1.0.0-test".into(), ..Options::new(self.db()) }
    }
    pub fn server(&self) -> Server { Server::new(self.options()) }
    pub fn server_with(&self, f: impl FnOnce(&mut Options)) -> Server {
        let mut o = self.options();
        f(&mut o);
        Server::new(o)
    }

    /// Une racine réelle (un dossier vide), dont l'étiquette est celle des documents.
    pub fn root(&self, label: &str) {
        let dir = self.dir.path().join("racines").join(label);
        std::fs::create_dir_all(&dir).unwrap();
        self.writer().add_root(&dir, Some(label)).unwrap();
    }
    pub fn bump_schema(&self, v: i64) { self.writer().set_meta_value("schema_version", &v.to_string()).unwrap(); }
}

/// La réponse entière à une ligne.
pub fn ask(s: &mut Server, line: &str) -> Value { serde_json::from_str(&s.handle(line.as_bytes()).expect("une réponse")).unwrap() }

/// Un appel d'outil : la réponse entière et la longueur de la ligne qui traverse le tuyau.
pub fn on_the_wire(s: &mut Server, tool: &str, args: Value) -> (Value, usize) {
    let line = s.handle(json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": tool, "arguments": args}}).to_string().as_bytes()).unwrap();
    (serde_json::from_str(&line).unwrap(), line.chars().count())
}

/// La réponse JSON-RPC entière à un appel d'outil, erreur comprise.
pub fn raw_call(s: &mut Server, tool: &str, args: Value) -> Value {
    ask(s, &json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": tool, "arguments": args}}).to_string())
}

/// Le `result` d'un appel d'outil, sans erreur JSON-RPC.
pub fn call(s: &mut Server, tool: &str, args: Value) -> Value {
    let r = ask(s, &json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": tool, "arguments": args}}).to_string());
    assert!(r.get("error").is_none(), "{tool} {r}");
    r["result"].clone()
}

pub fn structured(r: &Value) -> &Value { assert!(r.get("isError").is_none(), "{r}"); &r["structuredContent"] }
pub fn text(r: &Value) -> &str { r["content"][0]["text"].as_str().unwrap() }
pub fn refusal(r: &Value) -> &str { assert_eq!(r["isError"], true, "{r}"); text(r) }

/// `"<any>"` accepte n'importe quelle valeur à sa place ; l'ordre des clés ne compte pas.
pub fn mismatch(expected: &Value, actual: &Value, path: &str) -> Option<String> {
    if expected == "<any>" { return None }
    match (expected, actual) {
        (Value::Object(e), Value::Object(a)) => {
            if let Some(k) = e.keys().find(|k| !a.contains_key(*k)) { return Some(format!("{path}.{k}: absent de la réponse")) }
            if let Some(k) = a.keys().find(|k| !e.contains_key(*k)) { return Some(format!("{path}.{k}: en trop dans la réponse")) }
            e.iter().find_map(|(k, v)| mismatch(v, &a[k], &format!("{path}.{k}")))
        }
        (Value::Array(e), Value::Array(a)) if e.len() == a.len() =>
            e.iter().zip(a).enumerate().find_map(|(i, (x, y))| mismatch(x, y, &format!("{path}[{i}]"))),
        (e, a) if e == a => None,
        (e, a) => Some(format!("{path}: attendu {e}, rendu {a}")),
    }
}

pub fn quick() -> Duration { Duration::ZERO }
pub fn path_of(p: &Path) -> String { p.to_string_lossy().into_owned() }
