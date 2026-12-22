//! Anki : un fichier par paquet, une page par note. La collection est copiée avec son journal
//! (`-wal`), puis lue dans la copie : Anki peut rester ouvert, rien ne s'écrit à côté d'elle.
use super::{Note, Presence, Source, SourceError, write::clean_component};
use fouine_extract::copied::{CLOZE_CLOSE, CLOZE_OPEN, FIELD_LINE, PAGE_BREAK, image_line};
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use unicode_normalization::UnicodeNormalization;

/// Au-delà, un paquet se découpe en volumes : le plafond de pages d'un document ne tronque rien.
pub const NOTES_PER_FILE: usize = 2_000;
const COLLECTION: &str = "collection.anki2";
const NOT_PROFILES: &[&str] = &["addons21", "logs"];
const FIELD_SEPARATOR: char = '\u{1F}';

/// Le dossier `Anki2` : `ANKI_BASE` s'il est posé, sinon celui d'Anki installé normalement ou
/// par Flatpak. S'il y en a plusieurs, celui dont une collection a bougé le plus récemment.
pub fn default_store(home: &Path) -> Option<PathBuf> {
    let usual = if cfg!(target_os = "macos") { vec![home.join("Library/Application Support/Anki2")] } else {
        let data = std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()).map_or_else(|| home.join(".local/share"), PathBuf::from);
        vec![data.join("Anki2"), home.join(".var/app/net.ankiweb.Anki/data/Anki2")]
    };
    let candidates: Vec<PathBuf> = std::env::var_os("ANKI_BASE").filter(|v| !v.is_empty()).map(PathBuf::from).into_iter().chain(usual).collect();
    let newest = |store: &PathBuf| profiles(store).iter().filter_map(|(_, c)| c.metadata().and_then(|m| m.modified()).ok()).max();
    candidates.iter().filter_map(|c| Some((newest(c)?, c))).max_by_key(|(t, _)| *t).map(|(_, c)| c.clone())
        .or_else(|| candidates.into_iter().next())
}

/// Les profils et leur collection, par nom.
pub fn profiles(store: &Path) -> Vec<(String, PathBuf)> {
    let mut names: Vec<String> = std::fs::read_dir(store).into_iter().flatten().flatten()
        .filter_map(|e| e.file_name().into_string().ok()).collect();
    names.sort();
    names.into_iter().filter(|n| !n.starts_with('.') && !NOT_PROFILES.contains(&n.as_str()))
        .map(|n| { let c = store.join(&n).join(COLLECTION); (n, c) }).filter(|(_, c)| c.is_file()).collect()
}

pub fn presence(store: &Path) -> Presence {
    let found = profiles(store);
    if found.is_empty() { return Presence::Absent }
    if found.iter().all(|(_, c)| std::fs::File::open(c).is_ok()) { Presence::Ready } else { Presence::Denied }
}

pub fn notes(store: &Path, scratch: &Path) -> Result<Vec<Note>, SourceError> {
    let found = profiles(store);
    if found.is_empty() { return Err(SourceError::Missing(Source::Anki)) }
    let mut out = vec![];
    for (name, collection) in &found {
        let decks = read_collection(collection, scratch)?;
        out.extend(documents(decks, (found.len() > 1).then(|| clean_component(name)).as_deref()));
    }
    Ok(out)
}

fn unreadable(detail: impl Into<String>) -> SourceError { SourceError::Unreadable(Source::Anki, detail.into()) }

/// Un dossier de travail à nous, effacé quoi qu'il arrive.
struct Scratch(PathBuf);
impl Drop for Scratch { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); } }

fn read_collection(collection: &Path, scratch: &Path) -> Result<Vec<Deck>, SourceError> {
    let unique = format!("fouine-anki-{}-{}", std::process::id(),
                         std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos()));
    let folder = Scratch(scratch.join(unique));
    let copy = snapshot(collection, &folder.0)?;
    // La copie est à nous : elle s'ouvre en écriture, le journal s'y rejoue sans rien demander.
    let db = Connection::open_with_flags(&copy, OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX)
        .map_err(|e| unreadable(e.to_string()))?;
    db.create_collation("unicase", |a, b| a.to_lowercase().cmp(&b.to_lowercase())).map_err(|e| unreadable(e.to_string()))?;
    decks(&db).map_err(|e| match e { Failure::Schema(s) => s, Failure::Sql(e) => unreadable(e.to_string()) })
}

/// La collection et son journal, copiés ensemble tant qu'Anki les change pendant la copie.
fn snapshot(collection: &Path, folder: &Path) -> Result<PathBuf, SourceError> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};
    let wal = PathBuf::from(format!("{}-wal", collection.display()));
    let copy = folder.join(COLLECTION);
    let copy_wal = folder.join(format!("{COLLECTION}-wal"));
    let stamp = |p: &Path| p.metadata().map_or((-1, 0), |m| (m.size() as i64, m.mtime_nsec() + m.mtime() * 1_000_000_000));
    // Des notes personnelles : un dossier que personne d'autre ne lit.
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(folder)
        .map_err(|e| unreadable(format!("cannot prepare a copy: {e}")))?;
    for _ in 0..3 {
        let before = (stamp(collection), stamp(&wal));
        for p in [&copy, &copy_wal, &folder.join(format!("{COLLECTION}-shm"))] { let _ = std::fs::remove_file(p); }
        let copied = (|| {
            if wal.exists() { std::fs::copy(&wal, &copy_wal)?; }
            std::fs::copy(collection, &copy)
        })();
        if let Err(e) = copied {
            if e.kind() == std::io::ErrorKind::PermissionDenied { return Err(SourceError::Denied(Source::Anki)) }
            return Err(unreadable(format!("cannot copy the collection: {e}")));
        }
        if (stamp(collection), stamp(&wal)) == before { return Ok(copy) }
    }
    Err(unreadable("the collection kept changing while it was copied; the next pass will try again"))
}

#[derive(Debug, Clone, PartialEq)]
pub struct Deck { pub id: i64, pub path: Vec<String>, pub notes: Vec<Card> }

/// Une note d'Anki, qui peut donner plusieurs cartes : une page.
#[derive(Debug, Clone, PartialEq)]
pub struct Card { pub id: i64, pub modified: i64, pub text: String, pub images: Vec<String> }

enum Failure { Schema(SourceError), Sql(rusqlite::Error) }
impl From<rusqlite::Error> for Failure { fn from(e: rusqlite::Error) -> Self { Self::Sql(e) } }

fn has_table(db: &Connection, name: &str) -> Result<bool, Failure> {
    Ok(db.query_row("SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?", [name], |_| Ok(())).optional()?.is_some())
}

fn decks(db: &Connection) -> Result<Vec<Deck>, Failure> {
    if !has_table(db, "notes")? || !has_table(db, "cards")? { return Err(Failure::Schema(unreadable("unknown schema (no notes table)"))) }
    let names = deck_names(db)?;
    // Une note va avec sa PREMIÈRE carte ; une carte prêtée à un paquet filtré reste chez elle.
    let mut deck_of: HashMap<i64, i64> = HashMap::new();
    let mut st = db.prepare("SELECT nid, CASE WHEN odid != 0 THEN odid ELSE did END FROM cards ORDER BY nid, ord")?;
    for row in st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))? {
        let (note, deck) = row?;
        deck_of.entry(note).or_insert(deck);
    }
    let mut by_deck: BTreeMap<i64, Vec<Card>> = BTreeMap::new();
    let mut st = db.prepare("SELECT id, mod, flds FROM notes ORDER BY id")?;
    for row in st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Option<i64>>(1)?, r.get::<_, Option<String>>(2)?)))? {
        let (id, modified, fields) = row?;
        let Some(deck) = deck_of.get(&id) else { continue };
        let fields = fields.unwrap_or_default();
        let text = note_markup(&fields);
        if text.is_empty() { continue }
        by_deck.entry(*deck).or_default().push(Card { id, modified: modified.unwrap_or(0), text, images: image_names(&fields) });
    }
    Ok(by_deck.into_iter().map(|(id, notes)| Deck { id, path: names.get(&id).cloned().unwrap_or_else(|| vec!["Default".into()]), notes }).collect())
}

/// Les noms des paquets : une table depuis Anki 2.1.28, un JSON dans `col` avant.
fn deck_names(db: &Connection) -> Result<HashMap<i64, Vec<String>>, Failure> {
    let mut names = HashMap::new();
    if has_table(db, "decks")? {
        let mut st = db.prepare("SELECT id, name FROM decks")?;
        for row in st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Option<String>>(1)?)))? {
            if let (id, Some(name)) = row? { names.insert(id, deck_path(&name)); }
        }
        return Ok(names)
    }
    let json: Option<String> = if has_table(db, "col")? { db.query_row("SELECT decks FROM col LIMIT 1", [], |r| r.get(0)).optional()?.flatten() } else { None };
    let Some(serde_json::Value::Object(all)) = json.and_then(|j| serde_json::from_str(&j).ok()) else {
        return Err(Failure::Schema(unreadable("unknown schema (no deck list)")))
    };
    for (key, deck) in all {
        if let (Ok(id), Some(name)) = (key.parse(), deck.get("name").and_then(|n| n.as_str())) { names.insert(id, deck_path(name)); }
    }
    Ok(names)
}

/// « Chimie::Organique », ou les niveaux séparés par U+001F dans la table récente.
fn deck_path(name: &str) -> Vec<String> {
    let separator = if name.contains(FIELD_SEPARATOR) { "\u{1F}" } else { "::" };
    let levels: Vec<String> = name.split(separator).map(str::trim).filter(|l| !l.is_empty()).map(str::to_owned).collect();
    if levels.is_empty() { vec!["Default".into()] } else { levels }
}

fn segment(card: &Card) -> String {
    std::iter::once(card.text.clone()).chain(card.images.iter().map(|i| image_line(i))).collect::<Vec<_>>().join("\n") + "\n"
}

/// Les paquets en documents : l'arborescence en dossiers, un volume par tranche de 2 000 notes.
pub fn documents(decks: Vec<Deck>, profile: Option<&str>) -> Vec<Note> {
    let mut decks = decks;
    decks.sort_by_key(|d| d.id);
    let (mut used, mut out) = (HashSet::new(), vec![]);
    for deck in decks.iter().filter(|d| !d.notes.is_empty()) {
        let folders: Vec<String> = profile.map(str::to_owned).into_iter()
            .chain(deck.path[..deck.path.len().saturating_sub(1)].iter().map(|p| clean_component(p))).collect();
        let leaf = clean_component(deck.path.last().map_or("Default", String::as_str));
        for (index, notes) in deck.notes.chunks(NOTES_PER_FILE).enumerate() {
            let title = if index == 0 { leaf.clone() } else { format!("{leaf} ({})", index + 1) };
            let join = |file: String| folders.iter().cloned().chain([file]).collect::<Vec<_>>().join("/");
            let mut path = join(format!("{title}.md"));
            let key = |p: &str| p.to_lowercase().nfc().collect::<String>();
            if used.contains(&key(&path)) { path = join(format!("{title} {}.md", deck.id)); }
            used.insert(key(&path));
            out.push(Note {
                id: if index == 0 { deck.id.to_string() } else { format!("{}-{}", deck.id, index + 1) },
                title,
                text: notes.iter().map(segment).collect::<Vec<_>>().join(&PAGE_BREAK.to_string()),
                folder: Some(deck.path[..deck.path.len().saturating_sub(1)].join("::")),
                modified: notes.iter().map(|n| n.modified).max().unwrap_or(0) as f64,
                relative_path: Some(path),
                title_in_text: false,
                ..Default::default()
            });
        }
    }
    out
}

/// Le dossier des images du profil d'où vient un paquet recopié.
pub fn media_folder(store: &Path, copied_deck: &str) -> Option<PathBuf> {
    let found = profiles(store);
    let profile = if found.len() == 1 { found.first() } else {
        let first = copied_deck.split('/').next().unwrap_or_default();
        found.iter().find(|(name, _)| clean_component(name) == first)
    };
    profile.and_then(|(_, c)| c.parent()).map(|p| p.join("collection.media"))
}

/// Une image de ce dossier, jamais d'ailleurs : le nom vient d'un fichier.
pub fn media_file(name: &str, folder: &Path) -> Option<PathBuf> {
    let decoded = percent_decoded(name);
    [Some(name.to_owned()), decoded].into_iter().flatten().filter(|n| is_media_name(n))
        .map(|n| folder.join(n)).find(|p| p.parent() == Some(folder) && p.is_file())
}

fn percent_decoded(name: &str) -> Option<String> {
    if !name.contains('%') { return None }
    let (bytes, mut out, mut i) = (name.as_bytes(), Vec::new(), 0);
    while i < bytes.len() {
        let hex = (bytes[i] == b'%').then(|| name.get(i + 1..i + 3)).flatten().and_then(|h| u8::from_str_radix(h, 16).ok());
        match hex { Some(b) => { out.push(b); i += 3 } None => { out.push(bytes[i]); i += 1 } }
    }
    String::from_utf8(out).ok()
}

// ── Le texte d'une carte ─────────────────────────────────────────────────────

/// Les champs non vides, séparés d'une ligne blanche : ce que la recherche voit d'une note.
#[cfg(test)]
pub fn note_text(fields: &str) -> String {
    fields.split(FIELD_SEPARATOR).map(|f| field_text(f, false)).filter(|t| !t.is_empty()).collect::<Vec<_>>().join("\n\n")
}

/// Le texte du fichier recopié : les champs séparés par leur ligne, les réponses des trous bornées.
pub fn note_markup(fields: &str) -> String {
    fields.split(FIELD_SEPARATOR).map(|f| field_text(f, true))
        .filter(|t| !fouine_extract::copied::without_cloze_bounds(t).is_empty())
        .collect::<Vec<_>>().join(&format!("\n{FIELD_LINE}\n"))
}

static SOUND: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"\[sound:[^\]]*\]").expect("motif"));
static MATH: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"(?i)\[/?(?:latex|\$\$|\$)\]").expect("motif"));
static IMAGE: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r#"(?i)<img\b[^>]*?\bsrc\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>]+))"#).expect("motif")
});

/// Le texte d'un champ : trous résolus, sons et marques de formule retirés, HTML lu.
pub fn field_text(html: &str, marking: bool) -> String {
    let mut text = resolving_cloze(html, marking);
    if text.contains('[') {
        text = SOUND.replace_all(&text, "").into_owned();
        text = MATH.replace_all(&text, " ").into_owned();
    }
    fouine_extract::html_to_text(&text).trim().to_owned()
}

/// Le `src` de chaque image, sans doublon, et seulement un nom du dossier de médias.
pub fn image_names(fields: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    IMAGE.captures_iter(fields).filter_map(|c| (1..=3).find_map(|i| c.get(i)).map(|m| fouine_extract::html_unescape(m.as_str()).trim().to_owned()))
        .filter(|n| is_media_name(n) && seen.insert(n.clone())).collect()
}

pub fn is_media_name(name: &str) -> bool {
    !name.is_empty() && !name.starts_with('.') && !name.contains(['/', ':', '\n', '\r', '\0']) && !name.contains("-->")
}

/// `{{c1::réponse::indice}}` → `réponse`, de l'intérieur vers l'extérieur. Un trou mal fermé reste tel quel.
fn resolving_cloze(text: &str, marking: bool) -> String {
    let mut current = text.to_owned();
    while current.contains("{{c") {
        let Some((start, open_end, close)) = innermost(&current) else { break };
        let answer = cloze_answer(&current[open_end..close]);
        let replacement = if marking && !answer.is_empty() { format!("{CLOZE_OPEN}{answer}{CLOZE_CLOSE}") } else { answer };
        current.replace_range(start..close + 2, &replacement);
    }
    current
}

/// Le premier `}}` qui ferme un trou, et l'ouverture la plus proche avant lui.
fn innermost(text: &str) -> Option<(usize, usize, usize)> {
    let mut from = 0;
    while let Some(n) = text[from..].find("}}") {
        let close = from + n;
        let mut opener = None;
        for (at, _) in text[..close].match_indices("{{c") {
            let digits = text[at + 3..close].bytes().take_while(u8::is_ascii_digit).count();
            if digits > 0 && text[at + 3 + digits..close].starts_with("::") { opener = Some((at, at + 3 + digits + 2)); }
        }
        if let Some((start, open_end)) = opener { return Some((start, open_end, close)) }
        from = close + 2;
    }
    None
}

fn cloze_answer(content: &str) -> String {
    let answer = content.split_once("::").map_or(content, |(a, _)| a);
    if answer.starts_with("image-occlusion:") { String::new() } else { answer.to_owned() }
}
