//! Sons et vidéos : ce qu'ils disent d'eux-mêmes, lu dans le fichier pour les formats courants
//! (`probe`), par `ffprobe` pour les autres. La parole est l'affaire d'un autre étage, à qui l'on ne
//! donne que des échantillons.
use crate::{ExtractOptions, date, paginate, tool};
use fouine_core::{DocMeta, Extraction, FouineError, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{ffi::OsStr, path::{Path, PathBuf}, sync::OnceLock};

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

/// Un morceau d'enregistrement, en secondes : une « page » de l'index.
pub const WINDOW: u32 = 600;
/// Un reste plus court rejoint le morceau précédent.
const CRUMB: f64 = 30.0;

/// En combien de morceaux s'écoute un enregistrement.
pub fn windows(seconds: f64) -> u32 { ((seconds - CRUMB) / f64::from(WINDOW)).ceil().max(1.0) as u32 }

pub fn probe(path: &Path) -> Result<Media> { described(path).map(|root| media(&root)) }

/// Le JSON de ffprobe, ou son imitation quand le format se lit sans lui.
fn described(path: &Path) -> Result<Value> { crate::probe::probe(path).map_or_else(|| ffprobe(path), Ok) }

fn media(root: &Value) -> Media {
    // La pochette d'un album est une piste vidéo : seul le son compte.
    let audio = root["streams"].as_array().into_iter().flatten().any(|s| s["codec_type"] == "audio");
    Media { seconds: seconds(&root["format"]["duration"]).filter(|d| d.is_finite() && *d > 0.0).unwrap_or(0.0), audio }
}

/// Mono, 16 kHz, f32 petit-boutistes : ce qu'attend la reconnaissance de la parole.
///
/// ffmpeg s'arrête pour de bon quand trop de paquets sont abîmés, même si le son redevient bon plus
/// loin : un passage illisible emportait tout ce qui le suit. La suite se relit alors par tranches
/// courtes, du silence à la place de ce qui est perdu, pour que l'heure des mots reste juste.
pub fn sound(path: &Path, start: u32, seconds: u32) -> Result<Vec<u8>> {
    let whole = decode(path, start, seconds);
    if matches!(whole, Err(FouineError::Skipped(_))) { return whole }
    let there = probe(path).map_or(0.0, |m| m.seconds) - f64::from(start);
    let expected = there.clamp(0.0, f64::from(seconds)) as usize * SOUND_BYTES;
    let got = whole.as_ref().map_or(0, Vec::len);
    if got + SLICE as usize * SOUND_BYTES / 2 >= expected { return whole }
    let size = SLICE as usize * SOUND_BYTES;
    // La tranche où la lecture s'est arrêtée se relit : sa fin ne vaut rien.
    let kept = got / size;
    let mut pcm = whole.as_ref().map(|w| w[..kept * size].to_vec()).unwrap_or_default();
    let mut end = pcm.len();
    for at in (kept as u32 * SLICE..expected.div_ceil(SOUND_BYTES) as u32).step_by(SLICE as usize) {
        let slice = decode(path, start + at, SLICE).unwrap_or_default();
        let audible = slice.as_chunks::<4>().0.iter().all(|b| f32::from_le_bytes(*b).abs() <= GARBAGE);
        if audible && !slice.is_empty() { pcm.extend_from_slice(&slice); end = pcm.len(); }
        pcm.resize((at / SLICE + 1) as usize * size, 0);
    }
    // Rien de lisible après l'arrêt : la piste finit là, ou tout le reste est perdu.
    pcm.truncate(end.max(kept * size));
    if pcm.is_empty() { whole } else { Ok(pcm) }
}

/// Une seconde de son : 16 000 échantillons de quatre octets.
const SOUND_BYTES: usize = 64_000;
/// Longueur d'une tranche relue, en secondes.
const SLICE: u32 = 10;
/// Aucun son sain n'approche cette amplitude : ce sont des paquets abîmés pris pour du son.
const GARBAGE: f32 = 4.0;

fn decode(path: &Path, start: u32, seconds: u32) -> Result<Vec<u8>> {
    let (start, length) = (start.to_string(), seconds.to_string());
    let before = ["-v", "error", "-nostdin", "-threads", "1", "-protocol_whitelist", "file", "-ss", &start, "-t", &length, "-i"];
    // `async` : un trou laissé par des paquets perdus devient du silence. Un son sain ne change pas d'un bit.
    let after = ["-map", "0:a:0", "-vn", "-sn", "-dn", "-af", "aresample=async=1:first_pts=0", "-ac", "1", "-ar", "16000", "-f", "f32le", "pipe:1"];
    let args = before.iter().map(OsStr::new).chain([path.as_os_str()]).chain(after.iter().map(OsStr::new));
    let mut pcm = tool::run("ffmpeg", &tool::name(path), args, (seconds as usize + 1) * SOUND_BYTES)?;
    pcm.truncate(pcm.len() / 4 * 4);
    Ok(pcm)
}

fn seconds(v: &Value) -> Option<f64> { v.as_str().and_then(|s| s.parse().ok()) }

fn ffprobe(path: &Path) -> Result<Value> {
    // Une liste de lecture déguisée ne doit rien aller chercher ailleurs que sur le disque.
    let args = ["-v", "error", "-protocol_whitelist", "file", "-show_format", "-show_streams", "-show_chapters", "-print_format", "json", "-i"];
    let json = tool::run("ffprobe", &tool::name(path), args.iter().map(OsStr::new).chain([path.as_os_str()]), 8 << 20)?;
    let root: Value = serde_json::from_slice(&json).map_err(|_| FouineError::Extraction("unreadable media".into()))?;
    if root["format"].is_null() { return Err(FouineError::Extraction("unreadable media".into())); }
    Ok(root)
}

/// Les balises 3GPP (`moov/udta/titl`, `perf`…) qu'AVFoundation écrit dans un MP4 : ffmpeg les prend
/// pour des chaînes QuickTime et les rend vides.
/// Les boîtes parcourues à chaque niveau, au plus.
const MAX_BOXES: usize = 4_096;

fn asset_tags(path: &Path) -> Vec<(&'static str, String)> {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut f) = std::fs::File::open(path) else { return Vec::new() };
    let end = f.metadata().map_or(0, |m| m.len());
    // La boîte `want` entre deux positions : le début de son contenu et sa fin.
    let mut boxes = |from: u64, to: u64, want: &[u8; 4]| -> Option<(u64, u64)> {
        let mut at = from;
        // Des milliers de boîtes vides ne doivent pas faire lire tout un fichier par huit octets.
        for _ in 0..MAX_BOXES {
            if at + 8 > to { break }
            let mut h = [0u8; 16];
            f.seek(SeekFrom::Start(at)).ok()?;
            f.read_exact(&mut h[..8]).ok()?;
            let (mut size, mut head) = (u64::from(u32::from_be_bytes(h[..4].try_into().ok()?)), 8);
            if size == 1 { f.read_exact(&mut h[8..]).ok()?; size = u64::from_be_bytes(h[8..].try_into().ok()?); head = 16 }
            if size == 0 { size = to - at }
            if size < head || at.checked_add(size).is_none_or(|e| e > to) { return None }
            if &h[4..8] == want { return Some((at + head, at + size)) }
            at += size;
        }
        None
    };
    let Some((udta, udta_end)) = boxes(0, end, b"moov").and_then(|(a, b)| boxes(a, b, b"udta")) else { return Vec::new() };
    let mut data = vec![0u8; (udta_end - udta).min(1 << 20) as usize];
    if f.seek(SeekFrom::Start(udta)).and_then(|_| f.read_exact(&mut data)).is_err() { return Vec::new() }
    let mut tags = Vec::new();
    let mut rest = &data[..];
    while rest.len() >= 8 {
        let size = (u32::from_be_bytes(rest[..4].try_into().unwrap()) as usize).clamp(8, rest.len());
        let (kind, body) = (&rest[4..8], &rest[8..size]);
        rest = &rest[size..];
        // Boîte complète (4 octets), langue (2), puis la chaîne, UTF-8 ou UTF-16 marqué, finie par un nul.
        let key = match kind { b"titl" => "title", b"perf" => "artist", b"auth" => "author", b"dscp" => "description", b"albm" => "album",
                               b"yrrc" if body.len() >= 6 => { tags.push(("date", u16::from_be_bytes([body[4], body[5]]).to_string())); continue }
                               _ => continue };
        let Some(s) = body.get(6..) else { continue };
        let text = if let Some(u) = s.strip_prefix(&[0xFE, 0xFF]) {
            String::from_utf16_lossy(&u.as_chunks::<2>().0.iter().map(|c| u16::from_be_bytes(*c)).take_while(|c| *c != 0).collect::<Vec<_>>())
        } else {
            String::from_utf8_lossy(s.split(|b| *b == 0).next().unwrap_or_default()).into_owned()
        };
        if !text.trim().is_empty() { tags.push((key, text)); }
    }
    tags
}

pub fn read(path: &Path, ext: &str, o: &ExtractOptions) -> Result<Extraction> {
    let mut root = described(path)?;
    if matches!(ext, "mp4" | "m4v" | "m4a" | "m4b" | "mov")
        && let Some(table) = root["format"].as_object_mut().map(|f| f.entry("tags").or_insert_with(|| Value::Object(Default::default())))
        && let Some(table) = table.as_object_mut() {
        for (key, value) in asset_tags(path) {
            if table.get(key).and_then(Value::as_str).is_none_or(|v| v.trim().is_empty()) { table.insert(key.into(), Value::String(value)); }
        }
    }
    let (text, mut meta) = describe(&root);
    let to_hear = if o.transcribe_minutes == 0 { Err(String::new()) }
        else if let Some(why) = music(path, &root) { Err(why.into()) } else { to_hear(media(&root), o.transcribe_minutes) };
    // Une durée ou l'heure d'une caméra, seules, ne se cherchent pas.
    if let (true, Err(why)) = (text.is_empty(), &to_hear) {
        return Err(FouineError::Skipped(if why.is_empty() { "no metadata".into() } else { format!("no metadata ({why})") }));
    }
    if let Err(why) = &to_hear && !why.is_empty() { paginate::add_note(&mut meta, &format!("not transcribed: {why}")); }
    let mut out = if text.is_empty() { Extraction { meta, ..Default::default() } } else { paginate::from_text(text, &[], meta, &o.limits) };
    // La parole vient APRÈS les balises : des pages à écouter, comme d'autres sont à reconnaître.
    let first = out.page_count + 1;
    out.page_count += to_hear.unwrap_or(0);
    out.ocr_candidates = (first..=out.page_count).collect();
    Ok(out)
}

const SHORTEST: f64 = 3.0;

/// Le nombre de morceaux à écouter, ou pourquoi aucun.
pub(crate) fn to_hear(m: Media, max_minutes: u32) -> std::result::Result<u32, String> {
    if !m.audio { return Err("no audio track".into()) }
    if m.seconds <= 0.0 { return Err("unknown duration".into()) }
    if m.seconds > f64::from(max_minutes) * 60.0 { return Err(format!("longer than {max_minutes} min")) }
    // Moins de trois secondes : un bruit de jeu, un effet, un bip, pas une parole à écrire.
    if m.seconds < SHORTEST { return Err("no speech".into()) }
    Ok(windows(m.seconds))
}

/// La musique ne s'écoute pas : ce qui est rangé dans le dossier Musique, et les pistes qui disent
/// leur album ou leur artiste. Un livre audio, un podcast ou un mémo vocal parlent, eux.
fn music(path: &Path, root: &Value) -> Option<&'static str> {
    let tag = tags(root);
    let genre = tag(&["genre"]).unwrap_or_default().to_lowercase();
    let spoken = ["podcast", "audiobook", "audio book", "livre audio", "speech", "spoken", "voice"].iter().any(|w| genre.contains(w));
    if spoken || path.extension().is_some_and(|e| e.eq_ignore_ascii_case("m4b")) { return None }
    if music_folders().iter().any(|d| path.starts_with(d)) { return Some("music folder") }
    tag(&["album", "artist", "album_artist"]).map(|_| "music (album or artist)")
}

/// Le dossier Musique du bureau (`XDG_MUSIC_DIR`, sinon `~/Music`), tel qu'écrit et tel qu'il est.
fn music_folders() -> &'static [PathBuf] {
    static FOLDERS: OnceLock<Vec<PathBuf>> = OnceLock::new();
    FOLDERS.get_or_init(|| {
        let home = fouine_core::paths::home();
        let config = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()).map_or_else(|| home.join(".config"), PathBuf::from);
        let named = std::fs::read_to_string(config.join("user-dirs.dirs")).unwrap_or_default();
        let dir = user_dir(&named, "MUSIC", &home).unwrap_or_else(|| home.join("Music"));
        // Un dossier désactivé vaut le dossier personnel : rien n'y serait plus transcrit.
        if dir == home || dir.parent().is_none() { return vec![] }
        dir.canonicalize().ok().filter(|real| *real != dir).into_iter().chain([dir]).collect()
    })
}

/// `XDG_<KEY>_DIR="$HOME/…"` de `user-dirs.dirs`.
fn user_dir(named: &str, key: &str, home: &Path) -> Option<PathBuf> {
    let v = named.lines().find_map(|l| l.trim().strip_prefix("XDG_")?.strip_prefix(key)?.strip_prefix("_DIR="))?.trim().trim_matches('"');
    Some(match v.strip_prefix("$HOME") { Some(rest) => home.join(rest.trim_start_matches('/')), None => PathBuf::from(v) })
}

/// Une balise, quel que soit le conteneur : Ogg les range dans la piste, et la casse des noms varie.
/// La pochette n'en est pas une (« Cover (front) ») ; ffmpeg 9 suffixe la langue des commentaires
/// ID3 (`comment-fra`) et des paroles (`lyrics-eng`, `lyrics-refrain-eng`).
fn tags<'a>(root: &'a Value) -> impl Fn(&[&str]) -> Option<&'a str> {
    let tables: Vec<&Value> = std::iter::once(&root["format"]["tags"])
        .chain(root["streams"].as_array().into_iter().flatten().filter(|s| s["disposition"]["attached_pic"] != 1).map(|s| &s["tags"])).collect();
    let comment = |k: &str| k.len() == 11 && k.as_bytes()[..8].eq_ignore_ascii_case(b"comment-") && k.bytes().skip(8).all(|c| c.is_ascii_alphabetic());
    move |names: &[&str]| names.iter().find_map(|name| tables.iter().find_map(|t| t.as_object()?.iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name) || *name == "lyrics" && k.to_lowercase().starts_with("lyrics-") || *name == "comment" && comment(k))
        .and_then(|(_, v)| v.as_str()).map(str::trim).filter(|v| !v.is_empty())))
}

fn describe(root: &Value) -> (String, DocMeta) {
    let tag = tags(root);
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

    /// Lu sans ffprobe, un son répond comme avec : texte et fiche, musique ou non, piste son, durée
    /// (à la milliseconde : un MP4 la donne en millièmes).
    fn comme_ffprobe(path: &Path) -> std::result::Result<(), String> {
        let native = crate::probe::probe(path).ok_or("not read natively")?;
        let reference = ffprobe(path).map_err(|e| e.to_string())?;
        let said = |root: &Value| { let (text, meta) = describe(root); format!("{text:?} {:?} {:?} {:?} {:?}", meta.title, meta.author, meta.doc_date, music(path, root)) };
        let (a, b) = (said(&native), said(&reference));
        if a != b { return Err(format!("{a} ≠ {b}")) }
        let (a, b) = (media(&native), media(&reference));
        if a.audio != b.audio || (a.seconds - b.seconds).abs() > 0.0015 { return Err(format!("{a:?} ≠ {b:?}")) }
        Ok(())
    }

    /// `FOUINE_SONS=dossier` : chaque fichier comparé, les écarts et les refus listés.
    #[test]
    #[ignore = "a folder of recordings, and ffprobe"]
    fn un_dossier_se_lit_comme_avec_ffprobe() {
        let dir = std::env::var_os("FOUINE_SONS").expect("FOUINE_SONS");
        let (mut same, mut refused, mut differ) = (0, Vec::new(), Vec::new());
        let mut paths: Vec<PathBuf> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).collect();
        paths.sort();
        for path in paths {
            match comme_ffprobe(&path) {
                Ok(()) => same += 1,
                Err(e) if e == "not read natively" => refused.push(path.display().to_string()),
                Err(e) => differ.push(format!("{}: {e}", path.display())),
            }
        }
        eprintln!("{same} same, {} left to ffprobe: {refused:?}", refused.len());
        assert!(differ.is_empty(), "{}", differ.join("\n"));
    }

    /// Un passage illisible au milieu d'un enregistrement n'emporte pas ce qui le suit, et ce qui le
    /// suit garde son heure.
    #[test]
    fn un_passage_abime_n_emporte_pas_la_suite() {
        let Some(ffmpeg) = crate::tool::find("ffmpeg") else { return };
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("a.m4a");
        // Un son de plus en plus fort : chaque seconde se reconnaît à son niveau.
        let made = std::process::Command::new(&ffmpeg).args(["-v", "error", "-nostdin", "-f", "lavfi", "-i", "sine=frequency=300:duration=120:sample_rate=16000",
            "-af", "volume='0.2+t/60':eval=frame", "-c:a", "aac", "-b:a", "64k"]).arg(&path).status().is_ok_and(|s| s.success());
        if !made { return }
        let healthy = sound(&path, 0, 121).unwrap();
        let level = |pcm: &[u8], at: usize| {
            let second = &pcm[at * SOUND_BYTES..(at + 1) * SOUND_BYTES];
            (second.as_chunks::<4>().0.iter().map(|b| f64::from(f32::from_le_bytes(*b)).powi(2)).sum::<f64>() / 16_000.0).sqrt()
        };
        let whole = std::fs::read(&path).unwrap();
        // Ces graines-là arrêtent ffmpeg 9 pour de bon vers 24 s ; d'autres ne laissent que des trous.
        for mut seed in [1u64, 2, 11, 12] {
            let mut bytes = whole.clone();
            let (from, to) = (bytes.len() / 5, bytes.len() * 7 / 10);
            for b in &mut bytes[from..to] { seed ^= seed << 13; seed ^= seed >> 7; seed ^= seed << 17; *b = seed as u8; }
            std::fs::write(&path, &bytes).unwrap();
            let read = sound(&path, 0, 121).unwrap();
            assert!(read.len().abs_diff(healthy.len()) < SOUND_BYTES, "{} contre {}", read.len(), healthy.len());
            for at in [5, 15, 95, 105, 115] { assert!((level(&read, at) - level(&healthy, at)).abs() < 0.01, "seconde {at}"); }
        }
    }

    #[test]
    fn la_pochette_n_est_pas_une_balise_mais_un_commentaire_id3_si() {
        // ffmpeg 9 suffixe la langue d'un COMM ; la pochette devient une piste « Cover (front) ».
        let root = serde_json::json!({ "format": { "tags": { "comment-fra": "Dit en séance", "comment-iTunNORM-eng": " 0000" } },
            "streams": [{ "codec_type": "audio" }, { "codec_type": "video", "disposition": { "attached_pic": 1 }, "tags": { "title": "pochette", "comment": "Cover (front)" } }] });
        assert_eq!(describe(&root).0, "Comment: Dit en séance");
    }

    /// Les sons que fabrique ffmpeg, balisés ou non, avec ou sans en-tête Xing : lus sans ffprobe,
    /// ils disent la même chose qu'avec.
    #[test]
    fn les_sons_courants_se_lisent_comme_avec_ffprobe() {
        let (Some(ffmpeg), Some(_)) = (crate::tool::find("ffmpeg"), crate::tool::find("ffprobe")) else { return };
        let d = tempfile::tempdir().unwrap();
        let tags = ["title=Réunion", "artist=Une radio", "album=Saison 2", "date=2021-05-04", "comment=Un mot", "genre=Podcast", "description=Résumé", "lyrics=la la"];
        let tagged: Vec<&str> = tags.iter().flat_map(|t| ["-metadata", t]).collect();
        let cases: [(&str, &[&str], bool); 12] = [
            ("pcm.wav", &[], true), ("id3.wav", &["-write_id3v2", "1"], true), ("bext.wav", &["-write_bext", "1"], true), ("u8.wav", &["-c:a", "pcm_u8"], false),
            ("a.flac", &[], true), ("a.ogg", &["-c:a", "libvorbis"], true), ("a.opus", &["-c:a", "libopus"], true),
            ("info.mp3", &["-c:a", "libmp3lame", "-q:a", "5"], true), ("cbr.mp3", &["-c:a", "libmp3lame", "-b:a", "64k", "-write_xing", "0"], true),
            ("v23.mp3", &["-c:a", "libmp3lame", "-id3v2_version", "3"], true), ("a.m4a", &["-c:a", "aac"], true), ("nu.m4a", &["-c:a", "aac"], false),
        ];
        for (name, args, with_tags) in cases {
            let path = d.path().join(name);
            let made = std::process::Command::new(&ffmpeg).args(["-v", "error", "-nostdin", "-f", "lavfi", "-i", "sine=frequency=300:duration=3.7:sample_rate=48000", "-map_metadata", "-1"])
                .args(args).args(if with_tags { &tagged[..] } else { &[] }).arg(&path).status().is_ok_and(|s| s.success());
            // Un codec absent de cette version de ffmpeg : rien à comparer.
            if !made { continue }
            assert_eq!(comme_ffprobe(&path), Ok(()), "{name}");
        }
    }

    #[test]
    fn les_boites_piegees_ne_bloquent_ni_ne_paniquent() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("a.mp4");
        let boxed = |kind: &[u8], body: &[u8]| [&(body.len() as u32 + 8).to_be_bytes()[..], kind, body].concat();
        let titl = boxed(b"titl", &[&[0, 0, 0, 0, 0x15, 0xC7][..], b"Le titre\0"].concat());
        let good = boxed(b"moov", &boxed(b"udta", &titl));
        // Une taille sur 64 bits qui déborderait l'addition, avant la bonne boîte.
        let huge = [&1u32.to_be_bytes()[..], b"free", &u64::MAX.to_be_bytes()].concat();
        std::fs::write(&path, [huge.as_slice(), &good].concat()).unwrap();
        assert!(asset_tags(&path).is_empty());
        // Cent mille boîtes vides avant `moov` : on renonce sans lire jusqu'au bout.
        std::fs::write(&path, [boxed(b"free", b"").repeat(100_000), good.clone()].concat()).unwrap();
        assert!(asset_tags(&path).is_empty());
        std::fs::write(&path, &good).unwrap();
        assert_eq!(asset_tags(&path), [("title", "Le titre".to_string())]);
    }
    #[test]
    fn ce_qui_s_ecoute() {
        let m = |seconds, audio| to_hear(Media { seconds, audio }, 60);
        assert_eq!([3.0, 600.0, 629.0, 640.0, 1230.0, 3600.0].map(|s| m(s, true).unwrap()), [1, 1, 1, 2, 2, 6]);
        for (s, audio, why) in [(60.0, false, "no audio"), (0.0, true, "unknown"), (3601.0, true, "longer than 60 min"), (0.4, true, "no speech"), (2.9, true, "no speech")] {
            assert!(m(s, audio).unwrap_err().starts_with(why));
        }
    }
    #[test]
    fn la_musique_ne_s_ecoute_pas() {
        let with = |tags: Value| serde_json::json!({ "format": { "tags": tags } });
        let p = Path::new("/ailleurs/piste.mp3");
        assert_eq!(music(p, &with(serde_json::json!({ "ALBUM": "Disque" }))), Some("music (album or artist)"));
        assert_eq!(music(p, &serde_json::json!({ "format": {}, "streams": [{ "tags": { "artist": "Groupe" } }] })), Some("music (album or artist)"));
        assert_eq!(music(p, &with(serde_json::json!({ "title": "Réunion", "artist": " " }))), None);
        // Ce qui parle s'écoute, même avec un artiste.
        assert_eq!(music(p, &with(serde_json::json!({ "artist": "Une radio", "genre": "Podcast" }))), None);
        assert_eq!(music(Path::new("/ailleurs/livre.M4B"), &with(serde_json::json!({ "album": "Tome 1" }))), None);
        let named = "# xdg-user-dirs\nXDG_MUSIC_DIR=\"$HOME/Musique\"\nXDG_VIDEOS_DIR=\"/data/films\"\n";
        let home = Path::new("/home/a");
        assert_eq!(user_dir(named, "MUSIC", home), Some("/home/a/Musique".into()));
        assert_eq!(user_dir(named, "VIDEOS", home), Some("/data/films".into()));
        assert_eq!(user_dir(named, "DOCUMENTS", home), None);
    }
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
