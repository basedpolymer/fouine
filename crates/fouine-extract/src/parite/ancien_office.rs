//! `LegacyOfficeTests.swift` : le conteneur OLE, les classeurs et présentations d'avant 2007. Les
//! fabriques sont celles de `LegacyOfficeBuilder.swift`, au octet près.
use super::*;
use crate::ole::Ole;
use fouine_core::FouineError;

fn u16le(v: u16) -> Vec<u8> { v.to_le_bytes().to_vec() }
fn u32le(v: u32) -> Vec<u8> { v.to_le_bytes().to_vec() }

/// `OLEWriter.compoundFile` : un secteur de FAT, la mini-FAT pour les petits flux.
pub fn compound_file(streams: &[(&str, &[u8])]) -> Vec<u8> {
    const SECTOR: usize = 512;
    const MINI: usize = 64;
    const CUTOFF: usize = 4_096;
    const END: u32 = 0xFFFF_FFFE;
    const FREE: u32 = 0xFFFF_FFFF;
    let pad = |d: &[u8], len: usize| { let mut v = d.to_vec(); v.resize(len, 0); v };
    let mut mini_stream = Vec::new();
    let mut mini_start = std::collections::HashMap::new();
    for (i, (_, data)) in streams.iter().enumerate().filter(|(_, s)| !s.1.is_empty() && s.1.len() < CUTOFF) {
        mini_start.insert(i, mini_stream.len() / MINI);
        mini_stream.extend_from_slice(data);
        mini_stream.resize(mini_stream.len().next_multiple_of(MINI), 0);
    }
    let directory_sectors = (streams.len() + 1).div_ceil(4);
    let mini_count = mini_stream.len() / MINI;
    let mini_fat_sectors = if mini_count == 0 { 0 } else { (mini_count * 4).div_ceil(SECTOR) };
    let mini_stream_sectors = mini_stream.len().div_ceil(SECTOR);
    let mut next = 1;
    let directory_start = next; next += directory_sectors;
    let mini_fat_start = if mini_fat_sectors > 0 { next } else { END as usize }; next += mini_fat_sectors;
    let mini_stream_start = if mini_stream_sectors > 0 { next } else { END as usize }; next += mini_stream_sectors;
    let mut big = std::collections::BTreeMap::new();
    for (i, (_, data)) in streams.iter().enumerate().filter(|(_, s)| s.1.len() >= CUTOFF) {
        let count = data.len().div_ceil(SECTOR);
        big.insert(i, (next, count));
        next += count;
    }
    assert!(next <= SECTOR / 4, "fixture trop grosse pour un seul secteur de FAT");
    let mut fat = vec![FREE; SECTOR / 4];
    fat[0] = 0xFFFF_FFFD;
    let mut chain = |start: usize, count: usize| for o in 0..count { fat[start + o] = if o + 1 < count { (start + o + 1) as u32 } else { END }; };
    chain(directory_start, directory_sectors);
    if mini_fat_sectors > 0 { chain(mini_fat_start, mini_fat_sectors); }
    if mini_stream_sectors > 0 { chain(mini_stream_start, mini_stream_sectors); }
    for (start, count) in big.values() { chain(*start, *count); }
    let mut mini_fat = Vec::new();
    for (i, (_, data)) in streams.iter().enumerate() {
        let Some(start) = mini_start.get(&i) else { continue };
        let count = data.len().div_ceil(MINI);
        for o in 0..count { mini_fat.push(if o + 1 < count { (start + o + 1) as u32 } else { END }); }
    }
    let entry = |name: &str, kind: u8, start: u32, size: u64, child: u32, right: u32| {
        let mut units: Vec<u8> = name.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        let len = units.len() as u16;
        units.resize(64, 0);
        [units, u16le(len), vec![kind, 1], u32le(FREE), u32le(right), u32le(child), vec![0; 16], u32le(0), vec![0; 16], u32le(start), size.to_le_bytes().to_vec()].concat()
    };
    let mut directory = entry("Root Entry", 5, mini_stream_start as u32, mini_stream.len() as u64, if streams.is_empty() { FREE } else { 1 }, FREE);
    for (i, (name, data)) in streams.iter().enumerate() {
        let start = mini_start.get(&i).map(|s| *s as u32).or_else(|| big.get(&i).map(|b| b.0 as u32)).unwrap_or(END);
        directory.extend(entry(name, 2, start, data.len() as u64, FREE, if i + 2 <= streams.len() { (i + 2) as u32 } else { FREE }));
    }
    let mut head = vec![0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
    head.extend([0; 16]);
    for v in [0x003E, 0x0003, 0xFFFE, 9, 6] { head.extend(u16le(v)); }
    head.extend([0; 6]);
    for v in [0, 1, directory_start as u32, 0, CUTOFF as u32, mini_fat_start as u32, mini_fat_sectors as u32, END, 0, 0] { head.extend(u32le(v)); }
    for _ in 1..109 { head.extend(u32le(FREE)); }
    let mut body: Vec<u8> = fat.iter().flat_map(|v| v.to_le_bytes()).collect();
    body.extend(pad(&directory, directory_sectors * SECTOR));
    if mini_fat_sectors > 0 { body.extend(pad(&mini_fat.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>(), mini_fat_sectors * SECTOR)); }
    if mini_stream_sectors > 0 { body.extend(pad(&mini_stream, mini_stream_sectors * SECTOR)); }
    for (i, (_, data)) in streams.iter().enumerate() { if let Some((_, count)) = big.get(&i) { body.extend(pad(data, count * SECTOR)); } }
    [head, body].concat()
}

fn ole_message(r: Result<impl std::fmt::Debug>) -> String {
    match r { Err(FouineError::Extraction(m)) => m, other => panic!("attendu extraction, obtenu {other:?}") }
}

#[test]
fn flux_mini_et_ordinaires() {
    let d = tmp();
    let (small, big) = ("Colorimétrie".as_bytes(), vec![0x41; 5_000]);
    let ole = Ole::open(&write(d.path(), "essai", &compound_file(&[("Petit", small), ("Grand", &big)]))).unwrap();
    assert_eq!(ole.stream("Petit").as_deref(), Some(small));
    assert_eq!(ole.stream("Grand"), Some(big));
    assert_eq!(ole.stream("petit").as_deref(), Some(small));
    assert_eq!(ole.stream("Absent"), None);
}

#[test]
fn sans_signature_ole() {
    let d = tmp();
    let m = ole_message(Ole::open(&write(d.path(), "faux", &[0; 1_024])).map(|_| ()));
    assert!(m.contains("no OLE signature"), "{m}");
}

#[test]
fn un_ole_tronque_se_dit_tronque() {
    let d = tmp();
    let mut bytes = crate::ole::SIGNATURE.to_vec();
    bytes.extend([0; 200]);
    let m = ole_message(Ole::open(&write(d.path(), "trunc.xls", &bytes)).map(|_| ()));
    assert!(m.contains("OLE container without") && m.contains("truncated: 208 bytes") && !m.contains("no OLE signature"), "{m}");
}

#[test]
fn une_chaine_qui_boucle_est_refusee() {
    let d = tmp();
    let mut bytes = compound_file(&[("Grand", &[0x42; 5_000])]);
    for slot in 0..128 { bytes[512 + slot * 4..516 + slot * 4].copy_from_slice(&(slot as u32).to_le_bytes()); }
    let started = std::time::Instant::now();
    let m = ole_message(Ole::open(&write(d.path(), "boucle", &bytes)).map(|_| ()));
    assert!(m.contains("looping"), "{m}");
    assert!(started.elapsed().as_secs() < 5);
}

enum Cell { Text(&'static str, bool), Number(f64), Integer(i32) }
type Sheet = (&'static str, Vec<(u16, u16, Cell)>);

fn record(kind: u16, body: &[u8]) -> Vec<u8> { [u16le(kind), u16le(body.len() as u16), body.to_vec()].concat() }
fn bof(kind: u16) -> Vec<u8> { record(0x0809, &[u16le(0x0600), u16le(kind), vec![0; 12]].concat()) }
fn eof() -> Vec<u8> { record(0x000A, &[]) }
fn biff_string(text: &str, wide: bool) -> Vec<u8> {
    let units: Vec<u16> = text.encode_utf16().collect();
    let mut out = u16le(units.len() as u16);
    if wide || units.iter().any(|u| *u > 0xFF) { out.push(1); out.extend(units.iter().flat_map(|u| u.to_le_bytes())); }
    else { out.push(0); out.extend(units.iter().map(|u| *u as u8)); }
    out
}

/// `BIFFBuilder.workbook`.
fn workbook(sheets: &[Sheet]) -> Vec<u8> {
    let mut shared: Vec<(&str, bool)> = Vec::new();
    for (_, cells) in sheets { for (_, _, c) in cells { if let Cell::Text(t, w) = c && !shared.iter().any(|s| s.0 == *t) { shared.push((t, *w)); } } }
    let index = |t: &str| shared.iter().position(|s| s.0 == t).unwrap_or(0) as u32;
    let mut globals = bof(0x0005);
    let mut sst = [u32le(shared.len() as u32), u32le(shared.len() as u32)].concat();
    for (t, w) in &shared { sst.extend(biff_string(t, *w)); }
    globals.extend(record(0x00FC, &sst));
    let mut offsets = Vec::new();
    for (name, _) in sheets {
        let units: Vec<u16> = name.encode_utf16().collect();
        let body = [u32le(0), u16le(0), vec![units.len() as u8, 0], units.iter().map(|u| *u as u8).collect()].concat();
        offsets.push(globals.len() + 4);
        globals.extend(record(0x0085, &body));
    }
    globals.extend(eof());
    let (mut body, mut starts) = (Vec::new(), Vec::new());
    for (_, cells) in sheets {
        starts.push(globals.len() + body.len());
        body.extend(bof(0x0010));
        for (row, column, cell) in cells {
            let head = [u16le(*row), u16le(*column), u16le(0)].concat();
            body.extend(match cell {
                Cell::Text(t, _) => record(0x00FD, &[head, u32le(index(t))].concat()),
                Cell::Number(v) => record(0x0203, &[head, v.to_bits().to_le_bytes().to_vec()].concat()),
                Cell::Integer(v) => record(0x027E, &[head, u32le(((v << 2) | 0x02) as u32)].concat()),
            });
        }
        body.extend(eof());
    }
    for (offset, start) in offsets.iter().zip(&starts) { globals[*offset..offset + 4].copy_from_slice(&(*start as u32).to_le_bytes()); }
    [globals, body].concat()
}

fn xls(d: &Path, name: &str, workbook: &[u8]) -> PathBuf { write(d, name, &compound_file(&[("Workbook", workbook)])) }

#[test]
fn une_feuille_une_page_et_les_deux_formes_de_chaine() {
    let d = tmp();
    let book = workbook(&[("Mesures", vec![(0, 0, Cell::Text("Ébulliométrie", false)), (0, 1, Cell::Number(12.5)), (1, 0, Cell::Integer(42))]),
                          ("Calculs", vec![(0, 0, Cell::Text("Granulométrie μm", true))])]);
    let r = read(&xls(d.path(), "feuille.xls", &book)).unwrap();
    assert_eq!((r.page_count, r.pages.len()), (2, 2));
    let (one, two) = (&r.pages[0].text, &r.pages[1].text);
    assert!(one.contains("Ébulliométrie\t12,5") && one.contains("42"), "{one}");
    assert!(two.contains("Granulométrie μm") && !two.contains("Ébulliométrie"), "{two}");
}

#[test]
fn un_classeur_chiffre_refuse_par_son_nom() {
    let d = tmp();
    let encrypted = [bof(0x0005), record(0x002F, &[0x01, 0x00]), eof()].concat();
    assert_eq!(read(&xls(d.path(), "protege.xls", &encrypted)), Err(FouineError::Skipped("password-protected workbook".into())));
}

#[test]
fn un_ole_sans_classeur_refuse_par_son_nom() {
    let d = tmp();
    let url = write(d.path(), "faux.xls", &compound_file(&[("WordDocument", b"x")]));
    assert_eq!(read(&url), Err(FouineError::Skipped("OLE container without a workbook stream".into())));
}

#[test]
fn les_chaines_partagees_survivent_a_un_continue() {
    let first = [u32le(1), u32le(1), u16le(6), vec![0x01], "ABC".encode_utf16().flat_map(u16::to_le_bytes).collect()].concat();
    let second = [vec![0x00], b"DEF".to_vec()].concat();
    assert_eq!(crate::excel::shared_strings(vec![&first, &second], usize::MAX), ["ABCDEF"]);
}

#[test]
fn les_valeurs_rk_sous_leurs_deux_formes() {
    assert_eq!(crate::excel::rk(((42i32 << 2) | 0x02) as u32), 42.0);
    assert_eq!(crate::excel::rk(((1_250i32 << 2) | 0x03) as u32), 12.5);
    // `BIFFWorkbook.format` : la forme la plus courte, sans « .0 » (ce que rend la cellule).
    assert_eq!((12.5f64.to_string(), 42f64.to_string()), ("12.5".to_string(), "42".to_string()));
}

enum Text { Chars(&'static str), Bytes(&'static str) }

fn atom(kind: u16, instance: u16, body: &[u8]) -> Vec<u8> { [u16le(instance << 4), u16le(kind), u32le(body.len() as u32), body.to_vec()].concat() }
fn container(kind: u16, instance: u16, body: &[u8]) -> Vec<u8> { [u16le((instance << 4) | 0x0F), u16le(kind), u32le(body.len() as u32), body.to_vec()].concat() }
fn slide_list(pages: &[Vec<Text>]) -> Vec<u8> {
    let mut body = Vec::new();
    for (i, page) in pages.iter().enumerate() {
        body.extend(atom(0x03F3, 0, &[u32le(i as u32 + 1), vec![0; 16]].concat()));
        for t in page {
            body.extend(match t {
                Text::Chars(v) => atom(0x0FA0, 0, &v.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>()),
                Text::Bytes(v) => atom(0x0FA8, 0, &v.encode_utf16().map(|u| u as u8).collect::<Vec<_>>()),
            });
        }
    }
    body
}
/// `PPTBuilder.document`.
fn presentation(slides: &[Vec<Text>], notes: &[Vec<Text>]) -> Vec<u8> {
    let mut data = container(0x0FF0, 0, &slide_list(slides));
    if !notes.is_empty() { data.extend(container(0x0FF0, 2, &slide_list(notes))); }
    data
}
fn ppt(d: &Path, name: &str, document: &[u8]) -> PathBuf { write(d, name, &compound_file(&[("PowerPoint Document", document)])) }

#[test]
fn une_diapositive_une_page() {
    let d = tmp();
    let doc = presentation(&[vec![Text::Chars("Thermoluminescence")], vec![Text::Bytes("Anémométrie")], vec![Text::Chars("Tribologie")]], &[]);
    let r = read(&ppt(d.path(), "expose.ppt", &doc)).unwrap();
    assert_eq!(r.page_count, 3);
    assert!(r.pages[0].text.contains("Thermoluminescence") && r.pages[1].text.contains("Anémométrie") && r.pages[2].text.contains("Tribologie"), "{:?}", r.pages);
    assert!(!r.pages[0].text.contains("Tribologie"));
}

#[test]
fn les_notes_rejoignent_leur_diapositive() {
    let d = tmp();
    let doc = presentation(&[vec![Text::Chars("Thermoluminescence")], vec![Text::Chars("Tribologie")]], &[vec![Text::Chars("Rappeler la mesure")], vec![]]);
    let r = read(&ppt(d.path(), "notes.ppt", &doc)).unwrap();
    assert_eq!(r.page_count, 2);
    assert!(r.pages[0].text.contains("Rappeler la mesure") && !r.pages[1].text.contains("Rappeler la mesure"), "{:?}", r.pages);
}

#[test]
fn une_presentation_chiffree_refusee_par_son_nom() {
    let d = tmp();
    assert_eq!(read(&ppt(d.path(), "protege.ppt", &container(0x2F14, 0, &[0; 8]))), Err(FouineError::Skipped("password-protected presentation".into())));
}

#[test]
fn un_ole_sans_presentation_refuse_par_son_nom() {
    let d = tmp();
    let url = write(d.path(), "faux.ppt", &compound_file(&[("Workbook", b"x")]));
    assert_eq!(read(&url), Err(FouineError::Skipped("OLE container without a PowerPoint Document stream".into())));
}
