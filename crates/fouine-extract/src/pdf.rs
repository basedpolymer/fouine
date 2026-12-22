//! PDF, par PDFium.
use crate::{ExtractOptions, MAX_PAGE, Raster, date, paginate};
use fouine_core::{DocMeta, Extraction, FouineError, PageSource, PageText, Result};
use pdfium_render::prelude::*;
use std::{collections::HashSet, path::{Path, PathBuf}, sync::OnceLock};

/// Où PDFium se range, vu de l'exécutable. Une application du Mac a ses programmes dans `Contents/MacOS`
/// et `Contents/Helpers`, ses bibliothèques dans `Contents/Frameworks`.
const NEAR: &[&str] = if cfg!(target_os = "macos") {
    &["../Frameworks/libpdfium.dylib", "../lib/fouine/libpdfium.dylib", "libpdfium.dylib"]
} else { &["../lib/fouine/libpdfium.so", "libpdfium.so"] };

fn near(dir: &Path) -> Option<PathBuf> { NEAR.iter().map(|p| dir.join(p)).find(|p| p.is_file()) }

/// `FOUINE_PDFIUM`, à côté de l'exécutable, puis le système.
fn library() -> std::result::Result<Pdfium, String> {
    let fail = |e: PdfiumError| format!("PDFium is missing or unusable (set FOUINE_PDFIUM): {e}");
    if let Some(forced) = std::env::var_os("FOUINE_PDFIUM") {
        return Pdfium::bind_to_library(forced).map(Pdfium::new).map_err(fail);
    }
    let exe = std::env::current_exe().and_then(std::fs::canonicalize).unwrap_or_default();
    let dir = exe.parent().map(PathBuf::from).unwrap_or_default();
    match near(&dir) {
        Some(path) => Pdfium::bind_to_library(path),
        None => Pdfium::bind_to_system_library(),
    }.map(Pdfium::new).map_err(fail)
}

/// Lève si la bibliothèque manque : c'est l'installation qui est en cause, pas le document.
pub fn pdfium() -> Result<&'static Pdfium> {
    static LIBRARY: OnceLock<std::result::Result<Pdfium, String>> = OnceLock::new();
    LIBRARY.get_or_init(library).as_ref().map_err(|e| FouineError::Extraction(e.clone()))
}

/// À vérifier une fois avant une passe : sans PDFium, chaque PDF échouerait un par un.
pub fn check_pdfium() -> Result<()> { pdfium().map(|_| ()) }

pub fn read(path: &Path, _ext: &str, o: &ExtractOptions) -> Result<Extraction> {
    let pdfium = pdfium()?;
    extract(&|| pdfium.load_pdf_from_file(path, None), o, REOPEN_BYTES)
}

/// Un PDF rangé dans un autre document.
pub fn read_bytes(data: Vec<u8>, o: &ExtractOptions) -> Result<Extraction> {
    let pdfium = pdfium()?;
    extract(&|| pdfium.load_pdf_from_byte_slice(&data, None), o, REOPEN_BYTES)
}

/// PDFium garde jusqu'à la fermeture du document les fontes de chaque page lue, avec leur table
/// de caractères : cinq mégaoctets par page pour un scan dont chaque page a sa fonte de texte caché,
/// trois gigaoctets pour un livre. Quand la mémoire du lecteur a grossi d'autant depuis l'ouverture,
/// le document est fermé et rouvert : l'ouverture ne coûte presque rien, les pages se lisent à la
/// demande.
const REOPEN_BYTES: u64 = 256 << 20;
const REOPEN_EVERY: u32 = 8;

/// La mémoire de ce processus : résidente sous Linux avec la glibc, « empreinte » sur le Mac (la
/// compressée compte). Ailleurs : `None`, et chaque page compte pour un mégaoctet.
fn resident() -> Option<u64> {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        let statm = std::fs::read_to_string("/proc/self/statm").ok()?;
        Some(statm.split(' ').nth(1)?.parse::<u64>().ok()? * 4096)
    }
    #[cfg(target_os = "macos")]
    { fouine_core::macos::footprint(std::process::id()) }
    #[cfg(not(any(all(target_os = "linux", target_env = "gnu"), target_os = "macos")))]
    None
}

/// La même, une fois rendu au système ce que l'allocateur garde de libre : sans cela, elle ne
/// redescend pas après une fermeture, et le lecteur garderait le poids de son plus gros document.
fn settled() -> Option<u64> {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    unsafe { libc::malloc_trim(0); }
    #[cfg(target_os = "macos")]
    fouine_core::macos::give_memory_back();
    resident()
}

fn opened(document: std::result::Result<PdfDocument, PdfiumError>) -> Result<PdfDocument> {
    document.map_err(|e| match e {
        PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::PasswordError) => FouineError::Skipped("password-protected PDF".into()),
        PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::SecurityError) => FouineError::Skipped("PDF with an unsupported protection".into()),
        PdfiumError::PdfiumLibraryInternalError(e) => FouineError::Extraction(format!("unreadable PDF: {e:?}")),
        e => FouineError::Extraction(format!("unreadable PDF: {e}")),
    })
}

/// L'image d'une page telle qu'un lecteur la montre, rotation comprise.
pub fn render(path: &Path, page: u32) -> Result<Raster> { draw(opened(pdfium()?.load_pdf_from_file(path, None))?, page) }
pub fn render_bytes(data: Vec<u8>, page: u32) -> Result<Raster> { draw(opened(pdfium()?.load_pdf_from_byte_vec(data, None))?, page) }

fn draw(document: PdfDocument, number: u32) -> Result<Raster> {
    let fail = |e: PdfiumError| FouineError::Ocr(format!("cannot draw page {number}: {e}"));
    let page = document.pages().get(number as i32 - 1).map_err(fail)?;
    let (width, height) = page_pixels(page.width().value, page.height().value)
        .ok_or_else(|| FouineError::Ocr(format!("page {number} has no surface")))?;
    let config = PdfRenderConfig::new().set_fixed_size(width as i32, height as i32).set_clear_color(PdfColor::WHITE);
    let bitmap = page.render_with_config(&config).map_err(fail)?;
    let rgba = bitmap.as_rgba_bytes();
    let (width, height) = (bitmap.width() as u32, bitmap.height() as u32);
    Ok(Raster { width, height, pixels: rgba.as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2]]).collect() })
}

/// La définition d'une page dont on connaît la taille en points.
fn page_pixels(width: f32, height: f32) -> Option<(u32, u32)> {
    let (w, h) = (f64::from(width), f64::from(height));
    if !(w > 0.0 && h > 0.0 && w.is_finite() && h.is_finite()) { return None }
    let scale = (DPI / 72.0).min((MAX_PIXELS / (w * h)).sqrt());
    Some((((w * scale).round() as u32).max(1), ((h * scale).round() as u32).max(1)))
}
const DPI: f64 = 150.0;
const MAX_PIXELS: f64 = 4e6;

fn extract<'a>(open: &dyn Fn() -> std::result::Result<PdfDocument<'a>, PdfiumError>, o: &ExtractOptions, reopen: u64) -> Result<Extraction> {
    let mut document = opened(open())?;
    let count = document.pages().len() as u32;
    if count > MAX_PAGE { return Err(FouineError::Extraction(format!("document too long: {count} pages, limit {MAX_PAGE}"))); }
    let mut out = Extraction { page_count: count, meta: metadata(&document), ..Default::default() };
    chapters(&document, &mut out.meta);
    let (mut budget, mut labels) = (paginate::Budget::new(&o.limits), Vec::new());
    let (mut base, mut since) = (settled(), 0);
    for index in 0..count {
        let number = index + 1;
        if index % REOPEN_EVERY == 0 && index > 0 {
            let grown = match (resident(), base) { (Some(now), Some(base)) => now.saturating_sub(base), _ => u64::from(index - since) << 20 };
            if grown >= reopen {
                drop(document);
                document = opened(open())?;
                (base, since) = (settled(), index);
            }
        }
        let page = document.pages().get(index as i32);
        if let Some(label) = page.as_ref().ok().and_then(|p| printed(p, number)) { labels.push((number, label)); }
        let raw = page.as_ref().ok().and_then(|p| p.text().ok()).map(|t| page_text(&t)).unwrap_or_default();
        let (written, few) = (raw.trim().chars().count(), o.limits.ocr_threshold_chars);
        if written < few { out.ocr_candidates.push(number); continue; }
        // Ce peu de texte reste cherchable, avant la reconnaissance et sans elle.
        if written < 2 * few && page.as_ref().is_ok_and(is_picture) { out.ocr_candidates.push(number); }
        let text = budget.take(paginate::rejoin(&raw));
        if !text.trim().is_empty() { out.pages.push(PageText { page: number, text, source: PageSource::Native }); }
        if budget.cut { paginate::add_note(&mut out.meta, &format!("text cut at page {number} of {count}")); break; }
    }
    out.meta.page_labels = labels;
    Ok(out)
}

/// Une image couvre-t-elle au moins la moitié de la page ? Un livre scanné peut porter en vrai texte son
/// titre courant et la ligne de l'imprimeur : assez pour passer le seuil, et la page restait introuvable.
fn is_picture(page: &PdfPage) -> bool {
    let area = |o: &PdfPageObject| o.bounds().map_or(0.0, |b| { let r = b.to_rect(); r.width().value * r.height().value });
    // Un scan en bandes : leurs surfaces s'ajoutent. Dans un formulaire, c'est lui qui est à sa place.
    let pictures: f32 = page.objects().iter().filter(|o| match o {
        PdfPageObject::Image(_) => true,
        PdfPageObject::XObjectForm(f) => f.iter().any(|o| o.as_image_object().is_some()),
        _ => false,
    }).map(|o| area(&o)).sum();
    let whole = page.page_size();
    pictures >= 0.5 * whole.width().value * whole.height().value
}

const MAX_LABEL: usize = 20;

/// Le numéro imprimé, quand il dit autre chose que le rang.
fn printed(page: &PdfPage, number: u32) -> Option<String> {
    let label = page.label()?.trim().chars().take(MAX_LABEL).collect::<String>();
    (!label.is_empty() && label != number.to_string()).then_some(label)
}

/// Des signets qui se suivent en rond ne doivent pas tourner sans fin.
const MAX_BOOKMARKS: usize = 5_000;

/// Les signets, dans l'ordre où le lecteur les verrait.
fn chapters(document: &PdfDocument, meta: &mut DocMeta) {
    let mut todo: Vec<(PdfBookmark, u8)> = document.bookmarks().root().map(|b| (b, 1)).into_iter().collect();
    let mut seen = HashSet::new();
    for _ in 0..MAX_BOOKMARKS {
        let Some((mark, level)) = todo.pop() else { return };
        // (PDFium suit aussi l'action du signet quand il n'a pas de destination.)
        if let (Some(title), Some(page)) = (mark.title(), mark.destination().and_then(|d| d.page_index().ok())) && seen.insert((level, page, title.clone())) {
            paginate::add_chapter(meta, page as u32 + 1, level, &title);
        }
        todo.extend(mark.next_sibling().map(|b| (b, level)));
        if level < 16 { todo.extend(mark.first_child().map(|b| (b, level + 1))); }
    }
}


/// Le blanc vertical le plus étroit qui sépare deux colonnes, en points.
const GUTTER: f32 = 8.0;
/// Une colonne de texte plus étroite serait plutôt une colonne de tableau, lue ligne à ligne.
const MIN_COLUMN: f32 = 120.0;

/// Un morceau de ligne : ses bords (gauche, droite, bas, haut) et son texte.
/// `size` : la hauteur de sa dernière lettre, à la mesure de la fonte de la ligne (un appel de
/// note ou un exposant n'en change rien).
struct Piece { edges: [f32; 4], size: f32, text: String }

/// Une lettre de la page : `edges` (gauche, droite, bas, haut) quand elle est dessinée, `None` pour
/// un blanc ou une fin de ligne que PDFium ajoute.
struct Glyph { letter: char, edges: Option<[f32; 4]> }

/// Le texte d'une page. Ce qui est couché (un tableau en paysage, une page tournée d'un quart de
/// tour, une mention dans la marge) se lit à part, après ce qui est écrit dans le sens de la
/// plupart des lettres : PDFium donne la place des lettres sur la feuille, où ces lignes montent
/// ou descendent, et chaque lettre passait pour une ligne.
fn page_text(text: &PdfPageText) -> String {
    let mut out = String::new();
    for (quarter, mut glyphs) in glyphs(text) {
        upright(&mut glyphs, quarter);
        accented(&mut glyphs);
        let (plain, pieces) = laid_out(&glyphs);
        // PDFium range mal les lignes qui ne sont pas horizontales sur la feuille.
        let part = by_columns(&pieces).or_else(|| (quarter != 0).then(|| by_rows(&pieces))).unwrap_or(plain);
        if !out.is_empty() && !part.is_empty() && !out.ends_with('\n') { out.push('\n'); }
        out.push_str(&part);
    }
    out
}

/// Caractère par caractère (`all()` perd des fins de ligne), par quart de tour : 0 pour les lettres
/// droites sur la feuille. Le sens le plus fourni d'abord.
fn glyphs(text: &PdfPageText) -> Vec<(usize, Vec<Glyph>)> {
    let mut groups: [Vec<Glyph>; 4] = Default::default();
    let (mut high, mut quarter, mut drawn) = (None, 0, [0usize; 4]);
    for c in text.chars().iter() {
        // PDFium rend en deux moitiés (UTF-16) une lettre hors du plan de base : les 𝛼 et les 𝑘
        // des formules de Word et de PowerPoint disparaissaient.
        let letter = match (high.take(), c.unicode_value()) {
            (_, v @ 0xD800..=0xDBFF) => { high = Some(v); continue }
            (Some(h), v @ 0xDC00..=0xDFFF) => char::from_u32(0x10000 + ((h - 0xD800) << 10) + (v - 0xDC00)),
            (_, v) => char::from_u32(v),
        };
        let Some(letter) = letter else { continue };
        let generated = letter.is_control() || c.is_generated().unwrap_or(true);
        let edges = if generated { None } else { c.loose_bounds().ok().map(|b| [b.left().value, b.right().value, b.bottom().value, b.top().value]) };
        // Un blanc ou une fin de ligne que PDFium ajoute suit la lettre qui le précède.
        if edges.is_some() {
            quarter = ((c.get_rotation_clockwise_degrees() / 90.0).round() as i32).rem_euclid(4) as usize;
            drawn[quarter] += 1;
        }
        groups[quarter].push(Glyph { letter, edges });
    }
    let mut order: Vec<usize> = (0..4).filter(|q| drawn[*q] > 0).collect();
    order.sort_by_key(|q| std::cmp::Reverse(drawn[*q]));
    order.into_iter().map(|q| (q, std::mem::take(&mut groups[q]))).collect()
}

/// Les boîtes de lettres tournées de `quarter` quarts de tour, remises d'aplomb : leurs lignes se
/// lisent de gauche à droite et se suivent de haut en bas.
fn upright(glyphs: &mut [Glyph], quarter: usize) {
    if quarter == 0 { return }
    for [left, right, bottom, top] in glyphs.iter_mut().filter_map(|g| g.edges.as_mut()) {
        [*left, *right, *bottom, *top] = match quarter {
            1 => [-*top, -*bottom, *left, *right],
            2 => [-*right, -*left, -*top, -*bottom],
            _ => [*bottom, *top, -*right, -*left],
        };
    }
}

/// Des morceaux couchés, remis d'aplomb, de haut en bas : PDFium rend à l'envers les lignes
/// tournées d'un quart de tour sur deux.
fn by_rows(pieces: &[Piece]) -> String {
    let mut order: Vec<&Piece> = pieces.iter().collect();
    order.sort_by(|a, b| b.edges[3].total_cmp(&a.edges[3]));
    let mid = |p: &Piece| (p.edges[2] + p.edges[3]) / 2.0;
    let (mut out, mut at) = (String::new(), 0);
    while at < order.len() {
        let first = order[at];
        let end = at + order[at..].iter().take_while(|p| (first.edges[2]..=first.edges[3]).contains(&mid(p)) && (p.edges[2]..=p.edges[3]).contains(&mid(first))).count();
        order[at..end].sort_by(|a, b| a.edges[0].total_cmp(&b.edges[0]));
        for (k, p) in order[at..end].iter().enumerate() {
            if !out.is_empty() { out.push(if k > 0 { ' ' } else { '\n' }); }
            out.push_str(p.text.trim_end());
        }
        at = end;
    }
    out
}

/// L'accent qui se combine à la place de celui qui se dessine seul.
fn combining(accent: char) -> Option<char> {
    Some(match accent {
        '´' => '\u{301}', '`' => '\u{300}', 'ˆ' | '^' => '\u{302}', '¨' => '\u{308}', '˜' | '~' => '\u{303}', '¸' => '\u{327}',
        'ˇ' => '\u{30C}', '˚' => '\u{30A}', '¯' => '\u{304}', '˘' => '\u{306}', '˙' => '\u{307}', '˝' => '\u{30B}',
        _ => return None,
    })
}

/// LaTeX sans fonte accentuée (OT1) dessine « é » en deux temps, l'accent puis la lettre par-dessus :
/// PDFium rend « ´e », et « fécondité » ne se trouve plus. Un accent posé sur la lettre voisine (leurs
/// boîtes se recouvrent) s'y combine ; tapé à côté d'elle, il reste ce qu'il est.
fn accented(glyphs: &mut Vec<Glyph>) {
    if !glyphs.iter().any(|g| g.edges.is_some() && combining(g.letter).is_some()) { return }
    let over = |accent: [f32; 4], base: &Glyph| base.edges.is_some_and(|b| {
        let shared = accent[1].min(b[1]) - accent[0].max(b[0]);
        base.letter.is_alphabetic() && shared > 0.5 * (accent[1] - accent[0]) && accent[2] < b[3] && accent[3] > b[2]
    });
    let mut kept: Vec<Glyph> = Vec::with_capacity(glyphs.len());
    let mut waiting: Option<(char, [f32; 4])> = None;
    for g in glyphs.drain(..) {
        // L'accent d'abord, sa lettre ensuite (`\accent`).
        if let Some((mark, at)) = waiting.take() {
            let base = match g.letter { 'ı' => 'i', 'ȷ' => 'j', l => l };
            if over(at, &g) && let Some(whole) = unicode_normalization::char::compose(base, mark) {
                kept.pop();
                kept.push(Glyph { letter: whole, edges: g.edges });
                continue
            }
        }
        if let (Some(mark), Some(at)) = (combining(g.letter), g.edges) {
            // La lettre d'abord (la cédille d'une capitale).
            if let Some(before) = kept.last_mut().filter(|b| over(at, b)) && let Some(whole) = unicode_normalization::char::compose(before.letter, mark) {
                before.letter = whole;
                continue
            }
            waiting = Some((mark, at));
        }
        kept.push(g);
    }
    *glyphs = kept;
}

/// Le texte dans l'ordre du document, et ses morceaux de ligne. Un saut de ligne, un retour vers la
/// gauche, un grand blanc ou une lettre hors de la hauteur du morceau en commence un autre.
fn laid_out(glyphs: &[Glyph]) -> (String, Vec<Piece>) {
    let (mut plain, mut out) = (String::new(), Vec::<Piece>::new());
    let (mut open, mut last) = (false, None);
    for g in glyphs {
        let (u, edges, generated) = (g.letter, g.edges, g.edges.is_none());
        if let (Some(e), Some((before, b))) = (edges, last) && !plain.ends_with(char::is_whitespace) && note_mark(&plain, before, b, u, e) {
            plain.push(' ');
            if let Some(p) = out.last_mut().filter(|_| open) { p.text.push(' ') }
        }
        match u {
            // Le trait d'union d'une fin de ligne, que PDFium signale au lieu de l'écrire.
            '\u{2}' | '\u{FFFE}' => plain.push_str("-\n"),
            '\r' => {}
            '\n' if plain.ends_with("-\n") => {}
            '\n' | '\t' => plain.push(u),
            u if u.is_control() || u == '\u{FFFF}' => {}
            u => plain.push(u),
        }
        if generated {
            match u {
                '\u{2}' | '\u{FFFE}' => { if let Some(p) = out.last_mut().filter(|_| open) { p.text.push('-'); } open = false }
                '\n' | '\r' => open = false,
                ' ' => if let Some(p) = out.last_mut().filter(|_| open) { p.text.push(' ') },
                _ => {}
            }
            continue
        }
        let Some(e) = edges else { continue };
        last = Some((u, e));
        let height = (e[3] - e[2]).max(1.0);
        // Un exposant reste dans sa ligne : son milieu tombe dans la hauteur du morceau ouvert.
        let next = out.last().filter(|_| open).is_none_or(|p| {
            e[0] > p.edges[1] + 2.0 * height || e[1] < p.edges[0] || !(p.edges[2]..=p.edges[3]).contains(&((e[2] + e[3]) / 2.0))
        });
        if next { out.push(Piece { edges: e, size: 0.0, text: String::new() }); open = true; }
        let p = out.last_mut().expect("ouvert");
        if u.is_alphabetic() || p.size == 0.0 { p.size = e[3] - e[2] }
        p.edges = [p.edges[0].min(e[0]), p.edges[1].max(e[1]), p.edges[2].min(e[2]), p.edges[3].max(e[3])];
        if u != '\u{FFFF}' { p.text.push(u); }
    }
    (plain, out)
}

/// Un appel de note collé à son mot (« précis¹ », « ¹Échantillon ») : un chiffre plus petit et
/// plus haut que la lettre voisine. Sans espace, la recherche ne trouverait plus le mot. Un
/// exposant après une ou deux lettres (x², cm², mc²) reste collé ; un indice (H₂O) descend, un
/// ordinal (1ᵉʳ) monte en lettres : aucun n'est touché.
fn note_mark(plain: &str, before: char, b: [f32; 4], now: char, e: [f32; 4]) -> bool {
    let mark = |c: char| c.is_ascii_digit() || matches!(c, '*' | '†' | '‡');
    let raised = |small: [f32; 4], line: [f32; 4]| { let h = line[3] - line[2]; small[3] - small[2] < 0.8 * h && small[2] > line[2] + 0.2 * h };
    if before.is_alphabetic() && mark(now) { return raised(e, b) && plain.chars().rev().take(3).take_while(|c| c.is_alphabetic()).count() == 3 }
    mark(before) && now.is_alphabetic() && raised(b, e) && plain.chars().rev().take(4).find(|c| !mark(*c)).is_none_or(char::is_whitespace)
}

/// Une page en colonnes : son texte colonne par colonne, et de haut en bas entre deux morceaux qui
/// les traversent (un titre). Des documents dessinent ligne à ligne en travers des colonnes, et
/// PDFium suit leur ordre. `None` sans colonnes, ou quand elles ressemblent à un tableau.
fn by_columns(pieces: &[Piece]) -> Option<String> {
    let lines: Vec<Line> = pieces.iter().map(|p| Line { edges: p.edges, size: p.size }).collect();
    let mut out = String::new();
    for (i, follows) in column_order(&lines, 0.5)? {
        if !out.is_empty() { out.push(if follows { ' ' } else { '\n' }); }
        out.push_str(pieces[i].text.trim_end());
    }
    Some(out)
}

/// Un morceau de ligne sur la page : ses bords (gauche, droite, bas, haut) en points, et la hauteur
/// de ses lettres.
#[derive(Debug, Clone, Copy)]
pub struct Line { pub edges: [f32; 4], pub size: f32 }

/// L'ordre de lecture des morceaux d'une page en colonnes, et pour chacun s'il continue la ligne du
/// précédent. Sert aussi aux lignes d'un scan. `None` sans colonnes, ou quand elles ressemblent à
/// un tableau : l'ordre reçu est alors le bon. `full` : la part des lignes d'une colonne qui doivent
/// la remplir pour que ce soit de la prose.
pub fn column_order(pieces: &[Line], full: f32) -> Option<Vec<(usize, bool)>> {
    if pieces.len() < 8 { return None }
    let start = pieces.iter().map(|p| p.edges[0]).fold(f32::MAX, f32::min);
    let end = pieces.iter().map(|p| p.edges[1]).fold(f32::MIN, f32::max);
    if !(start.is_finite() && end.is_finite() && end - start > 2.0 * MIN_COLUMN && end - start < 20_000.0) { return None }
    // Combien de morceaux couvrent chaque point de la largeur : des marches, puis leur somme, pour
    // qu'une page de cent mille lignes larges ne coûte pas cent mille fois sa largeur.
    let last = (end - start) as usize;
    let mut cover = vec![0isize; last + 2];
    for p in pieces { cover[((p.edges[0] - start).max(0.0) as usize).min(last)] += 1; cover[((p.edges[1] - start) as usize).min(last) + 1] -= 1; }
    let cover: Vec<usize> = cover.iter().scan(0isize, |n, d| { *n += d; Some((*n).max(0) as usize) }).take(last + 1).collect();
    // Une gouttière : assez large, presque vide (un titre peut la traverser), entre deux colonnes larges.
    let crossing = pieces.len() / 10;
    let (mut gutters, mut from, mut left) = (Vec::new(), None, 0.0);
    for (x, c) in cover.iter().enumerate() {
        let x = x as f32;
        match (*c <= crossing, from) {
            (true, None) => from = Some(x),
            (false, Some(f)) => {
                if x - f >= GUTTER && f - left >= MIN_COLUMN { gutters.push((f + start, x + start)); left = x; }
                from = None;
            }
            _ => {}
        }
    }
    if gutters.is_empty() || end - gutters.last()?.1 < MIN_COLUMN { return None }
    // La colonne de chaque morceau ; `None` s'il traverse une gouttière. Un morceau dans une
    // gouttière (le numéro de page centré) passe après les colonnes de sa bande.
    let columns: Vec<Option<usize>> = pieces.iter().map(|p| {
        if gutters.iter().any(|g| p.edges[0] < g.0 && p.edges[1] > g.1) { return None }
        let mid = (p.edges[0] + p.edges[1]) / 2.0;
        if gutters.iter().any(|g| g.0 < mid && mid < g.1) { return Some(gutters.len() + 1) }
        Some(gutters.iter().filter(|g| g.1 <= mid).count())
    }).collect();
    // Des lignes de prose remplissent presque leur colonne ; les cellules d'un tableau, non.
    for c in 0..=gutters.len() {
        let mut widths: Vec<f32> = pieces.iter().zip(&columns).filter(|(_, k)| **k == Some(c)).map(|(p, _)| p.edges[1] - p.edges[0]).collect();
        let widest = widths.iter().copied().reduce(f32::max)?;
        widths.sort_by(f32::total_cmp);
        if widths[((widths.len() as f32 * (1.0 - full)) as usize).min(widths.len() - 1)] < 0.6 * widest { return None }
    }
    let top = |i: usize| pieces[i].edges[3];
    let mut order: Vec<usize> = (0..pieces.len()).collect();
    order.sort_by(|a, b| top(*b).total_cmp(&top(*a)));
    // Entre deux morceaux qui traversent, une bande : ses colonnes l'une après l'autre.
    let (mut out, mut band) = (Vec::with_capacity(pieces.len()), Vec::new());
    // Deux morceaux de la même ligne : le milieu de chacun dans la hauteur de l'autre. PDFium coupe
    // une ligne à chaque exposant, et le haut seul mettrait « x² + y² » avant le début de sa ligne.
    let mid = |e: [f32; 4]| (e[2] + e[3]) / 2.0;
    let inside = |a: [f32; 4], b: [f32; 4]| (b[2]..=b[3]).contains(&mid(a));
    let size = |i: usize| pieces[i].size;
    let flush = |band: &mut Vec<usize>, out: &mut Vec<(usize, bool)>| {
        band.sort_by(|a, b| columns[*a].cmp(&columns[*b]).then(top(*b).total_cmp(&top(*a))));
        // Les notes du bas d'une colonne, plus petites que son texte, passent après les colonnes :
        // un mot coupé d'une colonne à l'autre se rejoint.
        let (mut notes, mut at) = (Vec::new(), 0);
        while at < band.len() {
            let n = band[at..].iter().take_while(|i| columns[**i] == columns[band[at]]).count();
            let mut sizes: Vec<f32> = band[at..at + n].iter().map(|i| size(*i)).collect();
            sizes.sort_by(f32::total_cmp);
            let small = band[at..at + n].iter().rev().take_while(|i| size(**i) < 0.88 * sizes[n / 2]).count();
            notes.extend(band.drain(at + n - small..at + n));
            at += n - small;
        }
        band.extend(notes);
        let mut at = 0;
        while at < band.len() {
            let first = pieces[band[at]].edges;
            let end = at + band[at..].iter().take_while(|i| columns[**i] == columns[band[at]] && inside(pieces[**i].edges, first) && inside(first, pieces[**i].edges)).count();
            band[at..end].sort_by(|a, b| pieces[*a].edges[0].total_cmp(&pieces[*b].edges[0]));
            out.extend(band[at..end].iter().enumerate().map(|(k, &i)| (i, k > 0)));
            at = end;
        }
        band.clear();
    };
    for i in order {
        if columns[i].is_some() { band.push(i); continue }
        flush(&mut band, &mut out);
        out.push((i, false));
    }
    flush(&mut band, &mut out);
    Some(out)
}

/// Des outils écrivent de l'UTF-8 là où le format attend un octet par lettre : « FrÃ©dÃ©ric ».
fn mended(value: &str) -> String {
    let bytes: Option<Vec<u8>> = value.chars().map(|c| u8::try_from(u32::from(c)).ok()).collect();
    bytes.filter(|b| !b.is_ascii()).and_then(|b| String::from_utf8(b).ok()).unwrap_or_else(|| value.into())
}

fn metadata(document: &PdfDocument) -> DocMeta {
    let get = |tag| document.metadata().get(tag).map(|t| mended(t.value().trim())).filter(|v| !v.is_empty());
    DocMeta {
        title: get(PdfDocumentMetadataTagType::Title),
        author: get(PdfDocumentMetadataTagType::Author),
        doc_date: get(PdfDocumentMetadataTagType::CreationDate).and_then(|d| date::parse(&d)),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use crate::parite::{drawn, escaped, read, tmp, write};

    #[cfg(target_os = "macos")]
    #[test]
    fn pdfium_dans_une_application_et_a_cote() {
        let d = tempfile::tempdir().unwrap();
        let at = |p: &str| { let p = d.path().join(p); std::fs::create_dir_all(p.parent().unwrap()).unwrap(); std::fs::write(&p, "").unwrap(); };
        assert_eq!(super::near(&d.path().join("F.app/Contents/MacOS")), None);
        for p in ["F.app/Contents/Frameworks/libpdfium.dylib", "F.app/Contents/MacOS/x", "F.app/Contents/Helpers/x", "u/lib/fouine/libpdfium.dylib", "u/bin/x"] { at(p); }
        for dir in ["F.app/Contents/MacOS", "F.app/Contents/Helpers", "u/bin"] { assert!(super::near(&d.path().join(dir)).is_some(), "{dir}"); }
    }

    #[test]
    fn titres_mal_encodes() {
        for (raw, want) in [("FrÃ©dÃ©ric", "Frédéric"), ("Frédéric", "Frédéric"), ("œuvre Ã©", "œuvre Ã©"), ("plain", "plain")] { assert_eq!(super::mended(raw), want); }
    }

    /// Un vieux LaTeX : l'accent, un recul de sa largeur, puis la lettre par-dessus.
    #[test]
    fn accents_dessines_a_part() {
        let ops = "1 0 0 1 40 700 Tm [(F\\264) 333 (econdit\\264) 333 (e et le r\\210) 333 (ole du gar\\270) 333 (con na\\250) 333 (if, le code `x` et l'accent \\264 e seuls restent)] TJ \
                   1 0 0 1 40 680 Tm (la chromatographie separe les solutes et la colonne retient les plus polaires) Tj";
        let d = tmp();
        let text = read(&write(d.path(), "accents.pdf", &drawn(&[ops.to_string()]))).unwrap().pages[0].text.clone();
        assert!(text.starts_with("Fécondité et le rôle du garçon naïf, le code `x` et l'accent ´ e seuls restent"), "{text}");
    }

    /// Une page en paysage dans un livre en portrait : ses lignes montent le long de la feuille.
    #[test]
    fn page_couchee() {
        for (matrix, step) in [("0 1 -1 0", 16i32), ("0 -1 1 0", -16)] {
            let ops: Vec<String> = (0..24).map(|i| format!("{matrix} {} {} Tm (couchee{i} la chromatographie separe les solutes du melange) Tj",
                if step > 0 { 100 } else { 500 } + step * i, if step > 0 { 100 } else { 700 })).chain(["1 0 0 1 60 750 Tm (Chapitre 5 titre courant) Tj".to_string()]).collect();
            let d = tmp();
            let text = read(&write(d.path(), "couchee.pdf", &drawn(&[ops.join(" ")]))).unwrap().pages[0].text.clone();
            let lines: Vec<&str> = text.lines().collect();
            assert_eq!(lines.len(), 25, "{matrix} : {text}");
            assert!(lines[..24].iter().enumerate().all(|(i, l)| *l == format!("couchee{i} la chromatographie separe les solutes du melange")), "{matrix} : {text}");
            // Le titre courant, droit sur la feuille, se lit à part : ses lettres ne se mêlent pas au tableau.
            assert_eq!(lines[24], "Chapitre 5 titre courant", "{matrix} : {text}");
        }
    }

    /// Des pages dont chacune a sa propre fonte, avec cette table de caractères (`ToUnicode`).
    fn fonted(pages: &[String], cmap: &str) -> Vec<u8> {
        let cmap = format!("/CIDInit /ProcSet findresource begin 12 dict begin begincmap /CMapName /T def /CMapType 2 def\n\
            1 begincodespacerange <0000> <FFFF> endcodespacerange\n{cmap}endcmap end end");
        let mut objects = vec!["<</Type/Catalog/Pages 2 0 R>>".to_string(),
                               format!("<</Type/Pages/Kids[{}]/Count {}>>", (0..pages.len()).map(|i| format!("{} 0 R", 3 + 4 * i)).collect::<Vec<_>>().join(" "), pages.len())];
        for (i, text) in pages.iter().enumerate() {
            let (n, show) = (3 + 4 * i, format!("BT /F1 12 Tf 1 0 0 1 40 700 Tm ({text}) Tj ET"));
            objects.push(format!("<</Type/Page/Parent 2 0 R/MediaBox[0 0 612 792]/Contents {} 0 R/Resources<</Font<</F1 {} 0 R>>>>>>", n + 1, n + 2));
            objects.push(format!("<</Length {}>>stream\n{show}\nendstream", show.len()));
            objects.push(format!("<</Type/Font/Subtype/Type1/BaseFont/Helvetica/Encoding/WinAnsiEncoding/ToUnicode {} 0 R>>", n + 3));
            objects.push(format!("<</Length {}>>stream\n{cmap}\nendstream", cmap.len()));
        }
        let (mut out, mut offsets) = (String::from("%PDF-1.4\n"), Vec::new());
        for (i, o) in objects.iter().enumerate() { offsets.push(out.len()); out.push_str(&format!("{} 0 obj{o}endobj\n", i + 1)); }
        let start = out.len();
        out.push_str(&format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1));
        for o in offsets { out.push_str(&format!("{o:010} 00000 n \n")); }
        out.push_str(&format!("trailer<</Size {}/Root 1 0 R>>\nstartxref\n{start}\n%%EOF\n", objects.len() + 1));
        out.into_bytes()
    }

    /// Un livre scanné dont chaque page a sa fonte de texte caché, avec une table de caractères
    /// complète (65 536 codes) : PDFium garde chaque table jusqu'à la fermeture.
    fn fat_fonts(pages: usize) -> Vec<u8> {
        let ranges: String = (0..256).map(|h| format!("<{h:02X}00> <{h:02X}FF> <{h:02X}00>\n")).collect();
        let pages: Vec<String> = (0..pages).map(|i| format!("page {i} : {}", "la chromatographie separe les solutes ".repeat(4))).collect();
        fonted(&pages, &format!("256 beginbfrange\n{ranges}endbfrange\n"))
    }

    /// Les lettres de formule de Word (𝛼, 𝑘 : hors du plan de base) : PDFium les rend en deux
    /// moitiés. Elles se lisent, et se rangent en lettres simples : « α » les trouve.
    #[test]
    fn lettres_de_formule_hors_du_plan_de_base() {
        let cmap = "2 beginbfchar\n<61> <D835DEFC>\n<6B> <D835DC58>\nendbfchar\n";
        let d = tmp();
        let page = "la selectivite vaut a2 fois k2 sur a1 fois k1 pour ces deux reactions paralleles et pour un reacteur ferme";
        let e = read(&write(d.path(), "formule.pdf", &fonted(&[page.replace(['a', 'k'], "") + " a2 k2 a1 k1"], cmap))).unwrap();
        assert!(e.pages[0].text.ends_with("α2 k2 α1 k1"), "{:?}", e.pages[0].text);
    }

    /// Sans réouverture, ce document de 48 pages prend 250 Mo, et un livre de 600 pages dépasse la
    /// mémoire permise à un lecteur : il se bloquait jusqu'à l'échéance. La mesure porte sur la
    /// mémoire du processus, que les autres essais font bouger en parallèle (un échec sur trois) :
    /// l'essai se relance seul, dans un processus à lui.
    #[test]
    fn un_document_qui_enfle_est_rouvert_en_route() {
        let alone = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--ignored", "--exact", "pdf::tests::un_document_qui_enfle_seul", "--test-threads=1", "--quiet"]).output().unwrap();
        assert!(alone.status.success() && String::from_utf8_lossy(&alone.stdout).contains("1 passed"), "{}", String::from_utf8_lossy(&alone.stdout));
    }
    #[test]
    #[ignore = "lancé seul par un_document_qui_enfle_est_rouvert_en_route"]
    fn un_document_qui_enfle_seul() {
        let (data, opens) = (fat_fonts(48), std::cell::Cell::new(0));
        let pdfium = super::pdfium().unwrap();
        let open = || { opens.set(opens.get() + 1); pdfium.load_pdf_from_byte_slice(&data, None) };
        let o = crate::ExtractOptions::default();
        let often = super::extract(&open, &o, 32 << 20).unwrap();
        assert!(opens.get() >= 2, "rouvert {} fois", opens.get());
        opens.set(0);
        let once = super::extract(&open, &o, u64::MAX).unwrap();
        assert_eq!(opens.get(), 1);
        assert_eq!(often, once);
        assert_eq!(often.pages.len(), 48);
        assert!(often.pages.iter().enumerate().all(|(i, p)| p.page as usize == i + 1 && p.text.starts_with(&format!("page {i} : la chromatographie"))), "{:?}", often.pages[47]);
    }

    /// Une ligne en opérateurs : `^` met la lettre suivante en exposant, `_` en indice, aux deux tiers.
    fn line(x: u32, y: u32, size: u32, text: &str) -> String {
        let mut ops = format!("/F1 {size} Tf 1 0 0 1 {x} {y} Tm (");
        let mut chars = text.chars();
        while let Some(c) = chars.next() {
            if !matches!(c, '^' | '_') { ops.push_str(&escaped(&c.to_string())); continue }
            let (script, rise) = (chars.next().unwrap(), if c == '^' { size as i32 / 3 } else { -(size as i32) / 4 });
            ops.push_str(&format!(") Tj /F1 {} Tf {rise} Ts ({script}) Tj /F1 {size} Tf 0 Ts (", size * 2 / 3));
        }
        ops + ") Tj"
    }

    /// Un article à deux colonnes, comme LaTeX les écrit : la colonne gauche, ses notes en petit, le
    /// numéro de page dans la gouttière, puis la colonne droite.
    #[test]
    fn notes_appels_et_exposants_d_un_article_a_deux_colonnes() {
        let mut ops = vec![];
        for i in 0..20 {
            let text = match i {
                5 => "gauche5 la méthode^1 suit le protocole prévu".to_string(),
                7 => "gauche7 alpha^2 plus beta^2 egale gamma^2 enfin".to_string(),
                9 => "gauche9 dix cm^2 de H_2O pour la réaction".to_string(),
                19 => "gauche19 la chromatographie sépa-".to_string(),
                _ => format!("gauche{i} la chromatographie sépare tout"),
            };
            ops.push(line(40, 700 - 16 * i, 12, &text));
        }
        ops.push(line(40, 90, 9, "^1Une note en bas de la colonne gauche"));
        ops.push(line(40, 80, 9, "qui tient sur deux lignes entières ici"));
        ops.push(line(303, 40, 10, "7"));
        for i in 0..20 { ops.push(line(340, 700 - 16 * i, 12, &format!("{}droite{i} enthalpie et entropie du système", if i == 0 { "ration " } else { "" }))); }
        let d = tmp();
        let text = read(&write(d.path(), "article.pdf", &drawn(&[ops.join(" ")]))).unwrap().pages[0].text.clone();
        let at = |w: &str| text.find(w).unwrap_or_else(|| panic!("{w} : {text}"));
        // Le mot coupé d'une colonne à l'autre se rejoint : ni la note ni le numéro ne s'interposent.
        assert!(text.contains("sépa-\nration séparation"), "{text}");
        assert!(at("gauche19") < at("droite0") && at("droite19") < at("Une note") && at("Une note") < at("lignes entières"), "{text}");
        // L'appel de note se détache du mot, dans le texte comme dans la note ; l'exposant d'une
        // unité et l'indice d'une formule restent collés.
        assert!(text.contains("méthode 1") && text.contains("1 Une note") && text.contains("cm2") && text.contains("H2O"), "{text}");
        // Les exposants ne sortent pas leur ligne de l'ordre de lecture.
        assert!(at("gauche7") < at("alpha") && at("alpha") < at("beta") && at("beta") < at("gamma") && at("gamma") < at("gauche8"), "{text}");
    }
}
