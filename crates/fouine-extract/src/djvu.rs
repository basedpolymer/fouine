//! DjVu : la couche texte et les signets, lus ici. Les pages sans texte se dessinent par `ddjvu`, de
//! djvulibre, lancé comme un programme à part quand il est installé : jamais lié (GPL).
use crate::{ExtractOptions, MAX_PAGE, Raster, guard, paginate, tool};
use djvu_bzz::bzz_decode;
use fouine_core::{DocMeta, Extraction, FouineError, OcrLine, PageSource, PageText, Result, WordBox};
use std::{ops::Range, path::Path};

const MAX_FILE: usize = 1 << 30;

fn bad(why: &str) -> FouineError { FouineError::Extraction(format!("unreadable djvu: {why}")) }

/// Un morceau IFF : quatre lettres, une longueur, les données, une parité.
fn chunks(data: &[u8]) -> impl Iterator<Item = (&[u8], &[u8])> {
    let mut rest = data;
    std::iter::from_fn(move || {
        let (id, after) = rest.split_at_checked(4)?;
        let (size, body) = after.split_first_chunk::<4>()?;
        // Un fichier tronqué rend ce qu'il a.
        let size = (u32::from_be_bytes(*size) as usize).min(body.len());
        rest = body.get(size + size % 2..).unwrap_or_default();
        Some((id, &body[..size]))
    })
}

/// Les pages du document, et les identifiants de pages et signets d'un document à plusieurs pages.
type Parts<'a> = (Vec<&'a [u8]>, Vec<String>, Option<&'a [u8]>);

fn parts(data: &[u8]) -> Result<Parts<'_>> {
    let body = data.strip_prefix(b"AT&T").unwrap_or(data);
    let (_, form) = chunks(body).next().filter(|c| c.0 == b"FORM").ok_or_else(|| bad("no FORM"))?;
    let (pages, names, marks): (Vec<&[u8]>, _, _) = match form.split_at_checked(4) {
        Some((b"DJVU", page)) => (vec![page], vec![], None),
        Some((b"DJVM", parts)) => {
            let find = |id: &[u8]| chunks(parts).find(|c| c.0 == id).map(|c| c.1);
            let pages: Vec<&[u8]> = chunks(parts).filter(|c| c.0 == b"FORM").filter_map(|c| c.1.strip_prefix(b"DJVU")).collect();
            if pages.is_empty() { return Err(bad("its pages are in other files")); }
            (pages, find(b"DIRM").map(page_names).unwrap_or_default(), find(b"NAVM"))
        }
        _ => return Err(bad("not a document")),
    };
    Ok((pages, names, marks))
}

pub fn read(path: &Path, _ext: &str, o: &ExtractOptions) -> Result<Extraction> {
    let (data, _) = guard::read_up_to(path, MAX_FILE)?;
    let (pages, names, marks) = parts(&data)?;
    if pages.len() > MAX_PAGE as usize { return Err(FouineError::Extraction(format!("document too long: {} pages, limit {MAX_PAGE}", pages.len()))); }
    let mut out = Extraction { page_count: pages.len() as u32, meta: DocMeta::default(), ..Default::default() };
    let (mut budget, mut bare) = (paginate::Budget::new(&o.limits), Vec::new());
    for (i, page) in pages.iter().enumerate() {
        let text = budget.take(paginate::rejoin(&text_layer(page).map(|l| page_text(&l)).unwrap_or_default()));
        if text.trim().is_empty() { bare.push(i as u32 + 1); } else { out.pages.push(PageText { page: i as u32 + 1, text, source: PageSource::Native }); }
        if budget.cut { paginate::add_note(&mut out.meta, &format!("text cut at page {} of {}", i + 1, pages.len())); break; }
    }
    // Une page sans texte est une image : elle part aux scans, si l'on sait la dessiner.
    match (bare.is_empty(), tool::find(DRAW).is_some()) {
        (true, _) => {}
        (false, true) => out.ocr_candidates = bare,
        // Un refus qui nomme l'outil : la passe y revient d'elle-même quand il est installé.
        (false, false) if out.pages.is_empty() => return Err(FouineError::Skipped(format!("no text layer, and {}", fouine_core::tool::missing(DRAW)))),
        (false, false) => paginate::add_note(&mut out.meta, &format!("{} page(s) without text not read: {}", bare.len(), fouine_core::tool::missing(DRAW))),
    }
    if let Some(marks) = marks.and_then(|m| bzz_decode(m).ok()) { bookmarks(&marks, &names, &mut out); }
    Ok(out)
}

/// Le programme de djvulibre qui dessine une page.
const DRAW: &str = "ddjvu";
/// Comme une page de PDF : 150 points par pouce, quatre mégapixels au plus.
const DPI: f64 = 150.0;
const MAX_PIXELS: f64 = 4e6;

/// Le grand côté d'une image, comme pour la reconnaissance.
pub const MAX_SIDE: u32 = 4096;

/// Une page telle qu'elle est enregistrée : ses pixels, sa définition, et les quarts de tour (sens
/// inverse des aiguilles) qu'elle demande pour se montrer.
struct Info { width: u16, height: u16, dpi: f64, turns: u8 }

fn info(page: &[u8]) -> Option<Info> {
    // Largeur et hauteur (grand-boutiste), version, puis la définition (petit-boutiste), le gamma, le sens.
    let i = chunks(page).find(|c| c.0 == b"INFO").map(|c| c.1).filter(|i| i.len() >= 8)?;
    let dpi = f64::from(u16::from_le_bytes([i[6], i[7]]));
    Some(Info { width: u16::from_be_bytes([i[0], i[1]]), height: u16::from_be_bytes([i[2], i[3]]),
                dpi: if (25.0..=6000.0).contains(&dpi) { dpi } else { 300.0 },
                turns: match i.get(9).map_or(0, |f| f & 7) { 6 => 1, 2 => 2, 5 => 3, _ => 0 } })
}
impl Info {
    fn shown(&self) -> (u32, u32) { let (w, h) = (self.width.into(), self.height.into()); if self.turns % 2 == 1 { (h, w) } else { (w, h) } }
}

/// L'image d'une page, à la définition de celles des PDF.
pub fn render(path: &Path, number: u32) -> Result<Raster> {
    let data = load(path)?;
    let missing = || FouineError::Ocr(format!("no image for page {number}"));
    let page = *parts(&data)?.0.get(number.checked_sub(1).ok_or_else(missing)? as usize).ok_or_else(missing)?;
    let info = info(page).ok_or_else(|| bad("page without INFO"))?;
    // `-scale` est la définition voulue en points par pouce.
    let surface = f64::from(info.width) * f64::from(info.height);
    let scale = DPI.min(info.dpi * (MAX_PIXELS / surface.max(1.0)).sqrt()).clamp(1.0, 999.0) as u32;
    drawn(path, number, format!("-scale={scale}"))
}

/// L'image d'une page, dans un cadre de cette taille.
pub fn draw(path: &Path, number: u32, (width, height): (u32, u32)) -> Result<Raster> { drawn(path, number, format!("-size={width}x{height}")) }

fn drawn(path: &Path, number: u32, size: String) -> Result<Raster> {
    let file = if path.is_absolute() { path.to_path_buf() } else { Path::new(".").join(path) };
    let args = ["-format=ppm".to_string(), format!("-page={number}"), size];
    let args = args.iter().map(std::ffi::OsStr::new).chain([file.as_os_str(), std::ffi::OsStr::new("-")]);
    let ppm = tool::run(DRAW, &tool::name(path), args, 64 << 20)?;
    crate::render::decoded(&ppm)
}

/// Le refus qui nomme l'outil, s'il manque.
pub fn can_draw() -> Result<()> { tool::find(DRAW).map(|_| ()).ok_or_else(|| FouineError::Skipped(fouine_core::tool::missing(DRAW))) }
pub fn load(path: &Path) -> Result<Vec<u8>> { Ok(guard::read_up_to(path, MAX_FILE)?.0) }
/// Largeur et hauteur de chaque page telle qu'elle se montre. `None` : la page ne le dit pas.
pub fn sizes(data: &[u8]) -> Result<Vec<Option<(u32, u32)>>> {
    Ok(parts(data)?.0.into_iter().map(|p| info(p).map(|i| i.shown()).filter(|s| s.0 > 0 && s.1 > 0)).collect())
}

/// Les lignes d'une page et la place de leurs mots. Vide si la couche texte n'en dit rien.
pub fn lines(data: &[u8], number: u32) -> Vec<OcrLine> {
    let read = || {
        let page = *parts(data).ok()?.0.get(number.checked_sub(1)? as usize)?;
        let (info, layer) = (info(page).filter(|i| i.width > 0 && i.height > 0)?, text_layer(page)?);
        let (len, rest) = u24(&layer)?;
        let (text, mut zones) = rest.split_at_checked(len)?;
        // Un octet de version, puis la zone de la page, qui contient les autres.
        if zones.split_off_first() != Some(&1) { return None }
        let mut out = vec![];
        zone(&mut zones, None, None)?.lines(text, &info, &mut out);
        Some(out)
    };
    read().unwrap_or_default()
}

/// Les genres de zones, du plus grand au plus petit (2 : colonne, 3 : région).
const PAGE: u8 = 1;
const PARAGRAPH: u8 = 4;
const LINE: u8 = 5;
const WORD: u8 = 6;
const CHARACTER: u8 = 7;

/// Une part de la page : `[gauche, bas, droite, haut]` en pixels depuis le bas à gauche, et ses octets du texte.
struct Zone { kind: u8, area: [i64; 4], text: Range<i64>, inside: Vec<Zone> }

/// Chaque zone se place d'après la précédente, ou d'après celle qui la contient si elle est la première.
fn zone(d: &mut &[u8], parent: Option<(u8, [i64; 4], i64)>, before: Option<&Zone>) -> Option<Zone> {
    let (head, rest) = d.split_first_chunk::<17>()?;
    let signed = |n: usize| i64::from(u16::from_be_bytes([head[n], head[n + 1]])) - 0x8000;
    let kind = head[0];
    // Une zone ne contient que de plus petites : la descente s'arrête.
    if !(PAGE..=CHARACTER).contains(&kind) || parent.is_some_and(|p| kind <= p.0) { return None }
    let (x, y, w, h, start) = (signed(1), signed(3), signed(5), signed(7), signed(9));
    let (len, count) = (u24(&head[11..14])?.0 as i64, u24(&head[14..17])?.0);
    let (left, bottom, start) = match (before, parent) {
        // Un paragraphe, une ligne : sous la précédente. Une colonne, une région, un mot : à sa droite.
        (Some(b), _) if matches!(kind, PARAGRAPH | LINE) => (b.area[0] + x, b.area[1] - y - h, b.text.end + start),
        (Some(b), _) => (b.area[2] + x, b.area[1] + y, b.text.end + start),
        (None, Some((_, area, from))) => (area[0] + x, area[3] - y - h, from + start),
        (None, None) => (x, y, start),
    };
    *d = rest;
    let mut z = Zone { kind, area: [left, bottom, left + w, bottom + h], text: start..start + len, inside: vec![] };
    for _ in 0..count { let next = zone(d, Some((kind, z.area, start)), z.inside.last())?; z.inside.push(next); }
    Some(z)
}

impl Zone {
    fn said(&self, text: &[u8]) -> String {
        let part = usize::try_from(self.text.start).ok().zip(usize::try_from(self.text.end).ok()).and_then(|(a, b)| text.get(a..b));
        clean(part.unwrap_or_default()).split_whitespace().collect::<Vec<_>>().join(" ")
    }
    /// Sa place entre 0 et 1, depuis le bas à gauche de la page telle qu'elle se montre.
    fn place(&self, info: &Info) -> WordBox {
        let (w, h) = (f64::from(info.width), f64::from(info.height));
        let [x0, y0, x1, y1] = self.area.map(|v| v as f64);
        let (a, b) = ((x0 / w, y0 / h), (x1 / w, y1 / h));
        let turn = |(x, y): (f64, f64)| match info.turns { 1 => (1. - y, x), 2 => (1. - x, 1. - y), 3 => (y, 1. - x), _ => (x, y) };
        let (a, b) = (turn(a), turn(b));
        WordBox { x: a.0.min(b.0), y: a.1.min(b.1), w: (a.0 - b.0).abs(), h: (a.1 - b.1).abs() }
    }
    fn lines(&self, text: &[u8], info: &Info, out: &mut Vec<OcrLine>) {
        let words: Vec<(String, WordBox)> = self.inside.iter().filter(|z| z.kind == WORD).map(|z| (z.said(text), z.place(info))).filter(|w| !w.0.is_empty()).collect();
        // Une page ou un paragraphe d'un seul tenant ne dit pas où sont ses mots.
        if !words.is_empty() || self.kind == LINE {
            let WordBox { x, y, w, h } = self.place(info);
            let line = if words.is_empty() { self.said(text) } else { words.iter().map(|w| w.0.as_str()).collect::<Vec<_>>().join(" ") };
            out.push(OcrLine { text: line, x, y, w, h, confidence: 1., words: words.into_iter().map(|w| w.1).collect() });
        } else { for z in &self.inside { z.lines(text, info, out); } }
    }
}

/// La couche texte d'une page, décompressée : le texte, puis ses zones.
fn text_layer(page: &[u8]) -> Option<Vec<u8>> {
    chunks(page).find_map(|(id, data)| match id { b"TXTa" => Some(data.to_vec()), b"TXTz" => bzz_decode(data).ok(), _ => None })
}

fn u24(d: &[u8]) -> Option<(usize, &[u8])> { let (n, rest) = d.split_first_chunk::<3>()?; Some((usize::from(n[0]) << 16 | usize::from(n[1]) << 8 | usize::from(n[2]), rest)) }

/// Longueur, puis le texte ; les zones qui suivent ne disent que des positions.
fn page_text(layer: &[u8]) -> String {
    let Some((len, rest)) = u24(layer) else { return String::new() };
    clean(&rest[..len.min(rest.len())])
}
/// Colonnes, régions et paragraphes sont séparés par des caractères de commande.
fn clean(text: &[u8]) -> String {
    String::from_utf8_lossy(text).chars().filter_map(|c| match c { '\u{B}' | '\u{1D}' | '\u{1F}' | '\u{C}' => Some('\n'), '\n' | '\t' => Some(c), c if c.is_control() => None, c => Some(c) }).collect()
}

/// Les identifiants des pages, dans l'ordre : les signets peuvent y renvoyer.
fn page_names(dirm: &[u8]) -> Vec<String> {
    let parse = || {
        let (head, rest) = dirm.split_first_chunk::<3>()?;
        let count = usize::from(u16::from_be_bytes([head[1], head[2]]));
        let data = bzz_decode(rest.get(if head[0] & 0x80 != 0 { count * 4 } else { 0 }..)?).ok()?;
        let flags = data.get(count * 3..count * 4)?;
        let mut strings = data[count * 4..].split(|b| *b == 0).map(|s| String::from_utf8_lossy(s).into_owned());
        let mut out = Vec::new();
        for flag in flags {
            let id = strings.next()?;
            if flag & 0x80 != 0 { strings.next()?; }
            if flag & 0x40 != 0 { strings.next()?; }
            if flag & 0x3F == 1 { out.push(id); }
        }
        Some(out)
    };
    parse().unwrap_or_default()
}

fn bookmarks(data: &[u8], names: &[String], out: &mut Extraction) {
    let Some((_, mut rest)) = data.split_first_chunk::<2>() else { return };
    let string = |d: &mut &[u8]| { let (len, after) = u24(d)?; let (s, after) = after.split_at_checked(len)?; *d = after; Some(String::from_utf8_lossy(s).into_owned()) };
    // Combien d'enfants restent à lire à chaque niveau ouvert.
    let mut open: Vec<u8> = vec![];
    while let Some((children, after)) = rest.split_first() {
        rest = after;
        let (Some(title), Some(target)) = (string(&mut rest), string(&mut rest)) else { return };
        let target = target.trim_start_matches('#');
        let page = target.parse().ok().or_else(|| names.iter().position(|n| n == target).map(|i| i as u32 + 1));
        let level = open.len().min(16) as u8 + 1;
        if let Some(page) = page.filter(|p| (1..=out.page_count).contains(p)) { paginate::add_chapter(&mut out.meta, page, level, &title); }
        if let Some(n) = open.last_mut() { *n -= 1; }
        if *children > 0 { open.push(*children); }
        while open.last() == Some(&0) { open.pop(); }
    }
}

#[cfg(test)]
mod tests {
    use crate::tests::extract;
    use djvu_bzz::bzz_encode;
    fn chunk(id: &[u8], body: &[u8]) -> Vec<u8> { [id, &(body.len() as u32).to_be_bytes(), body, &[0][..body.len() % 2]].concat() }
    fn sized(s: &str) -> Vec<u8> { [&(s.len() as u32).to_be_bytes()[1..], s.as_bytes()].concat() }
    #[test]
    fn texte_et_signets() {
        let page = |text: Option<&str>| chunk(b"FORM", &[b"DJVU".to_vec(), chunk(b"INFO", &[0; 9]), text.map(|t| chunk(b"TXTz", &bzz_encode(&sized(t)))).unwrap_or_default()].concat());
        let dirm = [&[1, 0, 4][..], &bzz_encode(&[&[0; 12][..], &[1, 0, 1, 1], b"p1\0forme\0p2\0p3\0"].concat())].concat();
        let mark = |children: u8, title: &str, url: &str| [vec![children], sized(title), sized(url)].concat();
        let marks = [vec![0, 3], mark(1, "Un", "#1"), mark(0, "Dedans", "#p3"), mark(0, "Trois", "#3")].concat();
        let file = [b"AT&T".to_vec(), chunk(b"FORM", &[b"DJVM".to_vec(), chunk(b"DIRM", &dirm), chunk(b"NAVM", &bzz_encode(&marks)), page(Some("été\u{B}cou-\npé")), chunk(b"FORM", b"DJVIxx"), page(None), page(Some("fin"))].concat())].concat();
        let out = extract("a.djvu", &file).unwrap();
        assert_eq!(out.pages.iter().map(|p| (p.page, p.text.as_str())).collect::<Vec<_>>(), [(1, "été\ncou-\npé coupé"), (3, "fin")]);
        assert_eq!(out.meta.chapters.iter().map(|c| (c.page, c.level, c.title.as_str())).collect::<Vec<_>>(), [(1, 1, "Un"), (3, 2, "Dedans"), (3, 1, "Trois")]);
        for n in (0..file.len()).step_by(3) { let _ = extract("a.djvu", &file[..n]); }
        for i in 16..file.len() { let mut f = file.clone(); f[i] ^= 0xFF; let _ = extract("a.djvu", &f); }
    }

    /// Une zone : genre, place par rapport à la voisine, part du texte, enfants.
    fn part(kind: u8, [x, y, w, h]: [i32; 4], start: i32, len: u32, inside: &[Vec<u8>]) -> Vec<u8> {
        let signed = |v: i32| ((v + 0x8000) as u16).to_be_bytes();
        [vec![kind], [x, y, w, h, start].iter().flat_map(|v| signed(*v)).collect(), len.to_be_bytes()[1..].to_vec(),
         (inside.len() as u32).to_be_bytes()[1..].to_vec(), inside.concat()].concat()
    }
    fn page(size: (u16, u16), turn: u8, layer: &[u8]) -> Vec<u8> {
        let info = [&size.0.to_be_bytes()[..], &size.1.to_be_bytes(), &[24, 0], &300u16.to_le_bytes(), &[22, turn]].concat();
        [b"AT&T".to_vec(), chunk(b"FORM", &[b"DJVU".to_vec(), chunk(b"INFO", &info), chunk(b"TXTa", layer)].concat())].concat()
    }
    #[test]
    fn la_place_des_mots() {
        let text = "le mot\nfin ici";
        // Page de 200 × 100. Première ligne en haut à gauche, deux mots ; dessous, une ligne sans détail.
        let first = part(5, [20, 10, 100, 20], 0, 7, &[part(6, [0, 0, 40, 20], 0, 3, &[]), part(6, [10, 0, 50, 20], 0, 4, &[])]);
        let second = part(5, [0, 5, 60, 15], 0, 7, &[]);
        let whole = [sized(text), vec![1], part(1, [0, 0, 200, 100], 0, 14, &[first, second])].concat();
        let boxes = |turn: u8| super::lines(&page((200, 100), turn, &whole), 1).iter().map(|l| {
            let b = |x: f64, y: f64, w: f64, h: f64| [x, y, w, h].map(|v| (v * 1000.).round() as i32);
            (l.text.clone(), b(l.x, l.y, l.w, l.h), l.words.iter().map(|m| b(m.x, m.y, m.w, m.h)).collect::<Vec<_>>())
        }).collect::<Vec<_>>();
        assert_eq!(boxes(1), [("le mot".into(), [100, 700, 500, 200], vec![[100, 700, 200, 200], [350, 700, 250, 200]]), ("fin ici".into(), [100, 500, 300, 150], vec![])]);
        // Un quart de tour vers la gauche : le haut de la page passe à gauche.
        assert_eq!(boxes(6)[1].1, [350, 100, 150, 300]);
        assert_eq!(super::sizes(&page((200, 100), 6, b"")).unwrap(), [Some((100, 200))]);
        // Ni zones, ni page, ni couche entière : rien, sans tomber.
        assert!(super::lines(&page((200, 100), 1, &sized(text)), 1).is_empty() && super::lines(&page((200, 100), 1, &whole), 2).is_empty());
        for n in 0..whole.len() { let _ = super::lines(&page((200, 100), 1, &whole[..n]), 1); }
        for i in 0..whole.len() { let mut w = whole.clone(); w[i] ^= 0xFF; let _ = super::lines(&page((200, 100), 1, &w), 1); }
    }
    #[test]
    fn une_region_se_place_a_droite_de_la_precedente() {
        let region = |at: [i32; 4], start| part(3, at, 0, 2, &[part(5, [0, 0, at[2], at[3]], start, 2, &[])]);
        let layer = [sized("ab\ncd"), vec![1], part(1, [0, 0, 200, 100], 0, 5, &[region([10, 20, 30, 10], 0), region([-20, -50, 40, 10], 1)])].concat();
        let l = super::lines(&page((200, 100), 1, &layer), 1);
        assert_eq!(l.iter().map(|l| ((l.x * 200.).round(), (l.y * 100.).round())).collect::<Vec<_>>(), [(10., 70.), (20., 20.)]);
    }
    #[test]
    fn une_page_se_dessine_a_la_largeur_voulue() {
        if super::can_draw().is_err() { return }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.djvu");
        std::fs::write(&path, page((200, 100), 1, b"")).unwrap();
        let mut v = crate::Viewer::open(&path, "djvu").unwrap();
        assert_eq!(v.sizes(), [(200, 100)]);
        let r = v.draw(1, 50).unwrap();
        assert_eq!((r.width, r.height), (50, 25));
        assert!(v.draw(2, 50).is_err());
    }
}
