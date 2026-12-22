//! HTML → texte. Rien n'est jamais demandé au réseau : les adresses sont du texte.
use crate::{ExtractOptions, cite, decode, guard, mail, render, paginate::{self, Heading}};
use fouine_core::{DocMeta, Extraction, Result};
use std::{collections::{HashMap, HashSet}, path::Path};

mod layout;
pub use layout::{Block, Kind, Laid, Style, layout};

use layout::Event;
const BLOCKS: &[&str] = &[
    "p", "div", "br", "hr", "li", "ul", "ol", "tr", "td", "th", "table", "h1", "h2", "h3", "h4", "h5", "h6",
    "section", "article", "header", "footer", "nav", "aside", "blockquote", "pre", "figure", "figcaption",
    "dt", "dd", "dl", "body", "title",
];
const SCHEMES: &[&str] = &["http://", "https://", "mailto:", "doi:"];

pub fn read(path: &Path, _ext: &str, o: &ExtractOptions) -> Result<Extraction> {
    // Le balisage pèse plus que le texte : on lit large, le plafond s'applique au texte.
    let (data, _) = guard::read_up_to(path, o.limits.max_text_bytes.saturating_mul(4))?;
    Ok(from_source(&decode::decode_or_fail(&data, charset(&data).as_deref())?, o))
}

/// Une page web relue pour l'afficher : ses pages mises en forme, et les feuilles de style dont ses dessins
/// prennent leurs couleurs.
#[derive(Debug, Clone, Default)]
pub struct Web { pub pages: Vec<Laid>, pub style: String }

/// Relit une page web : l'index n'en garde que le texte.
pub fn layout_of(path: &Path, o: &ExtractOptions) -> Result<Web> {
    let (data, _) = guard::read_up_to(path, o.limits.max_text_bytes.saturating_mul(4))?;
    let source = decode::decode_or_fail(&data, charset(&data).as_deref())?;
    Ok(Web { style: styles(&source, path), pages: layout(&source, o) })
}

/// L'image d'une page web : un dessin à remplir, ou des pixels et leur taille d'origine.
pub enum Drawing { Svg(String), Pixels(render::Raster, [u32; 2]) }

/// L'image que nomme `src`, dans la page `page` : écrite dedans (`data:`), ou posée à côté. Une image du web ne se
/// demande pas. `side` : son grand côté, au plus.
pub fn drawing(page: &Path, src: &str, side: u32) -> Option<Drawing> {
    let src = unescape(src.trim());
    let data = if let Some(rest) = src.strip_prefix("data:") {
        let (kind, body) = rest.split_once(',')?;
        if kind.ends_with(";base64") { mail::base64(body.as_bytes()) } else { percent(body) }
    } else {
        if src.contains("//") || src.starts_with(['/', '\\']) { return None }
        let name = String::from_utf8(percent(src.split(['?', '#']).next()?)).ok()?;
        let file = page.parent()?.join(name);
        if !file.is_file() { return None }
        render::read(&file).ok()?
    };
    if data.trim_ascii_start().starts_with(b"<") {
        let svg = String::from_utf8(data).ok()?;
        return svg.find("<svg").map(|i| Drawing::Svg(svg[i..].to_owned()));
    }
    let (wide, high) = render::size(&data)?;
    render::shown(&data, side).ok().map(|r| Drawing::Pixels(r, [wide, high]))
}

/// `%20` est une espace.
fn percent(s: &str) -> Vec<u8> {
    let (b, mut out, mut i) = (s.as_bytes(), Vec::with_capacity(s.len()), 0);
    while i < b.len() {
        let code = (b[i] == b'%').then(|| b.get(i + 1..i + 3)).flatten().and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok());
        out.push(code.unwrap_or(b[i]));
        i += if code.is_some() { 3 } else { 1 };
    }
    out
}

/// Ses feuilles de style posées à côté d'elle, puis ses blocs `<style>`. Rien n'est demandé au réseau.
fn styles(html: &str, path: &Path) -> String {
    const MOST: u64 = 1 << 20;
    let mut out = String::new();
    let mut at = 0;
    while let Some(i) = find_ci(html, "<link", at) {
        at = i + 5;
        let body = &html[at..tag_end(html.as_bytes(), at)];
        let Some(href) = attribute("href", body).filter(|h| h.ends_with(".css") && !h.starts_with(['/', '\\']) && !h.contains(':')) else { continue };
        let Some(sheet) = path.parent().map(|d| d.join(unescape(href).replace("%20", " "))).filter(|p| p.metadata().is_ok_and(|m| m.is_file() && m.len() < MOST)) else { continue };
        if out.len() as u64 > 2 * MOST { break }
        if let Ok(css) = std::fs::read_to_string(sheet) { out.push_str(&css); out.push('\n'); }
    }
    at = 0;
    while let Some(i) = find_ci(html, "<style", at) {
        let from = (tag_end(html.as_bytes(), i + 6) + 1).min(html.len());
        let to = find_ci(html, "</style", from).unwrap_or(html.len());
        out.push_str(&html[from..to]);
        out.push('\n');
        at = to;
    }
    out
}

pub fn from_source(source: &str, o: &ExtractOptions) -> Extraction {
    let meta = DocMeta { title: title(source), doi: meta_doi(source), ..Default::default() };
    let marked = marked(source, &HashSet::new(), true);
    paginate::from_text(marked.text, &marked.headings, meta, &o.limits)
}

/// `<meta name="citation_doi">` : ce que les éditeurs posent dans la page d'un article.
fn meta_doi(html: &str) -> Option<String> {
    let mut at = 0;
    while let Some(tag) = find_ci(html, "<meta", at) {
        at = tag_end(html.as_bytes(), tag + 5);
        let body = &html[tag + 5..at];
        if attribute("name", body).is_some_and(|n| ["citation_doi", "dc.identifier", "prism.doi"].iter().any(|k| n.eq_ignore_ascii_case(k)))
            && let Some(doi) = attribute("content", body).and_then(cite::doi) { return Some(doi); }
    }
    None
}

/// `<meta charset=…>`, dans le premier kilo-octet comme le veut la norme, un peu plus par prudence.
pub fn charset(data: &[u8]) -> Option<String> {
    let head = String::from_utf8_lossy(&data[..data.len().min(4096)]);
    let rest = head[find_ci(&head, "charset=", 0)? + 8..].trim_start_matches(['"', '\'', ' ']);
    Some(rest.chars().take_while(|c| c.is_ascii_alphanumeric() || "-_:".contains(*c)).collect())
}

/// Recherche sans casse d'un motif ASCII.
pub fn find_ci(hay: &str, needle: &str, from: usize) -> Option<usize> {
    let (h, n) = (hay.as_bytes(), needle.as_bytes());
    (from..(h.len() + 1).saturating_sub(n.len())).find(|&i| h[i].eq_ignore_ascii_case(&n[0]) && h[i..i + n.len()].eq_ignore_ascii_case(n))
}

pub fn title(html: &str) -> Option<String> {
    let open = find_ci(html, "<title", 0)?;
    let start = open + html[open..].find('>')? + 1;
    let end = find_ci(html, "</title", start)?;
    Some(squeeze(&unescape(&html[start..end])).replace('\n', " ")).filter(|t| !t.is_empty())
}

/// Tient la place d'un repère pendant la mise au propre. Unicode réserve ce code : aucun texte ne le porte.
const MARK: char = '\u{FDD0}';
enum Mark { Open(u8), Close, Anchor(String), Event(Event) }

/// Un texte et les endroits où l'on peut vouloir aller.
#[derive(Default)]
pub struct Marked { pub text: String, pub headings: Vec<Heading>, pub anchors: HashMap<String, usize>, events: Vec<(usize, Event)> }

pub fn to_text(html: &str) -> String { to_marked(html, &HashSet::new()).text }

/// `ids` : les ancres dont on veut la position (celles d'une table des matières).
pub fn to_marked(html: &str, ids: &HashSet<String>) -> Marked { marked(html, ids, false) }

/// `page` : une page web, dont on garde aussi la mise en page. Un livre ou un courriel n'en a pas l'usage.
fn marked(html: &str, ids: &HashSet<String>, page: bool) -> Marked {
    if html.contains(MARK) { return marked(&html.replace(MARK, ""), ids, page); }
    let (raw, marks) = strip(html, ids, page);
    let (text, at) = squeeze_marked(&unescape(&raw));
    let mut out = Marked::default();
    let mut title: Option<(u8, usize)> = None;
    let end = |out: &mut Marked, title: Option<(u8, usize)>, at: usize| if let Some((level, offset)) = title {
        out.headings.push(Heading { offset, level, title: text[offset..at].into() });
    };
    for (mark, offset) in marks.into_iter().zip(at) {
        match mark {
            Mark::Anchor(id) => { out.anchors.entry(id).or_insert(offset); }
            Mark::Open(level) => { end(&mut out, title.take(), offset); title = Some((level, offset)); }
            Mark::Close => end(&mut out, title.take(), offset),
            Mark::Event(e) => out.events.push((offset, e)),
        }
    }
    end(&mut out, title, text.len());
    out.text = text;
    out
}

fn strip(html: &str, ids: &HashSet<String>, page: bool) -> (String, Vec<Mark>) {
    let mut marks = Vec::new();
    // Où commence le titre ouvert : son numéro, seul dans son `<span>`, se sépare du premier mot.
    let mut heading = None;
    let bytes = html.as_bytes();
    let mut out = String::with_capacity(html.len() / 2);
    let (mut i, mut link) = (0, None::<(String, usize)>);
    while i < bytes.len() {
        let Some(lt) = html[i..].find('<').map(|n| i + n) else { out.push_str(&html[i..]); break };
        out.push_str(&html[i..lt]);
        let rest = &html[lt..];
        if rest.starts_with("<!--") { i = rest.find("-->").map_or(html.len(), |n| lt + n + 3); continue; }
        if let Some(body) = rest.strip_prefix("<![CDATA[") {
            let n = body.find("]]>");
            out.push_str(&body[..n.unwrap_or(body.len())]);
            i = n.map_or(html.len(), |n| lt + 9 + n + 3);
            continue;
        }
        // « a < b » : seuls une lettre, « / » suivi d'une lettre, « ! » et « ? » ouvrent une balise.
        let closing = rest[1..].starts_with('/');
        let name_at = 1 + usize::from(closing);
        if !rest[name_at..].starts_with(|c: char| c.is_alphabetic() || !closing && (c == '!' || c == '?')) {
            out.push('<');
            i = lt + 1;
            continue;
        }
        let name_len = rest[name_at..].find(|c: char| !c.is_alphanumeric()).unwrap_or(rest.len() - name_at);
        let tag = rest[name_at..name_at + name_len].to_lowercase();
        let (body_at, end) = (lt + name_at + name_len, tag_end(bytes, lt + name_at + name_len));
        i = (end + 1).min(html.len());
        if !closing && (tag == "script" || tag == "style") {
            i = past(html, &tag, i);
            continue;
        }
        if page && !closing {
            // Ce qui se manie sans se lire : une liste de choix, un bouton.
            if (tag == "select" || tag == "button") && let Some(end) = find_ci(html, &format!("</{tag}"), i) { i = past(html, &tag, end); continue; }
            // KaTeX écrit chaque formule trois fois : en MathML, en TeX, en morceaux. Le TeX suffit.
            if tag == "math" && let Some((tex, end)) = tex_of(html, &html[body_at..end], i) { out.push_str(&tex); i = end; continue; }
            if tag == "span" && attribute("class", &html[body_at..end]).is_some_and(|c| c.split_whitespace().any(|c| c == "katex-html")) {
                i = past_nested(html, "span", i);
                continue;
            }
        }
        if tag == "a" {
            if let Some(pending) = link.take() { close_link(pending, &mut out); }
            if !closing { link = attribute("href", &html[body_at..end]).and_then(searchable).map(|t| (t.to_string(), out.len())); }
        }
        let level = tag.strip_prefix('h').and_then(|n| n.parse::<u8>().ok()).filter(|n| (1..=6).contains(n));
        if let Some(level) = level {
            marks.push(if closing { Mark::Close } else { Mark::Open(level) });
            out.push(MARK);
            heading = (!closing).then_some(out.len());
        }
        if page && closing && tag == "span" && heading.is_some_and(|h| numbered(&out[h..])) && html[i..].starts_with(char::is_alphabetic) { out.push(' '); }
        if BLOCKS.contains(&tag.as_str()) { out.push('\n'); }
        if page {
            for e in layout::events(&tag, closing, &html[body_at..end], || html[lt..past_nested(html, "svg", i)].into()) {
                match e {
                    // Le titre d'un encadré que le style écrit devant lui : du texte, qu'on lit et qu'on cherche.
                    layout::Found::Title(t) => {
                        out.push('\n');
                        for (e, t) in [(Event::Start("term", layout::Tag::Term), t), (Event::End("term"), "")] { marks.push(Mark::Event(e)); out.push(MARK); out.push_str(t); out.push_str(if t.is_empty() { "" } else { "\n" }); }
                    }
                    layout::Found::Event(e) => { marks.push(Mark::Event(e)); out.push(MARK); }
                }
            }
        }
        if !ids.is_empty() && !closing {
            let body = &html[body_at..end];
            for id in ["id", "name"].iter().filter_map(|a| attribute(a, body)).filter(|id| ids.contains(*id)) {
                marks.push(Mark::Anchor(id.into()));
                out.push(MARK);
            }
        }
    }
    if let Some(pending) = link { close_link(pending, &mut out); }
    (out, marks)
}

/// Après `</tag>`, d'où qu'on parte dans l'élément.
fn past(html: &str, tag: &str, from: usize) -> usize {
    find_ci(html, &format!("</{tag}"), from).and_then(|c| Some(c + html[c..].find('>')? + 1)).unwrap_or(html.len())
}

/// Le même, quand l'élément en contient de son nom.
fn past_nested(html: &str, tag: &str, from: usize) -> usize {
    let (open, close) = (format!("<{tag}"), format!("</{tag}"));
    let (mut at, mut depth) = (from, 1);
    while depth > 0 {
        let Some(end) = find_ci(html, &close, at) else { return html.len() };
        let mut inner = at;
        while let Some(o) = find_ci(&html[..end], &open, inner) { depth += 1; inner = o + open.len(); }
        depth -= 1;
        at = past(html, tag, end);
    }
    at
}

/// Le TeX qu'un `<math>` garde en annotation, entre les marques d'une formule, et la fin de l'élément.
fn tex_of(html: &str, body: &str, from: usize) -> Option<(String, usize)> {
    let end = past(html, "math", from);
    let at = find_ci(&html[..end], "application/x-tex", from)?;
    let start = at + html[at..end].find('>')? + 1;
    let tex = html[start..start + html[start..end].find('<')?].trim();
    let (open, close) = if attribute("display", body).is_some_and(|d| d.eq_ignore_ascii_case("block")) { ("\\[", "\\]") } else { ("\\(", "\\)") };
    (!tex.is_empty()).then(|| (format!("{open}{tex}{close}"), end))
}

/// « 1.2 », « 3. » : le numéro d'un titre, et rien d'autre.
fn numbered(text: &str) -> bool {
    let text = text.trim_matches(|c: char| c == MARK || c.is_whitespace());
    text.starts_with(|c: char| c.is_ascii_digit()) && text.chars().all(|c| c.is_ascii_digit() || c == '.' || c == MARK)
}

/// Le « > » qui ferme la balise, sans se prendre à ceux des valeurs entre guillemets.
fn tag_end(bytes: &[u8], from: usize) -> usize {
    let mut quote = 0;
    for (i, &b) in bytes.iter().enumerate().skip(from) {
        match b {
            _ if quote != 0 => if b == quote { quote = 0 },
            b'"' | b'\'' => quote = b,
            b'>' => return i,
            _ => {}
        }
    }
    bytes.len()
}

fn searchable(href: &str) -> Option<&str> {
    let href = href.trim();
    SCHEMES.iter().any(|s| href.len() > s.len() && find_ci(&href[..href.floor_char_boundary(s.len())], s, 0) == Some(0)).then_some(href)
}

/// L'adresse d'un lien suit son texte, sauf quand elle le répète.
fn close_link((target, start): (String, usize), out: &mut String) {
    let bare = |s: &str| {
        let s = s.to_lowercase();
        SCHEMES.iter().find_map(|p| s.strip_prefix(p)).unwrap_or(&s).trim_end_matches('/').to_string()
    };
    let label = squeeze(&unescape(&out[start..]));
    if label.is_empty() { out.extend([" ", &target, " "]); }
    else if bare(&label) != bare(&unescape(&target)) { out.extend([" (", &target, ")"]); }
}

pub fn attribute<'a>(name: &str, body: &'a str) -> Option<&'a str> {
    let mut rest = body;
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == '/');
        let n = rest.find(|c: char| c.is_whitespace() || c == '=' || c == '/').unwrap_or(rest.len());
        if n == 0 { return None; }
        let attr = &rest[..n];
        rest = rest[n..].trim_start();
        let Some(after) = rest.strip_prefix('=') else { continue };
        rest = after.trim_start();
        let value;
        if let Some(quote) = rest.chars().next().filter(|c| *c == '"' || *c == '\'') {
            let end = rest[1..].find(quote).map_or(rest.len(), |e| e + 1);
            value = &rest[1..end];
            rest = rest.get(end + 1..).unwrap_or("");
        } else {
            let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
            value = &rest[..end];
            rest = &rest[end..];
        }
        if attr.eq_ignore_ascii_case(name) { return Some(value); }
    }
}

pub fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        rest = &rest[amp + 1..];
        let name = rest[..rest.floor_char_boundary(32)].split_once(';').map(|(n, _)| n);
        match name.and_then(|n| Some((n, entity(n)?))) {
            Some((n, value)) => { out.push_str(&value); rest = &rest[n.len() + 1..]; }
            None => out.push('&'),
        }
    }
    out + rest
}

fn entity(name: &str) -> Option<String> {
    let Some(number) = name.strip_prefix('#') else {
        // Un trait d'union conditionnel couperait le mot dans l'index.
        if name == "shy" { return Some(String::new()); }
        // (La table de quick-xml tronque les lettres grecques.)
        let whole = format!("&{name};");
        let text = html_escape::decode_html_entities(&whole);
        return (text != whole).then(|| text.into_owned());
    };
    let code = match number.strip_prefix(['x', 'X']) { Some(hex) => u32::from_str_radix(hex, 16), None => number.parse() }.ok()?;
    let c = char::from_u32(code)?;
    Some(if c == MARK || c < ' ' && !"\t\n\r".contains(c) { '\u{FFFD}' } else { c }.into())
}

/// Suites de blancs réduites : une espace, ou deux retours au plus.
pub fn squeeze(text: &str) -> String { squeeze_marked(text).0 }

/// Rend aussi la position de chaque repère : celle du caractère lisible qui le suit.
fn squeeze_marked(text: &str) -> (String, Vec<usize>) {
    let (mut marks, mut placed) = (Vec::new(), 0);
    let mut out = String::with_capacity(text.len());
    let (mut newlines, mut space) = (0, false);
    for c in text.chars() {
        match c {
            '\n' | '\r' => { newlines += 1; space = false; }
            ' ' | '\t' | '\u{A0}' => space = true,
            '\u{AD}' => {}
            MARK => marks.push(0),
            _ => {
                if !out.is_empty() {
                    if newlines > 0 { out.push_str(&"\n\n"[..newlines.min(2)]); } else if space { out.push(' '); }
                }
                (newlines, space) = (0, false);
                while placed < marks.len() { marks[placed] = out.len(); placed += 1; }
                out.push(c);
            }
        }
    }
    marks[placed..].fill(out.len());
    (out, marks)
}

#[cfg(test)]
mod tests {
    use super::to_text as t;

    #[test]
    fn liens() {
        assert_eq!(t("<p>Voir <a href=\"https://doi.org/10.1000/xyz\">Article</a>.</p>"), "Voir Article (https://doi.org/10.1000/xyz).");
        assert_eq!(t("<a class=x href=mailto:marie@exemple.fr>Écrire</a>"), "Écrire (mailto:marie@exemple.fr)");
        assert_eq!(t("<A HREF=\"doi:10.1000/182\">manuel</A>"), "manuel (doi:10.1000/182)");
        assert_eq!(t("<a href=\"https://ex.org/?a=1&amp;b=2\">requête</a>"), "requête (https://ex.org/?a=1&b=2)");
        for (html, same) in [("<a href=\"#s\">plus bas</a>", "plus bas"), ("<a href=\"javascript:void(0)\">ouvrir</a>", "ouvrir"),
            ("<a data-href=\"https://ex.org\">rien</a>", "rien"), ("<a href=\"https://exemple.org/\">exemple.org</a>", "exemple.org"),
            ("<a href=\"https://\">vide</a>", "vide")] { assert_eq!(t(html), same); }
        assert_eq!(t("<p>avant<a href=\"https://ex.org/x\"></a>après</p>"), "avant https://ex.org/x après");
    }
    #[test]
    fn titres_et_ancres() {
        let ids = ["fin".to_string()].into();
        let m = super::to_marked("<p>avant\u{FDD0}</p><h1 class=a>Un <i>deux</i></h1>\n<p>corps &#xFDD0;</p><h2><a id=fin></a>Trois</h2> reste<h3>", &ids);
        assert_eq!(m.text, "avant\n\nUn deux\n\ncorps \u{FFFD}\n\nTrois\nreste");
        let titles: Vec<_> = m.headings.iter().map(|h| (h.level, h.title.trim(), m.text[h.offset..].starts_with(&h.title))).collect();
        assert_eq!(titles, [(1, "Un deux", true), (2, "Trois", true), (3, "", true)]);
        assert!(m.text[m.anchors["fin"]..].starts_with("Trois"));
    }
    /// Les blocs d'une page : ce qu'ils sont, et leur texte.
    fn laid(html: &str) -> Vec<(super::Kind, String)> {
        let p = super::layout(html, &Default::default());
        p.iter().flat_map(|p| p.blocks.iter().map(|b| (b.kind.clone(), p.text[b.range.clone()].to_owned()))).collect()
    }
    #[test]
    fn mise_en_page() {
        use super::Kind::*;
        let html = "<h2><span class=n>1.2</span>Le dépôt</h2><p>Un\nmot.<ul><li>gravier<li>sable<ol start=3><li>fin<li>moyen</ol></ul>\
            <div data-titre=\"Piège &amp; détour\"><p>Attention.</p></div><details><summary>Preuve</summary>Voilà.</details><hr><pre>a\n b</pre>";
        assert_eq!(laid(html), [(Heading(2), "1.2 Le dépôt".into()), (Paragraph, "Un\nmot.".into()), (Item(None), "gravier".into()), (Item(None), "sable".into()),
            (Item(Some(3)), "fin".into()), (Item(Some(4)), "moyen".into()), (Term, "Piège & détour".into()), (Paragraph, "Attention.".into()),
            (Term, "Preuve".into()), (Paragraph, "Voilà.".into()), (Rule, String::new()), (Code, "a\nb".into())]);
        let p = super::layout(html, &Default::default()).remove(0);
        assert_eq!(p.blocks.iter().map(|b| (b.indent, b.boxes.len())).collect::<Vec<_>>(), [(0, 0), (0, 0), (1, 0), (1, 0), (2, 0), (2, 0), (0, 1), (0, 1), (0, 1), (0, 1), (0, 0), (0, 0)]);
        assert_ne!(p.blocks[6].boxes, p.blocks[8].boxes);
        assert_eq!(p.text, super::from_source(html, &Default::default()).pages[0].text);
        // « CO₂ » n'est pas un numéro de titre.
        assert_eq!(laid("<h1>CO<sub>2</sub>dissous</h1>")[0].1, "CO2dissous");
    }
    #[test]
    fn tableaux_d_une_page() {
        let cells = |html: &str| laid(html).into_iter().map(|(k, t)| match k { super::Kind::Cell { row, column, head, .. } => format!("{row}.{column}{} {t}", if head { "*" } else { "" }), k => format!("{k:?} {t}") }).collect::<Vec<_>>();
        assert_eq!(cells("<table><caption>Relevé</caption><tr><th>Site<th>pH</tr><tr><td rowspan=2>Berge<td>7,1</tr><tr><td>7,4</table>fin"),
            ["Caption Relevé", "1.0* Site", "1.1* pH", "2.0 Berge", "2.1 7,1", "3.1 7,4", "Paragraph fin"]);
        assert_eq!(cells("<table><tr><td colspan=2>a</td><td>b</td></tr></table>"), ["1.0 a", "1.2 b"]);
        // Un tableau qui en contient un autre ne sert qu'à placer.
        assert_eq!(cells("<table><tr><td>menu</td><td><table><tr><td>x</td></tr></table></td></tr></table>"), ["Paragraph menu", "1.0 x"]);
    }
    #[test]
    fn styles_et_figures_d_une_page() {
        use super::Style::*;
        let html = "<p>Le <b>lit <i>mineur</i> </b>, <code>x</code><br>H<sub>2</sub>O <span class=\"src\">cours, p. 2</span></b>, <span>fin</span>.</p><figure><svg width=\"300\"><title>Plan</title><text>amont</text>\n<text>aval</text></svg><figcaption>Figure 1</figcaption></figure><svg width=16><text>ico</text></svg>";
        let p = super::layout(html, &Default::default()).remove(0);
        assert_eq!(p.blocks[0].styles.iter().map(|(r, s)| (&p.text[r.clone()], *s)).collect::<Vec<_>>(), [("lit mineur", Strong), ("mineur", Emphasis), ("x", Code), ("2", Subscript), ("cours, p. 2", Small)]);
        assert_eq!(p.blocks[0].breaks.iter().map(|b| &p.text[*b..*b + 1]).collect::<Vec<_>>(), ["H"]);
        let super::Kind::Figure(svg) = &p.blocks[1].kind else { panic!("{:?}", p.blocks) };
        assert!(svg.starts_with("<svg width") && svg.ends_with("</svg>"));
        assert_eq!(&p.text[p.blocks[1].range.clone()], "Plan\namont\naval");
        assert_eq!(p.blocks[2].kind, super::Kind::Caption);
        assert_eq!(p.blocks.len(), 4);
    }
    #[test]
    fn images_d_une_page() {
        let html = "<p>Avant <img src=\"plan%201.png?v=2\" width=300> après</p><img alt=vide><svg width=90><image href=x /></svg>";
        let k = laid(html);
        assert_eq!(k[..3], [(super::Kind::Paragraph, "Avant".into()), (super::Kind::Picture("plan%201.png?v=2".into(), Some(300)), String::new()), (super::Kind::Paragraph, "après".into())]);
        // Le texte de l'index ne change pas.
        assert_eq!(super::from_source("<p>Avant <img src=a.png> après</p>", &Default::default()).pages[0].text, super::layout("<p>Avant <img src=a.png> après</p>", &Default::default())[0].text);
        let dir = tempfile::tempdir().unwrap();
        let page = dir.path().join("cours.html");
        let raster = crate::Raster { width: 4, height: 2, pixels: vec![200; 24] };
        std::fs::write(dir.path().join("plan 1.png"), raster.png().unwrap()).unwrap();
        assert!(matches!(super::drawing(&page, "plan%201.png?v=2", 2), Some(super::Drawing::Pixels(r, [4, 2])) if (r.width, r.height) == (2, 1)));
        assert!(matches!(super::drawing(&page, "data:image/svg+xml,%3C?xml version='1.0'?%3E%3Csvg/%3E", 9), Some(super::Drawing::Svg(s)) if s == "<svg/>"));
        assert!(matches!(super::drawing(&page, "data:image/svg+xml;base64,PHN2Zy8+", 9), Some(super::Drawing::Svg(s)) if s == "<svg/>"));
        for s in ["https://exemple.fr/plan%201.png", "//exemple.fr/a.png", "/etc/hostname", "absente.png", "", "data:", "data:image/png;base64,AAAA", "."] { assert!(super::drawing(&page, s, 9).is_none(), "{s}"); }
    }
    #[test]
    fn formules_de_katex_et_reglages() {
        let katex = "<span class=\"katex\"><span class=\"katex-mathml\"><math><semantics><mrow><mi>x</mi></mrow><annotation encoding=\"application/x-tex\">x &lt; 1</annotation></semantics></math></span>\
            <span class=\"katex-html\" aria-hidden=true><span><span>x</span><span>&lt;1</span></span></span></span>";
        let text = |h: &str| super::from_source(h, &Default::default()).pages.remove(0).text;
        assert_eq!(text(&format!("<p>Si {katex}, stop.</p>")), "Si \\(x < 1\\), stop.");
        assert_eq!(text("<math display=block><annotation encoding=application/x-tex>y</annotation></math>"), "\\[y\\]");
        assert_eq!(text("<label>Débit <select><option>fort<option>faible</select></label><button>Tirer</button> fin<button>"), "Débit fin");
    }
    #[test]
    fn un_paragraphe_coupe_entre_deux_pages() {
        let mut o = crate::ExtractOptions::default();
        o.limits.page_split_chars = 40;
        let pages = super::layout(&format!("<ul><li><b>{}</b></li></ul><p>fin</p>", "berge ".repeat(12)), &o);
        assert!(pages.len() > 1);
        for p in &pages { for b in &p.blocks { assert!(p.text.get(b.range.clone()).is_some()); assert!(b.styles.iter().all(|s| s.0.end <= p.text.len())); } }
        assert!(matches!((&pages[0].blocks[0].kind, &pages[1].blocks[0].kind), (super::Kind::Item(None), super::Kind::Paragraph)));
        assert_eq!(pages.last().and_then(|p| p.blocks.last()).map(|b| b.kind.clone()), Some(super::Kind::Paragraph));
    }
    #[test]
    fn malformations() {
        assert_eq!(t("<a href=\"https://ex.org\">sans fin"), "sans fin (https://ex.org)");
        for html in ["<a href=\"https://ex.org>jamais", "<a href=", "<a =x href>", "<", "</", "<!", "<![CDATA[", "<script", "&", "&#", "&#x110000;", "<é", "<a href='é"] { t(html); }
        assert_eq!(t("si a < b et c > d"), "si a < b et c > d");
        assert_eq!(t("avant<!-- jamais fermé"), "avant");
    }
    #[test]
    fn script_entites_blancs() {
        assert_eq!(t("<SCRIPT>if (a<b) x()</SCRIPT><p>&Eacute;t&eacute;&nbsp;&#233;&#xE9; &inconnu; R&D &alpha;</p>"), "Été éé &inconnu; R&D α");
        assert_eq!(t("<div>a</div>\n\n\n<div>b   c</div>"), "a\n\nb c");
        assert_eq!(t("a&#0;b"), "a\u{FFFD}b");
        assert_eq!(super::title("<html><TITLE lang=fr>\n L&apos;été </TITLE>").as_deref(), Some("L'été"));
    }
}
