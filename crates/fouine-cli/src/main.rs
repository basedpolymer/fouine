//! La commande `fouine`. Sortie en anglais, contrat dans docs/cli.md.
mod config;
mod daemon;
mod index;
mod licenses;
mod maintain;
mod mcp;
mod models;
mod ocr;
mod names;
mod open;
mod out;
mod roots;
mod search;
mod service;
mod signe;
mod sources;
mod status;
mod why;

use clap::{CommandFactory, Parser, Subcommand, error::ErrorKind};
use fouine_core::{FouineError, Result, Store, paths};
use std::path::PathBuf;
use std::process::exit;

#[derive(Parser)]
#[command(name = "fouine", version, propagate_version = true, about = "Full-text search in your documents, down to the page.",
          after_help = "A read never creates an index: start with `fouine root add <folder>`, then `fouine index`.")]
struct Cli { #[command(subcommand)] command: Command }

#[derive(Subcommand)]
enum Command {
    /// Manage the indexed folders, and what Fouine skips in them
    Root(roots::RootArgs),
    /// Manage volumes (the external drive case)
    Volume(roots::VolumeArgs),
    /// Walk the folders and update the document table
    Crawl(index::CrawlArgs),
    /// Extract the text of the documents found
    Extract(index::ExtractArgs),
    /// Walk the folders, then extract what is new
    Index(index::IndexArgs),
    /// Read the scans and listen to the recordings that are waiting
    Ocr(ocr::OcrArgs),
    /// The recognition models: list, install, remove
    Models(models::ModelsArgs),
    /// Index the flashcards of Anki, and the notes of Apple Notes and Bear on a Mac
    Sources(sources::SourcesArgs),
    /// Search the index
    Search(Box<search::SearchArgs>),
    /// Find any file of this computer by its name
    Names(names::NamesArgs),
    /// Open a document at the right page
    Open(open::OpenArgs),
    /// Browse the indexed documents, without searching
    List(search::ListArgs),
    /// Read the indexed text of one page
    Read(search::ReadArgs),
    /// Say why a file is, or is not, in the index
    Why(why::WhyArgs),
    /// Read and write the settings shared by every Fouine program
    Config(config::ConfigArgs),
    /// State of the index and of the folders
    Status(status::StatusArgs),
    /// Diagnosis: volumes, effective read of the folders, recognition queue
    Doctor(status::DoctorArgs),
    /// The background service that keeps the index up to date
    Daemon(daemon::DaemonArgs),
    /// Copy the index to a file, even while it is being written
    Backup(maintain::BackupArgs),
    /// Optimize, repair or compact the index
    Maintain(maintain::MaintainArgs),
    /// The licence of Fouine and of the components it ships
    Licenses(licenses::LicensesArgs),
    /// Serve the index to an MCP client (Claude, Cursor, Codex, Antigravity…)
    Mcp(mcp::McpArgs),
    /// Print the completion script of a shell
    Completions { shell: clap_complete::Shell },
}

fn main() {
    if std::env::args_os().nth(1).is_some_and(|a| a == fouine_extract::WORKER_ARG) { fouine_extract::worker_main(); }
    let cli = Cli::try_parse().unwrap_or_else(|e| {
        if e.kind() == ErrorKind::DisplayVersion { version(); exit(0) }
        if matches!(e.kind(), ErrorKind::DisplayHelp | ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand) { let _ = e.print(); exit(0) }
        signe::usage_error(&e);
        if let Some(hint) = dashed_query_hint(&std::env::args().collect::<Vec<_>>()) { eprintln!("{hint}"); }
        exit(64)
    });
    let done = match cli.command {
        Command::Root(a) => roots::root(a),
        Command::Volume(a) => roots::volume(a),
        Command::Crawl(a) => index::crawl(a),
        Command::Extract(a) => index::extract(a),
        Command::Index(a) => index::index(a),
        Command::Ocr(a) => ocr::ocr(a),
        Command::Models(a) => models::models(a),
        Command::Sources(a) => sources::sources(a),
        Command::Search(a) => search::search(*a),
        Command::Names(a) => names::names(a),
        Command::Open(a) => open::open(a),
        Command::Daemon(a) => daemon::daemon(a),
        Command::List(a) => search::list(a),
        Command::Read(a) => search::read(a),
        Command::Why(a) => why::why(a),
        Command::Status(a) => status::status(a),
        Command::Doctor(a) => status::doctor(a),
        Command::Config(a) => config::config(a),
        Command::Backup(a) => maintain::backup(a),
        Command::Maintain(a) => maintain::maintain(a),
        Command::Licenses(a) => licenses::licenses(a),
        Command::Mcp(a) => mcp::mcp(a),
        Command::Completions { shell } => {
            let mut script = vec![];
            clap_complete::generate(shell, &mut Cli::command(), "fouine", &mut script);
            out::write(&script);
            Ok(())
        }
    };
    if let Err(e) = done {
        signe::error(&e.to_string());
        exit(e.exit_code());
    }
}

/// Le cartouche dans un terminal ; le numéro seul pour un script (sortie redirigée, ou `-V`).
fn version() {
    let version = env!("CARGO_PKG_VERSION");
    let short = std::env::args().any(|a| a == "-V");
    match out::ink().filter(|_| !short) { Some(ink) => say!("{}", signe::cartouche(version, Some(ink))), None => say!("{version}") }
}

/// Crée l'index s'il n'existe pas : réservé aux commandes qui ont de quoi le remplir.
fn open_writer() -> Result<Store> {
    let store = Store::open(&paths::database())?;
    store.on_lock_wait(|holder, timeout| {
        out::warn(&format!("{} — waiting up to {} s…", holder.phrase(), timeout.as_secs()));
    });
    store.on_lock_log(out::warn);
    if let Some(v) = store.rebuilt_from() {
        out::warn(&format!("the index was of an older schema (v{v}): it has been emptied, folders and settings kept — `fouine index` reads every document again"));
    }
    Ok(store)
}

fn open_reader() -> Result<Store> { Store::open_read_only(&paths::database()) }

fn usage<T>(message: impl Into<String>) -> Result<T> { Err(FouineError::Usage(message.into())) }

/// `~/x` reste entier quand l'interpréteur ne l'a pas développé (`--only=~/x`).
fn expand(path: &str) -> PathBuf {
    match path.strip_prefix('~') {
        Some("") => paths::home(),
        Some(rest) if rest.starts_with('/') => paths::home().join(&rest[1..]),
        _ => PathBuf::from(path),
    }
}

/// `fouine search -type:pdf réacteur` : le tiret appartient à la requête, pas aux options.
fn dashed_query_hint(args: &[String]) -> Option<String> {
    let typed: Vec<_> = args.iter().skip(1).take_while(|a| *a != "--").collect();
    let is_filter = |a: &str| a.strip_prefix('-').filter(|b| !b.starts_with('-')).and_then(|b| b.split_once(':')).is_some_and(|(head, value)| {
        head.chars().count() >= 2 && head.chars().all(char::is_alphabetic) && !value.is_empty() && !value.starts_with('/')
    });
    let first = typed.iter().position(|a| is_filter(a))?;
    let command = typed.iter().find(|a| !a.starts_with('-'))?;
    let query: Vec<_> = typed[first..].iter().filter(|a| !a.starts_with("--")).map(|a| a.as_str()).collect();
    Some(format!("fouine: hint — a query that starts with “-” is read as an option; put it after “--” (options before it): \
                  fouine {command} -- '{}'", query.join(" ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn la_ligne_de_commande_est_coherente() { Cli::command().debug_assert(); }

    #[test]
    fn requete_prise_pour_une_option() {
        let hint = |s: &str| dashed_query_hint(&s.split(' ').map(str::to_owned).collect::<Vec<_>>());
        assert!(hint("fouine search -type:pdf réacteur --json").unwrap().ends_with("fouine search -- '-type:pdf réacteur'"));
        for s in ["fouine search -limit 3", "fouine search -10:30", "fouine search -- -type:pdf", "fouine search -http://a"] {
            assert_eq!(hint(s), None, "{s}");
        }
    }
}
