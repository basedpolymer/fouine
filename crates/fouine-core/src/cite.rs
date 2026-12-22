//! Citer : BibTeX pour un logiciel de bibliographie, Markdown pour relire ses passages.
use crate::query::{dates, place};
use crate::{Passage, schema, text};
use std::collections::HashSet;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Reference {
    pub title: Option<String>,
    /// Plusieurs auteurs : séparés par « ; », « & » ou « and ».
    pub author: Option<String>,
    pub doi: Option<String>,
    pub isbn: Option<String>,
    pub doc_date: Option<f64>,
    pub file_name: String,
}

impl Reference {
    fn year(&self) -> Option<String> { self.doc_date.map(dates::day).and_then(|d| Some(d.split('-').next()?.to_owned())) }
    /// À défaut de titre, le nom du fichier sans son extension. Un titre que le logiciel a posé tout
    /// seul (« untitled », « Document1 », « Microsoft Word - x.docx ») n'en est pas un.
    pub fn display_title(&self) -> &str {
        self.title.as_deref().map(str::trim).filter(|t| !t.is_empty() && !placeholder(t)).unwrap_or_else(|| schema::strip_extension(&self.file_name))
    }
    fn authors(&self) -> Vec<String> {
        self.author.as_deref().unwrap_or("").replace(" and ", ";").replace(" et ", ";").split([';', '&', '\n'])
            .map(|a| a.trim().to_owned()).filter(|a| !a.is_empty()).collect()
    }
    /// `atkins2014`, sinon le premier long mot du titre.
    fn key(&self) -> String {
        let surname = self.authors().first().map(|a| match a.split_once(',') {
            Some((last, _)) => last.to_owned(),
            None => a.split_whitespace().next_back().unwrap_or("").to_owned(),
        });
        let word = |s: &str| text::fold(s).replace('œ', "oe").replace('æ', "ae").chars().filter(char::is_ascii_alphanumeric).collect::<String>();
        let base = surname.map(|s| word(&s)).filter(|s| !s.is_empty()).or_else(|| {
            text::words(self.display_title()).map(word).filter(|w| w.len() > 3).max_by_key(|w| (w.len(), std::cmp::Reverse(w.clone())))
        }).unwrap_or_else(|| "document".into());
        base + &self.year().unwrap_or_default()
    }
}

/// Une entrée par référence : `@article` avec un DOI, `@book` avec un ISBN, sinon `@misc`.
/// Deux références identiques n'en font qu'une.
pub fn bibtex(references: &[Reference]) -> String {
    let (mut keys, mut seen, mut out) = (HashSet::new(), Vec::new(), String::new());
    for r in references {
        if seen.contains(&r) { continue }
        seen.push(r);
        let base = r.key();
        // atkins2014, atkins2014b, atkins2014c…
        let key = std::iter::once(base.clone()).chain(('b'..='z').map(|c| format!("{base}{c}"))).chain((27..).map(|n| format!("{base}-{n}")))
            .find(|k| !keys.contains(k)).unwrap();
        keys.insert(key.clone());
        let kind = if r.isbn.is_some() { "book" } else if r.doi.is_some() { "article" } else { "misc" };
        let mut fields = vec![("title", format!("{{{}}}", escape(r.display_title())))];
        if !r.authors().is_empty() { fields.push(("author", r.authors().iter().map(|a| escape(a)).collect::<Vec<_>>().join(" and "))); }
        fields.extend(r.year().map(|y| ("year", y)));
        fields.extend(r.doi.clone().map(|d| ("doi", d)));
        fields.extend(r.isbn.clone().map(|i| ("isbn", i)));
        out += &format!("@{kind}{{{key},\n");
        for (k, v) in fields { out += &format!("  {k} = {{{v}}},\n"); }
        out += "}\n\n";
    }
    out.truncate(out.trim_end().len());
    if !out.is_empty() { out.push('\n'); }
    out
}

/// Les accents restent (UTF-8) ; une accolade seule casserait le fichier.
fn escape(s: &str) -> String {
    let mut out = String::new();
    for c in s.split_whitespace().collect::<Vec<_>>().join(" ").chars() {
        match c {
            '&' | '%' | '$' | '#' | '_' => { out.push('\\'); out.push(c); }
            '{' | '}' => {}
            '\\' => out += "\\textbackslash ",
            '~' => out += "\\textasciitilde ",
            '^' => out += "\\textasciicircum ",
            c => out.push(c),
        }
    }
    out
}

/// Les passages, document par document dans l'ordre reçu, pages croissantes.
pub fn markdown(passages: &[Passage]) -> String {
    let mut groups: Vec<(&Passage, Vec<&Passage>)> = Vec::new();
    for p in passages {
        match groups.iter_mut().find(|g| (&g.0.vol_uuid, &g.0.rel_path) == (&p.vol_uuid, &p.rel_path)) {
            Some(g) => g.1.push(p),
            None => groups.push((p, vec![p])),
        }
    }
    let mut out = String::new();
    for (first, mut list) in groups {
        let r = &first.reference;
        out += &format!("## {}\n\n", r.display_title());
        let mut line = r.authors();
        line.extend(r.year());
        line.extend(r.doi.as_ref().map(|d| format!("doi:{d}")));
        line.extend(r.isbn.as_ref().map(|i| format!("ISBN {i}")));
        line.push(format!("`{}`", r.file_name));
        out += &format!("{}\n\n", line.join(", "));
        list.sort_by_key(|p| (p.page, p.id));
        for p in list {
            for l in p.text.lines() { out += format!("> {}", l.trim()).trim_end(); out.push('\n'); }
            let label = p.page_label.clone().unwrap_or_else(|| p.page.to_string());
            let more = |sep: &str, x: &Option<String>| x.as_ref().map(|x| format!("{sep}{x}")).unwrap_or_default();
            out += &format!("\n— p. {label}{}{}\n\n", more(", ", &p.chapter), more(" · ", &p.topic));
            if let Some(n) = &p.note { out += &format!("{n}\n\n"); }
        }
    }
    out.truncate(out.trim_end().len());
    if !out.is_empty() { out.push('\n'); }
    out
}

/// « p. 12 » tel qu'on le cite, ou le moment d'un enregistrement. Une étiquette « Page 12 » dit déjà
/// le mot : « p. 12 » aussi.
pub fn locator(page: u32, label: Option<&str>, time: Option<u32>) -> String {
    let label = label.map(|l| match l.get(..5) { Some(p) if p.eq_ignore_ascii_case("page ") && !l[5..].trim().is_empty() => l[5..].trim(), _ => l });
    time.map_or_else(|| format!("p. {}", label.map_or_else(|| page.to_string(), str::to_owned)), place::clock)
}

fn placeholder(title: &str) -> bool {
    let t = title.to_lowercase();
    let document = t.strip_prefix("document").is_some_and(|n| n.trim().chars().all(|c| c.is_ascii_digit()));
    matches!(t.as_str(), "untitled" | "sans titre" | "titre" | "title" | "none" | "unknown") || document
        || ["microsoft word - ", "microsoft powerpoint - ", "microsoft excel - "].iter().any(|p| t.starts_with(p))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn une_etiquette_ne_repete_pas_page() {
        for (l, dit) in [("xii", "p. xii"), ("Page 12", "p. 12"), ("PAGE iv", "p. iv"), ("Page ", "p. Page "), ("Été 3", "p. Été 3")] {
            assert_eq!(locator(1, Some(l), None), dit);
        }
        assert_eq!((locator(3, None, None), locator(3, None, Some(61))), ("p. 3".into(), place::clock(61)));
    }
    #[test]
    fn un_titre_pose_par_le_logiciel_cede_au_nom_du_fichier() {
        let r = |t: &str| Reference { title: Some(t.into()), file_name: "herbier.pdf".into(), ..Default::default() };
        for t in ["untitled", "Untitled", "Document1", "document", "Microsoft Word - brouillon.docx", "  "] {
            assert_eq!(r(t).display_title(), "herbier", "{t}");
        }
        assert_eq!(r("Documents de 1923").display_title(), "Documents de 1923");
    }
    #[test]
    fn entrees_bibtex() {
        let r = Reference { title: Some("Chimie & {physique} 100 %".into()), author: Some("Peter Atkins; de Paula, Julio".into()),
            isbn: Some("9782804166519".into()), doc_date: Some(1_388_577_600.0), file_name: "a.pdf".into(), doi: None };
        let other = Reference { title: Some("Autre".into()), ..r.clone() };
        let out = bibtex(&[r.clone(), other, r, Reference { file_name: "Cours de réticulation.pdf".into(), ..Default::default() }]);
        assert_eq!(out, "@book{atkins2014,\n  title = {{Chimie \\& physique 100 \\%}},\n  author = {Peter Atkins and de Paula, Julio},\n  \
            year = {2014},\n  isbn = {9782804166519},\n}\n\n@book{atkins2014b,\n  title = {{Autre}},\n  author = {Peter Atkins and de Paula, Julio},\n  \
            year = {2014},\n  isbn = {9782804166519},\n}\n\n@misc{reticulation,\n  title = {{Cours de réticulation}},\n}\n");
        assert_eq!(bibtex(&[]), "");
    }
}
