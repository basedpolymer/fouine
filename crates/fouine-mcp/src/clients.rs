//! La configuration des clients MCP de cette machine : `fouine mcp install` l'écrit,
//! `fouine mcp status` la lit sans rien toucher.
//!
//! Claude Code par sa commande `claude mcp` ; Cursor dans `~/.cursor/mcp.json` ; Codex dans
//! `$CODEX_HOME/config.toml` (`~/.codex`) ; Antigravity dans `~/.gemini/config/mcp_config.json`.
//! Claude Desktop dans `~/Library/Application Support/Claude` sur le Mac ; il n'a pas de version Linux
//! officielle, son dossier (`~/.config/Claude`, celui des portages) y manque, et il est sauté comme
//! tout client absent.
//!
//! Ce qu'on écrit : la seule entrée `fouine`. Les autres serveurs et réglages restent, les
//! autres clés de l'entrée aussi (un `env` posé à la main). Copie `.fouine-bak` d'abord,
//! écriture atomique, et l'aperçu ne montre jamais le fichier fusionné : `mcpServers` est là où
//! les autres serveurs rangent leurs jetons d'API, et un `--dry-run` finit dans des rapports de
//! bogue.
use serde_json::{Map, Value, json};
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Client { ClaudeDesktop, ClaudeCode, Cursor, Codex, Antigravity }

impl Client {
    /// L'ordre de `--client all` et des rapports.
    pub const ALL: [Self; 5] = [Self::ClaudeDesktop, Self::ClaudeCode, Self::Cursor, Self::Codex, Self::Antigravity];
    pub fn name(self) -> &'static str {
        match self {
            Self::ClaudeDesktop => "claude-desktop", Self::ClaudeCode => "claude-code", Self::Cursor => "cursor",
            Self::Codex => "codex", Self::Antigravity => "antigravity",
        }
    }
    fn product(self) -> &'static str {
        match self {
            Self::ClaudeDesktop => "Claude Desktop", Self::ClaudeCode => "Claude Code", Self::Cursor => "Cursor",
            Self::Codex => "Codex", Self::Antigravity => "Antigravity",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome { Installed, Already, Skipped, DryRun, Failed }

impl Outcome {
    pub fn name(self) -> &'static str {
        match self { Self::Installed => "installed", Self::Already => "already", Self::Skipped => "skipped", Self::DryRun => "dry_run", Self::Failed => "failed" }
    }
    /// Configuré, déjà configuré, ou essai à blanc.
    pub fn is_success(self) -> bool { matches!(self, Self::Installed | Self::Already | Self::DryRun) }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    pub client: &'static str,
    pub outcome: Outcome,
    pub path: Option<String>,
    pub reason: String,
    /// La seule entrée écrite, jamais le document fusionné.
    pub preview: Option<String>,
}

impl Report {
    fn new(c: Client, outcome: Outcome, path: Option<&Path>, reason: String) -> Self {
        Self { client: c.name(), outcome, path: path.map(|p| p.to_string_lossy().into_owned()), reason, preview: None }
    }
    /// Rien du contenu des fichiers.
    pub fn json(&self) -> Value { json!({"client": self.client, "status": self.outcome.name(), "path": self.path, "reason": self.reason}) }
}

/// Où chaque client range sa configuration, et la commande de Claude Code.
#[derive(Debug, Clone)]
pub struct Places { /// Le dossier de réglages des applications, où Claude Desktop a le sien.
    pub config: PathBuf, pub home: PathBuf, pub codex: PathBuf, pub claude: Option<PathBuf> }

fn absolute_var(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).map(PathBuf::from).filter(|p| p.is_absolute())
}

impl Places {
    pub fn from_env() -> Self {
        let home = fouine_core::paths::home();
        #[cfg(target_os = "macos")]
        let config = home.join("Library/Application Support");
        #[cfg(not(target_os = "macos"))]
        let config = absolute_var("XDG_CONFIG_HOME").unwrap_or_else(|| home.join(".config"));
        Self { config,
               codex: absolute_var("CODEX_HOME").unwrap_or_else(|| home.join(".codex")),
               claude: which("claude", std::env::var_os("PATH").as_deref()), home }
    }
    fn claude_desktop(&self) -> PathBuf { self.config.join("Claude") }
    fn cursor(&self) -> PathBuf { self.home.join(".cursor") }
    /// Le dossier partagé par Antigravity, l'IDE et sa commande.
    fn antigravity(&self) -> PathBuf { self.home.join(".gemini/config") }
}

/// Le premier exécutable de ce nom dans le `PATH` ; les dossiers relatifs ne comptent pas.
pub fn which(name: &str, path: Option<&OsStr>) -> Option<PathBuf> {
    std::env::split_paths(path?).filter(|d| d.is_absolute()).map(|d| d.join(name)).find(|p| {
        use std::os::unix::fs::PermissionsExt;
        fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    })
}

/// Le programme à inscrire, et pourquoi lui.
#[derive(Debug, Clone, PartialEq)]
pub struct Binary { pub path: String, pub reason: String }

/// Le `fouine` du `PATH` quand c'est ce programme-ci : ce chemin-là survit aux mises à jour,
/// celui d'un dossier de compilation non. Sinon le programme lui-même.
pub fn resolve_binary(current: &Path, path: Option<&OsStr>) -> Binary {
    let real = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    let here = current.to_string_lossy().into_owned();
    match which("fouine", path) {
        Some(p) if real(&p) == real(current) => Binary { path: p.to_string_lossy().into_owned(), reason: "on your PATH, survives updates".into() },
        Some(p) => Binary { path: here, reason: format!("the fouine on your PATH is a different binary: {}", real(&p).display()) },
        None => Binary { path: here, reason: "fouine is not on your PATH".into() },
    }
}

/// Le périmètre est écrit dans la configuration du client : c'est elle qui relance le serveur.
/// `--links` pour une application qui affiche les liens cliquables, `--page-images` quand
/// l'utilisateur permet l'image d'une page.
pub fn server_args(folders: &[String], links: bool, images: bool) -> Vec<String> {
    let mut args = vec!["mcp".to_owned(), "--stdio".to_owned()];
    let kept: Vec<_> = folders.iter().filter(|f| !f.is_empty()).map(String::as_str).collect();
    if !kept.is_empty() { args.extend(["--folders".to_owned(), kept.join(",")]); }
    if links { args.push("--links".into()); }
    if images { args.push(PAGE_IMAGES.into()); }
    args
}

const PAGE_IMAGES: &str = "--page-images";

/// Ce que `install` doit écrire. Une chose non dite garde ce que la configuration porte déjà.
#[derive(Debug, Clone, Copy, Default)]
pub struct Wanted<'a> { pub folders: &'a [String], pub images: Option<bool> }

impl Wanted<'_> {
    fn over(&self, existing: &[String]) -> (Vec<String>, bool) {
        let folders = if self.folders.is_empty() { folders_in_args(existing).unwrap_or_default() } else { self.folders.to_vec() };
        (folders, self.images.unwrap_or_else(|| existing.iter().any(|a| a == PAGE_IMAGES)))
    }
}

/// Le périmètre déjà écrit : une réinstallation sans `--folders` ne doit pas rouvrir en grand
/// un serveur que l'utilisateur avait restreint.
pub fn folders_in_args(args: &[String]) -> Option<Vec<String>> {
    let i = args.iter().position(|a| a == "--folders")?;
    let kept = crate::folder_labels(std::slice::from_ref(args.get(i + 1)?));
    (!kept.is_empty()).then_some(kept)
}

fn serving(folders: &[String]) -> String {
    if folders.is_empty() { "already configured".into() } else { format!("already configured (serving {})", folders.join(", ")) }
}

pub fn install(only: Option<Client>, places: &Places, binary: &str, wanted: Wanted, dry_run: bool) -> Vec<Report> {
    let clients = only.map_or_else(|| Client::ALL.to_vec(), |c| vec![c]);
    clients.into_iter().map(|c| match c {
        Client::ClaudeDesktop => json_client(c, &places.claude_desktop(), "claude_desktop_config.json", binary, wanted, true, dry_run),
        Client::ClaudeCode => claude_code(places, binary, wanted, dry_run),
        Client::Cursor => json_client(c, &places.cursor(), "mcp.json", binary, wanted, false, dry_run),
        Client::Codex => codex(&places.codex, binary, wanted, dry_run),
        Client::Antigravity => json_client(c, &places.antigravity(), "mcp_config.json", binary, wanted, false, dry_run),
    }).collect()
}

fn preview(entry: &Value) -> String { serde_json::to_string_pretty(&json!({"mcpServers": {"fouine": entry}})).expect("du JSON") }

/// Un fichier vide est une configuration vide : Antigravity crée le sien à zéro octet.
fn json_object(bytes: &[u8]) -> Option<Map<String, Value>> {
    if bytes.trim_ascii().is_empty() { return Some(Map::new()) }
    match serde_json::from_slice(bytes) { Ok(Value::Object(m)) => Some(m), _ => None }
}

fn json_client(c: Client, dir: &Path, name: &str, binary: &str, asked: Wanted, links: bool, dry_run: bool) -> Report {
    let file = dir.join(name);
    if !dir.is_dir() { return Report::new(c, Outcome::Skipped, Some(&file), format!("{} is not installed", c.product())) }
    let fail = |why: String| Report::new(c, Outcome::Failed, Some(&file), why);
    let mut root = Map::new();
    if file.exists() {
        let Ok(bytes) = fs::read(&file) else { return fail(format!("cannot read {}", file.display())) };
        match json_object(&bytes) { Some(m) => root = m, None => return fail(format!("invalid JSON in {}", file.display())) }
    }
    let mut servers = match root.remove("mcpServers") { Some(Value::Object(m)) => m, _ => Map::new() };
    let mut entry = match servers.remove("fouine") { Some(Value::Object(m)) => m, _ => Map::new() };
    let existing: Option<Vec<String>> = entry.get("args").and_then(Value::as_array).and_then(|a| a.iter().map(|v| v.as_str().map(str::to_owned)).collect());
    let (folders, images) = asked.over(existing.as_deref().unwrap_or_default());
    let wanted = server_args(&folders, links, images);
    if entry.get("command").and_then(Value::as_str) == Some(binary) && existing.as_ref() == Some(&wanted) {
        return Report::new(c, Outcome::Already, Some(&file), serving(&folders));
    }
    entry.insert("command".into(), binary.into());
    entry.insert("args".into(), json!(wanted));
    let entry = Value::Object(entry);
    servers.insert("fouine".into(), entry.clone());
    root.insert("mcpServers".into(), Value::Object(servers));
    let text = serde_json::to_string_pretty(&root).expect("du JSON") + "\n";
    let mut out = if dry_run {
        Report::new(c, Outcome::DryRun, Some(&file), format!("would update configuration in {}", file.display()))
    } else {
        match write_atomically(&file, text.as_bytes()) {
            Ok(()) => Report::new(c, Outcome::Installed, Some(&file), format!("installed in {}", file.display())),
            Err(e) => return fail(format!("failed to write {}: {e}", file.display())),
        }
    };
    out.preview = Some(preview(&entry));
    out
}

/// Copie `.fouine-bak` de l'ancien, puis un fichier neuf à côté, renommé par-dessus. Un lien
/// symbolique (une configuration rangée avec ses dotfiles) est suivi, pas remplacé.
fn write_atomically(file: &Path, bytes: &[u8]) -> io::Result<()> {
    let file = if file.exists() { file.canonicalize()? } else { file.to_path_buf() };
    let dir = file.parent().ok_or_else(|| io::Error::other("no parent folder"))?;
    let temp = dir.join(format!(".fouine-cfg-tmp-{}", std::process::id()));
    if file.exists() {
        let mut backup = file.clone().into_os_string();
        backup.push(".fouine-bak");
        fs::copy(&file, &backup)?;
    }
    let written = fs::write(&temp, bytes).and_then(|()| match fs::metadata(&file) {
        // Les droits de l'ancien : ces fichiers portent parfois les jetons d'autres serveurs.
        Ok(m) => fs::set_permissions(&temp, m.permissions()),
        Err(_) => Ok(()),
    }).and_then(|()| fs::rename(&temp, &file));
    if written.is_err() { let _ = fs::remove_file(&temp); }
    written
}

// Codex : sans bibliothèque TOML. On n'écrit qu'UNE table, remplacée ligne à ligne si elle est
// là, ajoutée à la fin sinon ; tout le reste du fichier reste au caractère près, sous-tables de
// `fouine` comprises (`[mcp_servers.fouine.env]`).

/// La table, sous la forme de `codex mcp add <nom> -- <commande> <arguments>`.
pub fn codex_block(binary: &str, args: &[String]) -> String {
    let args: Vec<_> = args.iter().map(|a| toml_string(a)).collect();
    format!("[mcp_servers.fouine]\ncommand = {}\nargs = [{}]\n", toml_string(binary), args.join(", "))
}

fn toml_string(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '\\' => out += "\\\\", '"' => out += "\\\"", '\n' => out += "\\n", '\t' => out += "\\t",
            c if c.is_control() => out += &format!("\\u{:04X}", c as u32),
            c => out.push(c),
        }
    }
    out + "\""
}

/// `[mcp_servers . "fouine"]` vaut `[mcp_servers.fouine]`.
fn toml_header(line: &str) -> Option<String> {
    let inner = line.trim().strip_prefix('[')?.trim_start_matches('[');
    let inner = &inner[..inner.find(']')?];
    Some(inner.split('.').map(|p| p.trim().trim_matches(['"', '\''])).collect::<Vec<_>>().join("."))
}

/// De l'en-tête de la table à la ligne qui précède l'en-tête suivant, quel qu'il soit.
fn codex_range(lines: &[&str]) -> Option<Range<usize>> {
    let start = lines.iter().position(|l| toml_header(l).as_deref() == Some("mcp_servers.fouine"))?;
    let end = lines[start + 1..].iter().position(|l| toml_header(l).is_some()).map_or(lines.len(), |i| start + 1 + i);
    Some(start..end)
}

/// `command` et `args` sur une ligne, la forme qu'écrivent `mcp install` et `codex mcp add`.
/// Une forme exotique ne se lit pas : la table passe pour différente et se réécrit.
fn codex_entry(block: &[&str]) -> (Option<String>, Option<Vec<String>>) {
    let (mut command, mut args) = (None, None);
    for line in block {
        let Some((key, value)) = line.split_once('=') else { continue };
        let value = value.trim();
        match key.trim() {
            "command" => command = toml_unquote(value),
            "args" => if let Some(inner) = value.strip_prefix('[').and_then(|v| v.rsplit_once(']')).map(|v| v.0) {
                let parts: Vec<_> = inner.split(',').map(str::trim).filter(|p| !p.is_empty()).collect();
                args = parts.iter().map(|p| toml_unquote(p)).collect();
            },
            _ => {}
        }
    }
    (command, args)
}

fn toml_unquote(v: &str) -> Option<String> {
    let inner = v.strip_prefix('"')?.strip_suffix('"')?;
    let (mut out, mut escaped) = (String::new(), false);
    for c in inner.chars() {
        if escaped {
            out.push(match c { 'n' => '\n', 't' => '\t', c => c });
            escaped = false;
        } else if c == '\\' { escaped = true; } else { out.push(c); }
    }
    (!escaped).then_some(out)
}

fn codex(dir: &Path, binary: &str, asked: Wanted, dry_run: bool) -> Report {
    let c = Client::Codex;
    let file = dir.join("config.toml");
    if !dir.is_dir() { return Report::new(c, Outcome::Skipped, Some(&file), format!("{} is not installed", c.product())) }
    let fail = |why: String| Report::new(c, Outcome::Failed, Some(&file), why);
    let text = if file.exists() {
        match fs::read_to_string(&file) { Ok(t) => t, Err(_) => return fail(format!("cannot read {}", file.display())) }
    } else { String::new() };
    let lines: Vec<&str> = text.split('\n').collect();
    let range = codex_range(&lines);
    let (command, existing) = range.clone().map(|r| codex_entry(&lines[r])).unwrap_or_default();
    let (folders, images) = asked.over(existing.as_deref().unwrap_or_default());
    let wanted = server_args(&folders, false, images);
    if range.is_some() && command.as_deref() == Some(binary) && existing.as_ref() == Some(&wanted) {
        return Report::new(c, Outcome::Already, Some(&file), serving(&folders));
    }
    // `mcp_servers = { … }` : TOML interdit d'y ajouter une table après coup. On ne devine pas.
    if range.is_none() && lines.iter().any(|l| l.trim().strip_prefix("mcp_servers").is_some_and(|r| r.trim_start().starts_with('='))) {
        return fail(format!("mcp_servers is an inline table in {}; add the fouine server there by hand", file.display()));
    }
    let block = codex_block(binary, &wanted);
    let updated = match range {
        Some(r) => {
            let mut kept: Vec<&str> = lines.clone();
            // Les trois lignes, puis une vide : avant l'en-tête suivant elle sépare les tables,
            // en fin de fichier elle vaut le saut de ligne final.
            kept.splice(r, block.lines().chain([""]));
            kept.join("\n")
        }
        None if text.is_empty() => block.clone(),
        None => {
            let gap = if text.ends_with("\n\n") { "" } else if text.ends_with('\n') { "\n" } else { "\n\n" };
            format!("{text}{gap}{block}")
        }
    };
    let mut out = if dry_run {
        Report::new(c, Outcome::DryRun, Some(&file), format!("would update configuration in {}", file.display()))
    } else {
        match write_atomically(&file, updated.as_bytes()) {
            Ok(()) => Report::new(c, Outcome::Installed, Some(&file), format!("installed in {}", file.display())),
            Err(e) => return fail(format!("failed to write {}: {e}", file.display())),
        }
    };
    out.preview = Some(block);
    out
}

/// Ce que `claude mcp get fouine` dit de l'entrée : `Scope:`, `Command:`, `Args:`.
struct ClaudeEntry { scope: String, command: String, args: String, lines: Vec<String> }

fn claude_get(claude: &Path) -> io::Result<Option<ClaudeEntry>> {
    let o = Command::new(claude).args(["mcp", "get", "fouine"]).stdin(Stdio::null()).output()?;
    if !o.status.success() { return Ok(None) }
    let lines: Vec<String> = String::from_utf8_lossy(&o.stdout).lines().map(|l| l.trim().to_owned())
        .filter(|l| l.starts_with("Scope:") || l.starts_with("Command:") || l.starts_with("Args:")).collect();
    let field = |k: &str| lines.iter().find_map(|l| l.strip_prefix(k)).map_or(String::new(), |v| v.trim().to_owned());
    Ok(Some(ClaudeEntry { scope: field("Scope:"), command: field("Command:"), args: field("Args:"), lines }))
}

fn claude_code(places: &Places, binary: &str, asked: Wanted, dry_run: bool) -> Report {
    let c = Client::ClaudeCode;
    let add = |args: &[String]| format!("claude mcp add --scope user fouine -- {binary} {}", args.join(" "));
    let Some(claude) = &places.claude else {
        return Report::new(c, Outcome::Skipped, None, format!("claude CLI not found on PATH — run manually: {}", add(&server_args(asked.folders, false, asked.images == Some(true)))));
    };
    let report = |o, why: String| Report::new(c, o, Some(claude), why);
    let run = |args: &[&str]| Command::new(claude).args(args).stdin(Stdio::null()).output();
    let existing = match claude_get(claude) { Ok(e) => e, Err(e) => return report(Outcome::Failed, format!("could not execute claude: {e}")) };
    let written: Vec<String> = existing.iter().flat_map(|e| e.args.split(' ')).map(str::to_owned).collect();
    let (folders, images) = asked.over(&written);
    let wanted = server_args(&folders, false, images);
    if let Some(e) = &existing {
        if e.command == binary && e.args == wanted.join(" ") { return report(Outcome::Already, serving(&folders)) }
        // Une entrée de projet ou locale appartient à ce projet : on ne la remplace pas d'ici.
        if !e.scope.starts_with("User") { return report(Outcome::Already, format!("already configured ({}); not changed", e.scope)) }
        if dry_run { return report(Outcome::DryRun, format!("would run: claude mcp remove --scope user fouine, then {}", add(&wanted))) }
        match run(&["mcp", "remove", "--scope", "user", "fouine"]) {
            Ok(o) if o.status.success() => {}
            Ok(o) => return report(Outcome::Failed, format!("claude mcp remove failed (exit code {}): {}", o.status.code().unwrap_or(-1),
                                                            String::from_utf8_lossy(&o.stderr).trim())),
            Err(e) => return report(Outcome::Failed, format!("could not execute claude: {e}")),
        }
    } else if dry_run {
        return report(Outcome::DryRun, format!("would run: {}", add(&wanted)));
    }
    let mut args = vec!["mcp", "add", "--scope", "user", "fouine", "--", binary];
    args.extend(wanted.iter().map(String::as_str));
    match run(&args) {
        Ok(o) if o.status.success() => report(Outcome::Installed, "configured via claude mcp add".into()),
        Ok(o) => report(Outcome::Failed, format!("claude mcp add failed (exit code {}): {}", o.status.code().unwrap_or(-1),
                                                 String::from_utf8_lossy(&o.stderr).trim())),
        Err(e) => report(Outcome::Failed, format!("could not execute claude: {e}")),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State { Configured, NotConfigured, NotInstalled, Unreadable }

impl State {
    pub fn name(self) -> &'static str {
        match self { Self::Configured => "configured", Self::NotConfigured => "not_configured", Self::NotInstalled => "not_installed", Self::Unreadable => "unreadable" }
    }
}

/// Ce qu'une configuration dit de Fouine.
#[derive(Debug, Clone, PartialEq)]
pub struct Presence { pub client: &'static str, pub state: State, pub command: Option<Vec<String>>, pub detail: Option<String> }

impl Presence {
    fn new(client: &'static str, state: State) -> Self { Self { client, state, command: None, detail: None } }

    pub fn json(&self) -> Value {
        let mut out = json!({"client": self.client, "state": self.state.name()});
        if let Some(c) = &self.command { out["command"] = json!(c); }
        if let Some(d) = &self.detail { out["detail"] = d.as_str().into(); }
        out
    }

    pub fn describe(&self) -> String {
        let mut out = match self.state {
            State::Configured => {
                let word = if self.client == EXTENSION { "installed" } else { "configured" };
                self.command.as_ref().map_or_else(|| word.to_owned(), |c| format!("{word} ({})", c.join(" ")))
            }
            State::NotConfigured if self.client == Client::ClaudeDesktop.name() => "not in claude_desktop_config.json".into(),
            State::NotConfigured => format!("not configured — `fouine mcp install --client {}`", self.client),
            State::NotInstalled => "not installed".into(),
            State::Unreadable => "unreadable".into(),
        };
        if let Some(d) = &self.detail { out += &format!(" · {d}"); }
        out
    }
}

/// L'extension `.mcpb` de Claude Desktop, qui ne sert que lui.
pub const EXTENSION: &str = "claude-desktop-extension";

/// Lecture seule : `claude mcp get` est la seule commande lancée, et elle n'écrit rien.
pub fn inspect(places: &Places) -> Vec<Presence> {
    let desktop = places.claude_desktop();
    let antigravity = places.antigravity();
    vec![
        inspect_json(Client::ClaudeDesktop, &desktop, "claude_desktop_config.json"),
        extension(&desktop),
        match &places.claude {
            None => Presence::new(Client::ClaudeCode.name(), State::NotInstalled),
            Some(claude) => match claude_get(claude) {
                Err(_) => Presence { detail: Some(format!("could not run {} mcp get fouine", claude.display())),
                                     ..Presence::new(Client::ClaudeCode.name(), State::Unreadable) },
                Ok(None) => Presence::new(Client::ClaudeCode.name(), State::NotConfigured),
                Ok(Some(e)) => Presence { detail: (!e.lines.is_empty()).then(|| e.lines.join(" · ")),
                                          ..Presence::new(Client::ClaudeCode.name(), State::Configured) },
            },
        },
        inspect_json(Client::Cursor, &places.cursor(), "mcp.json"),
        inspect_codex(&places.codex),
        inspect_json(Client::Antigravity, &antigravity, "mcp_config.json"),
    ]
}

fn inspect_json(c: Client, dir: &Path, name: &str) -> Presence {
    let file = dir.join(name);
    if !dir.is_dir() { return Presence::new(c.name(), State::NotInstalled) }
    if !file.exists() { return Presence::new(c.name(), State::NotConfigured) }
    let Some(root) = fs::read(&file).ok().and_then(|b| json_object(&b)).map(Value::Object) else {
        return Presence { detail: Some(format!("invalid JSON in {}", file.display())), ..Presence::new(c.name(), State::Unreadable) };
    };
    let Some(entry) = root["mcpServers"]["fouine"].as_object() else { return Presence::new(c.name(), State::NotConfigured) };
    let mut command = vec![entry.get("command").and_then(Value::as_str).unwrap_or("?").to_owned()];
    command.extend(entry.get("args").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_owned));
    Presence { command: Some(command), detail: (entry.get("disabled") == Some(&Value::Bool(true))).then(|| format!("disabled in {name}")),
               ..Presence::new(c.name(), State::Configured) }
}

/// Un dossier `Claude Extensions/<id>.fouine`, son réglage `isEnabled` à côté. La version, pas la
/// commande : une extension restée en arrière du programme est le cas à voir.
fn extension(desktop: &Path) -> Presence {
    let folder = desktop.join("Claude Extensions");
    let Some(id) = fs::read_dir(&folder).ok().into_iter().flatten().flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned()).find(|n| n.ends_with(".fouine")) else {
        return Presence::new(EXTENSION, State::NotInstalled);
    };
    let read = |p: PathBuf| fs::read(p).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()).unwrap_or_default();
    let manifest = read(folder.join(&id).join("manifest.json"));
    let settings = read(desktop.join("Claude Extensions Settings").join(format!("{id}.json")));
    let mut detail = format!("version {}", manifest["version"].as_str().unwrap_or("?"));
    if settings["isEnabled"] == false { detail += ", disabled in Claude Desktop"; }
    Presence { detail: Some(detail), ..Presence::new(EXTENSION, State::Configured) }
}

fn inspect_codex(dir: &Path) -> Presence {
    let c = Client::Codex.name();
    if !dir.is_dir() { return Presence::new(c, State::NotInstalled) }
    let Ok(text) = fs::read_to_string(dir.join("config.toml")) else { return Presence::new(c, State::NotConfigured) };
    let lines: Vec<&str> = text.split('\n').collect();
    let Some(r) = codex_range(&lines) else { return Presence::new(c, State::NotConfigured) };
    let (command, args) = codex_entry(&lines[r]);
    let mut all = vec![command.unwrap_or_else(|| "?".into())];
    all.extend(args.unwrap_or_default());
    Presence { command: Some(all), ..Presence::new(c, State::Configured) }
}

#[cfg(test)]
mod tests;
