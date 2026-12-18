//! Les petits formats de texte balisé : XML quelconque, plist, webarchive, carnets Jupyter, sous-titres.
use crate::{ExtractOptions, decode, guard, html, paginate::{self, Heading}, plain, xml::{self, GO, Node, STOP}};
use fouine_core::{DocMeta, Extraction, FouineError, Result};
use plist::Value;
use std::path::Path;

fn load(path: &Path, o: &ExtractOptions) -> Result<Vec<u8>> { Ok(guard::read_up_to(path, o.limits.max_text_bytes.saturating_mul(4))?.0) }

/// Le texte des NŒUDS ; les attributs sont des identifiants et des chemins. Mal formé : le texte brut.
pub fn read_xml(path: &Path, ext: &str, o: &ExtractOptions) -> Result<Extraction> {
    let data = load(path, o)?;
    let listed = if ext == "plist" { plist_text(&data, o.limits.max_text_bytes) } else { None };
    let text = match listed {
        Some(text) => text,
        None => match nodes(&data, o.limits.max_text_bytes) { Some(t) => t, None => decode::decode_or_fail(&data, None)? },
    };
    let text = tidy(&text);
    if text.is_empty() { return Err(FouineError::Skipped("no text".into())); }
    if !decode::plausible(&text) { return Err(FouineError::Extraction("implausible content (mojibake)".into())); }
    Ok(paginate::from_text(text, &[], DocMeta::default(), &o.limits))
}

fn nodes(data: &[u8], max: usize) -> Option<String> {
    let (mut out, mut code) = (String::new(), 0usize);
    xml::walk(data, |n| {
        match n {
            Node::Start("script" | "style", _) => code += 1,
            Node::End("script" | "style") => code = code.saturating_sub(1),
            Node::Text(t) if code == 0 => out.push_str(t),
            // Un fichier écrit sur une seule ligne collerait sinon tous ses mots.
            Node::End(_) => out.push('\n'),
            _ => {}
        }
        if out.len() > max { STOP } else { GO }
    }).ok().map(|()| out)
}

/// Lignes sans blancs autour, une ligne vide au plus entre deux.
fn tidy(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut blank = false;
    for line in text.lines().map(str::trim) {
        if line.is_empty() { blank = true; continue; }
        if !out.is_empty() { out.push_str(if blank { "\n\n" } else { "\n" }); }
        out.push_str(line);
        blank = false;
    }
    out
}

/// Au-delà, un plist binaire qui cite cent fois les mêmes objets ne s'étend plus.
const PLIST_EVENTS: usize = 10_000_000;

/// « clé : valeur », une par ligne, les clés d'un dictionnaire dans l'ordre. Lu comme une suite
/// d'événements, sans récursion : un emboîtement sans fond ne fait pas déborder la pile.
fn plist_text(data: &[u8], max: usize) -> Option<String> {
    use plist::stream::{Event, Reader};
    enum Node { Dict(Vec<(String, usize)>), Array(Vec<usize>), Leaf(String) }
    let mut nodes: Vec<Node> = vec![];
    // Les collections ouvertes, et la clé qui attend sa valeur dans un dictionnaire.
    let mut open: Vec<(usize, Option<String>)> = vec![];
    let mut root = None;
    let mut size = 0;
    for (n, event) in Reader::new(std::io::Cursor::new(data)).enumerate() {
        if n > PLIST_EVENTS || size > max { break }
        let event = event.ok()?;
        // Dans un dictionnaire, une chaîne sans clé en attente EST la clé.
        if let (Event::String(k), Some((parent, key @ None))) = (&event, open.last_mut()) && matches!(nodes[*parent], Node::Dict(_)) {
            *key = Some(k.to_string());
            continue;
        }
        let node = match event {
            Event::StartArray(_) => Some(Node::Array(vec![])),
            Event::StartDictionary(_) => Some(Node::Dict(vec![])),
            Event::EndCollection => { open.pop(); continue }
            Event::String(t) => Some(Node::Leaf(t.into_owned())),
            Event::Boolean(b) => Some(Node::Leaf(b.to_string())),
            Event::Integer(i) => Some(Node::Leaf(i.to_string())),
            Event::Real(r) => Some(Node::Leaf(r.to_string())),
            Event::Date(d) => Some(Node::Leaf(d.to_xml_format())),
            _ => None,
        };
        let container = matches!(node, Some(Node::Array(_) | Node::Dict(_)));
        let key = match open.last_mut() { Some((_, key)) => key.take(), None => None };
        let Some(node) = node else { continue };
        if let Node::Leaf(t) = &node { size += t.len(); }
        let id = nodes.len();
        nodes.push(node);
        match open.last() {
            None => root = root.or(Some(id)),
            Some((parent, _)) => match &mut nodes[*parent] {
                Node::Dict(entries) => entries.push((key.unwrap_or_default(), id)),
                Node::Array(items) => items.push(id),
                Node::Leaf(_) => {}
            },
        }
        if container { open.push((id, None)); }
    }
    let mut out = String::new();
    let mut todo: Vec<(usize, Option<&str>, usize)> = root.map(|r| (r, None, 0)).into_iter().collect();
    while let Some((id, key, depth)) = todo.pop() {
        if depth > 32 || out.len() > max { continue }
        match &nodes[id] {
            Node::Dict(entries) => {
                if let Some(k) = key { out.extend([k, " :\n"]); }
                let mut sorted: Vec<&(String, usize)> = entries.iter().collect();
                sorted.sort_by(|a, b| a.0.cmp(&b.0));
                todo.extend(sorted.into_iter().rev().map(|(k, child)| (*child, Some(k.as_str()), depth + 1)));
            }
            Node::Array(items) => {
                if let Some(k) = key { out.extend([k, " :\n"]); }
                todo.extend(items.iter().rev().map(|child| (*child, None, depth + 1)));
            }
            Node::Leaf(text) => {
                if let Some(k) = key { out.extend([k, " : "]); }
                out.extend([text.as_str(), "\n"]);
            }
        }
    }
    Some(out)
}

/// Peu profond et de taille raisonnable : une archive de Safari a trois niveaux et quelques objets.
fn shallow(data: &[u8]) -> bool {
    use plist::stream::{Event, Reader};
    let mut depth = 0usize;
    for (n, event) in Reader::new(std::io::Cursor::new(data)).enumerate() {
        match event {
            _ if n > 1_000_000 || depth > 64 => return false,
            Ok(Event::StartArray(_) | Event::StartDictionary(_)) => depth += 1,
            Ok(Event::EndCollection) => depth = depth.saturating_sub(1),
            Ok(_) => {}
            Err(_) => return true,
        }
    }
    true
}

/// La page principale d'une archive de Safari ; ses images et ses scripts restent dedans.
pub fn read_webarchive(path: &Path, _ext: &str, o: &ExtractOptions) -> Result<Extraction> {
    let bad = |e: String| FouineError::Extraction(format!("unreadable webarchive: {e}"));
    let data = load(path, o)?;
    // L'arbre se bâtit en s'appelant lui-même : on mesure d'abord, sans rien bâtir.
    if !shallow(&data) { return Err(bad("too deeply nested".into())) }
    let root = Value::from_reader(std::io::Cursor::new(data)).map_err(|e| bad(e.to_string()))?;
    let main = root.as_dictionary().and_then(|d| d.get("WebMainResource")?.as_dictionary());
    let body = main.and_then(|m| m.get("WebResourceData")?.as_data()).ok_or_else(|| bad("no main page".into()))?;
    let charset = main.and_then(|m| m.get("WebResourceTextEncodingName")?.as_string()).map(str::to_string).or_else(|| html::charset(body));
    Ok(html::from_source(&decode::decode_or_fail(body, charset.as_deref())?, o))
}

/// Les cellules dans l'ordre. Les sorties répètent le code, et pèsent des images en base 64.
pub fn read_notebook(path: &Path, _ext: &str, o: &ExtractOptions) -> Result<Extraction> {
    use serde_json::Value as Json;
    let bad = || FouineError::Extraction("not a Jupyter notebook".into());
    // Les sorties peuvent peser bien plus que le texte : le fichier entier est lu.
    let root: Json = serde_json::from_slice(&guard::read_up_to(path, 256 << 20)?.0).map_err(|_| bad())?;
    let (mut text, mut headings) = (String::new(), Vec::new());
    for cell in root.get("cells").and_then(Json::as_array).ok_or_else(bad)? {
        let kind = cell.get("cell_type").and_then(Json::as_str).unwrap_or("");
        if !matches!(kind, "markdown" | "code" | "raw") { continue; }
        let source = match cell.get("source") {
            Some(Json::String(s)) => s.clone(),
            Some(Json::Array(lines)) => {
                let lines: Vec<&str> = lines.iter().filter_map(Json::as_str).collect();
                lines.join(if lines.iter().any(|l| l.contains('\n')) { "" } else { "\n" })
            }
            _ => continue,
        };
        if source.trim().is_empty() { continue; }
        if !text.is_empty() { text.push_str("\n\n"); }
        if kind == "markdown" { headings.extend(plain::markdown_headings(&source, text.len())); }
        text.push_str(&source);
    }
    Ok(paginate::from_text(text, &headings, DocMeta::default(), &o.limits))
}

/// srt, vtt : les répliques seules, une par ligne.
pub fn read_subtitles(path: &Path, _ext: &str, o: &ExtractOptions) -> Result<Extraction> {
    let text = cues(&plain::load(path, o)?.0).join("\n");
    if text.is_empty() { return Err(FouineError::Skipped("empty subtitle file".into())); }
    Ok(paginate::from_text(text, &[] as &[Heading], DocMeta::default(), &o.limits))
}

fn cues(text: &str) -> Vec<String> {
    let (mut out, mut current, mut timed, mut aside) = (Vec::<String>::new(), Vec::<&str>::new(), false, false);
    let mut close = |lines: &mut Vec<&str>| {
        let cue = lines.drain(..).map(clean_cue).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" ");
        // Les sous-titres défilants répètent chaque réplique.
        if !cue.is_empty() && out.last() != Some(&cue) { out.push(cue); }
    };
    for line in text.lines().map(str::trim) {
        let word = line.split([' ', '\t']).next().unwrap_or("");
        if line.is_empty() {
            close(&mut current);
            (timed, aside) = (false, false);
        } else if line.contains("-->") {
            // Sans ligne vide entre deux répliques, la dernière ligne est le numéro de la suivante.
            if timed && current.last().is_some_and(|l| l.parse::<u32>().is_ok()) { current.pop(); }
            close(&mut current);
            (timed, aside) = (true, false);
        } else if !timed && (line.starts_with("WEBVTT") || matches!(word, "NOTE" | "STYLE" | "REGION")) { aside = true; }
        else if timed && !aside { current.push(line); }
    }
    close(&mut current);
    out
}

/// Sans les balises : `<i>`, `<v Roger>`, `{\an8}`.
fn clean_cue(line: &str) -> String {
    let (mut out, mut rest) = (String::new(), line);
    while let Some(at) = rest.find(['<', '{']) {
        let close = if rest[at..].starts_with('<') { '>' } else { '}' };
        let Some(end) = rest[at..].find(close) else { break };
        out.push_str(&rest[..at]);
        rest = &rest[at + end + 1..];
    }
    html::unescape(&(out + rest)).trim().into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::extract;
    fn first(name: &str, data: &[u8]) -> String { extract(name, data).unwrap().pages[0].text.clone() }

    #[test]
    fn xml_et_plist() {
        assert_eq!(first("a.xml", b"<r a='non'><x>un</x><x>deux &amp; trois</x><y>\n\n\n</y><z>fin</z></r>"), "un\ndeux & trois\n\nfin");
        assert_eq!(first("a.xml", "<r>mal formé <x></r> & tant pis".as_bytes()), "<r>mal formé <x></r> & tant pis");
        assert_eq!(extract("a.svg", b"<svg><path d='M0'/><style>a{}</style></svg>"), Err(FouineError::Skipped("no text".into())));
        let list = b"<?xml version='1.0'?><plist version='1.0'><dict><key>b</key><array><string>x</string><integer>3</integer></array><key>a</key><true/><key>d</key><data>AAAA</data></dict></plist>";
        assert_eq!(first("a.plist", list), "a : true\nb :\nx\n3");
        let mut binary = Vec::new();
        Value::from_reader(std::io::Cursor::new(list)).unwrap().to_writer_binary(&mut binary).unwrap();
        assert_eq!(first("a.plist", &binary), "a : true\nb :\nx\n3");
        for n in 0..binary.len() { let _ = extract("a.plist", &binary[..n]); }
    }
    #[test]
    fn webarchive() {
        let page = plist::Dictionary::from_iter([("WebResourceData", Value::Data(b"<title>T</title><p>\xE9t\xE9".to_vec())), ("WebResourceTextEncodingName", Value::String("iso-8859-1".into()))]);
        let mut data = Vec::new();
        Value::Dictionary(plist::Dictionary::from_iter([("WebMainResource", Value::Dictionary(page))])).to_writer_binary(&mut data).unwrap();
        let out = extract("a.webarchive", &data).unwrap();
        assert_eq!((out.pages[0].text.as_str(), out.meta.title.as_deref()), ("T\n\nété", Some("T")));
        assert!(extract("a.webarchive", b"<html>").is_err());
    }
    #[test]
    fn carnet() {
        let out = extract("a.ipynb", br##"{"cells":[{"cell_type":"markdown","source":["# Titre\n","texte"]},{"cell_type":"code","source":"# pas un titre","outputs":[{"text":"non"}]},{"cell_type":"code","source":[]}]}"##).unwrap();
        assert_eq!((out.pages[0].text.as_str(), out.meta.chapters.len()), ("# Titre\ntexte\n\n# pas un titre", 1));
        assert!(extract("a.ipynb", b"{}").is_err());
    }
    #[test]
    fn sous_titres() {
        assert_eq!(first("a.srt", "1\r\n00:00:01,000 --> 00:00:02,000\r\n<i>Bonjour</i>\r\n{\\an8}toi\r\n\r\n2\n00:00:02,000 --> 00:00:03,000\nBonjour toi\n3\n00:00:03,000 --> 00:00:04,000\n1 < 2 &amp; {\n".as_bytes()), "Bonjour toi\n1 < 2 & {");
        assert_eq!(first("a.vtt", b"WEBVTT Kind: x\nLang: fr\n\nSTYLE\n::cue{}\n\nNOTE non\n\nid-1\n00:01.000 --> 00:02.000 align:start\n<v Roger>NOTE bien\n"), "NOTE bien");
        assert!(matches!(extract("a.srt", b"rien\n"), Err(FouineError::Skipped(_))));
    }
}
