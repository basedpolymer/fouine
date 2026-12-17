//! Ce que « page N » désigne quand ce n'est pas une page : une diapositive, une image rangée
//! après le texte, un moment d'un enregistrement.
use crate::PageSource;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Place { pub slide: Option<u32>, pub embedded_image: Option<u32>, pub time_seconds: Option<u32> }

/// Formats dont les images incorporées suivent les pages de texte.
pub fn stores_images_after_text(ext: &str) -> bool {
    ["docx", "odt", "ods", "odp", "xlsx", "pptx"].iter().any(|e| ext.eq_ignore_ascii_case(e))
}

impl Place {
    /// `text_pages` : dernière page de texte du document ([`crate::Store::text_page_counts`]).
    pub fn of(page: u32, ext: &str, text_pages: Option<u32>) -> Self {
        let Some(last) = text_pages.filter(|_| stores_images_after_text(ext)) else { return Self::default() };
        let slides = ["odp", "pptx"].iter().any(|e| ext.eq_ignore_ascii_case(e));
        if page > last { Self { embedded_image: Some(page - last), ..Self::default() } }
        else { Self { slide: slides.then_some(page), ..Self::default() } }
    }

    pub fn phrase(&self) -> Option<String> {
        self.slide.map(|n| format!("slide {n}"))
            .or_else(|| self.embedded_image.map(|n| format!("picture {n} in the file")))
            .or_else(|| self.time_seconds.map(|t| format!("at {}", clock(t))))
    }

    pub(crate) fn add_to(&self, out: &mut serde_json::Value) {
        for (k, v) in [("slide", self.slide), ("embedded_image", self.embedded_image), ("time_seconds", self.time_seconds)] {
            if let Some(v) = v { out[k] = v.into(); }
        }
    }
}

/// `12:40`, ou `1:02:05`.
pub fn clock(s: u32) -> String {
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s % 3600 / 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

/// `ocr` : le mot du filtre, pour qu'on puisse redemander ce qu'on vient de lire.
pub fn source_label(s: PageSource) -> &'static str {
    match s { PageSource::Native => "native", PageSource::Ocr => "ocr", PageSource::Transcript => "transcript" }
}

/// Le moment du paragraphe qui porte le mot trouvé : le dernier `[MM:SS]` avant lui.
pub fn time_in_snippet(snippet: &str, opening: &str) -> Option<u32> {
    let end = if opening.is_empty() { None } else { snippet.find(opening) };
    times(&snippet[..end.unwrap_or(snippet.len())]).last()
}

pub fn first_time(text: &str) -> Option<u32> { times(text).next() }

fn times(text: &str) -> impl Iterator<Item = u32> {
    text.split('[').skip(1).filter_map(|s| parse_time(s.split_once(']')?.0))
}

/// `MM:SS` ou `H:MM:SS`, rien d'autre.
fn parse_time(s: &str) -> Option<u32> {
    let parts: Vec<&str> = s.split(':').collect();
    if !(2..=3).contains(&parts.len()) { return None }
    let mut total = 0;
    for (i, p) in parts.iter().enumerate() {
        if !p.bytes().all(|b| b.is_ascii_digit()) || !(p.len() == 2 || (i == 0 && p.len() == 1)) { return None }
        let v: u32 = p.parse().ok()?;
        if v >= 60 && i + 2 >= parts.len() { return None }
        total = total * 60 + v;
    }
    Some(total)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn moments() {
        assert_eq!(time_in_snippet("[00:10] un [12:40] deux «trois» [13:00]", "«"), Some(760));
        assert_eq!(time_in_snippet("[voir p. 12] [1:02:05] a [1:2:3] [12:75]", "«"), Some(3725));
        assert_eq!(time_in_snippet("«mot» [00:10]", "«"), None);
        assert_eq!(first_time("[[01:00] x"), Some(60));
        assert_eq!((clock(760), clock(3725)), ("12:40".into(), "1:02:05".into()));
    }
    #[test]
    fn diapositives() {
        assert_eq!(Place::of(12, "pptx", Some(53)).phrase().unwrap(), "slide 12");
        assert_eq!(Place::of(54, "PPTX", Some(53)).phrase().unwrap(), "picture 1 in the file");
        assert_eq!(Place::of(2, "docx", Some(3)), Place::default());
        assert_eq!(Place::of(2, "pdf", Some(1)), Place::default());
    }
}
