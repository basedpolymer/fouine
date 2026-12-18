//! Les notes en fichiers Markdown, dans le dossier de leur source : écrire ce qui a changé,
//! effacer ce qui a disparu, ne jamais sortir du dossier.
use super::Note;
use fouine_extract::copied::{OPEN, SOURCE};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use unicode_normalization::UnicodeNormalization;

pub const UNTITLED: &str = "Untitled";
const TITLE_LIMIT: usize = 80;
/// Caractères de l'identifiant gardés au bout d'un nom de fichier : deux notes de même titre.
pub const ID_LENGTH: usize = 8;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Written { pub written: usize, pub unchanged: usize, pub removed: usize, pub skipped: usize, pub errors: Vec<String> }

/// Le titre enregistré, sinon la première ligne du texte.
pub fn title(stored: Option<&str>, text: &str) -> String {
    if let Some(t) = stored.map(str::trim).filter(|t| !t.is_empty()) { return t.into() }
    text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or(UNTITLED).into()
}

pub fn file_name(title: &str, id: &str) -> String {
    let suffix: String = id.chars().filter(|c| c.is_alphanumeric()).take(ID_LENGTH).collect();
    let cleaned = clean_component(title);
    if suffix.is_empty() { format!("{cleaned}.md") } else { format!("{cleaned}-{suffix}.md") }
}

/// Un nom de fichier sans séparateur, sans point en tête, de 80 caractères au plus.
pub fn clean_component(raw: &str) -> String {
    let cleaned = raw.replace(['/', ':', '\n', '\r', '\t'], " ");
    let cleaned = cleaned.trim().trim_start_matches('.').trim();
    let cleaned: String = cleaned.chars().take(TITLE_LIMIT).collect();
    let cleaned = cleaned.trim();
    if cleaned.is_empty() { UNTITLED.into() } else { cleaned.into() }
}

/// Relatif, en `.md`, sans segment vide ni caché : ni `..`, ni `/etc`.
fn is_safe(path: &str) -> bool {
    !path.starts_with('/') && path.to_lowercase().ends_with(".md") && path.split('/').all(|s| !s.is_empty() && !s.starts_with('.'))
}

/// Les fichiers `.md` du dossier, relatifs à lui.
pub fn markdown_files(folder: &Path) -> Vec<String> {
    let (mut out, mut todo) = (vec![], vec![PathBuf::new()]);
    while let Some(sub) = todo.pop() {
        for entry in fs::read_dir(folder.join(&sub)).into_iter().flatten().flatten() {
            let (Ok(kind), name) = (entry.file_type(), entry.file_name()) else { continue };
            let rel = sub.join(&name);
            if kind.is_dir() { todo.push(rel) }
            else if kind.is_file() && rel.extension().is_some_and(|e| e.eq_ignore_ascii_case("md")) && let Some(s) = rel.to_str() {
                out.push(s.to_owned())
            }
        }
    }
    out.sort();
    out
}

pub fn contents(source_id: &str, note: &Note) -> String {
    let mut out = format!("<!-- {SOURCE} {source_id} -->\n");
    if let Some(url) = &note.open_url { out += &format!("<!-- {OPEN} {url} -->\n"); }
    if note.title_in_text { out += &format!("# {}\n\n", note.title); }
    out += &note.text;
    if !note.text.ends_with('\n') { out.push('\n'); }
    out
}

fn nfc(name: &str) -> String { name.nfc().collect() }

/// Le disque d'un Mac ignore la casse : « chimie.md » y EST « Chimie.md ». Ailleurs ce sont
/// deux fichiers, et l'ancien doit partir.
fn same_file(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    matches!((fs::metadata(a), fs::metadata(b)), (Ok(x), Ok(y)) if (x.dev(), x.ino()) == (y.dev(), y.ino()))
}

pub fn write_notes(notes: &[Note], source_id: &str, folder: &Path) -> Written {
    let mut report = Written::default();
    if let Err(e) = fs::create_dir_all(folder) {
        report.errors.push(format!("cannot create {}: {e}", folder.file_name().unwrap_or_default().to_string_lossy()));
        return report;
    }
    let mut kept = HashSet::new();
    let mut by_case: HashMap<String, String> = HashMap::new();
    for note in notes {
        if let Some(problem) = &note.problem {
            report.errors.push(format!("“{}”: {problem}", note.title));
            report.skipped += 1;
            continue;
        }
        let empty = note.text.trim().is_empty() && note.title == UNTITLED;
        if note.deleted || note.locked || empty { report.skipped += 1; continue }
        let name = note.relative_path.clone().unwrap_or_else(|| file_name(&note.title, &note.id));
        if !is_safe(&name) {
            report.errors.push(format!("refused path “{name}”"));
            report.skipped += 1;
            continue;
        }
        kept.insert(nfc(&name));
        by_case.insert(nfc(&name).to_lowercase(), name.clone());
        let path = folder.join(&name);
        let body = contents(source_id, note);
        let modified = SystemTime::UNIX_EPOCH + Duration::from_secs_f64(note.modified.max(0.0));
        if up_to_date(&path, body.len(), modified) { report.unchanged += 1; continue }
        match save(&path, &body, modified) {
            Ok(()) => report.written += 1,
            Err(e) => report.errors.push(format!("cannot write “{name}”: {e}")),
        }
    }
    for name in markdown_files(folder) {
        if kept.contains(&nfc(&name)) { continue }
        if by_case.get(&nfc(&name).to_lowercase()).is_some_and(|twin| same_file(&folder.join(&name), &folder.join(twin))) { continue }
        match fs::remove_file(folder.join(&name)) {
            Ok(()) => report.removed += 1,
            Err(e) => report.errors.push(format!("cannot delete “{name}”: {e}")),
        }
    }
    remove_empty_folders(folder);
    report
}

/// Écrit à côté puis remplace : un fichier à moitié écrit ne se lit jamais. La date est celle
/// de la note, ce qui suffit à reconnaître une copie à jour.
fn save(path: &Path, body: &str, modified: SystemTime) -> std::io::Result<()> {
    if let Some(parent) = path.parent() { fs::create_dir_all(parent)?; }
    let tmp = path.with_file_name(format!(".{}.tmp", path.file_name().unwrap_or_default().to_string_lossy()));
    fs::write(&tmp, body)?;
    let file = fs::File::options().write(true).open(&tmp)?;
    file.set_modified(modified)?;
    drop(file);
    fs::rename(&tmp, path)
}

fn up_to_date(path: &Path, size: usize, modified: SystemTime) -> bool {
    let Ok(meta) = fs::metadata(path) else { return false };
    let Ok(on_disk) = meta.modified() else { return false };
    let gap = on_disk.duration_since(modified).unwrap_or_else(|e| e.duration());
    meta.len() == size as u64 && gap < Duration::from_secs(1)
}

fn remove_empty_folders(folder: &Path) {
    let mut dirs = vec![];
    let mut todo = vec![folder.to_path_buf()];
    while let Some(dir) = todo.pop() {
        for entry in fs::read_dir(&dir).into_iter().flatten().flatten() {
            if entry.file_type().is_ok_and(|t| t.is_dir()) { todo.push(entry.path()); dirs.push(entry.path()); }
        }
    }
    dirs.sort_by_key(|d| std::cmp::Reverse(d.as_os_str().len()));
    for d in dirs { let _ = fs::remove_dir(d); }
}
