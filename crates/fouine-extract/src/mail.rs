//! Courriels : eml, emlx, olk15MsgSource, mbox, msg. Les pièces jointes d'un message isolé deviennent des
//! pages du même document, après son texte.
use crate::{ExtractOptions, archive::{extension, natural}, date, decode, guard, html, ole::{Ole, SIGNATURE, filetime, u32_at, u64_at, utf16}, paginate::{self, Pager}};
use encoding_rs::Encoding;
use fouine_core::{DocMeta, Extraction, FouineError, PageSource, PageText, Result};
use std::{borrow::Cow, fs::File, io::{BufRead, BufReader}, path::Path};

const MAX_MESSAGE: usize = 256 << 20;
const MAX_ATTACHMENTS: usize = 10;
const DEPTH: usize = 16;
pub const MAILS: &[&str] = &["eml", "emlx", "olk15msgsource"];
/// Jamais ouvertes depuis un courriel : c'est l'entrée la moins sûre qui soit. La liste du Swift, plus cb7.
const ARCHIVES: &[&str] = &["zip", "cbz", "cbr", "cb7", "rar", "7z", "tar", "gz", "tgz", "bz2", "tbz", "xz", "txz", "zst", "lz", "lzh", "arj", "cab", "cpio", "iso", "dmg"];
const MAX_NAME: usize = 120;
const FALLBACK_NAME: &str = "attachment";

// ── En-têtes ─────────────────────────────────────────────────────────────────

struct Headers(Vec<(String, String)>);
impl Headers {
    fn parse(raw: &[u8]) -> Self {
        let text = decode::decode(raw, None).unwrap_or_else(|| String::from_utf8_lossy(raw).into_owned());
        let mut out: Vec<(String, String)> = Vec::new();
        for line in text.lines() {
            if line.starts_with([' ', '\t']) { if let Some(last) = out.last_mut() { last.1.push(' '); last.1.push_str(line.trim()); } }
            else if let Some((name, value)) = line.split_once(':') { out.push((name.trim().to_lowercase(), value.trim().into())); }
        }
        Self(out)
    }
    fn get(&self, name: &str) -> &str { self.0.iter().find(|h| h.0 == name).map_or("", |h| &h.1) }
    fn kind(&self) -> String { let k = self.get("content-type"); if k.is_empty() { "text/plain".into() } else { k.to_lowercase() } }
}

/// En-têtes et corps, séparés par la première ligne vide.
fn split_head(data: &[u8]) -> (&[u8], &[u8]) {
    let mut at = 0;
    while at < data.len() {
        let end = data[at..].iter().position(|b| *b == b'\n').map_or(data.len(), |n| at + n + 1);
        if matches!(&data[at..end], b"\n" | b"\r\n") { return (&data[..at], &data[end..]); }
        at = end;
    }
    (data, &[])
}

/// `boundary="…"`, `charset=…` ; et la forme longue `filename*=utf-8''…`, en un ou plusieurs morceaux.
fn parameter(header: &str, name: &str) -> Option<String> {
    let mut parts: Vec<(String, String)> = Vec::new();
    let mut rest = header.split_once(';')?.1;
    while !rest.is_empty() {
        let (key, after) = match rest.find(['=', ';']) { Some(n) if rest[n..].starts_with('=') => (&rest[..n], &rest[n + 1..]), Some(n) => { rest = &rest[n + 1..]; continue; } None => break };
        let after = after.trim_start();
        let value;
        if let Some(quoted) = after.strip_prefix('"') {
            let (mut v, mut end, mut escaped) = (String::new(), quoted.len(), false);
            for (i, c) in quoted.char_indices() {
                if !escaped && c == '\\' { escaped = true; continue; }
                if !escaped && c == '"' { end = i; break; }
                escaped = false;
                v.push(c);
            }
            value = v;
            rest = quoted[end..].find(';').map_or("", |n| &quoted[end + n + 1..]);
        } else {
            let end = after.find(';').unwrap_or(after.len());
            value = after[..end].split_whitespace().next().unwrap_or("").into();
            rest = after.get(end + 1..).unwrap_or("");
        }
        parts.push((key.trim().to_lowercase(), value));
    }
    if let Some(p) = parts.iter().find(|p| p.0 == name) { return Some(p.1.clone()); }
    let mut long: Vec<(usize, bool, &str)> = parts.iter().filter_map(|(k, v)| {
        let k = k.strip_prefix(name)?.strip_prefix('*')?;
        let (number, encoded) = k.strip_suffix('*').map_or((k, k.is_empty()), |n| (n, true));
        Some((if number.is_empty() { 0 } else { number.parse().ok()? }, encoded, v.as_str()))
    }).collect();
    long.sort_by_key(|p| p.0);
    let charset = long.first().filter(|p| p.1).and_then(|p| p.2.split('\'').next()).map(str::to_string);
    let bytes: Vec<u8> = long.iter().enumerate().flat_map(|(i, (_, encoded, v))| {
        let v = if i == 0 && *encoded { v.splitn(3, '\'').last().unwrap_or(v) } else { v };
        if *encoded { percent_bytes(v) } else { v.as_bytes().to_vec() }
    }).collect();
    (!long.is_empty()).then(|| text_of(&bytes, charset.as_deref()))
}

fn percent_bytes(s: &str) -> Vec<u8> { quoted_printable(s.replace('%', "=").as_bytes()) }

/// Les mots encodés de la RFC 2047. Deux mots voisins se recollent AVANT décodage : un caractère peut
/// être à cheval.
fn words(input: &str) -> String {
    let (mut out, mut rest) = (String::new(), input);
    let mut pending: (String, Vec<u8>) = Default::default();
    let word = |s: &str| -> Option<(String, Vec<u8>, usize)> {
        let mut parts = s.strip_prefix("=?")?.splitn(3, '?');
        let (charset, kind, tail) = (parts.next()?, parts.next()?, parts.next()?);
        let end = tail.find("?=")?;
        let body = &tail[..end];
        let bytes = match kind { "B" | "b" => base64(body.as_bytes()), "Q" | "q" => quoted_printable(body.replace('_', " ").as_bytes()), _ => return None };
        Some((charset.split('*').next().unwrap_or("").to_lowercase(), bytes, s.len() - tail.len() + end + 2))
    };
    let mut flush = |pending: &mut (String, Vec<u8>), then: &str| {
        out.push_str(&text_of(&std::mem::take(&mut pending.1), Some(&pending.0)));
        out.push_str(then);
    };
    let mut after_word = false;
    while let Some(at) = rest.find("=?") {
        let Some((charset, bytes, len)) = word(&rest[at..]) else {
            flush(&mut pending, &rest[..at + 2]);
            (rest, after_word) = (&rest[at + 2..], false);
            continue;
        };
        // Les blancs entre deux mots encodés ne comptent pas.
        let neighbours = after_word && rest[..at].trim().is_empty();
        if !neighbours { flush(&mut pending, &rest[..at]); } else if pending.0 != charset { flush(&mut pending, ""); }
        pending.0 = charset;
        pending.1.extend(bytes);
        (rest, after_word) = (&rest[at + len..], true);
    }
    flush(&mut pending, rest);
    out
}

// ── Codages ──────────────────────────────────────────────────────────────────

/// Tolérant : ce qui n'est pas de l'alphabet est sauté.
pub fn base64(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() / 4 * 3);
    let (mut bits, mut count) = (0u32, 0);
    for b in data {
        let v = match b { b'A'..=b'Z' => b - b'A', b'a'..=b'z' => b - b'a' + 26, b'0'..=b'9' => b - b'0' + 52, b'+' | b'-' => 62, b'/' | b'_' => 63, b'=' => { (bits, count) = (0, 0); continue } _ => continue };
        bits = bits << 6 | u32::from(v);
        count += 6;
        if count >= 8 { count -= 8; out.push((bits >> count) as u8); }
    }
    out
}

fn quoted_printable(data: &[u8]) -> Vec<u8> {
    let (mut out, mut i) = (Vec::with_capacity(data.len()), 0);
    while i < data.len() {
        let rest = &data[i + 1..];
        match data[i] {
            b'=' if rest.starts_with(b"\r\n") => i += 3,
            b'=' if rest.starts_with(b"\n") => i += 2,
            b'=' => match rest.get(..2).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok()) {
                Some(b) => { out.push(b); i += 3; }
                None => { out.push(b'='); i += 1; }
            },
            b => { out.push(b); i += 1; }
        }
    }
    out
}

fn transfer<'a>(h: &Headers, body: &'a [u8]) -> Cow<'a, [u8]> {
    match h.get("content-transfer-encoding").to_lowercase() {
        e if e.contains("base64") => base64(body).into(),
        e if e.contains("quoted-printable") => quoted_printable(body).into(),
        _ => body.into(),
    }
}

/// Des octets dont le message dit l'encodage. Celui-ci est cru d'abord quand ses octets passeraient pour de l'ASCII.
fn text_of(data: &[u8], charset: Option<&str>) -> String {
    if data.is_empty() { return String::new(); }
    let declared = charset.and_then(|c| Encoding::for_label(c.trim().as_bytes()));
    if let Some(e) = declared && (e == encoding_rs::ISO_2022_JP || e == encoding_rs::UTF_16LE || e == encoding_rs::UTF_16BE) { return e.decode(data).0.into_owned(); }
    decode::decode(data, charset).unwrap_or_else(|| declared.unwrap_or(encoding_rs::UTF_8).decode(data).0.replace('\0', ""))
}

// ── Message ──────────────────────────────────────────────────────────────────

enum Payload { File(Vec<u8>), Message(String), Unread(&'static str) }
struct Attachment { name: String, payload: Payload }
struct Message { head: Vec<(&'static str, String)>, date: Option<f64>, body: String, attachments: Vec<Attachment> }

impl Message {
    fn parse(data: &[u8], collect: bool) -> Self {
        let (head, body) = split_head(data);
        let h = Headers::parse(head);
        let mut attachments = Vec::new();
        let body = part(&h, body, collect, 0, &mut attachments);
        let head = [("Subject", "subject"), ("From", "from"), ("To", "to"), ("Date", "date")].map(|(label, name)| (label, words(h.get(name))));
        Self { date: date::parse(h.get("date")), head: head.into(), body, attachments }
    }
    fn text(&self) -> String {
        let mut out = String::new();
        for (label, value) in &self.head { if !value.is_empty() { out.extend([label, ": ", value, "\n"]); } }
        if !out.is_empty() { out.push('\n'); }
        out + &self.body
    }
    fn field(&self, label: &str) -> Option<String> { self.head.iter().find(|h| h.0 == label).map(|h| h.1.clone()).filter(|v| !v.is_empty()) }
    fn meta(&self) -> DocMeta { DocMeta { title: self.field("Subject"), author: self.field("From"), doc_date: self.date, ..Default::default() } }
}

/// Le texte d'une partie, et ses pièces jointes.
fn part(h: &Headers, body: &[u8], collect: bool, depth: usize, out: &mut Vec<Attachment>) -> String {
    let (raw, kind) = (h.get("content-type"), h.kind());
    if kind.starts_with("multipart/") {
        let Some(boundary) = parameter(raw, "boundary").filter(|b| !b.is_empty() && depth < DEPTH) else { return String::new() };
        let texts: Vec<(bool, String)> = parts(body, &boundary).into_iter().filter_map(|p| {
            let (head, body) = split_head(p);
            let h = Headers::parse(head);
            if depth > 0 || collect { if let Some(a) = attachment(&h, body, collect) { if collect { out.push(a); } return None; } }
            else if attachment(&h, b"", false).is_some() { return None; }
            let text = part(&h, body, collect, depth + 1, out);
            (!text.trim().is_empty()).then(|| (h.kind().starts_with("text/html"), text.trim().to_string()))
        }).collect();
        // Deux écritures du même message : le texte brut, sauf s'il manque.
        if kind.starts_with("multipart/alternative") { return texts.iter().find(|t| !t.0).or(texts.first()).map(|t| t.1.clone()).unwrap_or_default(); }
        return texts.into_iter().map(|t| t.1).collect::<Vec<_>>().join("\n\n");
    }
    let charset = parameter(raw, "charset");
    if kind.starts_with("text/html") {
        let data = transfer(h, body);
        return html::to_text(&text_of(&data, charset.or_else(|| html::charset(&data)).as_deref()));
    }
    if kind.starts_with("text/") || !kind.contains('/') { return text_of(&transfer(h, body), charset.as_deref()); }
    String::new()
}

/// Les parties entre les lignes `--limite`, jusqu'à `--limite--`.
fn parts<'a>(body: &'a [u8], boundary: &str) -> Vec<&'a [u8]> {
    let mark = format!("--{boundary}");
    let (mut out, mut start, mut at) = (Vec::new(), None, 0);
    while at < body.len() {
        let end = body[at..].iter().position(|b| *b == b'\n').map_or(body.len(), |n| at + n + 1);
        if let Some(rest) = body[at..end].strip_prefix(mark.as_bytes()) {
            let rest = rest.trim_ascii();
            if rest.is_empty() || rest == b"--" {
                if let Some(s) = start.replace(end) { out.push(&body[s..at]); }
                if rest == b"--" { return out; }
            }
        }
        at = end;
    }
    out.extend(start.map(|s| &body[s..]));
    out
}

fn attachment(h: &Headers, body: &[u8], read: bool) -> Option<Attachment> {
    let kind = h.kind();
    if kind.starts_with("multipart/") { return None; }
    let disposition = h.get("content-disposition");
    let message = kind.starts_with("message/rfc822");
    let text = kind.starts_with("text/") || !kind.contains('/');
    if text && !disposition.to_lowercase().contains("attachment") { return None; }
    let name = parameter(disposition, "filename").or_else(|| parameter(h.get("content-type"), "name")).map(|n| sanitized(&words(&n)));
    if !message && name.is_none() { return None; }
    let name = name.unwrap_or_default();
    if !read { return Some(Attachment { name, payload: Payload::Unread("") }); }
    payload(name, message, || transfer(h, body).into_owned())
}

/// `data` n'est décodé que si un lecteur en veut.
fn payload(name: String, message: bool, data: impl FnOnce() -> Vec<u8>) -> Option<Attachment> {
    let ext = extension(&name);
    let payload = if message || MAILS.contains(&ext.as_str()) || ext == "mbox" { nested(&data(), &ext)? }
        else if ARCHIVES.contains(&ext.as_str()) { Payload::Unread("archive") }
        else if ext == "msg" || !crate::supported_extensions(&ExtractOptions::default()).contains(ext.as_str()) { Payload::Unread("no reader") }
        else { Payload::File(data()) };
    Some(Attachment { name, payload })
}

/// Un courriel joint, ou une boîte entière : le texte, sans suivre leurs propres pièces. La profondeur
/// s'arrête là ; un courriel joint sans texte n'est pas une pièce.
fn nested(data: &[u8], ext: &str) -> Option<Payload> {
    let messages = match ext { "mbox" => envelopes(data), "emlx" => vec![unframe(data)], _ => vec![data] };
    let text = messages.into_iter().map(|m| Message::parse(m, false).text()).filter(|t| !t.is_empty()).collect::<Vec<_>>().join("\n\n");
    (!text.is_empty()).then_some(Payload::Message(text))
}

/// Les messages d'une boîte en mémoire, sans leur ligne `From ` ; sans elle, un message seul s'il en a l'air.
fn envelopes(data: &[u8]) -> Vec<&[u8]> {
    let starts: Vec<usize> = (0..data.len()).filter(|&i| (i == 0 || data[i - 1] == b'\n') && data[i..].starts_with(b"From ")).collect();
    if starts.is_empty() { return if looks_like_message(data) { vec![data] } else { vec![] }; }
    starts.iter().enumerate().filter_map(|(n, &start)| {
        let end = starts.get(n + 1).copied().unwrap_or(data.len());
        let body = data[start..end].iter().position(|b| *b == b'\n').map_or(end, |at| start + at + 1);
        (body < end).then(|| &data[body..end])
    }).collect()
}

/// `MailAttachments.sanitized` : le nom vient de l'expéditeur. Ni dossier, ni caractère de contrôle,
/// ni deux-points, ni tiret de tête (une option pour un outil), ni longueur sans fin.
pub(crate) fn sanitized(raw: &str) -> String {
    let unified = raw.replace('\\', "/");
    let last = unified.trim_end_matches('/').rsplit('/').next().unwrap_or("");
    let name: String = last.chars().map(|c| if (c as u32) < 0x20 || c == '\u{7f}' || c == ':' { '_' } else { c }).collect();
    let name = name.trim();
    if name.is_empty() || name == "." || name == ".." { return FALLBACK_NAME.into(); }
    let name = name.strip_prefix('-').map_or_else(|| name.to_string(), |rest| format!("_{rest}"));
    if name.len() <= MAX_NAME { return name; }
    // L'extension reste, si elle est raisonnable ; une extension démesurée part avec la coupe.
    let (base, ext) = name.rsplit_once('.').filter(|(b, e)| !b.is_empty() && !e.is_empty()).unwrap_or((&name, ""));
    let suffix = if ext.is_empty() || ext.len() > 16 { String::new() } else { format!(".{ext}") };
    let base = &base[..base.floor_char_boundary(MAX_NAME - suffix.len())];
    if base.is_empty() { format!("{FALLBACK_NAME}{suffix}") } else { format!("{base}{suffix}") }
}

// ── Lecteurs ─────────────────────────────────────────────────────────────────

/// emlx : la longueur du message sur la première ligne, les drapeaux de Mail après lui.
fn unframe(data: &[u8]) -> &[u8] {
    let Some(end) = data.iter().take(24).position(|b| *b == b'\n') else { return data };
    let count = std::str::from_utf8(&data[..end]).ok().and_then(|s| s.trim().parse::<usize>().ok()).filter(|n| *n > 0);
    count.map_or(data, |n| &data[end + 1..(end + 1).saturating_add(n).min(data.len())])
}

pub fn read(path: &Path, _ext: &str, o: &ExtractOptions) -> Result<Extraction> {
    let (data, more) = guard::read_up_to(path, MAX_MESSAGE)?;
    let mut out = assemble(Message::parse(unframe(&data), true), o);
    if more { paginate::add_note(&mut out.meta, "end of the message not read (file too long)"); }
    Ok(out)
}

fn assemble(message: Message, o: &ExtractOptions) -> Extraction {
    let mut pager = Pager::new(&o.limits, message.meta());
    pager.section(message.text(), false);
    // Pas d'image à reconnaître dans une pièce jointe : une page pauvre garde le texte qu'elle a.
    let mut inner = ExtractOptions { limits: o.limits.clone(), ..Default::default() };
    inner.limits.ocr_threshold_chars = 0;
    let (mut read, mut left_out, total) = (0, Vec::new(), message.attachments.len());
    for Attachment { name, payload } in message.attachments {
        // L'ordre et les mots du Swift ; le compte des ignorées est le sien (toutes les non lues).
        if read == MAX_ATTACHMENTS { left_out.push(format!("{} more attachment(s) ignored (limit {MAX_ATTACHMENTS})", total - read)); break; }
        if pager.full() { left_out.push(format!("{name} (text budget exhausted)")); continue; }
        let piece = match payload {
            Payload::Unread(why) => Err(why.to_string()),
            Payload::Message(text) => Ok(paginate::from_text(text, &[], DocMeta::default(), &o.limits)),
            Payload::File(data) if data.len() as u64 > o.limits.max_file_bytes => Err("too large".into()),
            Payload::File(data) => guard::in_memory(&data).and_then(|(_file, path)| crate::extract(&path, &extension(&name), &inner)).map_err(|e| reason(&e)),
        };
        match piece { Ok(piece) => { read += 1; append(&mut pager, &name, piece); } Err(why) => left_out.push(format!("{name} ({why})")) }
    }
    let mut out = pager.finish();
    if !left_out.is_empty() {
        // (Des milliers de parties sans lecteur ne font pas une note sans fin.)
        let more = left_out.len().saturating_sub(2 * MAX_ATTACHMENTS);
        left_out.truncate(2 * MAX_ATTACHMENTS);
        paginate::add_note(&mut out.meta, &format!("attachments not read: {}{}", left_out.join(", "), if more > 0 { format!(" and {more} more") } else { String::new() }));
    }
    out
}

/// `EMLExtractor.reason(of:)` : le motif d'une pièce illisible, tel que la note le dit.
fn reason(e: &FouineError) -> String {
    match e {
        FouineError::Extraction(m) | FouineError::Skipped(m) | FouineError::Ocr(m) => m.clone(),
        FouineError::FileTooLarge { bytes } => format!("file too large ({bytes} B)"),
        _ => "unreadable".into(),
    }
}

/// Les pages d'une pièce gardent leur numéro, décalé ; la première porte le nom du fichier, qui se cherche.
fn append(pager: &mut Pager, name: &str, piece: Extraction) {
    let offset = pager.out.page_count;
    let first = piece.pages.first().map_or(1, |p| p.page);
    if !name.is_empty() { pager.chapter(offset + first, 1, name); }
    let mut pages = piece.pages;
    if pages.is_empty() { pages.push(PageText { page: 1, text: String::new(), source: PageSource::Native }); }
    for p in pages {
        let text = if p.page == first && !name.is_empty() { format!("{name}\n{}", p.text) } else { p.text };
        pager.page(offset + p.page, text);
    }
    pager.out.page_count = offset + piece.page_count.max(1);
}

/// Une page par message. Le fichier se lit au fil de l'eau : une archive de courrier pèse des gigaoctets.
pub fn read_mbox(path: &Path, _ext: &str, o: &ExtractOptions) -> Result<Extraction> {
    let mut pager = Pager::new(&o.limits, DocMeta::default());
    let mut add = |data: &[u8]| {
        let message = Message::parse(data, false);
        let placed = pager.section(message.text(), true);
        if let Some(subject) = message.field("Subject") { pager.chapter(placed.page(0), 1, &subject); }
        !pager.full()
    };
    let none = || FouineError::Skipped("not a mailbox".into());
    let inner = path.join("mbox");
    if path.is_dir() && !inner.is_file() {
        let mut files: Vec<_> = std::fs::read_dir(path.join("Messages")).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("emlx"))).collect();
        files.sort_by(|a, b| natural(&a.to_string_lossy(), &b.to_string_lossy()));
        if files.is_empty() { return Err(none()); }
        for file in files { if let Ok((data, _)) = guard::read_up_to(&file, MAX_MESSAGE) && !add(unframe(&data)) { break; } }
        return Ok(pager.finish());
    }
    let mut file = BufReader::new(File::open(if path.is_dir() { &inner } else { path }).map_err(guard::io_error)?);
    let (mut line, mut message, mut open, mut first) = (Vec::new(), Vec::new(), false, true);
    loop {
        line.clear();
        // (Une « ligne » de plusieurs gigaoctets se lit par morceaux.)
        let n = std::io::Read::take(&mut file, 1 << 20).read_until(b'\n', &mut line).map_err(guard::io_error)?;
        if n == 0 { break; }
        let envelope = line.starts_with(b"From ");
        if first && !envelope && !looks_like_message(&line) { return Err(none()); }
        if envelope {
            if open && !add(&std::mem::take(&mut message)) { open = false; break; }
            message.clear();
        } else if message.len() < MAX_MESSAGE { message.extend_from_slice(&line); }
        (open, first) = (true, false);
    }
    if open { add(&message); }
    if first { return Err(none()); }
    Ok(pager.finish())
}

/// Un export sans ligne d'enveloppe commence quand même par un en-tête.
fn looks_like_message(line: &[u8]) -> bool {
    let line = String::from_utf8_lossy(line).to_lowercase();
    ["from:", "subject:", "to:", "date:", "received:", "message-id:", "return-path:", "delivered-to:", "mime-version:", "x-", "content-"].iter().any(|h| line.starts_with(h))
}

/// Outlook : un conteneur OLE, une propriété par flux.
pub fn read_msg(path: &Path, _ext: &str, o: &ExtractOptions) -> Result<Extraction> {
    // (Les catalogues de traduction portent la même extension.)
    if !guard::read_up_to(path, 8)?.0.starts_with(SIGNATURE) { return Err(FouineError::Skipped("not an Outlook message".into())); }
    let ole = Ole::open(path)?;
    let data = |at: &str, tag: &str| { let name = format!("{at}__substg1.0_{tag}"); ole.paths().any(|p| p.eq_ignore_ascii_case(&name)).then(|| ole.stream(&name)).flatten() };
    let text = |at: &str, tag: &str| data(at, &format!("{tag}001F")).map(|d| utf16(&d)).or_else(|| data(at, &format!("{tag}001E")).map(|d| text_of(&d, None)))
        .map(|t| decode::newlines(t.trim_matches('\0').trim().to_string())).filter(|t| !t.is_empty());
    let mut from = text("", "0C1A").unwrap_or_default();
    if let Some(address) = text("", "5D01").or_else(|| text("", "0C1F")).filter(|a| a.contains('@') && *a != from) { from = format!("{from} <{address}>").trim().into(); }
    let html = || data("", "10130102").map(|d| html::to_text(&text_of(&d, html::charset(&d).as_deref()))).or_else(|| text("", "1013").map(|t| html::to_text(&t)));
    // Les dates sont dans une table de propriétés fixes : tag, drapeaux, valeur.
    let table = ole.stream("__properties_version1.0").unwrap_or_default();
    let date = [0x0039_0040, 0x0E06_0040].iter().find_map(|tag| table.get(32..)?.as_chunks::<16>().0.iter().find(|p| u32_at(*p, 0) == *tag).and_then(|p| filetime(u64_at(p, 8))));
    let mut folders: Vec<String> = ole.paths().filter_map(|p| p.split_once('/').map(|(f, _)| format!("{f}/"))).filter(|f| f.starts_with("__attach")).collect();
    folders.sort();
    folders.dedup();
    let attachments = folders.iter().filter_map(|f| {
        let name = sanitized(&text(f, "3707").or_else(|| text(f, "3704"))?);
        payload(name, false, || data(f, "37010102").unwrap_or_default())
    }).collect();
    let head = vec![("Subject", text("", "0037").unwrap_or_default()), ("From", from), ("To", text("", "0E04").unwrap_or_default())];
    let message = Message { head, date, body: text("", "1000").or_else(html).unwrap_or_default(), attachments };
    if message.text().trim().is_empty() && message.attachments.is_empty() { return Err(FouineError::Skipped("no readable text in this Outlook message".into())); }
    Ok(assemble(message, o))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ole::build::ole, tests::{extract, zipped}};

    #[test]
    fn mots_encodes() {
        for (raw, want) in [
            ("=?UTF-8?B?w4l0w6k=?= et =?iso-8859-1?Q?caf=E9_noir?=", "Été et café noir"),
            ("Re: =?utf-8?Q?c=C3?=\t=?utf-8?Q?=A9?= x", "Re: cé x"), ("=?utf-8?Q?a?= =?iso-8859-1?Q?=E9?=", "aé"),
            ("=?ISO-2022-JP?B?GyRCRnxLXBsoQg==?=", "日本"), ("=? pas =?x?y?z?= =?", "=? pas =?x?y?z?= =?"), ("simple", "simple"),
        ] { assert_eq!(words(raw), want, "{raw}"); }
    }
    #[test]
    fn parametres() {
        assert_eq!(parameter("multipart/mixed; x; boundary=\"a;\\\"b\"; charset=UTF-8 (c)", "boundary").as_deref(), Some("a;\"b"));
        assert_eq!(parameter("text/plain; charset=UTF-8 (c)", "charset").as_deref(), Some("UTF-8"));
        assert_eq!(parameter("attachment; filename*0*=utf-8''%C3%A9t; filename*1*=%C3%A9; filename*2=\".pdf\"", "filename").as_deref(), Some("été.pdf"));
        for s in ["a", "a;", "a;=", "a; b=\"", "a; b", "é;é=é;", "a; filename*=x", "a; filename*9*=%"] { parameter(s, "filename"); }
    }
    fn mail(parts: &str) -> String { format!("Subject: Facture\r\nFrom: =?utf-8?Q?Ren=C3=A9?= <r@ex.fr>\r\nTo: a@ex.fr,\r\n b@ex.fr\r\nDate: Tue, 5 Mar 2024 10:00:00 +0100\r\nContent-Type: multipart/mixed; boundary=XX\r\n\r\npréambule\r\n{parts}--XX--\r\népilogue") }
    const BODY: &str = "--XX\r\nContent-Type: multipart/alternative; boundary=YY\r\n\r\n--YY\r\nContent-Type: text/plain; charset=iso-8859-1\r\nContent-Transfer-Encoding: quoted-printable\r\n\r\nVoici la pi=E8ce=\r\n jointe.\r\n--YY\r\nContent-Type: text/html\r\n\r\n<p>non</p>\r\n--YY--\r\n";

    #[test]
    fn corps_et_pieces() {
        let docx = zipped(&[("word/document.xml", "<w:d xmlns:w='w'><w:p><w:t>contenu joint</w:t></w:p></w:d>")]);
        let encoded: String = { const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/"; docx.chunks(3).map(|c| { let n = c.iter().fold(0u32, |n, b| n << 8 | u32::from(*b)) << (8 * (3 - c.len())); (0..=c.len()).map(|i| A[(n >> (18 - 6 * i) & 63) as usize] as char).collect::<String>() + &"=".repeat(3 - c.len()) }).collect::<Vec<_>>().join("\r\n") };
        let pieces = format!("{BODY}--XX\r\nContent-Type: application/octet-stream; name=\"../../rapport.docx\"\r\nContent-Transfer-Encoding: base64\r\n\r\n{encoded}\r\n\
            --XX\r\nContent-Type: image/png; name=logo.png\r\nContent-Transfer-Encoding: base64\r\n\r\nAAAA\r\n--XX\r\nContent-Disposition: attachment; filename=a.zip\r\nContent-Type: application/zip\r\n\r\nPK\r\n\
            --XX\r\nContent-Type: message/rfc822\r\n\r\nSubject: Dedans\r\nContent-Type: multipart/mixed; boundary=ZZ\r\n\r\n--ZZ\r\n\r\ntexte\r\n--ZZ\r\nContent-Type: application/pdf; name=x.pdf\r\n\r\n%PDF\r\n--ZZ--\r\n\
            --XX\r\nContent-Disposition: attachment; filename=abime.pdf\r\nContent-Type: application/pdf\r\n\r\nrien\r\n");
        let out = extract("a.eml", mail(&pieces).as_bytes()).unwrap();
        let texts: Vec<_> = out.pages.iter().map(|p| (p.page, p.text.as_str())).collect();
        assert_eq!(texts, [(1, "Subject: Facture\nFrom: René <r@ex.fr>\nTo: a@ex.fr, b@ex.fr\nDate: Tue, 5 Mar 2024 10:00:00 +0100\n\nVoici la pièce jointe."), (2, "rapport.docx\ncontenu joint\n"), (3, "Subject: Dedans\n\ntexte")]);
        assert_eq!((out.page_count, out.meta.doc_date, out.meta.title.as_deref()), (3, Some(1_709_640_000.0), Some("Facture")));
        let note = out.meta.note.unwrap();
        assert!(note.contains("logo.png (no reader)") && note.contains("a.zip (archive)") && note.contains("abime.pdf ("), "{note}");
        assert_eq!(out.meta.chapters.iter().map(|c| c.title.as_str()).collect::<Vec<_>>(), ["rapport.docx"]);
    }
    #[test]
    fn courriels_abimes() {
        let nested = (0..500).fold(String::from("fin"), |s, i| format!("Content-Type: multipart/mixed; boundary=b{i}\n\n--b{i}\n{s}\n"));
        for raw in [nested.as_str(), "", "\n", "\r\n\r\n", "Subject", "Content-Type: multipart/mixed\n\nx", "Content-Type: multipart/mixed; boundary=\"\"\n\n--\n", "12\nSubject: a\n\nb", "99999999999999999999\na: b\n\n"] { let _ = extract("a.eml", raw.as_bytes()); }
        assert_eq!(extract("a.emlx", b"13\nSubject: a\n\nb<plist>non</plist>").unwrap().pages[0].text, "Subject: a\n\nb");
        assert_eq!(extract("a.eml", "Content-Type: text/html; charset=iso-8859-1\n\n<b>\u{e9}</b>".as_bytes()).unwrap().pages[0].text, "é");
    }
    #[test]
    fn boite_aux_lettres() {
        let out = extract("a.mbox", b"From a@b Tue\nSubject: Un\n\n>From ici\nFromage\n\nFrom c@d Wed\nSubject: Deux\n\nsuite\n").unwrap();
        assert_eq!(out.pages.iter().map(|p| p.text.as_str()).collect::<Vec<_>>(), ["Subject: Un\n\n>From ici\nFromage\n\n", "Subject: Deux\n\nsuite\n"]);
        assert_eq!(out.meta.chapters[1].title, "Deux");
        assert_eq!(extract("a.mbox", b"Subject: seul\n\nx").unwrap().page_count, 1);
        for raw in [&b"n'importe quoi\n"[..], b""] { assert!(matches!(extract("a.mbox", raw), Err(FouineError::Skipped(_)))); }
    }
    #[test]
    fn outlook() {
        let wide = |s: &str| s.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>();
        let mut table = vec![0; 32];
        table.extend([0x40, 0, 0x39, 0, 0, 0, 0, 0]);
        table.extend(((1_709_640_000u64 + 11_644_473_600) * 10_000_000).to_le_bytes());
        let file = ole(&[("__substg1.0_0037001F", wide("Sujet")), ("__substg1.0_1000001F", wide("Corps\r\ndu message")), ("__substg1.0_0C1A001E", b"Ren\xE9".to_vec()), ("__properties_version1.0", table),
            ("__attach_version1.0_#00000000/__substg1.0_3707001F", wide("note.txt")), ("__attach_version1.0_#00000000/__substg1.0_37010102", b"jointe".to_vec())]);
        let out = extract("a.msg", &file).unwrap();
        assert_eq!(out.pages.iter().map(|p| p.text.as_str()).collect::<Vec<_>>(), ["Subject: Sujet\nFrom: René\n\nCorps\ndu message", "note.txt\njointe"]);
        assert_eq!(out.meta.doc_date, Some(1_709_640_000.0));
    }
}
