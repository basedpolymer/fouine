//! DjVu : la couche texte et les signets. Rien n'est rendu ni décodé des images.
use crate::{ExtractOptions, MAX_PAGE, guard, paginate};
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

pub fn read(path: &Path, _ext: &str, o: &ExtractOptions) -> Result<Extraction> {
    let (data, _) = guard::read_up_to(path, MAX_FILE)?;
    let body = data.strip_prefix(b"AT&T").unwrap_or(&data);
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
    if pages.len() > MAX_PAGE as usize { return Err(FouineError::Extraction(format!("document too long: {} pages, limit {MAX_PAGE}", pages.len()))); }
    let mut out = Extraction { page_count: pages.len() as u32, meta: DocMeta::default(), ..Default::default() };
    let mut budget = paginate::Budget::new(&o.limits);
    for (i, page) in pages.iter().enumerate() {
        let layer = chunks(page).find_map(|(id, data)| match id { b"TXTa" => Some(data.to_vec()), b"TXTz" => bzz_decode(data).ok(), _ => None });
        let text = budget.take(paginate::rejoin(&layer.map(|l| page_text(&l)).unwrap_or_default()));
        if !text.trim().is_empty() { out.pages.push(PageText { page: i as u32 + 1, text, source: PageSource::Native }); }
        if budget.cut { paginate::add_note(&mut out.meta, &format!("text cut at page {} of {}", i + 1, pages.len())); break; }
    }
    // Le Swift en fait un échec, pas un refus : rien ne la fera lire.
    if out.pages.is_empty() { return Err(FouineError::Extraction(format!("djvu: no text layer ({})", path.file_name().unwrap_or_default().to_string_lossy()))); }
    if let Some(marks) = marks.and_then(|m| bzz_decode(m).ok()) { bookmarks(&marks, &names, &mut out); }
    Ok(out)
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
