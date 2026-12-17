//! HTML → texte. Rien n'est jamais demandé au réseau : les adresses sont du texte.
use crate::{ExtractOptions, cite, decode, guard, paginate::{self, Heading}};
use fouine_core::{DocMeta, Extraction, Result};
use std::{collections::{HashMap, HashSet}, path::Path};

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

pub fn from_source(source: &str, o: &ExtractOptions) -> Extraction {
    let meta = DocMeta { title: title(source), doi: meta_doi(source), ..Default::default() };
    let marked = to_marked(source, &HashSet::new());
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
enum Mark { Open(u8), Close, Anchor(String) }

/// Un texte et les endroits où l'on peut vouloir aller.
#[derive(Default)]
pub struct Marked { pub text: String, pub headings: Vec<Heading>, pub anchors: HashMap<String, usize> }

pub fn to_text(html: &str) -> String { to_marked(html, &HashSet::new()).text }

/// `ids` : les ancres dont on veut la position (celles d'une table des matières).
pub fn to_marked(html: &str, ids: &HashSet<String>) -> Marked {
    if html.contains(MARK) { return to_marked(&html.replace(MARK, ""), ids); }
    let (raw, marks) = strip(html, ids);
    let (text, at) = squeeze_marked(&unescape(&raw));
    let mut out = Marked::default();
    let mut marks = marks.into_iter().zip(at).peekable();
    while let Some((mark, offset)) = marks.next() {
        match mark {
            Mark::Anchor(id) => { out.anchors.entry(id).or_insert(offset); }
            Mark::Open(level) => {
                while let Some((Mark::Anchor(id), at)) = marks.next_if(|m| matches!(m.0, Mark::Anchor(_))) { out.anchors.entry(id).or_insert(at); }
                let end = marks.peek().map_or(text.len(), |m| m.1);
                out.headings.push(Heading { offset, level, title: text[offset..end].into() });
            }
            Mark::Close => {}
        }
    }
    out.text = text;
    out
}

fn strip(html: &str, ids: &HashSet<String>) -> (String, Vec<Mark>) {
    let mut marks = Vec::new();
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
            i = find_ci(html, &format!("</{tag}"), i).and_then(|c| Some(c + html[c..].find('>')? + 1)).unwrap_or(html.len());
            continue;
        }
        if tag == "a" {
            if let Some(pending) = link.take() { close_link(pending, &mut out); }
            if !closing { link = attribute("href", &html[body_at..end]).and_then(searchable).map(|t| (t.to_string(), out.len())); }
        }
        let level = tag.strip_prefix('h').and_then(|n| n.parse::<u8>().ok()).filter(|n| (1..=6).contains(n));
        if let Some(level) = level { marks.push(if closing { Mark::Close } else { Mark::Open(level) }); out.push(MARK); }
        if BLOCKS.contains(&tag.as_str()) { out.push('\n'); }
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
