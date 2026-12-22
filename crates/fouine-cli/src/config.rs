//! `fouine config`.
use crate::{open_reader, open_writer, out, say, usage};
use clap::{Args, Subcommand};
use fouine_core::settings::{self, ALL, Kind, Origin, Settings, Spec};
use fouine_core::{Result, Store};
use fouine_index::ocr_priority;
use serde_json::{Value, json};

#[derive(Args)]
pub struct ConfigArgs { #[command(subcommand)] command: Option<ConfigCommand>, /// JSON output
    #[arg(long)] json: bool }

#[derive(Subcommand)]
enum ConfigCommand {
    /// Every setting, its effective value and where it comes from
    List { /// JSON output
           #[arg(long)] json: bool },
    /// The effective value of one setting, alone on standard output
    Get { key: String, /// JSON output
          #[arg(long)] json: bool },
    /// Write a setting (lists: items separated by commas)
    Set { key: String, #[arg(allow_hyphen_values = true)] value: String },
    /// Erase a setting: back to the default
    Reset { key: String },
}

fn shown(v: &str) -> &str { if v.is_empty() { "(empty)" } else { v } }

pub fn line(s: &Settings, spec: &Spec) -> String {
    let (value, origin) = s.get(spec);
    format!("{:28} {}  [{}]", spec.key, shown(&value), origin.english())
}

fn entry(s: &Settings, spec: &Spec) -> Value {
    let (value, origin) = s.get(spec);
    let source = match origin { Origin::Default => "fallback", Origin::Database => "database", Origin::Environment => "environment" };
    let mut out = json!({"key": spec.key, "value": value, "source": source, "default": spec.default, "summary": spec.summary, "env": spec.env});
    if let Kind::Int { min, max } = spec.kind { out["min"] = min.into(); out["max"] = max.into(); }
    out
}

pub fn table(s: &Settings) -> Value { ALL.iter().map(|spec| entry(s, spec)).collect() }

pub fn config(a: ConfigArgs) -> Result<()> {
    match a.command.unwrap_or(ConfigCommand::List { json: a.json }) {
        ConfigCommand::List { json } => {
            let s = Settings::load(Some(&open_reader()?));
            if json || a.json { out::json(&json!({"settings": table(&s)})); return Ok(()) }
            for w in &s.warnings { out::warn(w); }
            for spec in ALL {
                say!("{}\n      {}\n      default {} · variable {} (takes priority over this table)", line(&s, spec), spec.summary,
                     shown(spec.default), spec.env);
            }
        }
        ConfigCommand::Get { key, json } => {
            let spec = settings::spec(&key)?;
            let s = Settings::load(Some(&open_reader()?));
            if json { out::json(&entry(&s, spec)); return Ok(()) }
            say!("{}", s.get(spec).0);
            eprintln!("       ({})", s.get(spec).1.english());
        }
        ConfigCommand::Set { key, value } => {
            let spec = settings::spec(&key)?;
            let mut value = value;
            if spec == &settings::OCR_LANGUAGES { value = languages(&value)?; }
            let normal = spec.normalize(&value)?;
            // Une langue qu'aucun moteur ne lit est refusée tout de suite, et la forme canonique est retenue.
            let value = if spec == &settings::OCR_LANGUAGES {
                settings::canonical_languages(&normal).or_else(|unknown| usage(format!(
                    "language(s) unknown to the speech model{}: {} — choose among {} (nothing was written)",
                    if cfg!(target_os = "macos") { " and to the reader of scans" } else { "" }, unknown.join(", "), settings::LANGUAGES.join(", "))))?
            } else { value };
            let store = open_writer()?;
            if spec.kind == Kind::Ids { refuse_unknown_roots(&store, &normal)?; }
            let written = store.set_setting(&key, &value)?;
            crate::daemon::reload();
            let clamped = match spec.kind {
                Kind::Int { min, max } if value.trim().parse::<i64>().is_ok_and(|v| v.to_string() != written) =>
                    format!(" ({} is outside {min}–{max})", value.trim()),
                _ => String::new(),
            };
            say!("{key} = {}{clamped}", shown(&written));
            if let Some(v) = std::env::var(spec.env).ok().filter(|v| !v.is_empty()) {
                out::warn(&format!("the {} variable = “{v}” still takes PRIORITY over this setting in this terminal; unset it \
                                    to see the effect of the value you just wrote", spec.env));
            }
            if spec == &settings::PINNED_ROOTS { reprioritize(&store)?; }
        }
        ConfigCommand::Reset { key } => {
            let spec = settings::spec(&key)?;
            let store = open_writer()?;
            store.reset_setting(&key)?;
            crate::daemon::reload();
            let (value, origin) = Settings::load(Some(&store)).get(spec);
            say!("{key} erased — effective value: {} [{}]", shown(&value), origin.english());
            if spec == &settings::PINNED_ROOTS { reprioritize(&store)?; }
        }
    }
    Ok(())
}

/// Une langue qui n'en est pas une serait ignorée des jours plus tard, sans un mot : refusée ici, et
/// écrite sous sa forme canonique (« fr-fr » devient « fr-FR »).
fn languages(asked: &str) -> Result<String> {
    let tags: Vec<&str> = asked.split(',').map(str::trim).filter(|t| !t.is_empty()).collect();
    let unknown: Vec<&str> = tags.iter().copied().filter(|t| fouine_engine::canonical_language(t).is_none()).collect();
    if !unknown.is_empty() {
        return usage(format!("recognition language(s) unknown: {} — expected ISO 639-1 codes such as fr-FR, en-US, de or es (nothing was written)",
                             unknown.join(", ")));
    }
    Ok(tags.iter().filter_map(|t| fouine_engine::canonical_language(t)).collect::<Vec<_>>().join(","))
}

fn refuse_unknown_roots(store: &Store, ids: &str) -> Result<()> {
    let roots = store.roots()?;
    let unknown: Vec<_> = ids.split(',').filter(|i| !i.is_empty() && !roots.iter().any(|r| r.id.to_string() == *i)).collect();
    if roots.is_empty() || unknown.is_empty() { return Ok(()) }
    let yours: Vec<_> = roots.iter().map(|r| format!("{} · {}", r.id, r.label)).collect();
    usage(format!("no root with id {} — yours are: {} (nothing was written)", unknown.join(", "), yours.join(", ")))
}

/// Épingler un dossier sans toucher à la file déjà faite se lirait comme un réglage sans effet.
fn reprioritize(store: &Store) -> Result<()> {
    let pinned = Settings::load(Some(store)).ids(&settings::PINNED_ROOTS);
    let mut priorities = std::collections::BTreeMap::new();
    for root in store.roots()? {
        for (id, ext, pages) in store.queued_documents(root.id)? {
            let p = ocr_priority(&ext, pages.max(0) as u32, pinned.contains(&root.id));
            priorities.entry(id).and_modify(|old: &mut i64| *old = p.min(*old)).or_insert(p);
        }
    }
    let n = store.set_ocr_priorities(&priorities.into_iter().collect::<Vec<_>>())?;
    if n > 0 { say!("{n} page(s) already queued were re-prioritised"); }
    Ok(())
}
