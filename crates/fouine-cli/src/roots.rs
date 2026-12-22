//! `fouine root`, `fouine volume`.
use crate::{daemon, expand, open_reader, open_writer, out, say, usage};
use clap::{Args, Subcommand};
use fouine_core::{FouineError, Result, RootRecord, Store, volumes};
use fouine_crawl::{Crawler, IgnoreRules, RuleSource, StoredRules, ignore::FILE_NAME, policy};
use fouine_daemon::protocol::{Added, Request};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

#[derive(Args)]
pub struct RootArgs { #[command(subcommand)] command: Option<RootCommand>, /// JSON output
    #[arg(long)] json: bool }

#[derive(Subcommand)]
enum RootCommand {
    /// Add a folder to index; your whole home folder is allowed
    Add { path: String, /// Name shown in the "Folders" facet and in `folder:` (default: the folder's name)
          #[arg(long)] label: Option<String> },
    /// List the indexed folders and their state
    List { /// JSON output
           #[arg(long)] json: bool },
    /// Disable a folder; with --purge, also erase its documents from the index
    Remove { /// Identifier or label
             selector: String, /// Erase the documents and pages from the index (never your files)
             #[arg(long)] purge: bool },
    /// Show or change what Fouine skips in a folder (nothing is written into it)
    #[command(args_conflicts_with_subcommands = true)]
    Ignore { #[command(subcommand)] command: Option<IgnoreCommand>, /// Identifier or label
             selector: Option<String>, /// JSON output
             #[arg(long)] json: bool },
}

#[derive(Subcommand)]
enum IgnoreCommand {
    /// The rules of a folder, with their source
    List { selector: String, #[arg(long)] json: bool },
    /// Skip `Folder/`, '*.ext' or `name.ext`
    Add { selector: String, #[arg(allow_hyphen_values = true)] rule: String, #[arg(long)] json: bool },
    /// Stop skipping a rule kept in the settings
    Remove { selector: String, #[arg(allow_hyphen_values = true)] rule: String, #[arg(long)] json: bool },
}

pub fn root(a: RootArgs) -> Result<()> {
    match a.command {
        None => list(a.json),
        Some(RootCommand::List { json }) => list(json || a.json),
        Some(RootCommand::Add { path, label }) => add(&expand(&path), label.as_deref()),
        Some(RootCommand::Remove { selector, purge }) => remove(&selector, purge),
        Some(RootCommand::Ignore { command, selector, json }) => match command {
            Some(IgnoreCommand::List { selector, json }) => ignore_list(&selector, json),
            Some(IgnoreCommand::Add { selector, rule, json }) => ignore_add(&selector, &rule, json),
            Some(IgnoreCommand::Remove { selector, rule, json }) => ignore_remove(&selector, &rule, json),
            None => match selector {
                Some(s) => ignore_list(&s, json),
                None => usage("which folder? `fouine root ignore <id|label>`"),
            },
        },
    }
}

fn add(path: &Path, label: Option<&str>) -> Result<()> {
    // Avant d'ouvrir : un dossier refusé ne crée pas d'index.
    let real = policy::check(path).map_err(FouineError::Usage)?;
    let daemon = daemon::client();
    let store = if daemon.is_some() { open_reader()? } else { open_writer()? };
    let id = match daemon {
        Some(mut c) => {
            let request = Request::AddRoot { path: real.clone(), label: label.map(str::to_owned) };
            c.ask::<Added>(&request).unwrap_or_else(|f| daemon::refused(f)).id
        }
        None => store.add_root(&real, label)?,
    };
    let Some(r) = store.roots()?.into_iter().find(|r| r.id == id) else { return Ok(()) };
    say!("root {id} “{}” added", r.label);
    say!("  volume   {}", r.vol_uuid);
    say!("  rel_path {}", r.rel_path);
    if let Some(rules) = IgnoreRules::load_file(&real).filter(|r| !r.is_empty()) {
        let n = rules.entries.len();
        say!("  {FILE_NAME} found: {n} rule{} — matching files stay out of the index", plural(n));
    }
    if let Some(w) = policy::warning(&real) { say!("  {w}"); }
    if store.is_read_only() { say!("  fouined is indexing it (`fouine daemon status`)"); }
    Ok(())
}

fn remove(selector: &str, purge: bool) -> Result<()> {
    if let Some(mut c) = daemon::client() {
        let r = find(&open_reader()?, selector)?;
        c.ask::<Value>(&Request::RemoveRoot { id: r.id, purge }).unwrap_or_else(|f| daemon::refused(f));
        removed(&r, purge);
        return Ok(());
    }
    let store = open_writer()?;
    let r = find(&store, selector)?;
    if purge { store.remove_root(r.id)?; } else { store.set_root_enabled(r.id, false)?; }
    removed(&r, purge);
    Ok(())
}

fn removed(r: &RootRecord, purge: bool) {
    if purge {
        say!("root {} “{}” deleted (documents purged)", r.id, r.label);
    } else {
        say!("root {} “{}” disabled (index kept; --purge erases everything)", r.id, r.label);
    }
}

pub fn find(store: &Store, selector: &str) -> Result<RootRecord> {
    let roots = store.roots()?;
    let id = selector.parse().ok();
    roots.iter().find(|r| Some(r.id) == id).or_else(|| roots.iter().find(|r| r.label == selector)).cloned()
        .ok_or_else(|| FouineError::RootUnreadable { path: selector.into(), reason: "no root with that name or identifier".into() })
}

/// L'état d'une racine, le même pour `root list`, `status` et `doctor`.
pub struct Report { pub root: RootRecord, pub path: PathBuf, pub mounted: bool, pub reason: Option<String> }

impl Report {
    pub fn all(store: &Store) -> Result<Vec<Self>> {
        // Les réglages n'y changent rien : il s'agit de lire un fichier, pas de choisir lequel.
        let extensions: BTreeSet<_> = fouine_extract::supported_extensions(&fouine_extract::ExtractOptions {
            images: true, media: true, ..Default::default() });
        let crawler = Crawler::new(store, &extensions);
        store.roots()?.into_iter().map(|root| {
            let path = volumes::absolute(&root.vol_uuid, &root.rel_path);
            let reason = match crawler.probe(&root) {
                Ok(()) => None,
                Err(e @ FouineError::Database(_)) => return Err(e),
                Err(FouineError::RootUnreadable { reason, .. }) => Some(reason),
                Err(e) => Some(e.to_string()),
            };
            Ok(Self { mounted: path.is_ok(), path: path.unwrap_or_else(|_| Path::new("/").join(&root.rel_path)), reason, root })
        }).collect()
    }
    pub fn json(&self) -> Value {
        let r = &self.root;
        let mut out = json!({"id": r.id, "label": r.label, "path": self.path.to_string_lossy(), "enabled": r.enabled,
                             "mounted": self.mounted, "readable": self.reason.is_none()});
        if let Some(why) = &self.reason { out["reason"] = why.as_str().into(); }
        out
    }
    pub fn shown(&self) -> String {
        let text = out::plain(&self.path.to_string_lossy());
        if self.mounted { out::link(&self.path, &text) } else { text }
    }
    pub fn why(&self) -> String { self.reason.as_ref().map(|r| format!("  ({r})")).unwrap_or_default() }
}

pub fn yes(b: bool) -> &'static str { if b { "yes" } else { "no" } }
pub fn plural(n: usize) -> &'static str { if n == 1 { "" } else { "s" } }

fn list(as_json: bool) -> Result<()> {
    let store = open_reader()?;
    let reports = Report::all(&store)?;
    let rules = reports.iter().map(|r| Ok(Rules::of(&store, &r.root)?.all)).collect::<Result<Vec<_>>>()?;
    if as_json {
        out::json(&reports.iter().zip(&rules).map(|(r, rules)| {
            let mut j = r.json();
            j["ignore_rules"] = rules.entries.len().into();
            j["ignore_rule_list"] = entries(rules);
            j
        }).collect());
        return Ok(());
    }
    if reports.is_empty() { say!("no root registered"); }
    for (r, rules) in reports.iter().zip(&rules) {
        say!("{} {}  {}", out::number(r.root.id), r.root.label, r.shown());
        let sources: Vec<_> = [RuleSource::File, RuleSource::Settings].iter().filter(|s| rules.count(**s) > 0)
            .map(|s| format!("{} {}", s.name(), rules.count(*s))).collect();
        let sources = if sources.is_empty() { String::new() } else { format!("  ({})", sources.join(", ")) };
        say!("      enabled={} mounted={} readable={} ignore_rules={}{sources}{}", yes(r.root.enabled), yes(r.mounted),
             yes(r.reason.is_none()), rules.entries.len(), r.why());
    }
    Ok(())
}

fn entries(rules: &IgnoreRules) -> Value {
    rules.entries.iter().map(|e| json!({"rule": e.rule, "source": e.source.name()})).collect()
}

/// Les règles d'une racine, ses deux sources, et ce qu'elles retireront.
struct Rules { root: RootRecord, path: Option<PathBuf>, stored: StoredRules, all: IgnoreRules, matching: usize }

impl Rules {
    fn of(store: &Store, root: &RootRecord) -> Result<Self> {
        let (stored, kept_warnings) = StoredRules::decode(store.ignore_rules_json(root.id)?.as_deref());
        let path = volumes::absolute(&root.vol_uuid, &root.rel_path).ok();
        // Sans volume, le fichier ne se lit pas ; les règles gardées, si.
        let mut all = IgnoreRules::load(path.as_deref().unwrap_or(Path::new("/dev/null")), &stored);
        all.warnings.extend(kept_warnings);
        Ok(Self { root: root.clone(), path, stored, all, matching: 0 })
    }
    fn counted(store: &Store, selector: &str) -> Result<Self> {
        let mut r = Self::of(store, &find(store, selector)?)?;
        r.count(store)?;
        Ok(r)
    }
    fn count(&mut self, store: &Store) -> Result<()> {
        self.matching = if self.all.is_empty() { 0 } else {
            self.all.count_matching(&store.docs_under_root(self.root.id)?, &self.root.rel_path)
        };
        Ok(())
    }
    fn save(&mut self, store: &Store) -> Result<()> {
        let rules = self.stored.json();
        match daemon::client() {
            Some(mut c) => { c.ask::<Value>(&Request::SetRules { id: self.root.id, rules }).unwrap_or_else(|f| daemon::refused(f)); }
            None => store.set_ignore_rules_json(self.root.id, rules.as_deref())?,
        }
        *self = Self { matching: 0, ..Self::of(store, &self.root)? };
        self.count(store)
    }
    fn shown(&self) -> String {
        self.path.as_ref().map_or_else(|| format!("/{}", self.root.rel_path), |p| p.to_string_lossy().into_owned())
    }
    fn warn(&self) { self.all.warnings.iter().for_each(|w| out::warn(w)); }
    fn json(&self, changed: Option<bool>) -> Value {
        let mut out = json!({"id": self.root.id, "label": self.root.label, "path": self.shown(), "mounted": self.path.is_some(),
                             "rules": entries(&self.all), "documents_matching": self.matching, "warnings": self.all.warnings});
        if let Some(c) = changed { out["changed"] = c.into(); }
        out
    }
    fn consequence(&self) {
        let n = self.matching;
        if n == 0 { return }
        say!("      {n} document{} of the index match{} these rules and leave it at the next pass (`fouine index`, or on its own \
              when automatic updates are on) — your files are not touched", plural(n), if n == 1 { "es" } else { "" });
    }
}

fn ignore_list(selector: &str, as_json: bool) -> Result<()> {
    let r = Rules::counted(&open_reader()?, selector)?;
    r.warn();
    if as_json { out::json(&r.json(None)); return Ok(()) }
    say!("{} {}  {}", out::number(r.root.id), r.root.label, r.shown());
    if r.all.is_empty() { say!("      no rule: Fouine skips nothing more than usual in this root"); }
    let width = r.all.entries.iter().map(|e| e.rule.chars().count()).max().unwrap_or(0);
    for e in &r.all.entries { say!("      {:width$}  {}", e.rule, e.source.name()); }
    if r.path.is_none() { say!("      (volume not mounted: its {FILE_NAME} file cannot be read)"); }
    r.consequence();
    Ok(())
}

fn ignore_add(selector: &str, rule: &str, as_json: bool) -> Result<()> {
    let rule = StoredRules::canonical(rule).map_err(FouineError::Usage)?;
    let store = open_writer()?;
    let mut r = Rules::counted(&store, selector)?;
    r.warn();
    // Gardée en plus du fichier, elle survivrait à la ligne retirée sans que rien ne dise pourquoi.
    let in_file = r.all.contains(&rule, RuleSource::File);
    let changed = !in_file && r.stored.add(&rule).map_err(FouineError::Usage)?;
    let kept = r.stored.stored(&rule).unwrap_or(&rule).to_owned();
    if changed { r.save(&store)?; }
    if as_json { out::json(&r.json(Some(changed))); return Ok(()) }
    let who = format!("root {} “{}”", r.root.id, r.root.label);
    if in_file { say!("{who}: “{rule}” is already skipped by its {FILE_NAME} file"); }
    else if !changed { say!("{who} already skips “{kept}”"); }
    else { say!("{who} now skips “{rule}” (kept in the settings; nothing written into the folder)"); }
    r.consequence();
    Ok(())
}

fn ignore_remove(selector: &str, rule: &str, as_json: bool) -> Result<()> {
    let rule = StoredRules::canonical(rule).map_err(FouineError::Usage)?;
    let store = open_writer()?;
    let mut r = Rules::counted(&store, selector)?;
    r.warn();
    if !r.stored.remove(&rule) {
        if r.all.contains(&rule, RuleSource::File) {
            return usage(format!("“{rule}” comes from the {FILE_NAME} file in {} — Fouine never writes into your folders: edit \
                                  that file to remove the line", r.shown()));
        }
        return usage(format!("root “{}” does not skip “{rule}” — `fouine root ignore list {}` shows its rules", r.root.label, r.root.id));
    }
    r.save(&store)?;
    if as_json { out::json(&r.json(Some(true))); return Ok(()) }
    say!("root {} “{}” no longer skips “{rule}”: what it excluded comes back at the next pass", r.root.id, r.root.label);
    Ok(())
}

#[derive(Args)]
pub struct VolumeArgs { #[command(subcommand)] command: Option<VolumeCommand> }

#[derive(Subcommand)]
enum VolumeCommand {
    /// Register a mounted volume and, optionally, folders to index on it
    Add { /// Mount point
          #[arg(long)] path: String, /// Subfolders, separated by commas
          #[arg(long, value_delimiter = ',')] roots: Vec<String> },
    /// List the known volumes and where they are mounted
    List,
}

pub fn volume(a: VolumeArgs) -> Result<()> {
    match a.command {
        Some(VolumeCommand::Add { path, roots }) => {
            let path = expand(&path);
            let folders = roots.iter().map(|r| r.trim()).filter(|r| !r.is_empty())
                .map(|r| policy::check(&path.join(r)).map_err(FouineError::Usage)).collect::<Result<Vec<_>>>()?;
            let v = volumes::resolve(&path)?.volume;
            let store = open_writer()?;
            store.register_volume(&v.uuid, &v.label)?;
            say!("volume {} “{}” registered", v.uuid, v.label);
            for f in folders { say!("  root {}: {}", store.add_root(&f, None)?, f.display()); }
        }
        None | Some(VolumeCommand::List) => {
            let known = open_reader()?.volumes()?;
            if known.is_empty() { say!("no volume registered"); }
            for v in known {
                let at = volumes::mount_point(&v.uuid).map_or("NOT MOUNTED".into(), |m| format!("mounted on {}", m.display()));
                say!("{}  {}  {at}", v.uuid, v.label);
            }
        }
    }
    Ok(())
}
