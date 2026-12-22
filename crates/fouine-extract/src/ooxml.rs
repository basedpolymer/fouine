//! docx, xlsx, pptx et les formats OpenDocument : des archives de XML.
use crate::{ExtractOptions, archive::{Archive, natural}, date, guard, ole::{self, Ole}, paginate::{Heading, Pager}, sheet::{self, Formats, Grid}, symbols::{self, Font}, xml::{self, GO, Node, STOP}};
use fouine_core::{DocMeta, Extraction, FouineError, Result};
use std::{collections::HashMap, path::{Path, PathBuf}, sync::Mutex, time::SystemTime};
use unicode_normalization::UnicodeNormalization;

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
        (Some(_), _) if a.optional("mimetype").map_or(ext == "ods", |m| m.starts_with(b"application/vnd.oasis.opendocument.spreadsheet")) => open_sheets(&mut a, o)?,
        (Some(_), _) => open_document(&mut a, o)?,
        (None, "docx") => return Err(FouineError::Extraction("container without word/document.xml".into())),
        (None, "doc") => return Err(crate::word::unrecognised(path)),
        (None, _) => return Err(FouineError::Extraction("container without content.xml".into())),
    };
    properties(&mut a, &mut out.meta);
    // OpenDocument nomme la police dans un style, loin du texte : au mieux.
    for text in out.pages.iter_mut().map(|p| &mut p.text).chain(out.meta.chapters.iter_mut().map(|c| &mut c.title)) { *text = symbols::readable(std::mem::take(text)); }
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
    let (mut inside, mut properties, mut fallback, mut alts) = (0usize, 0usize, 0usize, Vec::<String>::new());
    // La police des lettres de la séquence, et celle de ses signes en zone privée.
    let (mut letters, mut signs) = (None, None);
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
                // La description d'une image suit le paragraphe qui la porte.
                for alt in alts.drain(..) { text.push_str(&alt); text.push('\n'); }
            }
            Node::Start("docPr", e) => alts.extend(xml::attr(e, "descr").and_then(|d| alt_text(&d))),
            Node::Start("pPr", _) => properties += 1,
            Node::End("pPr") => properties = properties.saturating_sub(1),
            Node::Start("pStyle", e) => if let Some(p) = paragraphs.last_mut() { p.1 = xml::attr(e, "val").and_then(|v| levels.get(&v).copied()); },
            Node::Start("outlineLvl", e) => if let Some(p) = paragraphs.last_mut() { p.1 = xml::number(e, "val").filter(|n| *n < 9).map(|n| n as u8 + 1); },
            // Un `tab` de mise en forme est un taquet, pas un caractère.
            Node::Start("tab", _) if properties == 0 => text.push('\t'),
            Node::Start("br" | "cr", _) if properties == 0 => text.push('\n'),
            Node::Start("noBreakHyphen", _) => text.push('-'),
            Node::Start("r", _) => (letters, signs) = (None, None),
            Node::Start("rFonts", e) => {
                let font = |name| xml::attr(e, name).and_then(|f| Font::named(&f));
                (letters, signs) = (font("ascii"), font("hAnsi").or_else(|| font("ascii")));
            }
            Node::Start("sym", e) => if let (Some(font), Some(code)) = (xml::attr(e, "font"), xml::attr(e, "char").and_then(|c| u32::from_str_radix(&c, 16).ok())) { text.extend(symbols::glyph(&font, code)); },
            Node::Start("t", _) => inside += 1,
            Node::End("t") => inside = inside.saturating_sub(1),
            Node::Text(t) if inside > 0 => symbols::push(&mut text, t, letters, signs),
            _ => {}
        }
        if text.len() > max { STOP } else { GO }
    });
    checked(entry, &text, read)?;
    for alt in alts { text.push_str(&alt); text.push('\n'); }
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
    pager.headed(text, &headings, false);
    Ok(pager.finish())
}

fn numbered(a: &Archive, under: &str) -> Vec<String> {
    let mut v: Vec<String> = a.names().iter().filter(|n| n.starts_with(under) && n.ends_with(".xml") && !n.contains("/_rels/")).cloned().collect();
    v.sort_by(|a, b| natural(a, b));
    v
}

/// Une diapositive, une page : son texte, les descriptions de ses images, puis les notes de
/// l'orateur, comme le ppt ancien.
fn slides(a: &mut Archive, o: &ExtractOptions) -> Result<Extraction> {
    let mut pager = Pager::new(&o.limits, DocMeta::default());
    for entry in slide_parts(a) {
        let data = a.read(&entry)?;
        let (mut text, mut title, mut alts, max) = (String::new(), String::new(), Vec::<String>::new(), pager.left());
        let (mut inside, mut in_title) = (0usize, false);
        let mut fonts = Fonts::default();
        let read = xml::walk(&data, |n| {
            fonts.see(&n);
            match n {
                Node::Start("sp", _) => in_title = false,
                Node::Start("ph", e) => in_title = title.is_empty() && matches!(xml::attr(e, "type").as_deref(), Some("title" | "ctrTitle")),
                Node::Start("cNvPr", e) => alts.extend(xml::attr(e, "descr").and_then(|d| alt_text(&d))),
                Node::End("sp") => in_title = false,
                Node::Start("br", _) => { text.push('\n'); if in_title { title.push(' '); } }
                Node::End("p") => { text.push('\n'); if in_title { title.push(' '); } }
                Node::Start("t", _) => inside += 1,
                Node::End("t") => inside = inside.saturating_sub(1),
                Node::Text(t) if inside > 0 => { fonts.push(&mut text, t); if in_title { fonts.push(&mut title, t); } }
                _ => {}
            }
            if text.len() > max { STOP } else { GO }
        });
        checked(&entry, &text, read)?;
        // Une légende recopiée dans la description n'est pas lue deux fois.
        for alt in alts { if !text.contains(&alt) { text.push_str(&alt); text.push('\n'); } }
        let notes = speaker_notes(a, &entry, max.saturating_sub(text.len()));
        if !notes.trim().is_empty() { text.push('\n'); text.push_str(notes.trim_end()); text.push('\n'); }
        pager.slide(text, &title);
        if pager.full() { break; }
    }
    Ok(pager.finish())
}

/// Les diapositives dans l'ordre de la présentation (celui des numéros de fichier peut en
/// différer quand un autre outil que PowerPoint l'a écrite) ; à défaut de liste, par numéros.
fn slide_parts(a: &mut Archive) -> Vec<String> {
    let targets: HashMap<String, String> = links(a, "ppt/presentation.xml").into_iter().map(|(id, _, part)| (id, part)).collect();
    let mut order = vec![];
    if let Some(data) = a.optional("ppt/presentation.xml") {
        let _ = xml::walk(&data, |n| {
            // `sldId` porte deux `id` : le sien, et `r:id` qui mène au fichier.
            if let Node::Start("sldId", e) = n && let Some(part) = rel_id(e).and_then(|id| targets.get(&id)) { order.push(part.clone()); }
            GO
        });
    }
    order.retain(|p| a.has(p));
    if order.is_empty() { numbered(a, "ppt/slides/slide") } else { order }
}

/// Les notes de l'orateur : le corps de la page de notes, sans la vignette de la diapositive,
/// son numéro, l'en-tête, le pied ni la date.
fn speaker_notes(a: &mut Archive, slide: &str, max: usize) -> String {
    let Some(part) = links(a, slide).into_iter().find(|(_, kind, _)| kind.ends_with("/notesSlide")).map(|(_, _, part)| part) else { return String::new() };
    let Some(data) = a.optional(&part) else { return String::new() };
    let (mut text, mut inside, mut aside, mut fonts) = (String::new(), 0usize, false, Fonts::default());
    let _ = xml::walk(&data, |n| {
        fonts.see(&n);
        match n {
            Node::Start("sp", _) => aside = false,
            Node::Start("ph", e) => aside = matches!(xml::attr(e, "type").as_deref(), Some("sldImg" | "sldNum" | "hdr" | "ftr" | "dt")),
            _ if aside => {}
            Node::Start("br", _) | Node::End("p") => text.push('\n'),
            Node::Start("t", _) => inside += 1,
            Node::End("t") => inside = inside.saturating_sub(1),
            Node::Text(t) if inside > 0 => fonts.push(&mut text, t),
            _ => {}
        }
        if text.len() > max { STOP } else { GO }
    });
    text
}

/// Les polices de signes d'une séquence de diapositive : `latin` dessine tout le texte, `sym`
/// seulement les signes en zone privée.
#[derive(Default)]
struct Fonts { letters: Option<Font>, signs: Option<Font> }
impl Fonts {
    fn see(&mut self, n: &Node) {
        let font = |e| xml::attr(e, "typeface").and_then(|f| Font::named(&f));
        match n {
            Node::Start("r" | "p" | "fld", _) => *self = Self::default(),
            Node::Start("latin", e) => self.letters = font(e),
            Node::Start("sym", e) => self.signs = font(e),
            _ => {}
        }
    }
    fn push(&self, out: &mut String, text: &str) { symbols::push(out, text, self.letters, self.signs); }
}

/// Les relations d'une partie de l'archive : (identifiant, type, partie visée), sans les liens
/// vers l'extérieur.
fn links(a: &mut Archive, part: &str) -> Vec<(String, String, String)> {
    let (dir, file) = part.rsplit_once('/').unwrap_or(("", part));
    let Some(data) = a.optional(&format!("{dir}/_rels/{file}.rels")) else { return vec![] };
    let mut out = vec![];
    let _ = xml::walk(&data, |n| {
        if let Node::Start("Relationship", e) = n && xml::attr(e, "TargetMode").as_deref() != Some("External")
            && let (Some(id), Some(target)) = (xml::attr(e, "Id"), xml::attr(e, "Target")) {
            out.push((id, xml::attr(e, "Type").unwrap_or_default(), resolve(part, &target)));
        }
        GO
    });
    out
}

/// Le chemin dans l'archive d'une cible écrite depuis `from` : `../notesSlides/notesSlide1.xml`
/// depuis `ppt/slides/slide1.xml` mène à `ppt/notesSlides/notesSlide1.xml`.
fn resolve(from: &str, target: &str) -> String {
    if let Some(absolute) = target.strip_prefix('/') { return absolute.into(); }
    let mut parts: Vec<&str> = from.split('/').collect();
    parts.pop();
    for step in target.split('/') {
        match step { ".." => { parts.pop(); } "." | "" => {} step => parts.push(step) }
    }
    parts.join("/")
}

/// L'attribut `r:id` (préfixé), pas l'`id` du même élément.
fn rel_id(e: &quick_xml::events::BytesStart) -> Option<String> {
    e.attributes().with_checks(false).flatten().find(|a| a.key.as_ref().ends_with(":id")).map(|a| crate::html::unescape(&a.value))
}

/// La description qu'un auteur a écrite pour une image, à lire avec le texte. Pas celle qu'Office
/// invente (« Une image contenant texte… », « …Description générée automatiquement », « AI-generated
/// content may be incorrect »), ni un chemin, une adresse ou un nom de fichier, que des outils y
/// recopient, ni ce qu'une copie depuis le web y laisse. Un mot seul fait de lettres (un sigle) reste.
fn alt_text(descr: &str) -> Option<String> {
    const MADE: [&str; 11] = ["description générée", "description generated", "description automatically generated", "ai-generated content",
        "généré par l'ia", "générée par l'ia", "descripción generada", "automatisch generierte beschreibung", "descrizione generata",
        "afficher l'image d'origine", "view original image"];
    const PICTURES: [&str; 13] = [".png", ".jpg", ".jpeg", ".gif", ".bmp", ".tif", ".tiff", ".emf", ".wmf", ".svg", ".webp", ".heic", ".pdf"];
    const OPENINGS: [&str; 7] = ["une image contenant", "une image qui contient", "a picture containing", "an image containing",
        "imagen que contiene", "ein bild, das", "immagine che contiene"];
    const NAMES: [&str; 18] = ["picture", "image", "imagen", "img", "photo", "figure", "graphique", "grafik", "bild", "logo", "icon", "icône",
        "decorative", "élément décoratif", "diapositive", "slide", "titre", "title"];
    const SHOTS: [&str; 4] = ["capture d'écran", "screenshot", "screen shot", "bildschirmfoto"];
    // Un nom venu d'un Mac est décomposé (« e » puis l'accent).
    let text = descr.nfc().collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ");
    let low = text.to_lowercase().replace('’', "'");
    let address = ["http:", "https:", "file:", "data:", "www."].iter().any(|s| low.starts_with(s)) || text.starts_with(['/', '\\', '~'])
        || matches!(text.as_bytes().get(1..3), Some(b":\\" | b":/"));
    let file_name = (!text.contains(' ') && text.contains(|c: char| c.is_ascii_digit() || matches!(c, '_' | '-' | '.' | '/' | '\\')))
        || (SHOTS.iter().any(|s| low.starts_with(s)) && text.contains(|c: char| c.is_ascii_digit())) || PICTURES.iter().any(|e| low.ends_with(e))
        // « t7 (1) » : pas un mot de trois lettres.
        || !text.split(|c: char| !c.is_alphabetic()).any(|w| w.chars().count() >= 3);
    let generic = NAMES.contains(&low.trim_end_matches(|c: char| c.is_ascii_digit() || c == ' '));
    let made = MADE.iter().any(|m| low.contains(m)) || OPENINGS.iter().any(|o| low.starts_with(o));
    (!text.is_empty() && !address && !file_name && !generic && !made).then_some(text)
}

/// Les feuilles d'un classeur, chacune sur ses pages.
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
        pager.sheet(text, &names.remove(&entry).unwrap_or_default());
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
    let (mut grid, mut value) = (Grid::default(), String::new());
    let (mut kind, mut style, mut inside) = (None, None, 0usize);
    // Où l'on est ; un producteur qui ne le dit pas compte sur l'ordre.
    let (mut row, mut column) = (0, 0);
    let read = xml::walk(data, |n| {
        match n {
            Node::Start("row", e) => { row = xml::number(e, "r").map_or(row, |r| r.saturating_sub(1)); column = 0; }
            Node::End("row") => row += 1,
            Node::Start("c", e) => {
                (kind, style) = (None, None);
                for a in e.attributes().with_checks(false).flatten() {
                    match a.key.as_ref() {
                        "t" => kind = Some(a.value.to_string()),
                        "s" => style = a.value.parse().ok(),
                        "r" => if let Some((c, r)) = sheet::position(&a.value) { (row, column) = (r, c); },
                        _ => {}
                    }
                }
                value.clear();
            }
            Node::Start("v" | "t", _) => inside += 1,
            Node::End("v" | "t") => inside = inside.saturating_sub(1),
            Node::Text(t) if inside > 0 => value.push_str(t),
            Node::End("c") => {
                let raw = value.trim();
                match kind.as_deref() {
                    _ if raw.is_empty() => {}
                    None | Some("n") => formats.push(grid.at(row, column), raw, style),
                    Some("b") => grid.at(row, column).push_str(if raw == "0" { "FAUX" } else { "VRAI" }),
                    Some("s") => if let Some(s) = raw.parse::<usize>().ok().and_then(|i| shared.get(i)).filter(|s| !s.trim().is_empty()) { sheet::push_text(grid.at(row, column), s); },
                    Some(_) => sheet::push_text(grid.at(row, column), raw),
                }
                column += 1;
            }
            _ => {}
        }
        if grid.text.len() > max { STOP } else { GO }
    });
    checked(entry, &grid.text, read)?;
    Ok(grid.text)
}

/// Une feuille ods : le texte de chaque cellule est déjà celui qu'elle montre.
fn open_sheets(a: &mut Archive, o: &ExtractOptions) -> Result<Extraction> {
    let data = a.read("content.xml")?;
    let mut pager = Pager::new(&o.limits, DocMeta::default());
    let (mut grid, mut title, mut cell, mut value, mut aside) = (Grid::default(), String::new(), String::new(), None::<String>, String::new());
    let (mut row, mut column, mut rows, mut columns) = (0usize, 0usize, 1usize, 1usize);
    let (mut inside, mut in_cell, mut paragraphs, mut tables) = (0usize, false, 0usize, 0usize);
    let mut max = pager.left();
    let read = xml::walk(&data, |n| {
        match n {
            Node::Start("table", e) => { tables += 1; if tables == 1 { title = xml::attr(e, "name").unwrap_or_default(); (row, grid) = (0, Grid::default()); aside.clear(); } }
            Node::End("table") => {
                tables = tables.saturating_sub(1);
                if tables == 0 {
                    // Une forme posée sur la feuille n'a pas de cellule : son texte suit.
                    for line in aside.lines() { sheet::push_text(grid.at(row, 0), line); row += 1; }
                    max = max.saturating_sub(grid.text.len());
                    pager.sheet(std::mem::take(&mut grid.text), &title);
                }
            }
            Node::Start("table-row", e) => { (column, rows) = (0, xml::number(e, "number-rows-repeated").unwrap_or(1)); }
            Node::End("table-row") => row += rows,
            Node::Start("table-cell" | "covered-table-cell", e) => {
                (in_cell, paragraphs, columns) = (true, 0, xml::number(e, "number-columns-repeated").unwrap_or(1));
                cell.clear();
                value = xml::attr(e, "value-type").and_then(|t| xml::attr(e, match t.as_str() { "date" => "date-value", "float" | "percentage" | "currency" => "value", _ => return None }));
            }
            Node::End("table-cell" | "covered-table-cell") => {
                in_cell = false;
                if !cell.trim().is_empty() {
                    // Une valeur recopiée sur des colonnes ; au-delà, c'est du remplissage.
                    for i in 0..columns.min(50) { sheet::push_shown(grid.at(row, column + i), &cell, value.as_deref()); }
                }
                column += columns;
            }
            Node::Start("p", _) => { inside += 1; if in_cell { if paragraphs > 0 { cell.push('\n'); } paragraphs += 1; } }
            Node::End("p") => { inside = inside.saturating_sub(1); if !in_cell { aside.push('\n'); } }
            Node::Start("tab" | "s", _) if inside > 0 => if in_cell { cell.push(' ') } else { aside.push(' ') },
            Node::Start("line-break", _) if inside > 0 => if in_cell { cell.push('\n') } else { aside.push('\n') },
            Node::Text(t) if inside > 0 => if in_cell { cell.push_str(t) } else { aside.push_str(t) },
            _ => {}
        }
        if grid.text.len() > max { STOP } else { GO }
    });
    // Un fichier coupé, ou plus long que le plafond : ce qui est lu reste.
    if !grid.text.is_empty() { pager.sheet(grid.text, &title); }
    if pager.out.pages.is_empty() { checked("content.xml", "", read)?; }
    Ok(pager.finish())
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
    fn signes_des_polices_symbol_et_wingdings() {
        let body = format!("<w:document {W}><w:p><w:r><w:t>Effet </w:t></w:r><w:r><w:rPr><w:rFonts w:ascii='Symbol' w:hAnsi='Symbol'/></w:rPr><w:t>D&#xF044;</w:t></w:r><w:r><w:t>H </w:t></w:r>\
            <w:r><w:sym w:font='Wingdings' w:char='F0E0'/></w:r><w:r><w:rPr><w:rFonts w:ascii='Arial' w:hAnsi='Wingdings'/></w:rPr><w:t>D&#xF0FC;</w:t></w:r><w:r><w:sym w:font='Webdings' w:char='F061'/></w:r></w:p></w:document>");
        assert_eq!(extract("a.docx", &zipped(&[("word/document.xml", &body)])).unwrap().pages[0].text, "Effet ΔΔH →D✓\n");
        // `sym` ne dessine que les signes ; `latin`, tout le texte.
        let slide = "<p:sld xmlns:p='p' xmlns:a='a'><p:sp><p:nvPr><p:ph type='title'/></p:nvPr><a:p><a:r><a:rPr><a:latin typeface='Calibri'/><a:sym typeface='Symbol'/></a:rPr><a:t>D&#xF067;</a:t></a:r>\
            <a:r><a:rPr><a:latin typeface='Symbol'/></a:rPr><a:t>t</a:t></a:r><a:r><a:rPr><a:sym typeface='Wingdings'/></a:rPr><a:t>&#xF0E8;</a:t></a:r><a:r><a:t>t&#xE123;</a:t></a:r></a:p></p:sp></p:sld>";
        let out = extract("a.pptx", &zipped(&[("ppt/presentation.xml", "<p/>"), ("ppt/slides/slide1.xml", slide)])).unwrap();
        assert_eq!((out.pages[0].text.as_str(), out.meta.chapters[0].title.as_str()), ("Dγτ➔t\n", "Dγτ➔t"));
    }
    #[test]
    fn classeur_a_deux_feuilles() {
        let sheet = "<worksheet><sheetData><row><c t='s'><v>0</v></c><c s='1'><v>46027</v></c><c t='inlineStr'><is><t>ici</t></is></c></row><row><c><f>A1</f><v>2.5</v></c></row></sheetData></worksheet>";
        let files = [("xl/workbook.xml", "<workbook xmlns:r='r'><sheets><sheet name='Budget' r:id='b'/><sheet name='Vide' r:id='a'/></sheets></workbook>"),
            ("xl/_rels/workbook.xml.rels", "<R><Relationship Id='a' Target='worksheets/sheet2.xml'/><Relationship Id='b' Target='/xl/worksheets/sheet1.xml'/></R>"),
            ("xl/sharedStrings.xml", "<sst><si><r><t>to</t></r><r><t>tal</t></r><rPh><t>non</t></rPh></si></sst>"),
            ("xl/styles.xml", "<s><cellXfs><xf numFmtId='0'/><xf numFmtId='14'/></cellXfs></s>"), ("xl/worksheets/sheet1.xml", sheet), ("xl/worksheets/sheet2.xml", "<worksheet/>")];
        let out = extract("a.xlsx", &zipped(&files)).unwrap();
        assert_eq!((out.page_count, out.pages.len(), out.pages[0].text.as_str()), (2, 1, "total\t05/01/2026\tici\n2,5"));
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
    fn diapositives_dans_l_ordre_de_la_presentation_avec_notes_et_descriptions() {
        let pres = "<p:presentation xmlns:p='p' xmlns:r='r'><p:sldIdLst><p:sldId id='256' r:id='b'/><p:sldId id='257' r:id='a'/></p:sldIdLst></p:presentation>";
        let rels = "<R><Relationship Id='a' Type='x/slide' Target='slides/slide1.xml'/><Relationship Id='b' Type='x/slide' Target='/ppt/slides/slide2.xml'/></R>";
        let pic = |d: &str| format!("<p:pic><p:nvPicPr><p:cNvPr id='4' name='Image 3' descr='{d}'/></p:nvPicPr></p:pic>");
        let one = format!("<p:sld xmlns:p='p' xmlns:a='a'><p:sp><p:nvSpPr><p:cNvPr id='2' name='Titre'/><p:nvPr><p:ph type='title'/></p:nvPr></p:nvSpPr><a:p><a:r><a:t>un</a:t></a:r></a:p></p:sp>{}{}{}{}</p:sld>",
            pic("Flux du verre  en 2022"), pic("Une image contenant texte&#xA;&#xA;Description générée automatiquement"), pic(r"C:\Users\x\a.png"), pic("un"));
        let one_rels = "<R><Relationship Id='n' Type='x/notesSlide' Target='../notesSlides/notesSlide7.xml'/><Relationship Id='w' Type='x/hyperlink' Target='https://x.org' TargetMode='External'/></R>";
        let notes = "<p:notes xmlns:p='p' xmlns:a='a'><p:sp><p:nvSpPr><p:nvPr><p:ph type='sldImg'/></p:nvPr></p:nvSpPr></p:sp>\
            <p:sp><p:nvSpPr><p:nvPr><p:ph type='body' idx='1'/></p:nvPr></p:nvSpPr><p:txBody><a:p><a:r><a:t>à dire</a:t></a:r><a:br/><a:r><a:t>ensuite</a:t></a:r></a:p><a:p/></p:txBody></p:sp>\
            <p:sp><p:nvSpPr><p:nvPr><p:ph type='sldNum' idx='5'/></p:nvPr></p:nvSpPr><p:txBody><a:p><a:fld type='slidenum'><a:t>1</a:t></a:fld></a:p></p:txBody></p:sp></p:notes>";
        let two = "<p:sld xmlns:p='p' xmlns:a='a'><p:sp><a:p><a:r><a:t>deux</a:t></a:r></a:p></p:sp></p:sld>";
        let files = [("ppt/presentation.xml", pres), ("ppt/_rels/presentation.xml.rels", rels), ("ppt/slides/slide1.xml", one.as_str()),
            ("ppt/slides/_rels/slide1.xml.rels", one_rels), ("ppt/notesSlides/notesSlide7.xml", notes), ("ppt/slides/slide2.xml", two),
            ("ppt/slides/slide3.xml", "<p:sld xmlns:p='p' xmlns:a='a'><a:p><a:r><a:t>hors de la liste</a:t></a:r></a:p></p:sld>")];
        let out = extract("a.pptx", &zipped(&files)).unwrap();
        assert_eq!(out.pages.iter().map(|p| p.text.as_str()).collect::<Vec<_>>(), ["deux\n", "un\nFlux du verre en 2022\n\nà dire\nensuite\n"]);
        assert_eq!(out.meta.chapters.iter().map(|c| (c.page, c.title.as_str())).collect::<Vec<_>>(), [(2, "un")]);
    }
    #[test]
    fn une_diapositive_aux_longues_notes_reste_une_page() {
        let long = "mot ".repeat(3_000);
        let notes = format!("<p:notes xmlns:p='p' xmlns:a='a'><p:sp><p:txBody><a:p><a:r><a:t>{long}</a:t></a:r></a:p></p:txBody></p:sp></p:notes>");
        let slide = |t: &str| format!("<p:sld xmlns:p='p' xmlns:a='a'><p:sp><a:p><a:r><a:t>{t}</a:t></a:r></a:p></p:sp></p:sld>");
        let (one, two) = (slide("un"), slide("deux"));
        let files = [("ppt/presentation.xml", "<p/>"), ("ppt/slides/slide1.xml", one.as_str()), ("ppt/slides/slide2.xml", &two),
            ("ppt/slides/_rels/slide1.xml.rels", "<R><Relationship Id='n' Type='x/notesSlide' Target='../notesSlides/notesSlide1.xml'/></R>"), ("ppt/notesSlides/notesSlide1.xml", &notes)];
        let out = extract("a.pptx", &zipped(&files)).unwrap();
        assert_eq!((out.page_count, out.pages[1].page, out.pages[1].text.as_str()), (2, 2, "deux\n"));
        assert!(out.pages[0].text.len() > 12_000);
    }
    #[test]
    fn docx_description_d_image_apres_son_paragraphe() {
        let image = |d: &str| format!("<w:r><w:drawing><wp:inline><wp:docPr id='1' name='Image 1' descr='{d}'/><a:graphic><pic:cNvPr id='0' name='photo.jpg' descr='{d}'/></a:graphic></wp:inline></w:drawing></w:r>");
        let body = format!("<w:document {W} xmlns:wp='wp' xmlns:a='a' xmlns:pic='pic'><w:p><w:r><w:t>avant</w:t></w:r>{}<w:r><w:t> après</w:t></w:r>{}</w:p><w:p><w:r><w:t>suite</w:t></w:r></w:p></w:document>",
            image("Schéma du montage"), image("A screenshot of a computer&#xA;&#xA;AI-generated content may be incorrect."));
        assert_eq!(extract("a.docx", &zipped(&[("word/document.xml", &body)])).unwrap().pages[0].text, "avant après\nSchéma du montage\nsuite\n");
    }
    #[test]
    fn descriptions_ecrites_par_l_auteur_seulement() {
        for kept in ["Flux du PET d’emballage en Europe", "LCMCP", "Échelle de température", "Capture d’écran du logiciel"] { assert!(alt_text(kept).is_some(), "{kept}"); }
        for dropped in ["", "  ", "rmn48", "logo-fac-sciences", "page5image17950256", "Picture", "Image 12", "élément décoratif",
            "https://upload.wikimedia.org/a.png", "/Users/x/Documents/M2/634 Applications", r"C:\Users\1\pictogramme.png", "D:/photos/a b.jpg",
            "Capture d’écran 2023-05-01 à 10.32.11", "Une image contenant texte, capture d’écran", "A close-up of a screen\n\nAI-generated content may be incorrect.",
            "Une image contenant carte\n\nDescription générée automatiquement", "Le contenu généré par l’IA peut être incorrect.",
            "Capture d\u{2019}e\u{301}cran 2022-02-08 à 12.48.36.png", "mon schéma final.png", "t7 (1)", "Afficher l’image d’origine", "Diapositive 12", "Titre"] {
            assert_eq!(alt_text(dropped), None, "{dropped}");
        }
        assert_eq!(alt_text(" Schéma\n du  montage "), Some("Schéma du montage".into()));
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
