//! Les petits formats de texte balisé : XML quelconque, plist, webarchive, carnets Jupyter, sous-titres.
use crate::{ExtractOptions, decode, guard, html, paginate::{self, Heading}, plain, xml::{self, GO, Node, STOP}};
use fouine_core::{DocMeta, Extraction, FouineError, Result};
use plist::Value;
use std::path::Path;

fn load(path: &Path, o: &ExtractOptions) -> Result<Vec<u8>> { Ok(guard::read_up_to(path, o.limits.max_text_bytes.saturating_mul(4))?.0) }

/// Le texte des NŒUDS ; les attributs sont des identifiants et des chemins. Mal formé : le texte brut.
pub fn read_xml(path: &Path, ext: &str, o: &ExtractOptions) -> Result<Extraction> {
    let data = load(path, o)?;
    let listed = if ext == "plist" { Value::from_reader(std::io::Cursor::new(&data)).ok() } else { None };
    let text = match listed {
        Some(value) => { let mut out = String::new(); render(&value, None, 0, o.limits.max_text_bytes, &mut out); out }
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

/// « clé : valeur », une par ligne.
fn render(value: &Value, key: Option<&str>, depth: usize, max: usize, out: &mut String) {
    if depth > 32 || out.len() > max { return; }
    let text = match value {
        Value::Dictionary(d) => {
            if let Some(k) = key { out.extend([k, " :\n"]); }
            let mut entries: Vec<_> = d.iter().collect();
            entries.sort_by_key(|e| e.0);
            for (k, v) in entries { render(v, Some(k), depth + 1, max, out); }
            return;
        }
        Value::Array(a) => {
            if let Some(k) = key { out.extend([k, " :\n"]); }
            for v in a { render(v, None, depth + 1, max, out); }
            return;
        }
        Value::String(s) => s.clone(),
        Value::Boolean(b) => b.to_string(),
        Value::Integer(n) => n.to_string(),
        Value::Real(n) => n.to_string(),
        Value::Date(d) => d.to_xml_format(),
        _ => return,
    };
    if let Some(k) = key { out.extend([k, " : "]); }
    out.extend([&text, "\n"]);
}

/// La page principale d'une archive de Safari ; ses images et ses scripts restent dedans.
pub fn read_webarchive(path: &Path, _ext: &str, o: &ExtractOptions) -> Result<Extraction> {
    let bad = |e: String| FouineError::Extraction(format!("unreadable webarchive: {e}"));
    let root = Value::from_reader(std::io::Cursor::new(load(path, o)?)).map_err(|e| bad(e.to_string()))?;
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
