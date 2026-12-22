//! Les notes d'autres applications : Anki (partout), Apple Notes et Bear (macOS seulement).
//!
//! Chaque note est RECOPIÉE en Markdown dans un dossier de Fouine, qui devient une racine
//! ordinaire : il n'y a pas d'autre chemin d'indexation, et rien de particulier à la recherche.
//! Les bases des applications ne sont jamais écrites.
mod anki;
mod apple;
mod write;

pub use anki::{NOTES_PER_FILE, media_file, media_folder};
pub use write::{Written, clean_component, markdown_files, write_notes};

use fouine_core::settings::{self, Spec};
use fouine_core::{FouineError, Result, RootRecord, Settings, Store, paths, relpath, volumes};
use std::fmt;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source { Notes, Bear, Anki }

impl Source {
    pub const ALL: [Self; 3] = [Self::Notes, Self::Bear, Self::Anki];

    pub fn from_id(id: &str) -> Option<Self> { Self::ALL.into_iter().find(|s| s.id() == id) }
    pub fn id(self) -> &'static str { match self { Self::Notes => "notes", Self::Bear => "bear", Self::Anki => "anki" } }
    pub fn name(self) -> &'static str { match self { Self::Notes => "Apple Notes", Self::Bear => "Bear", Self::Anki => "Anki" } }
    /// L'étiquette de sa racine, et le nom de son dossier.
    pub fn label(self) -> &'static str { match self { Self::Notes => "Notes", Self::Bear => "Bear", Self::Anki => "Anki" } }
    /// Ce qu'un fichier recopié contient : une note, ou tout un paquet de cartes.
    pub fn noun(self) -> &'static str { if self == Self::Anki { "deck" } else { "note" } }
    pub fn setting(self) -> &'static Spec {
        match self { Self::Notes => &settings::SOURCES_NOTES, Self::Bear => &settings::SOURCES_BEAR, Self::Anki => &settings::SOURCES_ANKI }
    }
    /// Seul Anki existe hors de macOS.
    pub fn available(self) -> bool { self == Self::Anki || cfg!(target_os = "macos") }

    /// Où l'application garde ses notes, à l'endroit habituel.
    pub fn place(self) -> Option<Place> {
        let home = paths::home();
        let store = match self {
            Self::Anki => anki::default_store(&home)?,
            _ if !self.available() => return None,
            Self::Notes => home.join("Library/Group Containers/group.com.apple.notes/NoteStore.sqlite"),
            Self::Bear => home.join("Library/Group Containers/9K33E3U3T4.net.shinyfrog.bear/Application Data/database.sqlite"),
        };
        Some(Place { source: self, store, scratch: std::env::temp_dir() })
    }

    /// Comment se lit le titre d'un document recopié, d'après le nom de son fichier.
    pub fn title(self, stem: &str) -> String {
        if self == Self::Anki { return stem.into() }
        // « Titre-ab12cd34 » : le suffixe d'identifiant ne fait pas partie du titre.
        match stem.rsplit_once('-') {
            Some((head, suffix)) if !head.trim().is_empty() && !suffix.is_empty() && suffix.chars().count() <= write::ID_LENGTH
                && suffix.chars().all(char::is_alphanumeric) => head.trim().into(),
            _ => stem.into(),
        }
    }
}

/// Une source et l'endroit où on la lit. `scratch` : là où se fait la copie de travail d'Anki.
#[derive(Debug, Clone)]
pub struct Place { pub source: Source, pub store: PathBuf, pub scratch: PathBuf }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Presence { Absent, Ready, Denied }

impl Place {
    pub fn presence(&self) -> Presence {
        match self.source {
            Source::Anki => anki::presence(&self.store),
            // Un refus de macOS porte aussi sur le dossier : ne pas voir la base n'est pas son absence.
            _ if self.store.metadata().is_err_and(|e| e.kind() == std::io::ErrorKind::PermissionDenied) => Presence::Denied,
            _ if !self.store.is_file() => Presence::Absent,
            _ => match apple::open(&self.store, self.source) { Ok(_) => Presence::Ready, Err(_) => Presence::Denied },
        }
    }

    pub fn notes(&self) -> Result<Vec<Note>, SourceError> {
        match self.source {
            Source::Anki => anki::notes(&self.store, &self.scratch),
            Source::Notes => apple::notes(&self.store),
            Source::Bear => apple::bear(&self.store),
        }
    }

    /// Les notes déjà recopiées, comptées sur le disque : une marque en base pourrait mentir.
    pub fn copied(&self, folder: &Path) -> usize {
        if self.source != Source::Anki { return markdown_files(folder).len() }
        markdown_files(folder).iter().filter_map(|name| std::fs::read_to_string(folder.join(name)).ok())
            .map(|text| text.split(fouine_extract::copied::PAGE_BREAK).count()).sum()
    }
}

/// Une note telle qu'elle sera recopiée.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Note {
    pub id: String,
    pub title: String,
    pub text: String,
    /// Le dossier dans l'application, pour mémoire.
    pub folder: Option<String>,
    /// Secondes depuis 1970 : la date du fichier recopié.
    pub modified: f64,
    /// Le lien qui rouvre la note dans son application.
    pub open_url: Option<String>,
    /// Chemin du fichier dans le dossier de la source ; sinon, tiré du titre et de l'identifiant.
    pub relative_path: Option<String>,
    /// `# Titre` en tête du fichier. Un paquet Anki n'en a pas : son nom n'est d'aucune carte.
    pub title_in_text: bool,
    pub deleted: bool,
    /// Protégée par un mot de passe : son texte est chiffré.
    pub locked: bool,
    /// Ce qui a empêché de la lire.
    pub problem: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourceError { Unavailable(Source), Missing(Source), Denied(Source), Unreadable(Source, String) }

impl fmt::Display for SourceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unavailable(s) => write!(f, "{}: not available on this system (a macOS application).", s.name()),
            Self::Missing(s) if cfg!(target_os = "macos") => write!(f, "{}: not installed on this Mac (nothing to read).", s.name()),
            Self::Missing(s) => write!(f, "{}: not installed on this computer (nothing to read).", s.name()),
            Self::Denied(s) if cfg!(target_os = "macos") => write!(f, "{}: macOS denies access to its notes. Grant Full Disk Access to \
                Fouine in System Settings ▸ Privacy & Security ▸ Full Disk Access, then try again.", s.name()),
            Self::Denied(s) => write!(f, "{}: its notes cannot be read (permission denied).", s.name()),
            Self::Unreadable(s, detail) => write!(f, "{}: notes are unreadable ({detail}).", s.name()),
        }
    }
}

/// Le dossier des copies : à côté de l'index, comme lui propre à Fouine.
pub fn directory() -> PathBuf {
    paths::database().parent().map_or_else(paths::data_dir, Path::to_path_buf).join("sources")
}

/// Les sources que les réglages allument et qu'on sait lire ici.
pub fn enabled(settings: &Settings) -> Vec<Place> {
    Source::ALL.into_iter().filter(|s| settings.bool(s.setting())).filter_map(Source::place).collect()
}

/// Ce qu'une synchronisation a fait d'une source.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry { pub source: Source, pub written: usize, pub unchanged: usize, pub removed: usize, pub skipped: usize,
                   pub error: Option<String> }

impl Entry {
    fn new(source: Source) -> Self { Self { source, written: 0, unchanged: 0, removed: 0, skipped: 0, error: None } }
    pub fn files(&self) -> usize { self.written + self.unchanged }
    pub fn summary(&self) -> String {
        if let Some(e) = &self.error { return e.clone() }
        format!("{}: {} {}(s) copied ({} written, {} removed, {} skipped)", self.source.name(), self.files(), self.source.noun(),
                self.written, self.removed, self.skipped)
    }
}

/// Recopie les notes, puis s'assure que leur dossier est une racine. Une erreur ne remonte
/// pas : elle est dans le bilan et dans le journal.
pub fn sync(store: &Store, places: &[Place], directory: &Path, log: &mut dyn FnMut(&str)) -> Vec<Entry> {
    let mut out = vec![];
    for place in places {
        let source = place.source;
        let mut entry = Entry::new(source);
        let folder = directory.join(source.label());
        match place.notes() {
            Err(e) => entry.error = Some(e.to_string()),
            Ok(notes) => {
                let w = write_notes(&notes, source.id(), &folder);
                (entry.written, entry.unchanged, entry.removed, entry.skipped) = (w.written, w.unchanged, w.removed, w.skipped);
                if let Some(first) = w.errors.first() { entry.error = Some(format!("{}: {first}", source.name())); }
                for e in &w.errors { log(e); }
                if let Err(e) = ensure_root(store, source, &folder, log) { entry.error = Some(format!("{}: {}", source.name(), crate::reason(&e))); }
                let locked = notes.iter().filter(|n| n.locked).count();
                if locked > 0 { log(&format!("{}: {locked} locked note(s) skipped (their text is encrypted)", source.name())); }
            }
        }
        log(&entry.summary());
        out.push(entry);
    }
    out
}

/// La racine de ce dossier, reconnue à son chemin : une racine de l'utilisateur peut aussi
/// s'appeler « Anki ».
fn root_of(store: &Store, folder: &Path) -> Result<Option<RootRecord>> {
    let Ok(r) = volumes::resolve(folder) else { return Ok(None) };
    Ok(store.roots()?.into_iter().find(|root| root.vol_uuid == r.volume.uuid && relpath::normalized(&root.rel_path) == r.rel_path))
}

fn ensure_root(store: &Store, source: Source, folder: &Path, log: &mut dyn FnMut(&str)) -> Result<()> {
    if root_of(store, folder)?.is_some() { return Ok(()) }
    std::fs::create_dir_all(folder).map_err(|e| FouineError::RootUnreadable { path: folder.display().to_string(), reason: e.to_string() })?;
    store.add_root(folder, Some(source.label()))?;
    log(&format!("{}: folder “{}” is now indexed", source.name(), source.label()));
    Ok(())
}

/// Retire la racine et efface les copies : rien des notes ne reste. Rend le nombre de notes effacées.
pub fn disable(store: &Store, place: &Place, directory: &Path, log: &mut dyn FnMut(&str)) -> Entry {
    let source = place.source;
    let mut entry = Entry::new(source);
    let folder = directory.join(source.label());
    match root_of(store, &folder) {
        Ok(Some(root)) => if let Err(e) = store.remove_root(root.id) { entry.error = Some(crate::reason(&e)) },
        Ok(None) => {}
        Err(e) => entry.error = Some(crate::reason(&e)),
    }
    if folder.exists() {
        let count = place.copied(&folder);
        match std::fs::remove_dir_all(&folder) {
            Ok(()) => entry.removed = count,
            Err(e) => entry.error = entry.error.take().or(Some(e.to_string())),
        }
    }
    log(&format!("{}: {} copied note(s) deleted", source.name(), entry.removed));
    entry
}

/// Un document recopié, tel que l'application le montre : « Anki › Chimie », titre « Organique ».
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Copied { pub source: Source, pub title: String, pub folders: Vec<String> }

/// La source dont `root_rel_path` est le dossier. `sources_rel_path` : celui du dossier des
/// copies, relatif à son volume.
pub fn source_of_root(sources_rel_path: &str, root_rel_path: &str) -> Option<Source> {
    let root = relpath::normalized(root_rel_path);
    Source::ALL.into_iter().find(|s| root == format!("{}/{}", relpath::normalized(sources_rel_path.trim_matches('/')), s.label()))
}

/// Le document recopié qu'est ce chemin, s'il en est un.
pub fn copied(sources_rel_path: &str, rel_path: &str) -> Option<Copied> {
    let path = relpath::normalized(rel_path);
    let inside = path.strip_prefix(&format!("{}/", relpath::normalized(sources_rel_path.trim_matches('/'))))?;
    let parts: Vec<&str> = inside.split('/').collect();
    let (name, folders) = parts[1..].split_last()?;
    let source = Source::ALL.into_iter().find(|s| s.label() == parts[0])?;
    let stem = name.strip_suffix(".md").or_else(|| name.strip_suffix(".MD")).filter(|s| !s.is_empty())?;
    Some(Copied { source, title: source.title(stem), folders: folders.iter().map(|f| (*f).to_owned()).collect() })
}

#[cfg(test)]
mod tests;
