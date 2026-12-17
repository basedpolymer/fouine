//! Sons et vidéos : ce qu'ils disent d'eux-mêmes, lu par `ffprobe`. La parole est l'affaire d'un
//! autre étage, à qui l'on ne donne que des échantillons.
use crate::{ExtractOptions, date, paginate, tool};
use fouine_core::{DocMeta, Extraction, FouineError, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{ffi::OsStr, path::Path};

pub const EXTENSIONS: &[&str] = &[
    "mp3", "m4a", "m4b", "aac", "wav", "aiff", "aif", "flac", "caf", "ogg", "oga", "opus", "mp4", "m4v", "mov", "avi", "mkv", "wmv", "webm",
];
const LABELS: &[(&str, &[&str])] = &[
    ("Title", &["title"]), ("Artist", &["artist", "album_artist"]), ("Album", &["album"]), ("Author", &["author"]), ("Creator", &["composer"]),
    ("Description", &["description", "synopsis"]), ("Publisher", &["publisher"]), ("Date", &["date"]), ("Comment", &["comment"]),
    ("Lyrics", &["lyrics", "unsyncedlyrics"]),
];

/// Ce qu'il faut savoir avant d'écouter.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Media { /// Durée en secondes, 0 si le fichier ne la dit pas.
    pub seconds: f64, pub audio: bool }

pub fn probe(path: &Path) -> Result<Media> {
    let root = ffprobe(path)?;
    // La pochette d'un album est une piste vidéo : seul le son compte.
    let audio = root["streams"].as_array().into_iter().flatten().any(|s| s["codec_type"] == "audio");
    Ok(Media { seconds: seconds(&root["format"]["duration"]).filter(|d| d.is_finite() && *d > 0.0).unwrap_or(0.0), audio })
}

/// Mono, 16 kHz, f32 petit-boutistes : ce qu'attend la reconnaissance de la parole.
pub fn sound(path: &Path, start: u32, seconds: u32) -> Result<Vec<u8>> {
    let (start, length) = (start.to_string(), seconds.to_string());
    let before = ["-v", "error", "-nostdin", "-threads", "1", "-protocol_whitelist", "file,pipe", "-ss", &start, "-t", &length, "-i"];
    let after = ["-map", "0:a:0", "-vn", "-sn", "-dn", "-ac", "1", "-ar", "16000", "-f", "f32le", "pipe:1"];
    let args = before.iter().map(OsStr::new).chain([path.as_os_str()]).chain(after.iter().map(OsStr::new));
    let mut pcm = tool::run("ffmpeg", args, (seconds as usize + 1) * 64_000)?;
    pcm.truncate(pcm.len() / 4 * 4);
    Ok(pcm)
}

fn seconds(v: &Value) -> Option<f64> { v.as_str().and_then(|s| s.parse().ok()) }

fn ffprobe(path: &Path) -> Result<Value> {
    // Une liste de lecture déguisée ne doit rien aller chercher ailleurs que sur le disque.
    let args = ["-v", "error", "-protocol_whitelist", "file", "-show_format", "-show_streams", "-show_chapters", "-print_format", "json", "-i"];
    let json = tool::run("ffprobe", args.iter().map(OsStr::new).chain([path.as_os_str()]), 8 << 20)?;
    let root: Value = serde_json::from_slice(&json).map_err(|_| FouineError::Extraction("unreadable media".into()))?;
    if root["format"].is_null() { return Err(FouineError::Extraction("unreadable media".into())); }
    Ok(root)
}

pub fn read(path: &Path, _ext: &str, o: &ExtractOptions) -> Result<Extraction> {
    let root = ffprobe(path)?;
    let (text, meta) = describe(&root);
    // Une durée ou l'heure d'une caméra, seules, ne se cherchent pas.
    if text.is_empty() { return Err(FouineError::Skipped("no metadata".into())); }
    Ok(paginate::from_text(text, &[], meta, &o.limits))
}

fn describe(root: &Value) -> (String, DocMeta) {
    // Ogg range ses balises dans la piste ; la casse des noms varie d'un conteneur à l'autre.
    let tables: Vec<&Value> = std::iter::once(&root["format"]["tags"]).chain(root["streams"].as_array().into_iter().flatten().map(|s| &s["tags"])).collect();
    let tag = |names: &[&str]| names.iter().find_map(|name| tables.iter().find_map(|t| t.as_object()?.iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name) || *name == "lyrics" && k.to_lowercase().starts_with("lyrics-"))
        .and_then(|(_, v)| v.as_str()).map(str::trim).filter(|v| !v.is_empty())));
    let mut lines: Vec<String> = LABELS.iter().filter_map(|(label, names)| Some(format!("{label}: {}", tag(names)?))).collect();
    let chapters: Vec<String> = root["chapters"].as_array().into_iter().flatten()
        .filter_map(|c| Some(format!("[{}] {}", timestamp(seconds(&c["start_time"])?), c["tags"]["title"].as_str().map(str::trim).filter(|t| !t.is_empty())?))).collect();
    let meta = DocMeta { title: tag(&["title"]).map(Into::into), author: tag(&["artist", "author", "album_artist"]).map(Into::into), doc_date: ["creation_time", "date"].iter().find_map(|t| date::parse(tag(&[t])?)), ..Default::default() };
    if lines.is_empty() && chapters.is_empty() { return (String::new(), meta); }
    if let Some(d) = seconds(&root["format"]["duration"]).filter(|d| *d > 0.0) { lines.push(format!("Duration: {}", timestamp(d))); }
    if !chapters.is_empty() { lines.push("Chapters:".into()); lines.extend(chapters); }
    (lines.join("\n"), meta)
}

/// `12:40`, ou `1:02:05`.
pub fn timestamp(seconds: f64) -> String {
    let t = seconds.max(0.0) as u64;
    if t >= 3600 { format!("{}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60) } else { format!("{:02}:{:02}", t / 60, t % 60) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn balises_et_chapitres() {
        let root = serde_json::json!({ "format": { "duration": "3725.9", "tags": { "creation_time": "2024-03-05T10:00:00Z", "date": "2024" } },
            "streams": [{ "tags": { "TITLE": "Cristallisation", "ARTIST": " M. ", "lyrics-fra": "la la" } }], "chapters": [{ "start_time": "61.0", "tags": { "title": "Début" } }, { "start_time": "90" }] });
        let (text, meta) = describe(&root);
        assert_eq!(text, "Title: Cristallisation\nArtist: M.\nDate: 2024\nLyrics: la la\nDuration: 1:02:05\nChapters:\n[01:01] Début");
        assert_eq!((meta.author.as_deref(), meta.doc_date), (Some("M."), Some(1_709_640_000.0)));
        assert_eq!(describe(&serde_json::json!({ "format": { "duration": "3", "tags": { "creation_time": "2024-03-05T10:00:00Z" } } })).0, "");
    }
}
