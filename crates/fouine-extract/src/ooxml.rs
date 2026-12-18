//! docx, xlsx, pptx et les formats OpenDocument : des archives de XML.
use crate::{ExtractOptions, archive::{Archive, natural}, date, guard, ole::{self, Ole}, paginate::{Heading, Pager}, sheet::Formats, xml::{self, GO, Node, STOP}};
use fouine_core::{DocMeta, Extraction, FouineError, Result};
use std::{collections::HashMap, path::{Path, PathBuf}, sync::Mutex, time::SystemTime};

pub fn read(path: &Path, ext: &str, o: &ExtractOptions) -> Result<Extraction> {
    // Chiffré, un document récent est rangé dans un conteneur ancien.
    if guard::read_up_to(path, 8)?.0.starts_with(ole::SIGNATURE) {
        return Err(if Ole::open(path)?.stream("EncryptedPackage").is_some() { FouineError::Skipped("password-protected document".into()) } else { FouineError::Extraction("an older Office file under this name".into()) });
    }
    let mut a = Archive::open(path)?;
    // Le contenu décide, pas le nom ; l'extension ne sert qu'à dire ce qui manque.
    let body = ["word/document.xml", "xl/workbook.xml", "ppt/presentation.xml", "content.xml"].into_iter().find(|b| a.has(b));
    let mut out = match (body, ext) {
        (Some("word/document.xml"), _) => word(&mut a, o)?,
        (Some("xl/workbook.xml"), _) | (None, "xlsx") => workbook(&mut a, o)?,
        (Some("ppt/presentation.xml"), _) | (None, "pptx") => slides(&mut a, o)?,
        (Some(_), _) => open_document(&mut a, o)?,
        (None, "docx") => return Err(FouineError::Extraction("container without word/document.xml".into())),
        (None, "doc") => return Err(crate::word::unrecognised(path)),
        (None, _) => return Err(FouineError::Extraction("container without content.xml".into())),
    };
    properties(&mut a, &mut out.meta);
    // Les images embarquées (figures scannées, schémas) : des pages à reconnaître, APRÈS le texte.
    let images = pictures(&a).len() as u32;
    out.ocr_candidates.extend(out.page_count + 1..=out.page_count + images);
    out.page_count += images;
    Ok(out)
}

pub(crate) fn pictures(a: &Archive) -> Vec<String> { a.images(&["word/media/", "ppt/media/", "xl/media/"]) }

/// L'image que la lecture a numérotée `page`. Le nombre de pages de texte ne se devine pas : on
/// relit, une fois par document.
pub fn image_of_page(path: &Path, ext: &str, page: u32, o: &ExtractOptions) -> Result<Option<(Archive, String)>> {
    static LAST: Mutex<Option<(PathBuf, Option<SystemTime>, u32)>> = Mutex::new(None);
    let a = Archive::open(path)?;
    let names = pictures(&a);
    let changed = std::fs::metadata(path).and_then(|m| m.modified()).ok();
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    let text_pages = match &*last {
        Some((p, t, n)) if p == path && *t == changed => *n,
        _ => read(path, ext, o)?.page_count - names.len() as u32,
    };
    *last = Some((path.into(), changed, text_pages));
    Ok(page.checked_sub(text_pages + 1).and_then(|n| names.into_iter().nth(n as usize)).map(|name| (a, name)))
}

fn properties(a: &mut Archive, meta: &mut DocMeta) {
    let (data, authors, dates): (_, &[&str], &[&str]) = match a.optional("docProps/core.xml") {
        Some(d) => (d, &["creator"], &["created"]),
        None => match a.optional("meta.xml") { Some(d) => (d, &["initial-creator", "creator"], &["creation-date", "date"]), None => return },
    };
    let first = |names: &[&str]| names.iter().find_map(|n| xml::first(&data, n));
    meta.title = meta.title.take().or_else(|| first(&["title"]));
    meta.author = first(authors);
    meta.doc_date = dates.iter().find_map(|n| date::parse(&xml::first(&data, n)?));
}

/// Ce qu'on tire d'un XML : le texte, et une erreur seulement s'il n'y en a pas.
fn checked(name: &str, text: &str, read: std::result::Result<(), String>) -> Result<()> {
    match read { Err(e) if text.trim().is_empty() => Err(FouineError::Extraction(format!("unreadable XML ({name}): {e}"))), _ => Ok(()) }
}

fn word(a: &mut Archive, o: &ExtractOptions) -> Result<Extraction> {
    let levels = a.optional("word/styles.xml").map(|d| style_levels(&d)).unwrap_or_default();
    let mut pager = Pager::new(&o.limits, DocMeta::default());
    let (mut text, headings) = word_text(a, "word/document.xml", &levels, pager.left())?;
    for notes in ["word/footnotes.xml", "word/endnotes.xml"] {
        if !a.has(notes) { continue; }
        let Ok((notes, _)) = word_text(a, notes, &levels, pager.left()) else { continue };
        if notes.trim().is_empty() { continue; }
        while !text.is_empty() && !text.ends_with("\n\n") { text.push('\n'); }
        text.push_str(notes.trim());
    }
    pager.headed(text, &headings, false);
    Ok(pager.finish())
}

/// Niveau de plan par style de paragraphe, héritage compris.
fn style_levels(data: &[u8]) -> HashMap<String, u8> {
    let (mut own, mut based): (HashMap<String, u8>, HashMap<String, String>) = Default::default();
    let mut id = String::new();
    let _ = xml::walk(data, |n| {
        if let Node::Start(name, e) = n {
            let val = || xml::attr(e, "val");
            match name {
                "style" => id = xml::attr(e, "styleId").unwrap_or_default(),
                "basedOn" => { based.insert(id.clone(), val().unwrap_or_default()); }
                "outlineLvl" => if let Some(n) = xml::number(e, "val").filter(|n| *n < 9) { own.insert(id.clone(), n as u8 + 1); },
                "name" => if let Some(n) = val().and_then(|v| v.to_lowercase().strip_prefix("heading ")?.parse().ok()) { own.entry(id.clone()).or_insert(n); },
                _ => {}
            }
        }
        GO
    });
    let find = |start: &str| {
        let mut at = start;
        for _ in 0..12 { if let Some(l) = own.get(at) { return Some(*l); } at = based.get(at)?; }
        None
    };
    own.keys().chain(based.keys()).filter_map(|id| Some((id.clone(), find(id)?))).collect()
}

fn word_text(a: &mut Archive, entry: &str, levels: &HashMap<String, u8>, max: usize) -> Result<(String, Vec<Heading>)> {
    let data = a.read(entry)?;
    let (mut text, mut headings) = (String::new(), Vec::new());
    // Un paragraphe peut en contenir d'autres (zone de texte) : une pile (début, niveau).
    let mut paragraphs: Vec<(usize, Option<u8>)> = vec![];
    let (mut inside, mut properties, mut fallback) = (0usize, 0usize, 0usize);
    let read = xml::walk(&data, |n| {
        match n {
            // La même zone de texte y est écrite une seconde fois, pour les vieux Word.
            Node::Start("Fallback", _) => fallback += 1,
            Node::End("Fallback") => fallback = fallback.saturating_sub(1),
            _ if fallback > 0 => {}
            Node::Start("p", _) => paragraphs.push((text.len(), None)),
            Node::End("p") => {
                if let Some((start, Some(level))) = paragraphs.pop() { headings.push(Heading { offset: start, level, title: text[start..].into() }); }
                text.push('\n');
            }
            Node::Start("pPr", _) => properties += 1,
            Node::End("pPr") => properties = properties.saturating_sub(1),
            Node::Start("pStyle", e) => if let Some(p) = paragraphs.last_mut() { p.1 = xml::attr(e, "val").and_then(|v| levels.get(&v).copied()); },
            Node::Start("outlineLvl", e) => if let Some(p) = paragraphs.last_mut() { p.1 = xml::number(e, "val").filter(|n| *n < 9).map(|n| n as u8 + 1); },
            // Un `tab` de mise en forme est un taquet, pas un caractère.
            Node::Start("tab", _) if properties == 0 => text.push('\t'),
            Node::Start("br" | "cr", _) if properties == 0 => text.push('\n'),
            Node::Start("noBreakHyphen", _) => text.push('-'),
            Node::Start("t", _) => inside += 1,
            Node::End("t") => inside = inside.saturating_sub(1),
            Node::Text(t) if inside > 0 => text.push_str(t),
            _ => {}
        }
        if text.len() > max { STOP } else { GO }
    });
    checked(entry, &text, read)?;
    headings.sort_by_key(|h| h.offset);
    Ok((text, headings))
}

fn open_document(a: &mut Archive, o: &ExtractOptions) -> Result<Extraction> {
    let data = a.read("content.xml")?;
    let mut pager = Pager::new(&o.limits, DocMeta::default());
    let (mut text, mut headings, max) = (String::new(), Vec::new(), pager.left());
    let (mut heading, mut inside, mut deleted, mut depth) = (None, 0usize, 0usize, 0usize);
    let read = xml::walk(&data, |n| {
        match n { Node::Start(..) => depth += 1, Node::End(_) => depth = depth.saturating_sub(1), Node::Text(_) => {} }
        match n {
            Node::Start("tracked-changes", _) => deleted += 1,
            Node::End("tracked-changes") => deleted = deleted.saturating_sub(1),
            _ if deleted > 0 => {}
            Node::Start("h", e) => { inside += 1; heading = Some((text.len(), xml::number(e, "outline-level").unwrap_or(1).clamp(1, 16) as u8)); }
            Node::Start("p", _) => inside += 1,
            Node::End(name @ ("p" | "h")) => {
                inside = inside.saturating_sub(1);
                if name == "h" && let Some((offset, level)) = heading.take() { headings.push(Heading { offset, level, title: text[offset..].into() }); }
                text.push('\n');
            }
            // Une feuille de calcul s'appelle par son nom.
            Node::Start("table", e) if inside == 0 => if let Some(title) = xml::attr(e, "name") { headings.push(Heading { offset: text.len(), level: 1, title }); },
            Node::Start("tab", _) if inside > 0 => text.push('\t'),
            Node::Start("line-break", _) => text.push('\n'),
            // Les espaces qui se suivent s'écrivent à part.
            Node::Start("s", _) if inside > 0 => text.push(' '),
            Node::Text(t) if inside > 0 => text.push_str(t),
            // Les blancs entre deux paragraphes les séparent d'une ligne vide, comme dans le Swift.
            Node::Text(t) if depth > 0 && t.trim().is_empty() => text.push_str(t),
            _ => {}
        }
        if text.len() > max { STOP } else { GO }
    });
    checked("content.xml", &text, read)?;
    // Dans un texte, les tableaux ne sont pas des chapitres.
    if a.optional("mimetype").is_none_or(|m| !m.ends_with(b"spreadsheet")) { headings.retain(|h| text[h.offset..].starts_with(&h.title)); }
    pager.headed(text, &headings, false);
    Ok(pager.finish())
}

fn numbered(a: &Archive, under: &str) -> Vec<String> {
    let mut v: Vec<String> = a.names().iter().filter(|n| n.starts_with(under) && n.ends_with(".xml") && !n.contains("/_rels/")).cloned().collect();
    v.sort_by(|a, b| natural(a, b));
    v
}

/// Une diapositive, une page.
fn slides(a: &mut Archive, o: &ExtractOptions) -> Result<Extraction> {
    let mut pager = Pager::new(&o.limits, DocMeta::default());
    for entry in numbered(a, "ppt/slides/slide") {
        let data = a.read(&entry)?;
        let (mut text, mut title, max) = (String::new(), String::new(), pager.left());
        let (mut inside, mut in_title) = (0usize, false);
        let read = xml::walk(&data, |n| {
            match n {
                Node::Start("sp", _) => in_title = false,
                Node::Start("ph", e) => in_title = title.is_empty() && matches!(xml::attr(e, "type").as_deref(), Some("title" | "ctrTitle")),
                Node::End("sp") => in_title = false,
                Node::Start("br", _) => { text.push('\n'); if in_title { title.push(' '); } }
                Node::End("p") => { text.push('\n'); if in_title { title.push(' '); } }
                Node::Start("t", _) => inside += 1,
                Node::End("t") => inside = inside.saturating_sub(1),
                Node::Text(t) if inside > 0 => { text.push_str(t); if in_title { title.push_str(t); } }
                _ => {}
            }
            if text.len() > max { STOP } else { GO }
        });
        checked(&entry, &text, read)?;
        let heading = Heading { offset: 0, level: 1, title };
        pager.headed(text, std::slice::from_ref(&heading), true);
        if pager.full() { break; }
    }
    Ok(pager.finish())
}

/// Une feuille, une page ; une ligne par rangée, cellules séparées d'une tabulation.
fn workbook(a: &mut Archive, o: &ExtractOptions) -> Result<Extraction> {
    let mut pager = Pager::new(&o.limits, DocMeta::default());
    let shared = a.optional("xl/sharedStrings.xml").map(|d| shared_strings(&d, o.limits.max_text_bytes)).unwrap_or_default();
    let (mut names, mut date1904) = (HashMap::new(), false);
    if let Some(book) = a.optional("xl/workbook.xml") {
        let rels = a.optional("xl/_rels/workbook.xml.rels").map(|d| relations(&d)).unwrap_or_default();
        let _ = xml::walk(&book, |n| {
            match n {
                Node::Start("workbookPr", e) => date1904 = matches!(xml::attr(e, "date1904").as_deref(), Some("1" | "true")),
                Node::Start("sheet", e) => if let (Some(name), Some(target)) = (xml::attr(e, "name"), xml::attr(e, "id").and_then(|id| rels.get(&id))) {
                    names.insert(format!("xl/{}", target.trim_start_matches("/xl/")), name);
                },
                _ => {}
            }
            GO
        });
    }
    let formats = Formats::parse(a.optional("xl/styles.xml").as_deref(), date1904);
    for entry in numbered(a, "xl/worksheets/") {
        let data = a.read(&entry)?;
        let text = cells(&entry, &data, &shared, &formats, pager.left())?;
        let heading = Heading { offset: 0, level: 1, title: names.remove(&entry).unwrap_or_default() };
        pager.headed(text, std::slice::from_ref(&heading), true);
        if pager.full() { break; }
    }
    Ok(pager.finish())
}

fn relations(data: &[u8]) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let _ = xml::walk(data, |n| {
        if let Node::Start("Relationship", e) = n && let (Some(id), Some(target)) = (xml::attr(e, "Id"), xml::attr(e, "Target")) { out.insert(id, target); }
        GO
    });
    out
}

fn shared_strings(data: &[u8], max: usize) -> Vec<String> {
    let (mut out, mut current, mut inside, mut phonetic, mut total) = (Vec::new(), String::new(), false, false, 0);
    let _ = xml::walk(data, |n| {
        match n {
            Node::Start("rPh", _) => phonetic = true,
            Node::End("rPh") => phonetic = false,
            Node::Start("t", _) => inside = !phonetic,
            Node::End("t") => inside = false,
            Node::End("si") => { total += current.len(); out.push(std::mem::take(&mut current)); }
            Node::Text(t) if inside => current.push_str(t),
            _ => {}
        }
        if total > max { STOP } else { GO }
    });
    out
}

fn cells(entry: &str, data: &[u8], shared: &[String], formats: &Formats, max: usize) -> Result<String> {
    let (mut text, mut row, mut value) = (String::new(), Vec::<String>::new(), String::new());
    let (mut kind, mut style, mut inside) = (None, None, 0usize);
    let read = xml::walk(data, |n| {
        match n {
            Node::Start("row", _) => row.clear(),
            Node::Start("c", e) => { kind = xml::attr(e, "t"); style = xml::number(e, "s"); value.clear(); }
            Node::Start("v" | "t", _) => inside += 1,
            Node::End("v" | "t") => inside = inside.saturating_sub(1),
            Node::Text(t) if inside > 0 => value.push_str(t),
            Node::End("c") => {
                let raw = value.trim();
                let string = raw.parse::<usize>().ok().filter(|_| kind.as_deref() == Some("s")).and_then(|i| shared.get(i));
                if let Some(s) = string { row.push(s.clone()); }
                else if !raw.is_empty() {
                    let shown = if matches!(kind.as_deref(), None | Some("n")) { formats.shown(raw, style) } else { None };
                    row.push(shown.map_or_else(|| raw.to_string(), |s| format!("{s} {raw}")));
                }
            }
            Node::End("row") => {
                if !text.is_empty() { text.push('\n'); }
                for (i, cell) in row.iter().enumerate() { if i > 0 { text.push('\t'); } text.push_str(cell); }
            }
            _ => {}
        }
        if text.len() > max { STOP } else { GO }
    });
    checked(entry, &text, read)?;
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{extract, zipped};
    const W: &str = "xmlns:w='w' xmlns:mc='mc' xmlns:m='m'";

    #[test]
    fn docx_titres_notes_et_images() {
        let body = format!("<w:document {W}><w:p><w:pPr><w:pStyle w:val='Titre1'/><w:tabs><w:tab w:val='left'/></w:tabs></w:pPr><w:r><w:t>Chapitre un</w:t></w:r></w:p>\
            <w:p><w:r><w:t>a</w:t><w:tab/><w:t>b</w:t><w:br/><w:t>R&amp;D</w:t></w:r></w:p>\
            <mc:AlternateContent><mc:Choice><w:p><w:r><w:t>zone</w:t></w:r></w:p></mc:Choice><mc:Fallback><w:p><w:r><w:t>zone</w:t></w:r></w:p></mc:Fallback></mc:AlternateContent></w:document>");
        let styles = format!("<w:styles {W}><w:style w:styleId='Base'><w:name w:val='heading 1'/></w:style><w:style w:styleId='Titre1'><w:basedOn w:val='Base'/></w:style></w:styles>");
        let notes = format!("<w:footnotes {W}><w:p><w:r><w:t>note</w:t></w:r></w:p></w:footnotes>");
        let core = "<c xmlns:dc='d' xmlns:dcterms='t'><dc:title>Essai</dc:title><dc:creator>M.</dc:creator><dcterms:created>2024-03-05T10:00:00Z</dcterms:created></c>";
        let files = [("word/document.xml", body.as_str()), ("word/styles.xml", &styles), ("word/footnotes.xml", &notes), ("docProps/core.xml", core), ("word/media/image10.png", "x"), ("word/media/image2.emf", "x"), ("word/media/image1.jpeg", "x")];
        let out = extract("a.docx", &zipped(&files)).unwrap();
        assert_eq!(out.pages[0].text, "Chapitre un\na\tb\nR&D\nzone\n\nnote");
        assert_eq!((out.page_count, &out.ocr_candidates[..]), (3, &[2, 3][..]));
        assert_eq!((out.meta.title.as_deref(), out.meta.author.as_deref(), out.meta.doc_date), (Some("Essai"), Some("M."), Some(1_709_640_000.0)));
        assert_eq!((out.meta.chapters[0].title.as_str(), out.meta.chapters[0].level, out.meta.chapters.len()), ("Chapitre un", 1, 1));
        // Le même, mal nommé.
        assert_eq!(extract("a.doc", &zipped(&files)).unwrap().pages, out.pages);
    }
    #[test]
    fn classeur_a_deux_feuilles() {
        let sheet = "<worksheet><sheetData><row><c t='s'><v>0</v></c><c s='1'><v>46027</v></c><c t='inlineStr'><is><t>ici</t></is></c></row><row><c><f>A1</f><v>2.5</v></c></row></sheetData></worksheet>";
        let files = [("xl/workbook.xml", "<workbook xmlns:r='r'><sheets><sheet name='Budget' r:id='b'/><sheet name='Vide' r:id='a'/></sheets></workbook>"),
            ("xl/_rels/workbook.xml.rels", "<R><Relationship Id='a' Target='worksheets/sheet2.xml'/><Relationship Id='b' Target='/xl/worksheets/sheet1.xml'/></R>"),
            ("xl/sharedStrings.xml", "<sst><si><r><t>to</t></r><r><t>tal</t></r><rPh><t>non</t></rPh></si></sst>"),
            ("xl/styles.xml", "<s><cellXfs><xf numFmtId='0'/><xf numFmtId='14'/></cellXfs></s>"), ("xl/worksheets/sheet1.xml", sheet), ("xl/worksheets/sheet2.xml", "<worksheet/>")];
        let out = extract("a.xlsx", &zipped(&files)).unwrap();
        assert_eq!((out.page_count, out.pages.len(), out.pages[0].text.as_str()), (2, 1, "total\t05/01/2026 46027\tici\n2.5"));
        assert_eq!(out.meta.chapters.iter().map(|c| (c.page, c.title.as_str())).collect::<Vec<_>>(), [(1, "Budget"), (2, "Vide")]);
    }
    #[test]
    fn diapositives_dans_l_ordre_des_nombres() {
        let slide = |t: &str| format!("<p:sld xmlns:p='p' xmlns:a='a'><p:sp><p:nvPr><p:ph type='title'/></p:nvPr><a:p><a:r><a:t>{t}</a:t></a:r></a:p></p:sp><p:sp><a:p><a:r><a:t>corps</a:t></a:r></a:p></p:sp></p:sld>");
        let out = extract("a.pptx", &zipped(&[("ppt/presentation.xml", "<p/>"), ("ppt/slides/slide10.xml", &slide("dix")), ("ppt/slides/slide2.xml", &slide("deux")), ("ppt/slides/_rels/slide2.xml.rels", "<r/>")])).unwrap();
        assert_eq!(out.pages.iter().map(|p| p.text.as_str()).collect::<Vec<_>>(), ["deux\ncorps\n", "dix\ncorps\n"]);
        assert_eq!(out.meta.chapters[1].title, "dix");
    }
    #[test]
    fn opendocument() {
        let body = "<o:document-content xmlns:o='o' xmlns:text='t' xmlns:table='b'>\n <text:tracked-changes><text:p>supprimé</text:p></text:tracked-changes><text:h text:outline-level='2'>Titre</text:h>\n<table:table table:name='T1'><text:p>a<text:s/>b<text:tab/>c</text:p></table:table></o:document-content>";
        let meta = "<m xmlns:meta='m' xmlns:dc='d'><dc:creator>Deux</dc:creator><meta:initial-creator>Un</meta:initial-creator><meta:creation-date>2024-03-05T08:00:00</meta:creation-date></m>";
        let out = extract("a.odt", &zipped(&[("content.xml", body), ("meta.xml", meta)])).unwrap();
        assert_eq!(out.pages[0].text, "\n Titre\n\na b\tc\n");
        assert_eq!((out.meta.chapters.len(), out.meta.chapters[0].level, out.meta.author.as_deref(), out.meta.doc_date), (1, 2, Some("Un"), Some(1_709_640_000.0)));
    }
    #[test]
    fn chiffre() {
        let file = crate::ole::build::ole(&[("EncryptedPackage", vec![1; 600]), ("EncryptionInfo", vec![2; 60])]);
        assert_eq!(extract("a.docx", &file), Err(FouineError::Skipped("password-protected document".into())));
    }
    #[test]
    fn bombe_et_archives_abimees() {
        let bomb = zipped(&[("word/document.xml", &"A".repeat(200 << 20))]);
        assert!(bomb.len() < 1 << 20);
        assert!(matches!(extract("a.docx", &bomb), Err(FouineError::Extraction(m)) if m.contains("uncompressed entry too large")));
        assert!(matches!(extract("a.docx", &zipped(&[("x", "y")])), Err(FouineError::Extraction(_))));
        assert!(matches!(extract("a.docx", b"PK\x03\x04tronqu\xE9"), Err(FouineError::Extraction(_))));
        assert!(matches!(extract("a.docx", b""), Err(FouineError::Extraction(_))));
        let cut = format!("<w:document {W}><w:p><w:r><w:t>gardé</w:t></w:r></w:p><w:p><w:r>");
        assert_eq!(extract("a.docx", &zipped(&[("word/document.xml", &cut)])).unwrap().pages[0].text, "gardé\n");
    }
}
