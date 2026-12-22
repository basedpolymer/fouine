//! `fouine mcp` : le serveur d'un assistant, et la configuration de ses clients. Contrat :
//! docs/mcp.md. Cette commande n'ouvre pas l'index comme les autres : jamais en écriture,
//! jamais créé, et c'est `fouine-mcp` qui l'ouvre, tard.
use crate::{expand, out, say, service, usage};
use clap::{Args, Subcommand, ValueEnum};
use fouine_core::{Result, paths};
use fouine_mcp::clients::{self, Client, Outcome, Places};
use fouine_mcp::{Options, folder_labels, wire};
use serde_json::json;

const ABOUT: &str = "\
Read-only Model Context Protocol server, speaking JSON-RPC over standard input and output. It never writes to the index, \
never starts an indexing pass, and never returns the original files.

To configure your clients in one go (see `fouine mcp install --help`):
  fouine mcp install
To see where Fouine is set up:
  fouine mcp status
Claude Code, by hand:
  claude mcp add --scope user fouine -- fouine mcp --stdio

--folders restricts the server to some of the indexed roots: anything else is invisible to it, including by doc_id. To keep \
a folder out of the index altogether, use `fouine root ignore add` or a .fouineignore file at the top of the root.

The assistant receives text only, unless the server runs with --page-images.

The log goes to standard error only; FOUINE_MCP_LOG=quiet|info|debug sets how much of it. See docs/mcp.md.";

#[derive(Args)]
#[command(after_help = ABOUT, args_conflicts_with_subcommands = true)]
pub struct McpArgs {
    #[command(subcommand)] command: Option<McpCommand>,
    /// Speak MCP on standard input and output. Required (it is the only transport)
    #[arg(long)] stdio: bool,
    /// Index to serve. Defaults to FOUINE_DB, then the standard location
    #[arg(long)] db: Option<String>,
    /// Only serve these roots, by label, separated by commas (for example: --folders Livres,M2SU). Repeatable.
    /// Everything else is invisible to this server, including by doc_id
    #[arg(long, value_name = "LABELS", num_args = 1..)] folders: Vec<String>,
    /// Give each document its fouine:// link, for an app that shows links as clickable (Claude Desktop)
    #[arg(long)] links: bool,
    /// Add the fouine_page_image tool: the picture of one page, for a figure or a formula. An online assistant sends that
    /// picture to its provider
    #[arg(long)] page_images: bool,
}

#[derive(Subcommand)]
enum McpCommand {
    /// Configure MCP clients (Claude Desktop, Claude Code, Cursor, Codex, Antigravity)
    #[command(after_help = INSTALL_ABOUT)]
    Install(InstallArgs),
    /// Show which MCP clients are set up to use Fouine. Writes nothing
    #[command(after_help = "Reads the same configurations as `fouine mcp install` and the Claude Desktop extension. The extension \
                            serves Claude Desktop only: Claude Code needs its own entry (`fouine mcp install --client claude-code`).")]
    Status { /// JSON output
             #[arg(long)] json: bool },
}

#[cfg(target_os = "macos")]
const INSTALL_ABOUT: &str = "\
Configures the local MCP clients to use Fouine: Claude Desktop (~/Library/Application Support/Claude/claude_desktop_config.json), \
Claude Code (claude mcp add), Cursor (~/.cursor/mcp.json), Codex ($CODEX_HOME/config.toml, ~/.codex by default) and Antigravity \
(~/.gemini/config/mcp_config.json). A client that is not installed is skipped; other servers and settings are kept. The `fouine` \
found on your PATH is registered when it is this program, so the configuration survives updates. Quit and reopen Claude Desktop \
afterwards.";
#[cfg(not(target_os = "macos"))]
const INSTALL_ABOUT: &str = "\
Configures the local MCP clients to use Fouine: Claude Code (claude mcp add), Cursor (~/.cursor/mcp.json), Codex \
($CODEX_HOME/config.toml, ~/.codex by default), Antigravity (~/.gemini/config/mcp_config.json) and Claude Desktop \
(~/.config/Claude/claude_desktop_config.json; it has no official Linux version, so it is usually skipped). A client that is not \
installed is skipped; other servers and settings are kept. The `fouine` found on your PATH is registered when it is this \
program, so the configuration survives updates.";

#[derive(Clone, Copy, ValueEnum)]
enum Target { All, ClaudeDesktop, ClaudeCode, Cursor, Codex, Antigravity }

#[derive(Args)]
struct InstallArgs {
    /// Target client
    #[arg(long, default_value = "all")] client: Target,
    /// Write --folders into each client configuration, so the server only ever serves these roots. Without it, a scope already
    /// written in a configuration is kept
    #[arg(long, value_name = "LABELS", num_args = 1..)] folders: Vec<String>,
    /// Write --page-images into each client configuration: the assistant may then ask for the picture of a page, which an
    /// online assistant sends to its provider. Without it, what a configuration already says is kept
    #[arg(long, overrides_with = "no_page_images")] page_images: bool,
    /// Take --page-images back out of each client configuration
    #[arg(long)] no_page_images: bool,
    /// Show what would be written without modifying any file
    #[arg(long)] dry_run: bool,
    /// Print the server entry (command and arguments) for a client that is not listed, and write nothing. With --json, a single
    /// object {"command", "args"}
    #[arg(long)] print: bool,
    /// JSON output
    #[arg(long)] json: bool,
}

pub fn mcp(a: McpArgs) -> Result<()> {
    match a.command {
        Some(McpCommand::Install(i)) => install(i),
        Some(McpCommand::Status { json }) => status(json),
        None => serve(a),
    }
}

fn serve(a: McpArgs) -> Result<()> {
    // Exigé alors qu'il n'y a pas d'autre transport : en ajouter un ne changera le sens d'aucune
    // invocation existante.
    if !a.stdio { return usage("fouine mcp needs a transport: pass --stdio (it is the transport every MCP client uses for a local server)") }
    let database = a.db.as_deref().filter(|d| !d.is_empty()).map_or_else(paths::database, expand);
    let folders = folder_labels(&a.folders);
    // Une étiquette mal écrite, sur un index lisible MAINTENANT, est une faute d'usage : le
    // serveur ne servirait rien. Index illisible : chaque outil dira la phrase, plus tard.
    if let Some(refusal) = fouine_mcp::scope_refusal(&database, &folders) { return usage(refusal) }
    let opts = Options { log: wire::Level::from_env(), folders, links: a.links, page_images: a.page_images.then(fouine_core::paths::this_program),
                         service_unit: service::file(), ..Options::new(database) };
    fouine_mcp::run(opts).map_err(|e| fouine_core::FouineError::Database(format!("the assistant server stopped: {e}")))
}

fn shown(path: &str, args: &[String]) -> String {
    std::iter::once(path).chain(args.iter().map(String::as_str)).map(|w| {
        if !w.is_empty() && w.chars().all(|c| c.is_ascii_alphanumeric() || "/._-,=:+@%".contains(c)) { w.to_owned() }
        else { format!("'{}'", w.replace('\'', "'\\''")) }
    }).collect::<Vec<_>>().join(" ")
}

fn install(a: InstallArgs) -> Result<()> {
    let folders = folder_labels(&a.folders);
    let here = std::env::current_exe().map_err(|e| fouine_core::FouineError::Usage(format!("cannot find the fouine program: {e}")))?;
    let binary = clients::resolve_binary(&here, std::env::var_os("PATH").as_deref());
    let images = match (a.page_images, a.no_page_images) { (true, _) => Some(true), (_, true) => Some(false), _ => None };
    if a.print {
        // Pour un client que la commande ne connaît pas : rien n'est écrit, aucun client requis.
        let args = clients::server_args(&folders, false, images == Some(true));
        if a.json {
            out::json(&json!({"command": binary.path, "args": args}));
            return Ok(());
        }
        say!("binary: {} ({})", binary.path, binary.reason);
        say!("command line: {}", shown(&binary.path, &args));
        say!("entry for an mcpServers-style configuration (Claude Desktop, Cursor, Antigravity, Gemini CLI, Windsurf…):");
        say!("{}", serde_json::to_string_pretty(&json!({"mcpServers": {"fouine": {"command": binary.path, "args": args}}})).expect("du JSON"));
        say!("table for a TOML configuration (Codex):");
        out::write(clients::codex_block(&binary.path, &args).as_bytes());
        return Ok(());
    }
    let only = match a.client {
        Target::All => None, Target::ClaudeDesktop => Some(Client::ClaudeDesktop), Target::ClaudeCode => Some(Client::ClaudeCode),
        Target::Cursor => Some(Client::Cursor), Target::Codex => Some(Client::Codex), Target::Antigravity => Some(Client::Antigravity),
    };
    let reports = clients::install(only, &Places::from_env(), &binary.path, clients::Wanted { folders: &folders, images }, a.dry_run);
    if a.json {
        out::json(&reports.iter().map(clients::Report::json).collect());
    } else {
        say!("binary: {} ({})", binary.path, binary.reason);
        for r in &reports {
            match r.outcome {
                Outcome::Skipped => {
                    say!("{}: skipped ({})", r.client, r.reason);
                    if r.client == Client::ClaudeCode.name() {
                        say!("  To configure manually, run:\n  claude mcp add --scope user fouine -- {}", shown(&binary.path, &clients::server_args(&folders, false, images == Some(true))));
                    }
                }
                Outcome::Failed => say!("{}: failed ({})", r.client, r.reason),
                Outcome::DryRun => {
                    say!("{}: {}", r.client, r.reason);
                    if let (Some(p), Some(preview)) = (&r.path, &r.preview) { say!("would write: {p}\n{}", preview.trim_end()); }
                }
                _ => say!("{}: {}", r.client, r.reason),
            }
        }
    }
    if !reports.iter().any(|r| r.outcome.is_success()) { std::process::exit(1) }
    Ok(())
}

fn status(as_json: bool) -> Result<()> {
    let found = clients::inspect(&Places::from_env());
    if as_json {
        out::json(&found.iter().map(clients::Presence::json).collect());
        return Ok(());
    }
    for p in &found { say!("{}: {}", p.client, p.describe()); }
    let desktop = found.iter().any(|p| p.client == clients::EXTENSION && p.state == clients::State::Configured);
    let code = found.iter().find(|p| p.client == Client::ClaudeCode.name());
    if desktop && code.is_some_and(|c| c.state == clients::State::NotConfigured) {
        say!("note: the Claude Desktop extension does not serve Claude Code; run `fouine mcp install --client claude-code`");
    }
    Ok(())
}
