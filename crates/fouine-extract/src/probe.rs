//! Les sons courants lus sans lancer `ffprobe` : WAV, FLAC, Ogg (Vorbis, Opus), MP3 et MP4.
//! Démarrer ffprobe coûte 60 à 500 ms par fichier ; lire quelques en-têtes, moins d'une
//! milliseconde. Le JSON rendu reprend le sien clé pour clé (noms, ordre, doublons joints, durée
//! arrondie à la microseconde) : les balises, la règle de la musique et les morceaux à écouter
//! répondent pareil. Ce qui sort de l'ordinaire rend `None` et ffprobe reprend la main :
//! chapitres, débit variable sans en-tête Xing, MP4 fragmenté, flux Ogg chaînés, codecs rares.
use serde_json::{Value, json};
use std::{fs::File, io::{Read, Seek, SeekFrom}, path::Path};

/// Ce qu'on lit d'un coup, au plus (balises et pochette comprises) : au-delà, ffprobe.
const MAX_READ: u64 = 16 << 20;
/// Les morceaux parcourus à chaque niveau (chunks, boîtes, blocs, cadres, pages), au plus.
const MAX_PARTS: usize = 4_096;

pub(crate) fn probe(path: &Path) -> Option<Value> {
    let mut src = Source::open(path)?;
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
    let head = src.read(0, 12)?;
    let found = if head.starts_with(b"RIFF") && head.get(8..12) == Some(&b"WAVE"[..]) { wav(&mut src) }
        else if head.starts_with(b"fLaC") { flac(&mut src, 0, Tags::default()) }
        else if head.starts_with(b"OggS") { ogg(&mut src) }
        else if head.get(4..8) == Some(&b"ftyp"[..]) && matches!(ext.as_str(), "mp4" | "m4a" | "m4b" | "m4v" | "mov") { mp4(&mut src) }
        else if head.starts_with(b"ID3") {
            // Comme libavformat : les balises ID3v2 de tête, puis le format qui suit.
            let mut tags = Tags::default();
            let end = id3v2(&mut src, 0, &mut tags)?;
            if src.read(end, 4)? == b"fLaC" { flac(&mut src, end, tags) } else if ext == "mp3" { mp3(&mut src, end, tags) } else { None }
        } else if ext == "mp3" { mp3(&mut src, 0, Tags::default()) } else { None };
    found.map(Found::json)
}

/// Ce que ffprobe aurait dit : durée, balises du fichier, pistes (son, image) et les leurs.
struct Found { micros: u64, format: Tags, streams: Vec<(&'static str, Tags)> }

impl Found {
    fn json(self) -> Value {
        let streams: Vec<Value> = self.streams.iter().map(|(kind, tags)| json!({ "codec_type": kind, "tags": tags.json() })).collect();
        let duration = format!("{}.{:06}", self.micros / 1_000_000, self.micros % 1_000_000);
        json!({ "format": { "duration": duration, "tags": self.format.json() }, "streams": streams, "chapters": [] })
    }
    fn audio(micros: u64, format: Tags, stream: Tags) -> Self { Self { micros, format, streams: vec![("audio", stream)] } }
}

/// `n / rate` secondes en microsecondes, arrondies au plus près comme `av_rescale`.
fn micros(n: u64, rate: u64) -> Option<u64> {
    if rate == 0 { return None }
    u64::try_from((u128::from(n) * 1_000_000 + u128::from(rate / 2)) / u128::from(rate)).ok()
}

/// Un dictionnaire de libavformat, imité : clés comparées sans casse, ordre gardé (ffprobe l'écrit
/// tel quel), et une entrée remplacée passe au bout tandis que la dernière vient boucher le trou.
#[derive(Debug, Default, Clone, PartialEq)]
struct Tags(Vec<(String, String)>);

#[derive(Clone, Copy, PartialEq)]
enum Set { Replace, Keep, Append }

impl Tags {
    fn has(&self, key: &str) -> bool { self.0.iter().any(|(k, _)| k.eq_ignore_ascii_case(key)) }
    /// `av_dict_set` : remplacer, garder l'ancienne valeur, ou l'allonger ; `None` efface.
    fn set(&mut self, key: &str, value: Option<&str>, how: Set) {
        let mut value = value.map(str::to_owned);
        if let Some(i) = self.0.iter().position(|(k, _)| k.eq_ignore_ascii_case(key)) {
            if how == Set::Keep { return }
            let (_, old) = self.0.swap_remove(i);
            if how == Set::Append && let Some(v) = &mut value { v.insert_str(0, &old) }
        }
        if let Some(v) = value { self.0.push((key.to_owned(), v)) }
    }
    fn put(&mut self, key: &str, value: &str) { self.set(key, Some(value), Set::Replace) }
    /// `ff_metadata_conv` : les noms du format deviennent ceux de ffmpeg ; les doublons restent,
    /// sauf à l'identique.
    fn rename(&mut self, table: &[(&str, &str)]) {
        for (key, value) in std::mem::take(&mut self.0) {
            let key = table.iter().find(|(from, _)| from.eq_ignore_ascii_case(&key)).map_or(key, |(_, to)| (*to).to_owned());
            if !self.0.iter().any(|(k, v)| k.eq_ignore_ascii_case(&key) && *v == value) { self.0.push((key, value)) }
        }
    }
    fn json(&self) -> Value { Value::Object(self.0.iter().map(|(k, v)| (k.clone(), Value::from(v.as_str()))).collect()) }
}

struct Source { file: File, len: u64 }

impl Source {
    fn open(path: &Path) -> Option<Self> {
        let file = File::open(path).ok()?;
        let len = file.metadata().ok()?.len();
        Some(Self { file, len })
    }
    /// Jusqu'à `n` octets depuis `at`, moins au bout du fichier ; `None` au-delà de `MAX_READ`.
    fn read(&mut self, at: u64, n: u64) -> Option<Vec<u8>> {
        if n > MAX_READ { return None }
        let mut buf = vec![0; usize::try_from(n.min(self.len.saturating_sub(at))).ok()?];
        self.file.seek(SeekFrom::Start(at)).ok()?;
        self.file.read_exact(&mut buf).ok()?;
        Some(buf)
    }
}

fn be(b: &[u8], at: usize, n: usize) -> Option<u64> { Some(b.get(at..at.checked_add(n)?)?.iter().fold(0, |v, x| v << 8 | u64::from(*x))) }
fn le(b: &[u8], at: usize, n: usize) -> Option<u64> { Some(b.get(at..at.checked_add(n)?)?.iter().rev().fold(0, |v, x| v << 8 | u64::from(*x))) }
fn usize_of(n: u64) -> Option<usize> { usize::try_from(n).ok() }
/// Une chaîne C : jusqu'au premier nul.
fn cstr(b: &[u8]) -> &[u8] { b.split(|c| *c == 0).next().unwrap_or_default() }
fn lossy(b: &[u8]) -> String { String::from_utf8_lossy(cstr(b)).into_owned() }
fn latin1(b: &[u8]) -> String { b.iter().map(|c| char::from(*c)).collect() }

// ---------------------------------------------------------------------------------------- WAV

const WAV_NAMES: &[(&str, &str)] = &[("description", "comment"), ("originator", "encoded_by"), ("origination_date", "date"), ("origination_time", "creation_time")];
const RIFF_INFO: &[(&str, &str)] = &[
    ("IART", "artist"), ("ICMT", "comment"), ("ICOP", "copyright"), ("ICRD", "date"), ("IGNR", "genre"), ("ILNG", "language"), ("INAM", "title"),
    ("IPRD", "album"), ("IPRT", "track"), ("ITRK", "track"), ("ISFT", "encoder"), ("ISMP", "timecode"), ("ITCH", "encoded_by"),
];

fn wav(src: &mut Source) -> Option<Found> {
    let mut tags = Tags::default();
    let (mut fmt, mut data) = (None::<Vec<u8>>, None);
    let mut at = 12u64;
    for _ in 0..MAX_PARTS {
        let h = src.read(at, 8)?;
        if h.len() < 8 { break }
        let (size, body) = (le(&h, 4, 4)?, at + 8);
        match &h[..4] {
            b"fmt " if fmt.is_none() => fmt = Some(src.read(body, size.min(40))?),
            // Une taille nulle ou maximale : un enregistrement inachevé, que ffprobe estime.
            b"data" if size == 0 || size == 0xFFFF_FFFF => return None,
            b"data" => data = Some((body, size)),
            b"bext" => bext(&src.read(body, size)?, &mut tags)?,
            b"LIST" | b"list" => {
                let list = src.read(body, size)?;
                match list.get(..4) {
                    Some(b"INFO") => info(&list[4..], &mut tags)?,
                    // Des noms de repères : des chapitres.
                    Some(b"adtl") => return None,
                    _ => {}
                }
            }
            b"ID3 " | b"id3 " => { id3v2(src, body, &mut tags)?; }
            _ => {}
        }
        at = body + size + (size & 1);
        if at >= src.len { break }
    }
    tags.rename(WAV_NAMES);
    tags.rename(RIFF_INFO);
    let (fmt, (data_at, size)) = (fmt?, data?);
    if data_at + size > src.len { return None }
    let (channels, rate, bits) = (le(&fmt, 2, 2)?, le(&fmt, 4, 4)?, le(&fmt, 14, 2)?);
    let mut tag = le(&fmt, 0, 2)?;
    if tag == 0xFFFE {
        // WAVE_FORMAT_EXTENSIBLE : le vrai format au début du GUID, et des bits utiles pleins.
        if le(&fmt, 18, 2)? != bits { return None }
        tag = le(&fmt, 24, 2)?;
    }
    // Le seul cas sûr : du PCM, dont la durée se compte. ADPCM, MP3 dans un WAV… : ffprobe.
    let width = match tag {
        1 if (1..=64).contains(&bits) && matches!(bits.div_ceil(8), 1..=4 | 8) => bits.div_ceil(8) * 8,
        3 if bits == 32 || bits == 64 => bits,
        6 | 7 if bits == 8 => 8,
        _ => return None,
    };
    if channels == 0 { return None }
    Some(Found::audio(micros(size * 8 / (channels * width), rate)?, tags, Tags::default()))
}

/// Les chaînes RIFF n'ont pas d'encodage dit : de l'UTF-8 s'il est valide, sinon du Windows-1252.
fn riff_text(b: &[u8]) -> String {
    let b = cstr(b);
    std::str::from_utf8(b).map_or_else(|_| encoding_rs::WINDOWS_1252.decode_without_bom_handling(b).0.into_owned(), str::to_owned)
}

/// `LIST INFO` : `INAM`, `IART`…
fn info(b: &[u8], tags: &mut Tags) -> Option<()> {
    let mut at = 0;
    for _ in 0..MAX_PARTS {
        if at + 8 > b.len() { break }
        let size = usize_of(le(b, at + 4, 4)?)?;
        // Un sous-chunk qui déborde : ffmpeg rattrape certains, pas nous.
        let value = b.get(at + 8..at + 8 + size)?;
        if b[at..at + 4] != [0; 4] { tags.put(&latin1(cstr(&b[at..at + 4])), &riff_text(value)) }
        at += 8 + size + (size & 1);
    }
    Some(())
}

/// Le `bext` des enregistreurs (Broadcast Wave).
fn bext(b: &[u8], tags: &mut Tags) -> Option<()> {
    if b.len() < 602 { return None }
    for (key, from, n) in [("description", 0, 256), ("originator", 256, 32), ("originator_reference", 288, 32), ("origination_date", 320, 10), ("origination_time", 330, 8)] {
        let s = riff_text(&b[from..from + n]);
        if !s.is_empty() { tags.put(key, &s) }
    }
    tags.put("time_reference", &le(b, 338, 8)?.to_string());
    if b.len() > 602 { tags.put("coding_history", &riff_text(&b[602..])) }
    Some(())
}

// --------------------------------------------------------------------------------------- FLAC

fn flac(src: &mut Source, start: u64, id3: Tags) -> Option<Found> {
    let (mut at, mut tags, mut info) = (start + 4, Tags::default(), None);
    for _ in 0..MAX_PARTS {
        let h = src.read(at, 4)?;
        if h.len() < 4 { return None }
        let (last, kind, size) = (h[0] & 0x80 != 0, h[0] & 0x7F, be(&h, 1, 3)?);
        match kind {
            0 if info.is_none() && size == 34 => {
                let b = src.read(at + 4, 34)?;
                info = Some((be(&b, 10, 3)? >> 4, be(&b, 13, 5)? & ((1 << 36) - 1)));
            }
            // STREAMINFO d'abord, et une seule fois.
            _ if info.is_none() => return None,
            0 => return None,
            4 => comments(&src.read(at + 4, size)?, &mut tags)?,
            _ => {}
        }
        at += 4 + size;
        if last { break }
    }
    let (rate, samples) = info?;
    // Sans nombre d'échantillons, ffprobe estime la durée par le débit.
    if samples == 0 { return None }
    // Les balises ID3 de tête ne servent qu'à défaut des commentaires.
    Some(Found::audio(micros(samples, rate)?, if tags.0.is_empty() { id3 } else { tags }, Tags::default()))
}

const VORBIS_NAMES: &[(&str, &str)] = &[("ALBUMARTIST", "album_artist"), ("TRACKNUMBER", "track"), ("DISCNUMBER", "disc"), ("DISCSUBTITLE", "disc_subtitle"), ("DESCRIPTION", "comment")];

/// Les commentaires Vorbis (FLAC, Ogg) : `CLÉ=valeur`, les doublons joints par « ; ». `None` pour
/// des chapitres (`CHAPTER001=…`), que ffprobe range à part.
fn comments(b: &[u8], tags: &mut Tags) -> Option<()> {
    let Some(vendor) = le(b, 0, 4).and_then(usize_of).filter(|v| b.len() >= 8 && b.len() - 8 >= *v) else { return Some(()) };
    let mut n = le(b, 4 + vendor, 4)?;
    let mut at = 8 + vendor;
    while b.len() - at >= 4 && n > 0 {
        let size = usize_of(le(b, at, 4)?)?;
        at += 4;
        if b.len() - at < size { break }
        let c = &b[at..at + size];
        (at, n) = (at + size, n - 1);
        let Some(eq) = c.iter().position(|x| *x == b'=') else { continue };
        if eq == 0 || eq + 1 == c.len() { continue }
        let (key, value) = (lossy(&c[..eq]), lossy(&c[eq + 1..]));
        if key.eq_ignore_ascii_case("METADATA_BLOCK_PICTURE") { continue }
        if key.len() >= 9 && key.as_bytes()[..7].eq_ignore_ascii_case(b"CHAPTER") && key.as_bytes()[7].is_ascii_digit() { return None }
        if tags.has(&key) { tags.set(&key, Some(";"), Set::Append) }
        tags.set(&key, Some(&value), Set::Append);
    }
    tags.rename(VORBIS_NAMES);
    Some(())
}

// ---------------------------------------------------------------------------------------- Ogg

/// Une page Ogg en tête de `b`, sa somme de contrôle vérifiée : (drapeaux, granule, série,
/// segments, début du corps, longueur).
struct Page<'a> { flags: u8, granule: i64, serial: u32, segments: &'a [u8], body: usize, len: usize }

fn page(b: &[u8]) -> Option<Page<'_>> {
    if !b.starts_with(b"OggS") || *b.get(4)? != 0 { return None }
    let n = usize::from(*b.get(26)?);
    let segments = b.get(27..27 + n)?;
    let len = 27 + n + segments.iter().map(|s| usize::from(*s)).sum::<usize>();
    if u64::from(ogg_crc(b.get(..len)?)) != le(b, 22, 4)? { return None }
    Some(Page { flags: b[5], granule: le(b, 6, 8)?.cast_signed(), serial: u32::try_from(le(b, 14, 4)?).ok()?, segments, body: 27 + n, len })
}

/// La somme de contrôle d'une page entière, son propre champ compté nul.
fn ogg_crc(page: &[u8]) -> u32 {
    [&page[..22], &[0; 4], &page[26..]].iter().flat_map(|p| p.iter()).fold(0u32, |crc, byte| {
        (0..8).fold(crc ^ (u32::from(*byte) << 24), |c, _| if c & 0x8000_0000 != 0 { c << 1 ^ 0x04C1_1DB7 } else { c << 1 })
    })
}

/// La page qui commence à `at` dans le fichier.
fn page_at(src: &mut Source, at: u64) -> Option<Vec<u8>> {
    let head = src.read(at, 27)?;
    let n = u64::from(*head.get(26)?);
    let table = src.read(at + 27, n)?;
    let body: u64 = table.iter().map(|s| u64::from(*s)).sum();
    src.read(at, 27 + n + body)
}

/// La plus longue page Ogg.
const MAX_PAGE: u64 = 65_307;

fn ogg(src: &mut Source) -> Option<Found> {
    // Les paquets d'en-tête d'un seul flux, Vorbis ou Opus, puis la première page de son.
    let (mut at, mut serial, mut packets, mut partial) = (0u64, None, Vec::<Vec<u8>>::new(), Vec::new());
    let mut first = None;
    for _ in 0..MAX_PARTS {
        let raw = page_at(src, at)?;
        let p = page(&raw)?;
        if p.flags & 2 != 0 { if serial.is_some() { return None } serial = Some(p.serial) } else if Some(p.serial) != serial { return None }
        let headers = match packets.first().map(|p| &p[..]) {
            Some(h) if h.starts_with(b"\x01vorbis") => 3,
            Some(h) if h.starts_with(b"OpusHead") => 2,
            Some(_) => return None,
            None => 1,
        };
        if packets.len() >= headers && headers > 1 {
            // Les en-têtes finissent une page : celle-ci ne porte que du son.
            let mut sizes = Vec::new();
            let (mut from, mut size) = (p.body, 0);
            for s in p.segments {
                size += usize::from(*s);
                if *s < 255 { sizes.push((from, size)); from += size; size = 0 }
            }
            first = Some((p.granule, p.flags, sizes.iter().map(|(f, n)| raw.get(*f..f + n).map(<[u8]>::to_vec)).collect::<Option<Vec<_>>>()?));
            break;
        }
        let mut from = p.body;
        for s in p.segments {
            let s = usize::from(*s);
            partial.extend_from_slice(raw.get(from..from + s)?);
            from += s;
            if partial.len() as u64 > MAX_READ { return None }
            if s < 255 { packets.push(std::mem::take(&mut partial)) }
        }
        at += p.len as u64;
    }
    let (granule, flags, audio) = first?;
    let (serial, head) = (serial?, packets.first()?);
    let mut tags = Tags::default();
    let (rate, start) = if head.starts_with(b"\x01vorbis") {
        if head.len() != 30 || le(head, 7, 4)? != 0 || !packets[1].starts_with(b"\x03vorbis") || !packets[2].starts_with(b"\x05vorbis") { return None }
        if packets[1].len() > 8 { comments(&packets[1][7..packets[1].len() - 1], &mut tags)? }
        // Un flux pris en route commence loin de zéro : la durée de ses paquets, que seul le
        // décodeur connaît, dirait où ; ffprobe s'en charge. Un paquet Vorbis rend au plus 4 096
        // échantillons.
        if granule < 0 || granule.cast_unsigned() > audio.len() as u64 * 4_096 { return None }
        (le(head, 12, 4)?, 0)
    } else {
        if head.len() < 19 || head[8] & 0xF0 != 0 || !packets[1].starts_with(b"OpusTags") { return None }
        comments(&packets[1][8..], &mut tags)?;
        // Le début d'un flux Opus : la granule de la première page moins ses paquets.
        if flags & 4 != 0 || granule < 0 { return None }
        let length: u64 = audio.iter().map(|p| opus_samples(p)).sum::<Option<u64>>()?;
        (48_000, granule.cast_unsigned().checked_sub(length)?)
    };
    // La fin : la dernière granule du flux, dans la dernière page possible.
    let from = src.len.saturating_sub(MAX_PAGE);
    let tail = src.read(from, src.len - from)?;
    let mut last = None;
    let mut i = 0;
    while let Some(k) = tail.get(i..).and_then(|t| t.windows(4).position(|w| w == b"OggS")) {
        i += k;
        match page(&tail[i..]) {
            Some(p) if p.serial != serial => return None,
            Some(p) => { if p.granule != -1 && p.granule != 0 { last = Some(p.granule) } i += p.len }
            None => i += 4,
        }
    }
    let samples = last?.cast_unsigned().checked_sub(start).filter(|n| *n > 0)?;
    Some(Found::audio(micros(samples, rate)?, Tags::default(), tags))
}

/// Les échantillons d'un paquet Opus, à 48 kHz, d'après son octet de table.
fn opus_samples(packet: &[u8]) -> Option<u64> {
    let toc = u64::from(*packet.first()?);
    let config = toc >> 3;
    let size = if config < 12 { (960 * (config & 3)).max(480) } else if config < 16 { 480 << (config & 1) } else { 120 << (config & 3) };
    let frames = match toc & 3 { 0 => 1, 3 => u64::from(*packet.get(1)? & 0x3F), _ => 2 };
    Some(size * frames)
}

// ---------------------------------------------------------------------------------------- MP3

/// L'en-tête d'une trame MPEG audio de couche III : (MPEG-1 ?, mono ?, débit en bit/s, fréquence,
/// taille de la trame).
fn frame(h: u32) -> Option<(bool, bool, u64, u64, u64)> {
    const BITRATES: [[u64; 15]; 2] = [[0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320], [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160]];
    if h >> 21 != 0x7FF || h >> 17 & 3 != 1 { return None }
    let version = h >> 19 & 3;
    let (bitrate, rate) = (h >> 12 & 15, h >> 10 & 3);
    if version == 1 || bitrate == 0 || bitrate == 15 || rate == 3 { return None }
    let mpeg1 = version == 3;
    let bitrate = BITRATES[usize::from(!mpeg1)][bitrate as usize] * 1000;
    let rate = [44_100, 48_000, 32_000][rate as usize] >> if mpeg1 { 0 } else if version == 2 { 1 } else { 2 };
    let size = if mpeg1 { 144 } else { 72 } * bitrate / rate + u64::from(h >> 9 & 1);
    Some((mpeg1, h >> 6 & 3 == 3, bitrate, rate, size))
}

fn mp3(src: &mut Source, off: u64, mut tags: Tags) -> Option<Found> {
    if tags.0.is_empty() { id3v1(src, &mut tags) }
    let b = src.read(off, 4_096)?;
    let (mpeg1, mono, bitrate, rate, _) = frame(u32::try_from(be(&b, 0, 4)?).ok()?)?;
    let spf: u64 = if mpeg1 { 1152 } else { 576 };
    let (mut frames, mut bytes, mut lame, mut pads) = (0, 0, false, 0);
    // Xing (débit variable) ou Info (constant), après les informations annexes de la trame.
    let x = 4 + match (mpeg1, mono) { (true, false) => 32, (true, true) | (false, false) => 17, (false, true) => 9 };
    if matches!(b.get(x..x + 4), Some(b"Xing" | b"Info")) {
        let flags = be(&b, x + 4, 4)?;
        let mut p = x + 8;
        if flags & 1 != 0 { frames = be(&b, p, 4)?; p += 4 }
        if flags & 2 != 0 { bytes = be(&b, p, 4)?; p += 4 }
        // Un fichier bien plus long que ne le dit l'en-tête : des morceaux mis bout à bout.
        let rest = src.len.saturating_sub(off + 4);
        if rest > bytes && bytes > 0 && rest - bytes > bytes >> 4 { frames = 0 }
        p += if flags & 4 != 0 { 100 } else { 0 } + if flags & 8 != 0 { 4 } else { 0 };
        // L'extension LAME : le silence ajouté au début et à la fin.
        if matches!(b.get(p..p + 4), Some(b"LAME" | b"Lavf" | b"Lavc")) { (lame, pads) = (true, be(&b, p + 21, 3)?) }
    }
    if matches!(b.get(36..40), Some(b"VBRI")) && be(&b, 40, 2)? == 1 { (bytes, frames) = (be(&b, 46, 4)?, be(&b, 50, 4)?) }
    // Le silence décrit par iTunes, en commentaire : ffprobe sait le lire.
    if !lame && tags.0.iter().any(|(k, _)| k.to_ascii_lowercase().starts_with("comment-itunsmpb") || k.eq_ignore_ascii_case("iTunSMPB")) { return None }
    let micros = if frames > 0 {
        micros((frames * spf).checked_sub((pads >> 12) + (pads & 4095)).filter(|n| *n > 0)?, rate)?
    } else if bytes > 0 {
        return None;
    } else {
        // Sans en-tête, ffprobe tire la durée de la taille et du débit : juste s'il est constant.
        let mut at = 0;
        for _ in 0..64 {
            let Some(h) = be(&b, at, 4) else { break };
            match frame(u32::try_from(h).ok()?) {
                Some((m, _, br, r, size)) if (m, br, r) == (mpeg1, bitrate, rate) => at += usize_of(size)?,
                Some(_) => return None,
                None if at == 0 || b.len() < 4_096 => break,
                None => return None,
            }
        }
        // En tics de 1/14 112 000 s, puis en microsecondes, arrondis à chaque fois comme ffmpeg.
        let ticks = (u128::from(src.len - off) * 8 * 14_112_000 + u128::from(bitrate / 2)) / u128::from(bitrate);
        u64::try_from((ticks * 1_000_000 + 7_056_000) / 14_112_000).ok()?
    };
    Some(Found::audio(micros, tags, Tags::default()))
}

/// Les genres numérotés d'ID3v1, que reprennent ID3v2 (« (13) ») et MP4 (`gnre`).
const GENRES: &str = "Blues|Classic Rock|Country|Dance|Disco|Funk|Grunge|Hip-Hop|Jazz|Metal|New Age|Oldies|Other|Pop|R&B|Rap|Reggae|Rock|\
Techno|Industrial|Alternative|Ska|Death Metal|Pranks|Soundtrack|Euro-Techno|Ambient|Trip-Hop|Vocal|Jazz+Funk|Fusion|Trance|Classical|\
Instrumental|Acid|House|Game|Sound Clip|Gospel|Noise|AlternRock|Bass|Soul|Punk|Space|Meditative|Instrumental Pop|Instrumental Rock|\
Ethnic|Gothic|Darkwave|Techno-Industrial|Electronic|Pop-Folk|Eurodance|Dream|Southern Rock|Comedy|Cult|Gangsta|Top 40|Christian Rap|\
Pop/Funk|Jungle|Native American|Cabaret|New Wave|Psychedelic|Rave|Showtunes|Trailer|Lo-Fi|Tribal|Acid Punk|Acid Jazz|Polka|Retro|\
Musical|Rock & Roll|Hard Rock|Folk|Folk-Rock|National Folk|Swing|Fast Fusion|Bebop|Latin|Revival|Celtic|Bluegrass|Avantgarde|\
Gothic Rock|Progressive Rock|Psychedelic Rock|Symphonic Rock|Slow Rock|Big Band|Chorus|Easy Listening|Acoustic|Humour|Speech|Chanson|\
Opera|Chamber Music|Sonata|Symphony|Booty Bass|Primus|Porn Groove|Satire|Slow Jam|Club|Tango|Samba|Folklore|Ballad|Power Ballad|\
Rhythmic Soul|Freestyle|Duet|Punk Rock|Drum Solo|A Cappella|Euro-House|Dance Hall|Goa|Drum & Bass|Club-House|Hardcore Techno|Terror|\
Indie|BritPop|Negerpunk|Polsk Punk|Beat|Christian Gangsta Rap|Heavy Metal|Black Metal|Crossover|Contemporary Christian|Christian Rock|\
Merengue|Salsa|Thrash Metal|Anime|Jpop|Synthpop|Abstract|Art Rock|Baroque|Bhangra|Big Beat|Breakbeat|Chillout|Downtempo|Dub|EBM|\
Eclectic|Electro|Electroclash|Emo|Experimental|Garage|Global|IDM|Illbient|Industro-Goth|Jam Band|Krautrock|Leftfield|Lounge|Math Rock|\
New Romantic|Nu-Breakz|Post-Punk|Post-Rock|Psytrance|Shoegaze|Space Rock|Trop Rock|World Music|Neoclassical|Audiobook|Audio Theatre|\
Neue Deutsche Welle|Podcast|Indie Rock|G-Funk|Dubstep|Garage Rock|Psybient";

fn genre(n: u64) -> Option<&'static str> { GENRES.split('|').nth(usize_of(n)?) }

/// Les 128 derniers octets : `TAG`, puis titre, artiste, album, année, commentaire, genre.
fn id3v1(src: &mut Source, tags: &mut Tags) {
    let Some(b) = src.read(src.len.saturating_sub(128), 128).filter(|b| src.len > 128 && b.starts_with(b"TAG")) else { return };
    for (key, from, n) in [("title", 3, 30), ("artist", 33, 30), ("album", 63, 30), ("date", 93, 4), ("comment", 97, 30)] {
        let s = lossy(&b[from..from + n]).trim_end_matches(' ').to_owned();
        if !s.is_empty() { tags.put(key, &s) }
    }
    if b[125] == 0 && b[126] != 0 { tags.put("track", &b[126].to_string()) }
    if let Some(g) = genre(u64::from(b[127])) { tags.put("genre", g) }
}

// -------------------------------------------------------------------------------------- ID3v2

const ID3_34: &[(&str, &str)] = &[
    ("COMM", "comment"), ("TALB", "album"), ("TCOM", "composer"), ("TCON", "genre"), ("TCOP", "copyright"), ("TENC", "encoded_by"), ("TIT2", "title"),
    ("TLAN", "language"), ("TPE1", "artist"), ("TPE2", "album_artist"), ("TPE3", "performer"), ("TPOS", "disc"), ("TPUB", "publisher"), ("TRCK", "track"),
    ("TSSE", "encoder"), ("USLT", "lyrics"),
];
const ID3_22: &[(&str, &str)] = &[
    ("TAL", "album"), ("TCO", "genre"), ("TCP", "compilation"), ("TT2", "title"), ("TEN", "encoded_by"), ("TP1", "artist"), ("TP2", "album_artist"),
    ("TP3", "performer"), ("TRK", "track"),
];
const ID3_4: &[(&str, &str)] = &[
    ("TCMP", "compilation"), ("TDRC", "date"), ("TDRL", "date"), ("TDEN", "creation_time"), ("TSOA", "album-sort"), ("TSOP", "artist-sort"),
    ("TSOT", "title-sort"), ("TSST", "disc_subtitle"), ("TIT1", "grouping"),
];

/// Les balises ID3v2 à partir de `at`, tag après tag, rangées dans `tags` comme le fait
/// libavformat. Rend où elles finissent ; `None` pour des chapitres ou des cadres compressés.
fn id3v2(src: &mut Source, mut at: u64, tags: &mut Tags) -> Option<u64> {
    for _ in 0..MAX_PARTS {
        let h = src.read(at, 10)?;
        if h.len() < 10 || !h.starts_with(b"ID3") || h[3] == 0xFF || h[4] == 0xFF || h[6..].iter().any(|b| b & 0x80 != 0) { break }
        let len = seven_bits(be(&h, 6, 4)?);
        frames(&src.read(at + 10, len)?, h[3], h[5], tags)?;
        at += 10 + len + if h[3] == 4 && h[5] & 0x10 != 0 { 10 } else { 0 };
    }
    tags.rename(ID3_34);
    tags.rename(ID3_22);
    tags.rename(ID3_4);
    merge_date(tags);
    Some(at)
}

/// Quatre octets de sept bits utiles.
fn seven_bits(v: u64) -> u64 { (v & 0x7F) | (v >> 1 & 0x3F80) | (v >> 2 & 0x1F_C000) | (v >> 3 & 0xFE0_0000) }
fn syncsafe(v: u64) -> Option<u64> { (v & 0x8080_8080 == 0).then(|| seven_bits(v)) }

/// Les cadres d'un tag. La version 2.4 se trompe souvent de façon de compter les tailles :
/// comme ffmpeg, on garde celle après laquelle tombe un cadre plausible.
fn frames(body: &[u8], version: u8, flags: u8, tags: &mut Tags) -> Option<()> {
    let (v34, head, comm) = match version { 2 if flags & 0x40 == 0 => (false, 6, &b"COM"[..]), 3 | 4 => (true, 10, &b"COMM"[..]), _ => return Some(()) };
    let unsync = flags & 0x80 != 0;
    let (mut at, mut len) = (0usize, body.len());
    if v34 && flags & 0x40 != 0 {
        let size = seven_bits(be(body, 0, 4)?);
        let Some(ext) = size.checked_sub(if version == 4 { 4 } else { 0 }).and_then(usize_of) else { return Some(()) };
        let Some(rest) = len.checked_sub(ext + 4) else { return Some(()) };
        (at, len) = (ext + 4, rest);
    }
    // Rend 1 si `rem` octets après `pos` finissent le tag, ne sont que du bourrage, ou commencent
    // par un cadre plausible.
    let plausible = |pos: usize, rem: usize| -> bool {
        if rem == 0 { return true }
        let Some(next) = body.get(pos..pos + rem.min(4)) else { return false };
        if rem < 4 { return next.iter().all(|b| *b == 0) }
        if next == [0; 4] { return true }
        if rem < 10 || !next.iter().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit()) { return false }
        be(body, pos + 4, 4).is_some_and(|n| syncsafe(n).unwrap_or(n) <= (rem - 10) as u64)
    };
    for _ in 0..MAX_PARTS {
        if len < head { break }
        let Some(id) = body.get(at..at + if v34 { 4 } else { 3 }) else { break };
        let (mut size, mut tflags) = (if v34 { be(body, at + 4, 4)? } else { be(body, at + 3, 3)? }, 0);
        if v34 {
            if version == 4 && size > 0x7F {
                let rem = len - head;
                let cur = at + 8;
                if size <= rem as u64 {
                    match syncsafe(size) {
                        Some(ss) if plausible(cur + 2 + usize_of(ss)?, rem - usize_of(ss)?) => size = ss,
                        _ if plausible(cur + 2 + usize_of(size)?, rem - usize_of(size)?) => {}
                        _ => break,
                    }
                } else if let Some(ss) = syncsafe(size) { size = ss }
            }
            tflags = be(body, at + 8, 2)?;
        }
        if size > 1 << 28 { break }
        let Some(rest) = len.checked_sub(head + usize_of(size)?) else { break };
        len = rest;
        let (mut data, mut size) = (at + head, usize_of(size)?);
        at = data + size;
        if size == 0 { continue }
        if tflags & 1 != 0 { if size < 4 { break } (data, size) = (data + 4, size - 4) }
        let wanted = id[0] == b'T' || id == b"USLT" || id == comm;
        if tflags & 4 != 0 { continue }
        // Un cadre compressé (zlib) : ffprobe sait l'ouvrir.
        if wanted && tflags & 8 != 0 { return None }
        if v34 && id == b"CHAP" { return None }
        if !wanted { if id[0] == 0 { break } continue }
        let Some(raw) = body.get(data..data + size) else { break };
        let frame = if unsync || tflags & 2 != 0 {
            let mut out = Vec::with_capacity(raw.len());
            for (i, b) in raw.iter().enumerate() { if !(*b == 0 && i > 0 && raw[i - 1] == 0xFF) { out.push(*b) } }
            out
        } else { raw.to_vec() };
        let id = latin1(id);
        if id.starts_with('T') { text_frame(&frame, &id, tags) } else if id == "USLT" { described(&frame, "lyrics", tags) } else { described(&frame, "comment", tags) }
    }
    Some(())
}

/// Une chaîne d'un cadre, selon son encodage, jusqu'au nul : (texte, octets lus). `None` pour une
/// marque d'ordre fautive, comme ffmpeg qui saute alors le cadre.
fn decoded(encoding: u8, b: &[u8]) -> Option<(String, usize)> {
    let until_nul = |b: &[u8]| { let n = cstr(b).len(); (n, (n + 1).min(b.len())) };
    match encoding {
        0 => { let (n, used) = until_nul(b); Some((latin1(&b[..n]), used)) }
        3 => { let (n, used) = until_nul(b); Some((String::from_utf8_lossy(&b[..n]).into_owned(), used)) }
        1 | 2 => {
            let (big, skip) = if encoding == 2 { (true, 0) } else {
                match be(b, 0, 2)? { 0xFEFF => (true, 2), 0xFFFE => (false, 2), 0 => return Some((String::new(), 2)), _ => return None }
            };
            let units = b[skip..].as_chunks::<2>().0.iter().map(|c| if big { u16::from_be_bytes(*c) } else { u16::from_le_bytes(*c) });
            let (mut text, mut used) = (String::new(), skip);
            for c in char::decode_utf16(units) {
                let Ok(c) = c else { break };
                used += c.len_utf16() * 2;
                if c == '\0' { break }
                text.push(c);
            }
            Some((text, used.min(b.len())))
        }
        _ => Some((String::new(), 0)),
    }
}

/// `TIT2`, `TPE1`… et `TXXX` (une clé libre, puis sa valeur).
fn text_frame(b: &[u8], id: &str, tags: &mut Tags) {
    let Some((&encoding, b)) = b.split_first() else { return };
    let Some((text, used)) = decoded(encoding, b) else { return };
    let (key, text) = if id == "TXXX" || id == "TXX" {
        let Some((value, _)) = decoded(encoding, &b[used..]) else { return };
        (text, value)
    } else if (id == "TCON" || id == "TCO") && let Some(g) = genre_number(&text).and_then(genre) {
        (id.to_owned(), g.to_owned())
    } else if text.is_empty() { return } else { (id.to_owned(), text) };
    tags.set(&key, Some(&text), Set::Keep);
}

/// « (13) » ou « 13 » : le numéro d'un genre ID3v1, lu comme `sscanf`.
fn genre_number(s: &str) -> Option<u64> {
    let s = s.strip_prefix('(').unwrap_or(s).trim_start();
    let digits = s.strip_prefix('+').unwrap_or(s);
    let n: String = digits.chars().take_while(char::is_ascii_digit).collect();
    if s.starts_with('-') { return None }
    n.parse().ok().filter(|g| *g <= 191)
}

/// `COMM` et `USLT` : langue, description, texte. La clé dit les deux, comme ffmpeg 9 :
/// `comment-fra`, `lyrics-refrain-eng`…
fn described(b: &[u8], base: &str, tags: &mut Tags) {
    if b.len() < 4 { return }
    let mut lang = latin1(cstr(&b[1..4])).to_ascii_lowercase();
    if lang == "xxx" || lang == "und" { lang.clear() }
    let Some((descr, used)) = decoded(b[0], &b[4..]) else { return };
    let Some((text, _)) = decoded(b[0], &b[4 + used..]) else { return };
    // Une description qui ressemble à une langue garde « -und » pour rester sans ambiguïté.
    let looks_like_lang = |s: &[u8]| s.len() == 3 && s.iter().all(u8::is_ascii_lowercase);
    let d = descr.as_bytes();
    let key = if !descr.is_empty() {
        if !lang.is_empty() { format!("{base}-{descr}-{lang}") }
        else if looks_like_lang(d) || d.len() > 4 && d[d.len() - 4] == b'-' && looks_like_lang(&d[d.len() - 3..]) { format!("{base}-{descr}-und") }
        else { format!("{base}-{descr}") }
    } else if lang.len() == 3 { format!("{base}-{lang}") } else { base.to_owned() };
    tags.set(&key, Some(&text), Set::Keep);
}

/// ID3v2.3 range l'année, le jour et l'heure à part (`TYER`, `TDAT`, `TIME`) : ffmpeg en fait
/// une date.
fn merge_date(tags: &mut Tags) {
    let get = |tags: &Tags, key: &str| tags.0.iter().find(|(k, v)| k == key && v.len() == 4 && v.bytes().all(|c| c.is_ascii_digit())).map(|(_, v)| v.clone());
    let Some(year) = get(tags, "TYER").or_else(|| get(tags, "TYE")) else { return };
    let mut date = year;
    for key in ["TYER", "TYE"] { tags.set(key, None, Set::Replace) }
    if let Some(d) = get(tags, "TDAT").or_else(|| get(tags, "TDA")) {
        date += &format!("-{}-{}", &d[2..], &d[..2]);
        for key in ["TDAT", "TDA"] { tags.set(key, None, Set::Replace) }
        if let Some(t) = get(tags, "TIME").or_else(|| get(tags, "TIM")) {
            date += &format!(" {}:{}", &t[..2], &t[2..]);
            for key in ["TIME", "TIM"] { tags.set(key, None, Set::Replace) }
        }
    }
    tags.put("date", &date);
}

// ---------------------------------------------------------------------------------------- MP4

/// Les boîtes d'un bloc : (type, contenu). S'arrête à la première qui déborde.
fn boxes(b: &[u8]) -> impl Iterator<Item = (&[u8], &[u8])> {
    let mut rest = b;
    (0..MAX_PARTS).map_while(move |_| {
        let size = be(rest, 0, 4)?;
        let (size, head) = match size { 1 => (be(rest, 8, 8)?, 16), 0 => (rest.len() as u64, 8), s => (s, 8) };
        if size < head || size > rest.len() as u64 { return None }
        let (kind, body) = (&rest[4..8], &rest[usize_of(head)?..usize_of(size)?]);
        rest = &rest[usize_of(size)?..];
        Some((kind, body))
    })
}

fn child<'a>(b: &'a [u8], kind: &[u8]) -> Option<&'a [u8]> { boxes(b).find(|(k, _)| *k == kind).map(|(_, body)| body) }

/// Les balises iTunes (`ilst`) et QuickTime (`©nam` dans `udta`) que la suite lit.
const MP4_KEYS: &[(&[u8; 4], &str)] = &[
    (b"aART", "album_artist"), (b"desc", "description"), (b"ldes", "synopsis"), (b"\xA9ART", "artist"), (b"\xA9alb", "album"), (b"\xA9aut", "artist"),
    (b"\xA9cmt", "comment"), (b"\xA9com", "composer"), (b"\xA9day", "date"), (b"\xA9gen", "genre"), (b"\xA9inf", "comment"), (b"\xA9lyr", "lyrics"),
    (b"\xA9nam", "title"), (b"\xA9wrt", "composer"),
];

fn mp4(src: &mut Source) -> Option<Found> {
    // La boîte `moov` parmi celles du haut ; `moof` : un fichier fragmenté, dont ffprobe somme les morceaux.
    let (mut at, mut moov) = (0u64, None);
    for _ in 0..MAX_PARTS {
        let h = src.read(at, 16)?;
        if h.len() < 8 { break }
        let size = match be(&h, 0, 4)? { 1 => be(&h, 8, 8)?, 0 => src.len - at, s => s };
        if size < 8 { return None }
        match &h[4..8] {
            b"moov" if moov.is_none() => moov = Some(src.read(at, size)?),
            b"moof" => return None,
            _ => {}
        }
        at = at.checked_add(size)?;
        if at >= src.len { break }
    }
    let moov = moov?;
    let moov = boxes(&moov).next()?.1;
    if child(moov, b"mvex").is_some() { return None }
    let mvhd = child(moov, b"mvhd")?;
    let mut format = Tags::default();
    let (created, _) = times(mvhd)?;
    if let Some(t) = created { format.put("creation_time", &t) }
    let movie_scale = be(mvhd, if mvhd[0] == 1 { 20 } else { 12 }, 4)?.max(1);
    let (mut streams, mut longest) = (Vec::new(), 0u64);
    for (kind, trak) in boxes(moov) {
        if kind != b"trak" { continue }
        if child(trak, b"tref").is_some_and(|t| child(t, b"chap").is_some()) { return None }
        let mdia = child(trak, b"mdia")?;
        let mdhd = child(mdia, b"mdhd")?;
        let (created, (scale, length)) = times(mdhd)?;
        let mut tags = Tags::default();
        if let Some(t) = created { tags.put("creation_time", &t) }
        let kind = match child(mdia, b"hdlr").and_then(|h| h.get(8..12)) { Some(b"soun") => "audio", Some(b"vide") => "video", _ => "data" };
        if let Some(udta) = child(trak, b"udta") { user_data(udta, &mut tags)? }
        // La durée présentée : la liste d'éditions, si elle n'en a qu'une qui ne décale rien.
        let edits = child(trak, b"edts").and_then(|e| child(e, b"elst"));
        let shown = match edits {
            None => length,
            Some(elst) => {
                let v1 = elst.first() == Some(&1);
                if be(elst, 4, 4)? != 1 { return None }
                let (segment, media) = if v1 { (be(elst, 8, 8)?, be(elst, 16, 8)?.cast_signed()) } else { (be(elst, 8, 4)?, i64::from(i32::from_be_bytes(elst.get(12..16)?.try_into().ok()?))) };
                if media < 0 { return None }
                let segment = u64::try_from(u128::from(segment) * u128::from(scale) / u128::from(movie_scale)).ok()?;
                segment.min(length.checked_sub(media.cast_unsigned())?)
            }
        };
        longest = longest.max(micros(shown, scale)?);
        streams.push((kind, tags));
    }
    if let Some(udta) = child(moov, b"udta") { user_data(udta, &mut format)? }
    if let Some(meta) = child(moov, b"meta") { metadata(meta, &mut format)? }
    if streams.is_empty() || longest == 0 { return None }
    Some(Found { micros: longest, format, streams })
}

/// Création (en ISO 8601, comme ffmpeg) et (échelle, durée) d'un `mvhd` ou d'un `mdhd`.
fn times(b: &[u8]) -> Option<(Option<String>, (u64, u64))> {
    let (created, scale, length) = if *b.first()? == 1 { (be(b, 4, 8)?, be(b, 20, 4)?, be(b, 24, 8)?) } else {
        let mut c = be(b, 4, 4)?;
        // Des logiciels y écrivent l'heure Unix.
        if c > 0 && c < 2_082_844_800 { c += 2_082_844_800 }
        (c, be(b, 12, 4)?, be(b, 16, 4)?)
    };
    if scale == 0 || length == u64::from(u32::MAX) && b[0] == 0 || length == u64::MAX { return None }
    let created = match created.checked_sub(2_082_844_800) {
        None if created != 0 => return None,
        Some(t) if created != 0 && t < 253_402_300_800 => Some(iso(t)),
        _ => None,
    };
    Some((created, (scale, length)))
}

/// `2024-03-05T10:00:00.000000Z`, pour des secondes Unix.
fn iso(t: u64) -> String {
    let (days, secs) = (t.cast_signed() / 86_400, t % 86_400);
    // Le calendrier civil depuis le nombre de jours (Howard Hinnant).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (day, month) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.000000Z", secs / 3600, secs / 60 % 60, secs % 60)
}

/// Un `udta` : chaînes QuickTime (`©nam`…), et `meta` qui porte les balises iTunes. Les
/// chapitres Nero (`chpl`) : ffprobe.
fn user_data(udta: &[u8], tags: &mut Tags) -> Option<()> {
    for (kind, body) in boxes(udta) {
        match kind {
            b"chpl" => return None,
            b"meta" => metadata(body, tags)?,
            _ => if let Some((_, key)) = MP4_KEYS.iter().find(|(k, _)| k[..] == *kind) {
                // Taille et langue sur deux octets chacune ; une taille plus grande que la boîte :
                // tout est texte. ffmpeg lit au-delà d'une taille un peu trop grande, où un nul l'arrête.
                let size = usize_of(be(body, 0, 2)?)?;
                let (text, mac) = if body.len() > 4 && size <= body.len() {
                    (&body[4..body.len().min(4 + size)], be(body, 2, 2)? < 0x400 || be(body, 2, 2)? == 0x7FFF)
                } else { (body, false) };
                tags.put(key, &if mac { mac_roman(text) } else { lossy(text) });
            },
        }
    }
    Some(())
}

fn mac_roman(b: &[u8]) -> String { encoding_rs::MACINTOSH.decode_without_bom_handling(cstr(b)).0.into_owned() }

/// Un `meta` : son `hdlr` (ou rien devant, chez QuickTime), puis `ilst`. Les clés `mdta`
/// (`com.apple.quicktime.…`) ne disent rien que la suite lise.
fn metadata(meta: &[u8], tags: &mut Tags) -> Option<()> {
    let start = (0..meta.len().saturating_sub(8)).step_by(4).find(|i| meta.get(i + 4..i + 8) == Some(&b"hdlr"[..]))?;
    let body = &meta[start..];
    if child(body, b"hdlr").and_then(|h| h.get(8..12)) == Some(&b"mdta"[..]) { return Some(()) }
    let Some(ilst) = child(body, b"ilst") else { return Some(()) };
    for (kind, item) in boxes(ilst) {
        if kind == b"----" { freeform(item, tags); continue }
        if kind == b"gnre" {
            // Un genre numéroté à partir de 1, au second octet.
            if let Some(g) = child(item, b"data").and_then(|d| d.get(9)).filter(|g| (1..=191).contains(*g)).and_then(|g| genre(u64::from(*g) - 1)) { tags.put("genre", g) }
            continue;
        }
        let Some((_, key)) = MP4_KEYS.iter().find(|(k, _)| k[..] == *kind) else { continue };
        // Plusieurs `data` : plusieurs valeurs, jointes par « ; ».
        for (kind, data) in boxes(item) {
            if kind != b"data" || data.len() < 8 { break }
            let text = &data[8..];
            let value = match be(data, 0, 4)? {
                0 | 3 => mac_roman(text),
                1 | 4 => lossy(text),
                21 => match text.len() { 1 => i64::from(text[0].cast_signed()), 2 => i64::from(i16::from_be_bytes([text[0], text[1]])), 3 => (be(text, 0, 3)?.cast_signed() << 40) >> 40, 4 => i64::from(i32::from_be_bytes([text[0], text[1], text[2], text[3]])), _ => 0 }.to_string(),
                22 => if (1..=4).contains(&text.len()) { be(text, 0, text.len())?.to_string() } else { "0".into() },
                _ => break,
            };
            if tags.has(key) { tags.set(key, Some(";"), Set::Append) }
            tags.set(key, Some(&value), Set::Append);
        }
    }
    Some(())
}

/// `----` : un nom libre (`mean`, `name`) et sa valeur.
fn freeform(item: &[u8], tags: &mut Tags) {
    let (mut name, mut value) = (None, None);
    for (kind, body) in boxes(item).take(3) {
        match kind {
            b"name" if name.is_none() && body.len() >= 4 => name = Some(lossy(&body[4..])),
            b"data" if value.is_none() && body.len() > 8 => value = Some(lossy(&body[8..])),
            b"mean" => {}
            _ => break,
        }
    }
    if let (Some(name), Some(value)) = (name, value) && name != "cdec" {
        tags.put(if name == "DISCSUBTITLE" { "disc_subtitle" } else { &name }, &value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn le32(n: usize) -> [u8; 4] { u32::try_from(n).unwrap().to_le_bytes() }
    fn be32(n: usize) -> [u8; 4] { u32::try_from(n).unwrap().to_be_bytes() }
    fn chunk(id: &[u8], body: &[u8]) -> Vec<u8> { [id, &le32(body.len()), body, if body.len() % 2 == 1 { &[0] } else { &[] }].concat() }
    fn mp4_box(kind: &[u8], body: &[u8]) -> Vec<u8> { [&be32(body.len() + 8)[..], kind, body].concat() }
    fn syncsafe_bytes(n: usize) -> [u8; 4] { [(n >> 21 & 0x7F) as u8, (n >> 14 & 0x7F) as u8, (n >> 7 & 0x7F) as u8, (n & 0x7F) as u8] }
    fn id3(version: u8, frames: &[Vec<u8>]) -> Vec<u8> { let body = frames.concat(); [&b"ID3"[..], &[version, 0, 0], &syncsafe_bytes(body.len()), &body].concat() }
    fn frame3(id: &str, body: &[u8]) -> Vec<u8> { [id.as_bytes(), &be32(body.len()), &[0, 0], body].concat() }

    /// Une seconde de silence en PCM 16 bits mono à 8 kHz, et ses chunks.
    fn wav_with(chunks: &[Vec<u8>]) -> Vec<u8> {
        let fmt = chunk(b"fmt ", &[&1u16.to_le_bytes()[..], &1u16.to_le_bytes(), &8000u32.to_le_bytes(), &16000u32.to_le_bytes(), &2u16.to_le_bytes(), &16u16.to_le_bytes()].concat());
        let body = [&b"WAVE"[..], &fmt, &chunks.concat(), &chunk(b"data", &[0; 16_000])].concat();
        [&b"RIFF"[..], &le32(body.len()), &body].concat()
    }
    /// Un MP3 de 100 trames MPEG-1 à 128 kbit/s et 44,1 kHz, avec un en-tête Info sans LAME.
    fn mp3_with(tag: &[u8]) -> Vec<u8> {
        let header = 0xFFFB_9064u32.to_be_bytes();
        let mut info = [&header[..], &[0; 32], b"Info", &be32(1), &be32(100)].concat();
        info.resize(417, 0);
        let mut plain = header.to_vec();
        plain.resize(417, 0);
        [tag, &info, &plain.repeat(99)].concat()
    }
    /// Un FLAC (STREAMINFO : 44,1 kHz, 88 200 échantillons) et ses commentaires.
    fn flac_with(comments: &[&str]) -> Vec<u8> {
        let mut info = vec![0; 34];
        info[10..13].copy_from_slice(&[0x0A, 0xC4, 0x40]);
        info[13..18].copy_from_slice(&[0, 0, 1, 0x58, 0x88]);
        let vc = [&le32(4)[..], b"test", &le32(comments.len()), &comments.iter().flat_map(|c| [&le32(c.len())[..], c.as_bytes()].concat()).collect::<Vec<_>>()].concat();
        [&b"fLaC\x00\x00\x00\x22"[..], &info, &[0x84], &be32(vc.len())[1..], &vc].concat()
    }
    /// Une page Ogg, sa somme de contrôle posée.
    fn ogg_page(flags: u8, granule: i64, serial: u32, sequence: u32, packets: &[&[u8]]) -> Vec<u8> {
        let mut lacing = Vec::new();
        for p in packets { lacing.extend(std::iter::repeat_n(255, p.len() / 255)); lacing.push(u8::try_from(p.len() % 255).unwrap()) }
        let mut page = [&b"OggS\x00"[..], &[flags], &granule.to_le_bytes(), &serial.to_le_bytes(), &sequence.to_le_bytes(), &[0; 4], &[u8::try_from(lacing.len()).unwrap()], &lacing, &packets.concat()].concat();
        let crc = ogg_crc(&page).to_le_bytes();
        page[22..26].copy_from_slice(&crc);
        page
    }
    /// Un Opus : en-tête, commentaires, puis des paquets de 20 ms (960 échantillons).
    fn opus_with(comments: &[&str], pre_skip: u16, packets: usize) -> Vec<u8> {
        let head = [&b"OpusHead\x01\x01"[..], &pre_skip.to_le_bytes(), &48_000u32.to_le_bytes(), &[0, 0, 0]].concat();
        let tags = [&b"OpusTags"[..], &le32(4), b"test", &le32(comments.len()), &comments.iter().flat_map(|c| [&le32(c.len())[..], c.as_bytes()].concat()).collect::<Vec<_>>()].concat();
        let audio = [0xF8u8, 0xFF, 0xFE];
        let mut out = [ogg_page(2, 0, 7, 0, &[&head]), ogg_page(0, 0, 7, 1, &[&tags])].concat();
        for (i, chunk) in (0..packets).collect::<Vec<_>>().chunks(50).enumerate() {
            let end = i64::try_from((chunk.last().unwrap() + 1) * 960).unwrap();
            let last = chunk.last() == Some(&(packets - 1));
            out.extend(ogg_page(if last { 4 } else { 0 }, end, 7, u32::try_from(i + 2).unwrap(), &vec![&audio[..]; chunk.len()]));
        }
        out
    }
    /// Un MP4 : `mvhd` (1 000 par seconde), une piste son de 2,5 s à 44,1 kHz, et un `udta`.
    fn mp4_with(udta: &[u8]) -> Vec<u8> {
        let mvhd = mp4_box(b"mvhd", &[&[0u8; 12][..], &be32(1000), &be32(2500), &[0; 80]].concat());
        let mdhd = mp4_box(b"mdhd", &[&[0u8; 4][..], &be32(3_786_912_000), &[0; 4], &be32(44_100), &be32(110_250), &[0; 4]].concat());
        let hdlr = mp4_box(b"hdlr", &[&[0u8; 8][..], b"soun", &[0; 13]].concat());
        let trak = mp4_box(b"trak", &mp4_box(b"mdia", &[mdhd, hdlr].concat()));
        [mp4_box(b"ftyp", b"M4A \0\0\0\0"), mp4_box(b"moov", &[mvhd, trak, mp4_box(b"udta", udta)].concat())].concat()
    }

    fn probed(name: &str, bytes: &[u8]) -> Option<Value> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(name);
        std::fs::write(&path, bytes).unwrap();
        probe(&path)
    }

    #[test]
    fn chaque_format_dit_sa_duree_et_ses_balises() {
        let wav = probed("a.wav", &wav_with(&[chunk(b"LIST", &[&b"INFO"[..], &chunk(b"INAM", b"Caf\xE9\0"), &chunk(b"IART", b"Moi")].concat())])).unwrap();
        assert_eq!(wav["format"]["duration"], "1.000000");
        assert_eq!(wav["format"]["tags"], json!({ "title": "Café", "artist": "Moi" }));
        assert_eq!(wav["streams"][0]["codec_type"], "audio");

        let mp3 = probed("a.mp3", &mp3_with(&id3(3, &[frame3("TIT2", b"\x01\xFF\xFEL\0e\0\0\0"), frame3("TYER", b"\x002019"), frame3("TDAT", b"\x000503"), frame3("TCON", b"\x00(101)"),
            frame3("COMM", b"\x00eng\0Un mot"), frame3("TXXX", b"\x00DESCRIPTION\0d")]))).unwrap();
        // 100 trames de 1 152 échantillons à 44,1 kHz.
        assert_eq!(mp3["format"]["duration"], "2.612245");
        assert_eq!(mp3["format"]["tags"], json!({ "title": "Le", "genre": "Speech", "comment-eng": "Un mot", "DESCRIPTION": "d", "date": "2019-03-05" }));

        let flac = probed("a.flac", &flac_with(&["ARTIST=a", "artist=b", "DESCRIPTION=d", "=x", "sans", "ALBUMARTIST=AA"])).unwrap();
        assert_eq!(flac["format"]["duration"], "2.000000");
        assert_eq!(flac["format"]["tags"], json!({ "artist": "a;b", "comment": "d", "album_artist": "AA" }));

        let opus = probed("a.opus", &opus_with(&["TITLE=Voix"], 312, 120)).unwrap();
        // Les paquets comptent l'amorce (312 échantillons) : ffprobe ne la retranche pas.
        assert_eq!(opus["format"]["duration"], "2.400000");
        assert_eq!(opus["streams"][0]["tags"], json!({ "TITLE": "Voix" }));

        let ilst = mp4_box(b"ilst", &[mp4_box(b"\xA9ART", &[mp4_box(b"data", b"\0\0\0\x01\0\0\0\0Un"), mp4_box(b"data", b"\0\0\0\x01\0\0\0\0Deux")].concat()),
            mp4_box(b"gnre", &mp4_box(b"data", b"\0\0\0\0\0\0\0\0\0\xBB"))].concat());
        let meta = mp4_box(b"meta", &[&[0u8; 4][..], &mp4_box(b"hdlr", &[&[0u8; 8][..], b"mdir", &[0; 13]].concat()), &ilst].concat());
        let qt = mp4_box(b"\xA9nam", b"\0\x05\0\0Caf\x8E!");
        let m4a = probed("a.m4a", &mp4_with(&[meta, qt].concat())).unwrap();
        assert_eq!(m4a["format"]["duration"], "2.500000");
        assert_eq!(m4a["format"]["tags"], json!({ "artist": "Un;Deux", "genre": "Podcast", "title": "Café!" }));
        assert_eq!(m4a["streams"][0], json!({ "codec_type": "audio", "tags": { "creation_time": "2024-01-01T00:00:00.000000Z" } }));
    }

    #[test]
    fn l_inhabituel_revient_a_ffprobe() {
        // Des chapitres, un débit variable sans en-tête, des données tronquées, un MP4 fragmenté.
        assert!(probed("a.mp3", &mp3_with(&id3(3, &[frame3("CHAP", b"c1\0")]))).is_none());
        assert!(probed("a.flac", &flac_with(&["CHAPTER001=00:00:01.000"])).is_none());
        let mut vbr = mp3_with(&[]);
        vbr[417 + 2] = 0x40;
        vbr[36..40].copy_from_slice(b"\0\0\0\0");
        assert!(probed("a.mp3", &vbr).is_none());
        let wav = wav_with(&[]);
        assert!(probed("a.wav", &wav[..wav.len() - 10]).is_none());
        assert!(probed("a.m4a", &[mp4_with(&[]), mp4_box(b"moof", &[])].concat()).is_none());
        // Ce qui n'est pas un son connu, ou porte une autre extension.
        assert!(probed("a.mkv", b"\x1A\x45\xDF\xA3 matroska").is_none());
        assert!(probed("a.wav", &mp3_with(&id3(3, &[frame3("TIT2", b"\0x")]))).is_none());
    }

    #[test]
    fn les_fichiers_abimes_ne_font_pas_paniquer() {
        let samples = [
            ("a.wav", wav_with(&[chunk(b"LIST", &[&b"INFO"[..], &chunk(b"INAM", b"x")].concat()), chunk(b"bext", &[0; 602]), chunk(b"id3 ", &id3(4, &[frame3("TIT2", b"\x03y")]))])),
            ("a.mp3", mp3_with(&id3(4, &[frame3("TIT2", b"\x01\xFF\xFEa\0"), frame3("COMM", b"\x01eng\xFF\xFE\0\0\xFF\xFEb\0"), frame3("TCON", b"\x00(13)")]))),
            ("a.flac", flac_with(&["TITLE=t", "ARTIST=a"])),
            ("a.opus", opus_with(&["TITLE=t"], 312, 60)),
            ("a.m4a", mp4_with(&mp4_box(b"\xA9nam", b"\0\x01\0\0x"))),
        ];
        let dir = tempfile::tempdir().unwrap();
        let mut seed = 0x2545_F491_4F6C_DD1Du64;
        for (name, good) in samples {
            let path = dir.path().join(name);
            let mut cases: Vec<Vec<u8>> = (0..good.len().min(400)).map(|n| good[..n].to_vec()).collect();
            for _ in 0..300 {
                let mut bad = good.clone();
                for _ in 0..3 {
                    seed ^= seed << 13; seed ^= seed >> 7; seed ^= seed << 17;
                    let at = usize::try_from(seed % good.len() as u64).unwrap();
                    bad[at] = (seed >> 32) as u8;
                }
                cases.push(bad);
            }
            for bytes in cases {
                std::fs::write(&path, &bytes).unwrap();
                let _ = probe(&path);
            }
        }
    }

    #[test]
    fn les_tailles_demesurees_et_les_morceaux_sans_fin_coutent_peu() {
        let start = std::time::Instant::now();
        // Un tag ID3 qui se dit de 256 Mo, une boîte `moov` de 4 Go, une page Ogg qui tourne en rond.
        let huge_id3 = [&b"ID3\x03\x00\x00\x7F\x7F\x7F\x7F"[..], &[0; 64]].concat();
        assert!(probed("a.mp3", &huge_id3).is_none());
        let huge_moov = [mp4_box(b"ftyp", b"M4A \0\0\0\0"), [&be32(u32::MAX as usize)[..], b"moov"].concat()].concat();
        assert!(probed("a.m4a", &huge_moov).is_none());
        assert!(probed("a.ogg", &b"OggS".repeat(100_000)).is_none());
        // Cent mille chunks vides avant les données : on renonce après quelques milliers.
        let empty = chunk(b"junk", b"").repeat(100_000);
        assert!(probed("a.wav", &wav_with(&[empty])).is_none());
        // Une liste INFO de sous-chunks vides, des commentaires Vorbis qui se disent des milliards.
        let info = chunk(b"LIST", &[&b"INFO"[..], &chunk(b"\0\0\0\0", b"").repeat(50_000)].concat());
        assert!(probed("a.wav", &wav_with(&[info])).is_some());
        let mut flac = flac_with(&["TITLE=t"]);
        let at = flac.len() - 4 - 7;
        flac[at..at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(probed("a.flac", &flac).is_some());
        assert!(start.elapsed().as_secs() < 5, "{:?}", start.elapsed());
    }
}
