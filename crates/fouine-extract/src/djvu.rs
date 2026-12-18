//! DjVu : la couche texte et les signets, lus ici. Les pages sans texte se dessinent par `ddjvu`, de
//! djvulibre, lancé comme un programme à part quand il est installé : jamais lié (GPL).
use crate::{ExtractOptions, MAX_PAGE, Raster, guard, paginate, tool};
use djvu_bzz::bzz_decode;
use fouine_core::{DocMeta, Extraction, FouineError, PageSource, PageText, Result};
use std::path::Path;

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
        let layer = chunks(page).find_map(|(id, data)| match id { b"TXTa" => Some(data.to_vec()), b"TXTz" => bzz_decode(data).ok(), _ => None });
        let text = budget.take(paginate::rejoin(&layer.map(|l| page_text(&l)).unwrap_or_default()));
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

/// L'image d'une page, par `ddjvu`, à la définition de celles des PDF.
pub fn render(path: &Path, number: u32) -> Result<Raster> {
    let (data, _) = guard::read_up_to(path, MAX_FILE)?;
    let missing = || FouineError::Ocr(format!("no image for page {number}"));
    let page = *parts(&data)?.0.get(number.checked_sub(1).ok_or_else(missing)? as usize).ok_or_else(missing)?;
    // INFO : largeur et hauteur en pixels (grand-boutiste), puis la définition (petit-boutiste).
    let info = chunks(page).find(|c| c.0 == b"INFO").map(|c| c.1).filter(|i| i.len() >= 8).ok_or_else(|| bad("page without INFO"))?;
    let (w, h, dpi) = (f64::from(u16::from_be_bytes([info[0], info[1]])), f64::from(u16::from_be_bytes([info[2], info[3]])), f64::from(u16::from_le_bytes([info[6], info[7]])));
    let dpi = if (25.0..=6000.0).contains(&dpi) { dpi } else { 300.0 };
    // `-scale` est la définition voulue en points par pouce.
    let scale = DPI.min(dpi * (MAX_PIXELS / (w * h).max(1.0)).sqrt()).clamp(1.0, 999.0) as u32;
    let file = if path.is_absolute() { path.to_path_buf() } else { Path::new(".").join(path) };
    let args = ["-format=ppm".to_string(), format!("-page={number}"), format!("-scale={scale}")];
    let args = args.iter().map(std::ffi::OsStr::new).chain([file.as_os_str(), std::ffi::OsStr::new("-")]);
    let ppm = tool::run(DRAW, &tool::name(path), args, 64 << 20)?;
    crate::render::decoded(&ppm)
}

fn u24(d: &[u8]) -> Option<(usize, &[u8])> { let (n, rest) = d.split_first_chunk::<3>()?; Some((usize::from(n[0]) << 16 | usize::from(n[1]) << 8 | usize::from(n[2]), rest)) }

/// Longueur, puis le texte ; les zones qui suivent ne disent que des positions.
fn page_text(layer: &[u8]) -> String {
    let Some((len, rest)) = u24(layer) else { return String::new() };
    // Colonnes, régions et paragraphes sont séparés par des caractères de commande.
    String::from_utf8_lossy(&rest[..len.min(rest.len())]).chars().filter_map(|c| match c { '\u{B}' | '\u{1D}' | '\u{1F}' | '\u{C}' => Some('\n'), '\n' | '\t' => Some(c), c if c.is_control() => None, c => Some(c) }).collect()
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
}
