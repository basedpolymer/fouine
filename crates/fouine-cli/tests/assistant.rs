//! `fouine mcp`, le vrai binaire : un index du corpus d'essai, une séance JSON-RPC sur stdio,
//! puis la configuration des clients dans un dossier personnel jetable.
use serde_json::{Value, json};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

struct Bench { dir: tempfile::TempDir }

impl Bench {
    fn new() -> Self {
        let b = Self { dir: tempfile::tempdir_in("/tmp").unwrap() };
        fs::create_dir_all(b.home()).unwrap();
        fs::create_dir_all(b.dir.path().join("bin")).unwrap();
        b
    }
    fn home(&self) -> PathBuf { self.dir.path().join("home") }
    fn db(&self) -> PathBuf { self.dir.path().join("base/fouine.db") }
    fn command(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_fouine"));
        c.args(args).env("FOUINE_DB", self.db()).env("HOME", self.home()).env("XDG_RUNTIME_DIR", self.dir.path())
            .env("XDG_CONFIG_HOME", self.home().join(".config")).env_remove("CODEX_HOME").env_remove("FOUINE_MCP_LOG")
            // Un PATH vide : ni le fouine d'un paquet installé (/usr/bin), ni le claude de la machine.
            .env("PATH", self.dir.path().join("bin")).current_dir(self.dir.path());
        c
    }
    fn run(&self, args: &[&str]) -> Output { self.command(args).output().unwrap() }
    fn ok(&self, args: &[&str]) -> String {
        let o = self.run(args);
        assert!(o.status.success(), "{args:?}: {o:?}");
        String::from_utf8(o.stdout).unwrap()
    }
    fn corpus(&self) {
        let corpus = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Tests/Fixtures/corpus").canonicalize().unwrap();
        self.ok(&["config", "set", "extract.images", "false"]);
        self.ok(&["root", "add", corpus.to_str().unwrap(), "--label", "Corpus"]);
        self.ok(&["index"]);
    }
    /// Une séance entière : les lignes envoyées, l'entrée fermée, ce qui est revenu.
    fn session(&self, args: &[&str], lines: &[String]) -> (Vec<Value>, String, Option<i32>) {
        let mut child = self.command(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        let mut input = child.stdin.take().unwrap();
        let payload = lines.join("\n") + "\n";
        let writer = std::thread::spawn(move || { let _ = input.write_all(payload.as_bytes()); });
        let o = child.wait_with_output().unwrap();
        writer.join().unwrap();
        let out = String::from_utf8(o.stdout).unwrap();
        // Rien d'autre que le protocole : chaque ligne est un message JSON-RPC complet.
        let replies = out.lines().map(|l| {
            let v: Value = serde_json::from_str(l).unwrap_or_else(|e| panic!("{e}: {l}"));
            assert_eq!(v["jsonrpc"], "2.0", "{l}");
            assert!(l.chars().count() <= 60_000, "réponse de {} caractères", l.chars().count());
            v
        }).collect();
        (replies, String::from_utf8(o.stderr).unwrap(), o.status.code())
    }
}

fn rpc(id: i64, method: &str, params: Value) -> String { json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}).to_string() }
fn tool(id: i64, name: &str, args: Value) -> String { rpc(id, "tools/call", json!({"name": name, "arguments": args})) }
fn by_id(replies: &[Value], id: i64) -> &Value { replies.iter().find(|r| r["id"] == id).unwrap_or_else(|| panic!("pas de réponse {id}")) }

#[test]
fn une_seance_sur_le_corpus() {
    let b = Bench::new();
    b.corpus();
    let before = fs::read(b.db()).unwrap();
    let doc: Value = serde_json::from_str(&b.ok(&["search", "polymere", "--json"])).unwrap();
    let id = doc["hits"][0]["doc_id"].as_i64().unwrap();
    let lines = vec![
        rpc(1, "initialize", json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "essai", "version": "1"}})),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}).to_string(),
        rpc(2, "tools/list", json!({})),
        tool(3, "fouine_search", json!({"query": "polymere", "limit": 2})),
        tool(4, "fouine_read_page", json!({"doc_id": id, "page": 1, "max_chars": 40_000, "context_pages": 2})),
        tool(5, "fouine_list_documents", json!({"state": "any", "limit": 200})),
        tool(6, "fouine_status", json!({})),
        tool(7, "fouine_list_documents", json!({"state": "failed"})),
        tool(8, "fouine_search", json!({"query": "polymere OR azote"})),
        tool(9, "fouine_read_page", json!({"doc_id": id, "page": 9_999})),
        tool(10, "fouine_search", json!({"query": "polymere", "folder": "Ailleurs"})),
        tool(11, "fouine_index", json!({})),
        tool(12, "fouine_search", json!({"query": "polymere", "limit": 2, "cursor": "pas-un-curseur"})),
        "ceci n'est pas du JSON".into(),
        rpc(13, "ping", json!({})),
        tool(14, "fouine_search", json!({"query": "polymere", "pad": "x".repeat(2 << 20)})),
        rpc(15, "server/discover", json!({})),
        tool(16, "fouine_search", json!({"query": "corpus", "limit": 50, "snippet_words": 64})),
    ];
    let (r, log, code) = b.session(&["mcp", "--stdio"], &lines);
    assert_eq!(code, Some(0), "{log}");
    assert_eq!(r.len(), 17, "une réponse par requête, rien pour la notification");
    assert_eq!(by_id(&r, 1)["result"]["serverInfo"], json!({"name": "fouine", "title": "Fouine", "version": env!("CARGO_PKG_VERSION")}));
    assert_eq!(by_id(&r, 2)["result"]["tools"].as_array().unwrap().len(), 6);
    let search = &by_id(&r, 3)["result"];
    assert!(search["structuredContent"]["hits"].as_array().unwrap().len() == 2 && search["structuredContent"]["next_cursor"].is_string());
    let text = search["content"][0]["text"].as_str().unwrap();
    assert!(text.starts_with(&format!("{} pages in ", search["structuredContent"]["total_pages"])) && text.contains("«polymere»") && text.contains("more: cursor=\""), "{text}");
    // La suite, par le curseur rendu, sans doublon.
    let next = search["structuredContent"]["next_cursor"].as_str().unwrap();
    let (r2, _, _) = b.session(&["mcp", "--stdio"], &[tool(1, "fouine_search", json!({"query": "polymere", "limit": 2, "cursor": next}))]);
    let first: Vec<_> = search["structuredContent"]["hits"].as_array().unwrap().iter().map(|h| (h["doc_id"].clone(), h["page"].clone())).collect();
    assert!(r2[0]["result"]["structuredContent"]["hits"].as_array().unwrap().iter().all(|h| !first.contains(&(h["doc_id"].clone(), h["page"].clone()))));
    let page = &by_id(&r, 4)["result"]["structuredContent"];
    assert!(page["doc_id"] == id && page["page"] == 1 && page["text"].is_string(), "{page}");
    assert!(by_id(&r, 4)["result"]["content"][0]["text"].as_str().unwrap().starts_with(&format!("[{id}] ")));
    let list = &by_id(&r, 5)["result"]["structuredContent"];
    assert_eq!(list["total"].as_i64(), Some(list["documents"].as_array().unwrap().len() as i64));
    let status = &by_id(&r, 6)["result"]["structuredContent"];
    assert_eq!((&status["agent"], &status["roots"][0]["label"]), (&json!({"healthy": true, "summary": "not registered"}), &json!("Corpus")));
    assert!(by_id(&r, 7)["result"]["structuredContent"]["documents"].as_array().unwrap().iter().all(|d| d["state"] == "failed" && d["error"].is_string()));
    assert!(by_id(&r, 8)["result"]["content"][0]["text"].as_str().unwrap().contains("is a search operator"));
    assert_eq!(by_id(&r, 9)["result"]["isError"], true);
    assert_eq!(by_id(&r, 10)["result"]["content"][0]["text"], "fouine_search: unknown folder “Ailleurs” — yours are: Corpus");
    assert_eq!(by_id(&r, 11)["error"]["code"], -32602);
    let refus = |id: i64| { let x = by_id(&r, id)["result"].clone(); assert_eq!(x["isError"], true, "{x}"); x["content"][0]["text"].as_str().unwrap().to_owned() };
    assert_eq!(refus(12), "cursor is not a cursor produced by this server");
    assert!(r.iter().any(|x| x["id"].is_null() && x["error"]["code"] == -32700));
    assert_eq!(by_id(&r, 13)["result"], json!({}));
    assert!(refus(14).contains("unknown argument \"pad\""));
    assert_eq!(by_id(&r, 15)["result"]["supportedVersions"], json!(["2026-07-28"]));
    assert!(by_id(&r, 16)["result"]["structuredContent"]["hits"].is_array());
    // Le journal : une ligne par requête, jamais une requête ni un chemin de document.
    let lines: Vec<_> = log.lines().collect();
    assert!(lines[0].contains(" info start fouine/") && lines[0].ends_with(&format!("schema=v{}", fouine_core::schema::VERSION)), "{log}");
    assert!(lines.iter().any(|l| l.contains(" info tools/call fouine_search ")) && lines.last().unwrap().ends_with("info stop - - 0"), "{log}");
    assert!(!log.contains("polymere") && !log.contains("corpus/"), "{log}");
    // Et l'index n'a pas bougé d'un octet.
    assert!(fs::read(b.db()).unwrap() == before);
}

/// Le fichier s'ouvre dans un lecteur à part, lancé par ce même binaire.
#[test]
fn l_image_d_une_page() {
    let b = Bench::new();
    let dir = b.home().join("Images");
    fs::create_dir_all(&dir).unwrap();
    // Un BMP de 2 000 × 10 points, écrit sans outil.
    let head: Vec<u8> = [54 + 60_000, 0, 54, 40, 2_000, 10, 1 | 24 << 16, 0, 60_000, 0, 0, 0, 0].into_iter().flat_map(u32::to_le_bytes).collect();
    fs::write(dir.join("schéma.bmp"), [b"BM".to_vec(), head, (0..60_000u32).map(|n| (n % 251) as u8).collect()].concat()).unwrap();
    fs::write(dir.join("note.txt"), "Une note sans image.").unwrap();
    b.ok(&["root", "add", dir.to_str().unwrap()]);
    b.ok(&["index"]);
    let listed: Value = serde_json::from_str(&b.ok(&["list", "--json"])).unwrap();
    let id = |end: &str| listed["documents"].as_array().unwrap().iter().find(|d| d["path"].as_str().unwrap().ends_with(end)).unwrap()["doc_id"].clone();
    let ask = [tool(1, "fouine_page_image", json!({"doc_id": id(".bmp"), "page": 1})), tool(2, "fouine_page_image", json!({"doc_id": id(".txt"), "page": 1}))];
    let (r, log, _) = b.session(&["mcp", "--stdio", "--page-images"], &ask);
    let content = &by_id(&r, 1)["result"]["content"];
    assert_eq!((&content[1]["type"], &content[1]["mimeType"]), (&json!("image"), &json!("image/webp")), "{r:?}");
    assert!(content[1]["data"].as_str().unwrap().starts_with("UklGR"), "« RIFF » en base64");
    let shown = &by_id(&r, 1)["result"]["structuredContent"];
    assert_eq!((&shown["width"], &shown["height"]), (&json!(1_568), &json!(8)));
    assert!(by_id(&r, 2)["result"]["content"][0]["text"].as_str().unwrap().contains("has no picture of its pages"), "{r:?}");
    assert!(log.contains(" page-images ") && !log.contains("schéma"), "{log}");
    let (r, _, _) = b.session(&["mcp", "--stdio"], &ask[..1]);
    assert_eq!(r[0]["error"]["code"], -32602, "sans l'option, l'outil n'existe pas");
}

#[test]
fn refus_avant_de_parler_et_index_absent() {
    let b = Bench::new();
    let o = b.run(&["mcp"]);
    assert_eq!(o.status.code(), Some(64));
    assert!(String::from_utf8_lossy(&o.stderr).contains("fouine mcp needs a transport: pass --stdio"));
    // Sans index, la poignée de main répond et chaque outil dit le geste ; rien n'est créé.
    let (r, _, code) = b.session(&["mcp", "--stdio"], &[rpc(1, "initialize", json!({"protocolVersion": "2025-06-18"})),
                                                       tool(2, "fouine_status", json!({}))]);
    assert_eq!(code, Some(0));
    assert_eq!(r[0]["result"]["protocolVersion"], "2025-06-18");
    assert!(r[1]["result"]["content"][0]["text"].as_str().unwrap().starts_with("no Fouine index at "));
    assert!(!b.db().parent().unwrap().exists());
    b.corpus();
    let o = b.run(&["mcp", "--stdio", "--folders", "Corpu"]);
    assert_eq!(o.status.code(), Some(64));
    assert_eq!(String::from_utf8_lossy(&o.stderr).trim(), "fouine: unknown folder “Corpu” — yours are: Corpus");
    let (r, _, _) = b.session(&["mcp", "--stdio", "--folders", "corpus", "--links", "--db", b.db().to_str().unwrap()], &[tool(1, "fouine_status", json!({}))]);
    assert_eq!(r[0]["result"]["structuredContent"]["scope"], json!({"folders": ["Corpus"]}));
    let quiet = b.command(&["mcp", "--stdio"]).env("FOUINE_MCP_LOG", "quiet").stdin(Stdio::null()).output().unwrap();
    assert!(quiet.status.success() && quiet.stderr.is_empty() && quiet.stdout.is_empty());
}

#[test]
fn un_signal_arrete_proprement() {
    let b = Bench::new();
    let mut child = b.command(&["mcp", "--stdio"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    let mut input = child.stdin.take().unwrap();
    writeln!(input, "{}", rpc(1, "ping", json!({}))).unwrap();
    let mut first = String::new();
    BufReader::new(child.stdout.take().unwrap()).read_line(&mut first).unwrap();
    assert!(first.contains("\"result\":{}"));
    rustix::process::kill_process(rustix::process::Pid::from_child(&child), rustix::process::Signal::TERM).unwrap();
    let o = child.wait_with_output().unwrap();
    assert_eq!(o.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&o.stderr).contains(" info signal SIGTERM - 0"));
}

#[test]
fn installer_et_voir_les_clients() {
    let b = Bench::new();
    fs::create_dir_all(b.home().join(".cursor")).unwrap();
    fs::create_dir_all(b.home().join(".codex")).unwrap();
    let dry = b.ok(&["mcp", "install", "--dry-run"]);
    assert!(dry.starts_with("binary: ") && dry.contains("(fouine is not on your PATH)"), "{dry}");
    assert!(dry.contains("claude-desktop: skipped (Claude Desktop is not installed)") && dry.contains("claude-code: skipped (claude CLI not found on PATH"));
    assert!(dry.contains(&format!("would write: {}", b.home().join(".cursor/mcp.json").display())) && dry.contains("[mcp_servers.fouine]"), "{dry}");
    assert!(!b.home().join(".cursor/mcp.json").exists());
    let done: Value = serde_json::from_str(&b.ok(&["mcp", "install", "--folders", "Livres,M2SU", "--json"])).unwrap();
    let states: Vec<_> = done.as_array().unwrap().iter().map(|r| format!("{}={}", r["client"].as_str().unwrap(), r["status"].as_str().unwrap())).collect();
    assert_eq!(states, ["claude-desktop=skipped", "claude-code=skipped", "cursor=installed", "codex=installed", "antigravity=skipped"]);
    assert!(done[1]["path"].is_null());
    let cursor: Value = serde_json::from_slice(&fs::read(b.home().join(".cursor/mcp.json")).unwrap()).unwrap();
    assert_eq!(cursor["mcpServers"]["fouine"]["args"], json!(["mcp", "--stdio", "--folders", "Livres,M2SU"]));
    let status = b.ok(&["mcp", "status"]);
    assert!(status.contains("cursor: configured (") && status.contains("mcp --stdio --folders Livres,M2SU)") && status.contains("antigravity: not installed"), "{status}");
    b.ok(&["mcp", "install", "--client", "cursor", "--page-images"]);
    let cursor: Value = serde_json::from_slice(&fs::read(b.home().join(".cursor/mcp.json")).unwrap()).unwrap();
    assert_eq!(cursor["mcpServers"]["fouine"]["args"], json!(["mcp", "--stdio", "--folders", "Livres,M2SU", "--page-images"]));
    let printed: Value = serde_json::from_str(&b.ok(&["mcp", "install", "--print", "--json"])).unwrap();
    assert_eq!(printed["args"], json!(["mcp", "--stdio"]));
    assert!(b.ok(&["mcp", "install", "--print"]).contains("table for a TOML configuration (Codex):\n[mcp_servers.fouine]\n"));
    // Claude Desktop, là où chaque système le range ; lui affiche les liens.
    let desktop = b.home().join(if cfg!(target_os = "macos") { "Library/Application Support/Claude" } else { ".config/Claude" });
    fs::create_dir_all(&desktop).unwrap();
    b.ok(&["mcp", "install", "--client", "claude-desktop"]);
    let desktop: Value = serde_json::from_slice(&fs::read(desktop.join("claude_desktop_config.json")).unwrap()).unwrap();
    assert_eq!(desktop["mcpServers"]["fouine"]["args"], json!(["mcp", "--stdio", "--links"]));
    // Aucun client configuré ni configurable : code 1.
    let nothing = Bench::new();
    assert_eq!(nothing.run(&["mcp", "install"]).status.code(), Some(1));
    assert_eq!(nothing.run(&["mcp", "install", "--client", "vscode"]).status.code(), Some(64));
}
