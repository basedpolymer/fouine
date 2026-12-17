//! Texte brut, Markdown et code source.
use crate::{ExtractOptions, decode, guard, html, paginate::{self, Heading}};
use fouine_core::{DocMeta, Extraction, FouineError, Result};
use std::path::Path;

pub const DOCUMENTS: &[&str] = &["txt", "md", "markdown", "mkd", "mdx", "csv", "tsv", "tex", "json", "log"];
pub const SOURCES: &[&str] = &[
    "js", "mjs", "cjs", "jsx", "ts", "tsx", "vue", "svelte", "java", "kt", "kts", "scala", "groovy", "gradle",
    "c", "cc", "cpp", "cxx", "h", "hh", "hpp", "m", "mm", "cmake", "swift", "py", "pyi", "rb", "rs", "go", "php",
    "pl", "pm", "lua", "r", "cs", "fs", "vb", "sql", "graphql", "proto", "sh", "bash", "zsh", "fish", "ps1", "bat",
    "cmd", "dockerfile", "css", "scss", "sass", "less", "yaml", "yml", "toml", "ini", "cfg", "conf", "properties",
    "rst", "adoc", "asciidoc", "org", "textile",
];
const MAX_RUN: usize = 2_000;
const MAX_MEAN_LINE: usize = 1_000;
const JSON_PROBE: usize = 4 << 20;

/// Le texte décodé, sans lire au-delà de ce que le plafond laisserait garder.
pub fn load(path: &Path, o: &ExtractOptions) -> Result<(String, bool)> {
    let (data, more) = guard::read_up_to(path, o.limits.max_text_bytes.saturating_mul(2))?;
    Ok((decode::decode_or_fail(&data, None)?, more))
}

fn finish(text: String, headings: &[Heading], more: bool, o: &ExtractOptions) -> Extraction {
    let mut out = paginate::from_text(text, headings, DocMeta::default(), &o.limits);
    if more && out.meta.note.is_none() { paginate::add_note(&mut out.meta, "end of the file not read (file too long)"); }
    out
}

pub fn read_document(path: &Path, ext: &str, o: &ExtractOptions) -> Result<Extraction> {
    let (mut text, more) = load(path, o)?;
    let run = decode::longest_run(&text);
    // Un export JSON compacté est une syntaxe, pas un vidage de données.
    if run >= MAX_RUN && !(text.len() <= JSON_PROBE && serde_json::from_str::<serde::de::IgnoredAny>(&text).is_ok()) {
        return Err(FouineError::Skipped(format!("no readable text: {run}-character run without a space — data dump?")));
    }
    let headings = match ext {
        "md" | "markdown" | "mkd" | "mdx" => { text = without_data_uris(text); markdown_headings(&text, 0) }
        "tex" => latex_headings(&text),
        _ => vec![],
    };
    Ok(finish(text, &headings, more, o))
}

/// Les titres « # … », hors des blocs de code. `base` décale les positions.
pub fn markdown_headings(text: &str, base: usize) -> Vec<Heading> {
    let (mut out, mut offset, mut fence) = (Vec::new(), base, None::<&str>);
    for line in text.split_inclusive('\n') {
        let body = line.trim();
        let mark = ["```", "~~~"].into_iter().find(|m| body.starts_with(m));
        let level = body.len() - body.trim_start_matches('#').len();
        if mark.is_some() && (fence.is_none() || fence == mark) { fence = if fence.is_some() { None } else { mark }; }
        else if fence.is_none() && (1..=6).contains(&level) && body[level..].starts_with([' ', '\t']) && !line.starts_with("    ") {
            out.push(Heading { offset, level: level as u8, title: body[level..].trim_end_matches('#').trim().into() });
        }
        offset += line.len();
    }
    out
}

fn latex_headings(text: &str) -> Vec<Heading> {
    let mut out = Vec::new();
    for (offset, _) in text.match_indices('\\') {
        let rest = &text[offset + 1..];
        let Some((level, rest)) = [("part", 1), ("chapter", 1), ("section", 2), ("subsection", 3), ("subsubsection", 4)].iter()
            .find_map(|(name, level)| Some((*level, rest.strip_prefix(name)?.trim_start_matches('*').strip_prefix('{')?))) else { continue };
        let mut depth = 1;
        let end = rest.char_indices().take(500).find(|(_, c)| { depth += i32::from(*c == '{') - i32::from(*c == '}'); depth == 0 });
        if let Some((end, _)) = end { out.push(Heading { offset, level, title: rest[..end].into() }); }
    }
    // Un article commence aux sections : le niveau le plus haut présent vaut 1.
    let top = out.iter().map(|h| h.level).min().unwrap_or(1);
    for h in &mut out { h.level -= top - 1; }
    out
}

pub fn read_source(path: &Path, _ext: &str, o: &ExtractOptions) -> Result<Extraction> {
    let (text, more) = load(path, o)?;
    let name = path.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
    if name.ends_with(".min.js") || name.ends_with(".min.css") || mean_line(&text) > MAX_MEAN_LINE {
        return Err(FouineError::Skipped("minified source".into()));
    }
    Ok(finish(text, &[], more, o))
}

fn mean_line(text: &str) -> usize {
    let sample = &text[..text.floor_char_boundary(64_000)];
    let mut lines: Vec<usize> = sample.split('\n').map(|l| l.chars().count()).collect();
    if lines.len() > 1 { lines.pop(); } // la dernière est coupée par l'échantillon
    lines.iter().sum::<usize>() / lines.len()
}

/// Une image écrite en base 64 dans un Markdown : des pages entières de faux mots.
fn without_data_uris(text: String) -> String {
    let (mut out, mut at) = (String::new(), 0);
    while let Some(start) = html::find_ci(&text, "data:", at) {
        let end = text[start..].find(|c: char| c.is_whitespace() || matches!(c, ')' | '"' | '\'' | '>')).map_or(text.len(), |n| start + n);
        let keep = if text[start..end].contains(";base64,") { start + 5 } else { end };
        out.push_str(&text[at..keep]);
        at = end;
    }
    if at == 0 { return text; }
    out + &text[at..]
}

#[cfg(test)]
mod tests {
    use super::*;
    fn read(name: &str, content: &[u8]) -> Result<Extraction> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(name);
        std::fs::write(&path, content).unwrap();
        crate::extract(&path, name.rsplit('.').next().unwrap(), &ExtractOptions::default())
    }
    #[test]
    fn vidage_de_donnees_refuse_sauf_json() {
        assert!(matches!(read("a.txt", &[b'A'; 2_000]), Err(FouineError::Skipped(m)) if m.starts_with("no readable text: 2000-")));
        assert!(read("a.txt", format!("début {} fin", "b".repeat(1_999)).as_bytes()).is_ok());
        let rows = vec!["{\"sku\":\"REF-42\"}"; 600].join(",");
        assert!(read("a.json", format!("[{rows}]").as_bytes()).is_ok());
    }
    #[test]
    fn image_incorporee_au_markdown() {
        let md = format!("# Compte rendu\n\n![courbe](data:image/png;base64,{}) suite\n", "iVBORw0KGgo".repeat(2_000));
        let out = read("a.md", md.as_bytes()).unwrap();
        assert_eq!(out.page_count, 1);
        assert_eq!(out.pages[0].text, "# Compte rendu\n\n![courbe](data:) suite\n");
    }
    #[test]
    fn titres() {
        let chapters = |name, text: &str| read(name, text.as_bytes()).unwrap().meta.chapters.into_iter().map(|c| (c.level, c.title)).collect::<Vec<_>>();
        assert_eq!(chapters("a.md", "# Un #\n```sh\n# non\n```\n## Deux ﬁn\n#non\n"), [(1, "Un".into()), (2, "Deux fin".into())]);
        assert_eq!(chapters("a.tex", "\\section{L'\\emph{eau}}\n\\subsection*{Sel} \\sectionmark{x} \\section{ouvert"), [(1, "L'\\emph{eau}".into()), (2, "Sel".into())]);
    }
    #[test]
    fn source_minifiee() {
        let long = format!("var x={};", "a".repeat(4_000));
        assert_eq!(read("paquet.js", long.as_bytes()), Err(FouineError::Skipped("minified source".into())));
    }
    #[test]
    fn crlf_et_plafond_de_pages() {
        let out = read("a.txt", b"un\r\ndeux\rtrois").unwrap();
        assert_eq!(out.pages[0].text, "un\ndeux\ntrois");
        let mut o = ExtractOptions::default();
        (o.limits.page_split_chars, o.limits.max_split_pages) = (10, 3);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.txt");
        std::fs::write(&path, "mot ".repeat(100)).unwrap();
        let out = crate::extract(&path, "txt", &o).unwrap();
        assert_eq!((out.page_count, out.pages.len()), (3, 3));
        assert!(out.meta.note.unwrap().starts_with("pages beyond 3 dropped"));
    }
}
