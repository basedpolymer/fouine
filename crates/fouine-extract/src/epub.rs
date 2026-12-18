//! EPUB : les fichiers du `spine`, dans l'ordre, chacun redécoupé ; les chapitres viennent de sa navigation.
use crate::{ExtractOptions, archive::{Archive, extension, natural}, cite, date, decode, html, paginate::Pager, xml::{self, GO, Node}};
use fouine_core::{DocMeta, Extraction, FouineError, Result};
use std::{collections::{HashMap, HashSet}, path::Path};

#[derive(Default)]
struct Package { meta: DocMeta, files: Vec<String>, nav: Option<String>, ncx: Option<String> }
/// Une ligne de la table des matières : fichier, ancre, niveau, titre.
struct Entry { file: String, anchor: String, level: u8, title: String }

pub fn read(path: &Path, _ext: &str, o: &ExtractOptions) -> Result<Extraction> {
    let mut a = Archive::open(path)?;
    let package = package(&mut a);
    if package.files.is_empty() { return Err(FouineError::Extraction("epub with no readable document".into())); }
    let mut entries = package.nav.and_then(|n| Some(nav(&a.optional(&n)?, &n))).unwrap_or_default();
    if entries.is_empty() { entries = package.ncx.and_then(|n| Some(ncx(&a.optional(&n)?, &n))).unwrap_or_default(); }
    let mut wanted: HashMap<&str, HashSet<String>> = HashMap::new();
    for e in &entries { wanted.entry(&e.file).or_default().insert(e.anchor.clone()); }

    let mut pager = Pager::new(&o.limits, package.meta);
    let (mut places, mut headings) = (HashMap::new(), Vec::new());
    for file in &package.files {
        let Ok(data) = a.read(file) else { continue };
        let Some(source) = decode::decode(&data, html::charset(&data).as_deref()) else { continue };
        let marked = html::to_marked(&source, wanted.get(file.as_str()).unwrap_or(&HashSet::new()));
        let placed = pager.section(marked.text, false);
        headings.extend(marked.headings.into_iter().map(|h| (placed.page(h.offset), h.level, h.title)));
        places.entry(file.as_str()).or_insert((placed, marked.anchors));
        if pager.full() { break; }
    }
    if pager.out.page_count == 0 && a.has("META-INF/encryption.xml") { return Err(FouineError::Skipped("DRM-protected epub".into())); }
    if entries.is_empty() {
        for (page, level, title) in headings { pager.chapter(page, level, &title); }
    }
    for e in &entries {
        let Some((placed, anchors)) = places.get(e.file.as_str()) else { continue };
        let page = placed.page(anchors.get(&e.anchor).copied().unwrap_or(0)).min(pager.out.page_count);
        pager.chapter(page, e.level, &e.title);
    }
    Ok(pager.finish())
}

fn package(a: &mut Archive) -> Package {
    let mut root = None;
    if let Some(data) = a.optional("META-INF/container.xml") {
        let _ = xml::walk(&data, |n| { if let Node::Start("rootfile", e) = n && root.is_none() { root = xml::attr(e, "full-path"); } GO });
    }
    let root = root.filter(|r| a.has(r)).or_else(|| a.names().iter().find(|n| extension(n) == "opf").cloned());
    let mut p = Package::default();
    if let Some(opf) = root && let Some(data) = a.optional(&opf) { opf_into(&data, &opf, a, &mut p); }
    if p.files.is_empty() {
        p.files = a.names().iter().filter(|n| matches!(extension(n).as_str(), "xhtml" | "html" | "htm")).cloned().collect();
        p.files.sort_by(|a, b| natural(a, b));
    }
    p
}

fn opf_into(data: &[u8], opf: &str, a: &Archive, p: &mut Package) {
    let names: HashSet<&str> = a.names().iter().map(String::as_str).collect();
    let (mut manifest, mut spine) = (HashMap::new(), Vec::new());
    let (mut toc, mut field, mut text, mut version2) = (None, "", String::new(), None);
    let _ = xml::walk(data, |n| {
        match n {
            Node::Start("item", e) => if let (Some(id), Some(href)) = (xml::attr(e, "id"), xml::attr(e, "href")) {
                let file = resolve(opf, &href).0;
                if xml::attr(e, "properties").is_some_and(|p| p.split_whitespace().any(|p| p == "nav")) { p.nav = Some(file.clone()); }
                if xml::attr(e, "media-type").as_deref() == Some("application/x-dtbncx+xml") { version2 = Some(file.clone()); }
                manifest.insert(id, file);
            },
            Node::Start("spine", e) => toc = xml::attr(e, "toc"),
            Node::Start("itemref", e) => spine.extend(xml::attr(e, "idref")),
            Node::Start(name @ ("title" | "creator" | "date" | "identifier" | "language"), _) => {
                field = match name { "title" => "title", "creator" => "creator", "date" => "date", "language" => "language", _ => "identifier" };
                text.clear();
            }
            Node::Text(t) if !field.is_empty() => text.push_str(t),
            Node::End(_) if !field.is_empty() => {
                let value = text.trim();
                match field {
                    _ if value.is_empty() => {}
                    "title" => { p.meta.title.get_or_insert_with(|| value.into()); }
                    "creator" => { p.meta.author.get_or_insert_with(|| value.into()); }
                    // Celle que le livre annonce ; `docs.lang` reste celle qu'on détecte, comme le Swift.
                    "language" => { p.meta.lang.get_or_insert_with(|| value.into()); }
                    "date" => if p.meta.doc_date.is_none() { p.meta.doc_date = date::parse(value); },
                    _ => {
                        if p.meta.isbn.is_none() { p.meta.isbn = cite::isbn(value.rsplit(':').next().unwrap_or(value)); }
                        if p.meta.doi.is_none() { p.meta.doi = cite::doi(value); }
                    }
                }
                field = "";
            }
            _ => {}
        }
        GO
    });
    p.ncx = toc.and_then(|id| manifest.get(&id).cloned()).or(version2);
    p.files = spine.iter().filter_map(|id| manifest.get(id)).filter(|f| names.contains(f.as_str())).cloned().collect();
}

/// Une adresse relative, « ../ » et « %20 » compris : (fichier de l'archive, ancre).
fn resolve(base: &str, href: &str) -> (String, String) {
    let (path, anchor) = href.split_once('#').unwrap_or((href, ""));
    if path.is_empty() { return (base.into(), percent(anchor)); }
    let mut parts: Vec<&str> = base.split('/').collect();
    parts.pop();
    let path = percent(path);
    for part in path.split('/') { match part { "" | "." => {} ".." => { parts.pop(); } p => parts.push(p) } }
    (parts.join("/"), percent(anchor))
}

pub fn percent(s: &str) -> String {
    let (mut out, bytes, mut i) = (Vec::new(), s.as_bytes(), 0);
    while i < bytes.len() {
        let hex = (bytes[i] == b'%').then(|| std::str::from_utf8(bytes.get(i + 1..i + 3)?).ok().and_then(|h| u8::from_str_radix(h, 16).ok())).flatten();
        out.push(hex.unwrap_or(bytes[i]));
        i += if hex.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// EPUB 3 : `<nav epub:type="toc">`, des listes dans des listes.
fn nav(data: &[u8], file: &str) -> Vec<Entry> {
    let (mut out, mut inside, mut depth, mut open) = (Vec::<Entry>::new(), false, 0u8, false);
    let _ = xml::walk(data, |n| {
        match n {
            Node::Start("nav", e) => inside = out.is_empty() && xml::attr(e, "type").is_none_or(|t| t.contains("toc")),
            Node::End("nav") => inside = false,
            _ if !inside => {}
            Node::Start("ol", _) => depth = depth.saturating_add(1),
            Node::End("ol") => depth = depth.saturating_sub(1),
            Node::Start("a", e) => if let Some(href) = xml::attr(e, "href") {
                let (file, anchor) = resolve(file, &href);
                out.push(Entry { file, anchor, level: depth.max(1), title: String::new() });
                open = true;
            },
            Node::End("a") => open = false,
            Node::Text(t) if open => if let Some(e) = out.last_mut() { e.title.push_str(t); },
            _ => {}
        }
        GO
    });
    out
}

/// EPUB 2 : des `navPoint` emboîtés.
fn ncx(data: &[u8], file: &str) -> Vec<Entry> {
    let (mut out, mut depth, mut label) = (Vec::<Entry>::new(), 0u8, None::<String>);
    let mut title = String::new();
    let _ = xml::walk(data, |n| {
        match n {
            Node::Start("navPoint", _) => { depth = depth.saturating_add(1); title.clear(); }
            Node::End("navPoint") => depth = depth.saturating_sub(1),
            Node::Start("text", _) if depth > 0 => label = Some(String::new()),
            Node::Text(t) => if let Some(l) = &mut label { l.push_str(t); },
            Node::End("text") => if let Some(l) = label.take() { title = l; },
            Node::Start("content", e) if depth > 0 => if let Some(src) = xml::attr(e, "src") {
                let (file, anchor) = resolve(file, &src);
                out.push(Entry { file, anchor, level: depth, title: std::mem::take(&mut title) });
            },
            _ => {}
        }
        GO
    });
    out
}

#[cfg(test)]
mod tests {
    use crate::tests::{extract, zipped};
    const CONTAINER: &str = "<container><rootfiles><rootfile full-path='OPS/livre.opf'/></rootfiles></container>";
    fn opf(items: &str, spine: &str) -> String {
        format!("<package xmlns:dc='d' xmlns:opf='o'><metadata><dc:title>Le Livre</dc:title><dc:creator>A. B.</dc:creator><dc:identifier>urn:isbn:978-0-306-40615-7</dc:identifier><dc:date opf:event='p'>2024-03-05</dc:date><dc:date>1999</dc:date></metadata>\
            <manifest><item id='c1' href='Text/un%20.xhtml'/><item id='c2' href='Text/deux.xhtml'/>{items}</manifest>{spine}</package>")
    }
    #[test]
    fn navigation_des_deux_versions() {
        let long = format!("<html><head><title>x</title></head><body><h1 id='t'>Un</h1><p>{}</p><h2 id='s'>Suite</h2><p>fin</p></body></html>", "mot ".repeat(1500));
        let nav = "<html xmlns:epub='e'><body><nav epub:type='toc'><ol><li><a href='Text/un%20.xhtml'>Un</a><ol><li><a href='Text/un%20.xhtml#s'>La <b>suite</b></a></li></ol></li><li><a href='Text/deux.xhtml#absente'>Deux</a></li></ol></nav><nav epub:type='page-list'><ol><li><a href='x'>1</a></li></ol></nav></body></html>";
        let ncx = "<ncx><docTitle><text>non</text></docTitle><navMap><navPoint><navLabel><text>Un</text></navLabel><content src='Text/un%20.xhtml#t'/><navPoint><navLabel><text>La suite</text></navLabel><content src='./Text/un%20.xhtml#s'/></navPoint></navPoint><navPoint><navLabel><text>Deux</text></navLabel><content src='../OPS/Text/deux.xhtml'/></navPoint></navMap></ncx>";
        let v3 = opf("<item id='n' href='nav.xhtml' properties='nav'/>", "<spine><itemref idref='c1'/><itemref idref='c2'/></spine>");
        let v2 = opf("<item id='n' href='toc.ncx'/>", "<spine toc='n'><itemref idref='c1'/><itemref idref='c2'/></spine>");
        for (opf, name, toc) in [(v3, "OPS/nav.xhtml", nav), (v2, "OPS/toc.ncx", ncx)] {
            let out = extract("a.epub", &zipped(&[("META-INF/container.xml", CONTAINER), ("OPS/livre.opf", &opf), (name, toc), ("OPS/Text/deux.xhtml", "<p>le second</p>"), ("OPS/Text/un .xhtml", &long)])).unwrap();
            assert_eq!((out.page_count, out.pages[3].text.as_str()), (4, "le second"));
            assert_eq!(out.meta.chapters.iter().map(|c| (c.page, c.level, c.title.as_str())).collect::<Vec<_>>(), [(1, 1, "Un"), (3, 2, "La suite"), (4, 1, "Deux")]);
            assert_eq!((out.meta.title.as_deref(), out.meta.isbn.as_deref(), out.meta.doc_date), (Some("Le Livre"), Some("9780306406157"), Some(1_709_640_000.0)));
        }
    }
    #[test]
    fn sans_navigation_ni_opf() {
        let out = extract("a.epub", &zipped(&[("c10.html", "<h1>Dix</h1>"), ("c2.html", "<h1>Deux</h1>")])).unwrap();
        assert_eq!(out.meta.chapters.iter().map(|c| (c.page, c.title.as_str())).collect::<Vec<_>>(), [(1, "Deux"), (2, "Dix")]);
        assert!(extract("a.epub", &zipped(&[("mimetype", "x")])).is_err());
        let locked = zipped(&[("META-INF/encryption.xml", "<e/>"), ("c1.html", "\0\u{1}\u{2}\0")]);
        assert_eq!(extract("a.epub", &locked), Err(fouine_core::FouineError::Skipped("DRM-protected epub".into())));
    }
}
