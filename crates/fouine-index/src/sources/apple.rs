//! Apple Notes et Bear : deux bases SQLite de macOS, lues figées (`immutable=1`), sans jamais
//! toucher à leur journal. Le code se compile partout ; les bases n'existent que sur un Mac.
use super::{Note, Source, SourceError, write::title};
use rusqlite::{Connection, OpenFlags, OptionalExtension, types::Value};
use std::io::Read;
use std::path::Path;

/// Une note décompressée ne dépasse pas ceci : au-delà, c'est une bombe ou une base abîmée.
pub const MAX_NOTE: u64 = 128 << 20;
/// Secondes entre 1970 et 2001, l'origine des dates de Core Data.
const APPLE_EPOCH: f64 = 978_307_200.0;

pub fn open(store: &Path, source: Source) -> Result<Connection, SourceError> {
    // SQLite dit d'un refus de macOS « unable to open database file » : seul le fichier dit pourquoi.
    if std::fs::File::open(store).is_err_and(|e| e.kind() == std::io::ErrorKind::PermissionDenied) { return Err(SourceError::Denied(source)) }
    let path = store.to_string_lossy().replace('%', "%25").replace('?', "%3F").replace('#', "%23");
    let uri = format!("file:{path}?mode=ro&immutable=1");
    let db = Connection::open_with_flags(uri, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI | OpenFlags::SQLITE_OPEN_NO_MUTEX)
        .map_err(|e| classify(&e, source))?;
    // L'ouverture ne lit rien : la première requête dit si l'accès est permis.
    db.query_row("SELECT count(*) FROM sqlite_master", [], |_| Ok(())).map_err(|e| classify(&e, source))?;
    Ok(db)
}

fn classify(e: &rusqlite::Error, source: Source) -> SourceError {
    let text = e.to_string().to_lowercase();
    let denied = matches!(e, rusqlite::Error::SqliteFailure(f, _) if f.code == rusqlite::ErrorCode::AuthorizationForStatementDenied)
        || text.contains("authorization denied") || text.contains("permission denied");
    if denied { SourceError::Denied(source) } else { SourceError::Unreadable(source, e.to_string()) }
}

fn columns(db: &Connection, table: &str) -> Vec<String> {
    let Ok(mut st) = db.prepare(&format!("PRAGMA table_info({table})")) else { return vec![] };
    st.query_map([], |r| r.get::<_, String>(1)).map(|rows| rows.flatten().map(|c| c.to_lowercase()).collect()).unwrap_or_default()
}

fn has_table(db: &Connection, name: &str) -> bool {
    db.query_row("SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?", [name], |_| Ok(())).optional().ok().flatten().is_some()
}

fn text(v: &Value) -> Option<String> { if let Value::Text(t) = v { Some(t.clone()) } else { None } }
fn number(v: &Value) -> f64 { match v { Value::Integer(n) => *n as f64, Value::Real(r) => *r, _ => 0.0 } }
fn truthy(v: &Value) -> bool { number(v) != 0.0 }

fn rows(db: &Connection, sql: &str, source: Source, mut each: impl FnMut(&[Value])) -> Result<(), SourceError> {
    let fail = |e: rusqlite::Error| classify(&e, source);
    let mut st = db.prepare(sql).map_err(fail)?;
    let n = st.column_count();
    let mut found = st.query([]).map_err(fail)?;
    while let Some(row) = found.next().map_err(fail)? {
        let values: Vec<Value> = (0..n).map(|i| row.get(i).unwrap_or(Value::Null)).collect();
        each(&values);
    }
    Ok(())
}

/// L'identifiant entre dans une adresse : ce qui n'est pas sûr s'y écrit en `%XX`.
fn link(template: &str, id: &str) -> String {
    let escaped: String = id.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
    template.replace("%@", &escaped)
}

pub fn notes(store: &Path) -> Result<Vec<Note>, SourceError> {
    let source = Source::Notes;
    let db = open(store, source)?;
    if !has_table(&db, "ZICCLOUDSYNCINGOBJECT") || !has_table(&db, "ZICNOTEDATA") {
        return Err(SourceError::Unreadable(source, "unknown schema (no ZICCLOUDSYNCINGOBJECT table)".into()))
    }
    let available = columns(&db, "ZICCLOUDSYNCINGOBJECT");
    let column = |name: &str| if available.contains(&name.to_lowercase()) { format!("n.{name}") } else { "NULL".into() };
    let folder = available.iter().any(|c| c == "zfolder");
    let sql = format!("SELECT {}, {}, {}, {}, {}, {}, d.ZDATA FROM ZICCLOUDSYNCINGOBJECT AS n JOIN ZICNOTEDATA AS d ON d.Z_PK = n.ZNOTEDATA {}",
        column("ZIDENTIFIER"), column("ZTITLE1"), column("ZMODIFICATIONDATE1"), column("ZMARKEDFORDELETION"), column("ZISPASSWORDPROTECTED"),
        if available.iter().any(|c| c == "ztitle2") && folder { "f.ZTITLE2" } else { "NULL" },
        if folder { "LEFT JOIN ZICCLOUDSYNCINGOBJECT AS f ON f.Z_PK = n.ZFOLDER" } else { "" });
    let mut out = vec![];
    rows(&db, &sql, source, |r| {
        let Some(id) = text(&r[0]).filter(|i| !i.is_empty()) else { return };
        let (deleted, locked) = (truthy(&r[3]), truthy(&r[4]));
        let (mut body, mut problem) = (String::new(), None);
        if !locked && !deleted && let Value::Blob(blob) = &r[6] {
            match note_text(blob) { Ok(t) => body = t.unwrap_or_default(), Err(p) => problem = Some(p) }
        }
        out.push(Note { title: title(text(&r[1]).as_deref(), &body), id: id.clone(), text: body, folder: text(&r[5]),
            modified: number(&r[2]) + APPLE_EPOCH, open_url: Some(link("notes://showNote?identifier=%@", &id)),
            title_in_text: true, deleted, locked, problem, relative_path: None });
    })?;
    Ok(out)
}

pub fn bear(store: &Path) -> Result<Vec<Note>, SourceError> {
    let source = Source::Bear;
    let db = open(store, source)?;
    if !has_table(&db, "ZSFNOTE") { return Err(SourceError::Unreadable(source, "unknown schema (no ZSFNOTE table)".into())) }
    let available = columns(&db, "ZSFNOTE");
    let column = |name: &str| if available.contains(&name.to_lowercase()) { name.to_owned() } else { "NULL".into() };
    let sql = format!("SELECT {}, {}, {}, {}, {}, {} FROM ZSFNOTE", column("ZUNIQUEIDENTIFIER"), column("ZTITLE"), column("ZTEXT"),
                      column("ZMODIFICATIONDATE"), column("ZTRASHED"), column("ZENCRYPTED"));
    let mut out = vec![];
    rows(&db, &sql, source, |r| {
        let Some(id) = text(&r[0]).filter(|i| !i.is_empty()) else { return };
        let locked = truthy(&r[5]);
        let body = if locked { String::new() } else { text(&r[2]).unwrap_or_default() };
        out.push(Note { title: title(text(&r[1]).as_deref(), &body), id: id.clone(), text: body, folder: None,
            modified: number(&r[3]) + APPLE_EPOCH, open_url: Some(link("bear://x-callback-url/open-note?id=%@", &id)),
            title_in_text: true, deleted: truthy(&r[4]), locked, problem: None, relative_path: None });
    })?;
    Ok(out)
}

/// Le texte d'une note d'Apple Notes : du protobuf compressé. `Err` : la raison de ne pas la lire.
pub fn note_text(blob: &[u8]) -> Result<Option<String>, String> {
    match inflate(blob) {
        Ok(data) => Ok(protobuf_text(&data)),
        Err(Inflate::TooLarge) => Err(format!("note too large after decompression (limit {} MiB)", MAX_NOTE >> 20)),
        Err(Inflate::Broken) => Ok(None),
    }
}

#[derive(Debug, PartialEq)]
enum Inflate { TooLarge, Broken }

/// gzip (en-tête sauté, nom de fichier compris), zlib, ou DEFLATE brut ; jamais plus de `MAX_NOTE`.
fn inflate(input: &[u8]) -> Result<Vec<u8>, Inflate> {
    if input.len() <= 2 { return Err(Inflate::Broken) }
    let mut body = gzip_body(input).ok_or(Inflate::Broken)?;
    let zlib = body.as_ptr() == input.as_ptr() && body[0] & 0x0f == 8 && (u16::from(body[0]) << 8 | u16::from(body[1])) % 31 == 0;
    if zlib { body = &body[2..]; }
    let mut out = Vec::new();
    let read = flate2::read::DeflateDecoder::new(body).take(MAX_NOTE + 1).read_to_end(&mut out);
    if out.len() as u64 > MAX_NOTE { return Err(Inflate::TooLarge) }
    read.map_err(|_| Inflate::Broken)?;
    Ok(out)
}

fn gzip_body(b: &[u8]) -> Option<&[u8]> {
    if b.len() <= 10 || b[0] != 0x1f || b[1] != 0x8b { return Some(b) }
    let flags = b[3];
    let mut at = 10;
    if flags & 0x04 != 0 { at += 2 + (usize::from(*b.get(at)?) | usize::from(*b.get(at + 1)?) << 8); }
    for bit in [0x08, 0x10] { if flags & bit != 0 { at += b.get(at..)?.iter().position(|c| *c == 0)? + 1; } }
    if flags & 0x02 != 0 { at += 2; }
    b.get(at..).filter(|r| !r.is_empty())
}

/// Champ 2 (document) → 3 (note) → 2 (texte) ; sinon la plus longue chaîne plausible, si le
/// schéma a changé.
fn protobuf_text(data: &[u8]) -> Option<String> {
    let found = message(data, 2).and_then(|d| message(d, 3)).and_then(|n| message(n, 2))
        .and_then(|t| String::from_utf8(t.to_vec()).ok()).filter(|s| !s.is_empty());
    found.or_else(|| longest(data, 0))
}

fn message(data: &[u8], number: u64) -> Option<&[u8]> { fields(data).into_iter().find(|f| f.0 == number).map(|f| f.1) }

/// Les champs de longueur (type 2) d'un message ; les autres sont sautés.
fn fields(data: &[u8]) -> Vec<(u64, &[u8])> {
    let (mut out, mut at) = (vec![], 0);
    while at < data.len() {
        let Some((key, next)) = varint(data, at) else { break };
        let (number, wire) = (key >> 3, key & 7);
        if number == 0 { break }
        at = match wire {
            0 => match varint(data, next) { Some((_, n)) => n, None => break },
            1 => next + 8,
            2 => {
                let Some((len, start)) = varint(data, next) else { break };
                let Some(end) = usize::try_from(len).ok().and_then(|l| start.checked_add(l)).filter(|e| *e <= data.len()) else { break };
                out.push((number, &data[start..end]));
                end
            }
            5 => next + 4,
            _ => break,
        };
        if at > data.len() { break }
    }
    out
}

fn varint(data: &[u8], start: usize) -> Option<(u64, usize)> {
    let (mut value, mut shift) = (0u64, 0);
    for (i, b) in data.get(start..)?.iter().enumerate() {
        value |= u64::from(b & 0x7f) << shift;
        if b & 0x80 == 0 { return Some((value, start + i + 1)) }
        shift += 7;
        if shift > 63 { return None }
    }
    None
}

fn longest(data: &[u8], depth: usize) -> Option<String> {
    if depth >= 6 { return None }
    let mut best: Option<String> = None;
    let better = |s: &str, best: &Option<String>| s.chars().count() > best.as_ref().map_or(0, |b| b.chars().count());
    for (_, payload) in fields(data) {
        if payload.is_empty() { continue }
        if let Some(deeper) = longest(payload, depth + 1) {
            if better(&deeper, &best) { best = Some(deeper) }
            continue;
        }
        if let Ok(s) = std::str::from_utf8(payload)
            && s.chars().all(|c| c == '\n' || c == '\t' || c as u32 >= 32) && s.chars().count() >= 4 && better(s, &best) {
            best = Some(s.to_owned());
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn field(number: u64, payload: &[u8]) -> Vec<u8> {
        let mut out = vec![(number << 3 | 2) as u8];
        let mut len = payload.len();
        loop { let b = (len & 0x7f) as u8; len >>= 7; if len == 0 { out.push(b); break } out.push(b | 0x80); }
        out.extend_from_slice(payload);
        out
    }
    fn gzip(data: &[u8]) -> Vec<u8> {
        let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        e.write_all(data).unwrap();
        e.finish().unwrap()
    }
    fn note(text: &str) -> Vec<u8> { field(2, &field(3, &[vec![8, 1], field(2, text.as_bytes())].concat())) }

    #[test]
    fn le_texte_d_une_note() {
        assert_eq!(note_text(&gzip(&note("Liste de courses\nlait"))), Ok(Some("Liste de courses\nlait".into())));
        // Un nom de fichier dans l'en-tête gzip.
        let mut named = gzip(&note("avec nom"));
        named[3] |= 0x08;
        named.splice(10..10, b"note.pb\0".iter().copied());
        assert_eq!(note_text(&named), Ok(Some("avec nom".into())));
        // L'arbre a changé : la plus longue chaîne lisible.
        assert_eq!(note_text(&gzip(&field(9, &field(4, b"ailleurs dans l'arbre")))), Ok(Some("ailleurs dans l'arbre".into())));
        assert_eq!(note_text(b"\x1f\x8b\x08\x00 pas du gzip"), Ok(None));
        assert_eq!(note_text(b""), Ok(None));
    }

    #[test]
    fn une_note_demesuree_est_refusee() {
        let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
        for _ in 0..(MAX_NOTE >> 20) + 1 { e.write_all(&[b'a'; 1 << 20]).unwrap(); }
        let bomb = e.finish().unwrap();
        assert!(bomb.len() < 1 << 20);
        assert!(note_text(&bomb).unwrap_err().starts_with("note too large after decompression (limit 128 MiB)"));
    }

    #[test]
    fn les_bases_de_notes_et_de_bear() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("NoteStore.sqlite");
        let db = Connection::open(&path).unwrap();
        db.execute_batch("CREATE TABLE ZICNOTEDATA (Z_PK INTEGER PRIMARY KEY, ZDATA BLOB);
            CREATE TABLE ZICCLOUDSYNCINGOBJECT (Z_PK INTEGER PRIMARY KEY, ZIDENTIFIER TEXT, ZTITLE1 TEXT, ZTITLE2 TEXT, ZMODIFICATIONDATE1 REAL,
              ZMARKEDFORDELETION INTEGER, ZISPASSWORDPROTECTED INTEGER, ZNOTEDATA INTEGER, ZFOLDER INTEGER);
            INSERT INTO ZICCLOUDSYNCINGOBJECT (Z_PK, ZTITLE2) VALUES (9, 'Cuisine');").unwrap();
        for (pk, id, locked, deleted, text) in [(1, "A-1", 0, 0, "Tarte\naux pommes"), (2, "B 2", 1, 0, "secret"), (3, "C", 0, 1, "jeté")] {
            db.execute("INSERT INTO ZICNOTEDATA VALUES (?, ?)", (pk, gzip(&note(text)))).unwrap();
            db.execute("INSERT INTO ZICCLOUDSYNCINGOBJECT (ZIDENTIFIER, ZMODIFICATIONDATE1, ZMARKEDFORDELETION, ZISPASSWORDPROTECTED, ZNOTEDATA, ZFOLDER)
                        VALUES (?, 0, ?, ?, ?, 9)", (id, deleted, locked, pk)).unwrap();
        }
        drop(db);
        let all = notes(&path).unwrap();
        assert_eq!(all.iter().map(|n| (n.title.as_str(), n.text.as_str(), n.locked, n.deleted)).collect::<Vec<_>>(),
                   [("Tarte", "Tarte\naux pommes", false, false), ("Untitled", "", true, false), ("Untitled", "", false, true)]);
        assert_eq!((all[0].folder.as_deref(), all[0].modified, all[1].open_url.as_deref()),
                   (Some("Cuisine"), APPLE_EPOCH, Some("notes://showNote?identifier=B%202")));

        let path = dir.path().join("database.sqlite");
        let db = Connection::open(&path).unwrap();
        db.execute_batch("CREATE TABLE ZSFNOTE (ZUNIQUEIDENTIFIER TEXT, ZTITLE TEXT, ZTEXT TEXT, ZMODIFICATIONDATE REAL, ZTRASHED INTEGER);
            INSERT INTO ZSFNOTE VALUES ('u1', '', '# Idées\nune', 10, 0);").unwrap();
        drop(db);
        let all = bear(&path).unwrap();
        assert_eq!((all[0].title.as_str(), all[0].modified, all[0].locked), ("# Idées", APPLE_EPOCH + 10.0, false));
        assert!(matches!(bear(&dir.path().join("NoteStore.sqlite")), Err(SourceError::Unreadable(_, m)) if m.contains("ZSFNOTE")));
        std::fs::write(dir.path().join("x.sqlite"), "pas une base").unwrap();
        assert!(matches!(bear(&dir.path().join("x.sqlite")), Err(SourceError::Unreadable(..))));
    }
}
