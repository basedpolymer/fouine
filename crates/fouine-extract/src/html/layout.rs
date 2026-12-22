//! La mise en page d'une page web, à côté de son texte : titres, listes, tableaux, encadrés, figures, gras et
//! italique. Les positions sont en octets du texte que l'index garde ; rien n'est exécuté ni demandé au réseau.
use super::{attribute, from_source, marked};
use crate::ExtractOptions;
use std::{collections::HashSet, ops::Range, sync::Arc};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Style { Strong, Emphasis, Code, Superscript, Subscript, Link, /// Une note, une source citée : à lire en second.
    Small }

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    Paragraph, Heading(u8), Code, Caption, Rule,
    /// L'intitulé d'un encadré, d'un repli ou d'une définition.
    Term,
    /// Le premier paragraphe d'un élément de liste : son numéro, ou rien pour une puce.
    Item(Option<u32>),
    /// Une cellule d'un vrai tableau, à sa place.
    Cell { table: u32, row: u32, column: u32, head: bool },
    /// Un dessin SVG, tel qu'écrit. Le texte du bloc est celui de ses légendes.
    Figure(Arc<str>),
    /// Une image, son adresse telle qu'écrite et sa largeur demandée. Le bloc n'a pas de texte.
    Picture(Arc<str>, Option<u32>),
}

/// Un paragraphe, au sens large.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    pub range: Range<usize>, pub kind: Kind,
    /// La profondeur dans les listes.
    pub indent: u8,
    /// Les encadrés qui le contiennent, du plus grand au plus petit.
    pub boxes: Vec<u32>,
    pub styles: Vec<(Range<usize>, Style)>,
    /// Les retours à la ligne voulus (`<br>`) : les autres ne viennent que du fichier.
    pub breaks: Vec<usize>,
}

/// Une page de l'index et ses blocs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Laid { pub page: u32, pub text: String, pub blocks: Vec<Block> }

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Tag {
    /// Un bloc sans rôle : il ne fait que séparer.
    Plain,
    Heading(u8), Code, Caption, Term, Box, Definition,
    List(Option<u32>), Item(Option<u32>),
    Table, Row, Cell { head: bool, columns: u32, rows: u32 },
    Figure(Arc<str>), Style(Style),
}
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Event { Start(&'static str, Tag), End(&'static str), Break, Rule, Picture(Arc<str>, Option<u32>) }
pub(super) enum Found<'a> { Event(Event), Title(&'a str) }

/// Sous cette largeur, un SVG est une icône.
const ICON: f32 = 48.;

fn named(tag: &str) -> Option<(&'static str, Tag)> {
    Some(match tag {
        "p" => ("p", Tag::Plain), "div" => ("div", Tag::Plain), "section" => ("section", Tag::Plain), "article" => ("article", Tag::Plain),
        "header" => ("header", Tag::Plain), "footer" => ("footer", Tag::Plain), "nav" => ("nav", Tag::Plain), "figure" => ("figure", Tag::Plain),
        "body" => ("body", Tag::Plain), "title" => ("title", Tag::Plain), "dl" => ("dl", Tag::Plain),
        "h1" => ("h1", Tag::Heading(1)), "h2" => ("h2", Tag::Heading(2)), "h3" => ("h3", Tag::Heading(3)),
        "h4" => ("h4", Tag::Heading(4)), "h5" => ("h5", Tag::Heading(5)), "h6" => ("h6", Tag::Heading(6)),
        "pre" => ("pre", Tag::Code), "caption" => ("caption", Tag::Caption), "figcaption" => ("figcaption", Tag::Caption),
        "summary" => ("summary", Tag::Term), "dt" => ("dt", Tag::Term), "dd" => ("dd", Tag::Definition),
        "blockquote" => ("blockquote", Tag::Box), "aside" => ("aside", Tag::Box), "details" => ("details", Tag::Box),
        "ul" => ("ul", Tag::List(None)), "ol" => ("ol", Tag::List(Some(1))), "li" => ("li", Tag::Item(None)),
        "table" => ("table", Tag::Table), "tr" => ("tr", Tag::Row),
        "td" => ("td", Tag::Cell { head: false, columns: 1, rows: 1 }), "th" => ("th", Tag::Cell { head: true, columns: 1, rows: 1 }),
        "b" => ("b", Tag::Style(Style::Strong)), "strong" => ("strong", Tag::Style(Style::Strong)),
        "i" => ("i", Tag::Style(Style::Emphasis)), "em" => ("em", Tag::Style(Style::Emphasis)), "cite" => ("cite", Tag::Style(Style::Emphasis)),
        "var" => ("var", Tag::Style(Style::Emphasis)), "dfn" => ("dfn", Tag::Style(Style::Emphasis)),
        "code" => ("code", Tag::Style(Style::Code)), "kbd" => ("kbd", Tag::Style(Style::Code)), "samp" => ("samp", Tag::Style(Style::Code)), "tt" => ("tt", Tag::Style(Style::Code)),
        "sup" => ("sup", Tag::Style(Style::Superscript)), "sub" => ("sub", Tag::Style(Style::Subscript)), "a" => ("a", Tag::Style(Style::Link)),
        "small" => ("small", Tag::Style(Style::Small)), "span" => ("span", Tag::Style(Style::Small)),
        "svg" => ("svg", Tag::Figure("".into())),
        _ => return None,
    })
}

/// Ce qu'une balise dit de la mise en page. `drawing` : la source du dessin qu'elle ouvre.
pub(super) fn events<'a>(tag: &str, closing: bool, body: &'a str, drawing: impl FnOnce() -> Arc<str>) -> Vec<Found<'a>> {
    match tag { "br" => return vec![Found::Event(Event::Break)], "hr" if !closing => return vec![Found::Event(Event::Rule)],
        "img" => {
            let wide = attribute("width", body).and_then(|v| v.trim().trim_end_matches("px").parse().ok());
            return attribute("src", body).filter(|s| !s.trim().is_empty()).map(|s| Found::Event(Event::Picture(s.into(), wide))).into_iter().collect()
        }
        _ => {} }
    let Some((name, kind)) = named(tag) else { return vec![] };
    if closing { return vec![Found::Event(Event::End(name))]; }
    let number = |a: &str| attribute(a, body).and_then(|v| v.trim().parse::<u32>().ok());
    let title = attribute("data-titre", body).or_else(|| attribute("data-title", body)).filter(|t| !t.trim().is_empty() && matches!(kind, Tag::Plain | Tag::Box));
    let kind = match kind {
        Tag::Plain if title.is_some() => Tag::Box,
        Tag::List(Some(_)) => Tag::List(Some(number("start").unwrap_or(1))),
        Tag::Item(_) => Tag::Item(number("value")),
        Tag::Cell { head, .. } => Tag::Cell { head, columns: number("colspan").unwrap_or(1).clamp(1, 100), rows: number("rowspan").unwrap_or(1).clamp(1, 1000) },
        // Le gabarit des cours marque ainsi ses sources ; les autres `<span>` ne disent rien.
        Tag::Style(Style::Small) if tag == "span" && !attribute("class", body).is_some_and(|c| c.split_whitespace().any(|c| c == "src")) => return vec![],
        Tag::Style(Style::Link) if attribute("href", body).is_none() => return vec![],
        Tag::Figure(_) => {
            let side = |a: &str| attribute(a, body).and_then(|v| v.trim().trim_end_matches("px").parse::<f32>().ok());
            let wide = side("width").or_else(|| attribute("viewBox", body).and_then(|v| v.split([' ', ',']).filter(|x| !x.is_empty()).nth(2)?.parse().ok()));
            if wide.is_none_or(|w| w < ICON) { return vec![] }
            Tag::Figure(drawing())
        }
        k => k,
    };
    std::iter::once(Found::Event(Event::Start(name, kind))).chain(title.map(Found::Title)).collect()
}

struct Open { name: &'static str, tag: Tag, id: u32, /// Rien n'y est encore écrit : le prochain bloc porte sa puce.
    fresh: bool }

/// Où en est un tableau : sa rangée, sa colonne, et ce que chaque colonne doit encore à une cellule haute.
#[derive(Default)]
struct Grid { row: u32, column: usize, tall: Vec<u32> }

impl Grid {
    fn next_row(&mut self) { self.row += 1; self.column = 0; for t in &mut self.tall { *t = t.saturating_sub(1); } }
    /// La colonne de la cellule qui s'ouvre.
    fn cell(&mut self, columns: u32, rows: u32) -> u32 {
        while self.tall.get(self.column).is_some_and(|t| *t > 0) { self.column += 1; }
        let (from, to) = (self.column, self.column + columns as usize);
        if self.tall.len() < to { self.tall.resize(to, 0); }
        self.tall[from..to].fill(rows);
        self.column = to;
        from as u32
    }
}

#[derive(Default)]
struct Walk { stack: Vec<Open>, grids: Vec<Grid>, out: Vec<Block>, ids: u32, /// Les tableaux qui en contiennent un autre : de la mise en page, pas des données.
    outer: HashSet<u32> }

impl Walk {
    fn boxes(&self) -> Vec<u32> { self.stack.iter().filter(|o| o.tag == Tag::Box).map(|o| o.id).collect() }
    fn last(&self, f: impl Fn(&Tag) -> bool) -> Option<usize> { self.stack.iter().rposition(|o| f(&o.tag)) }

    fn block(&mut self, range: Range<usize>, kind: Kind) {
        let indent = self.stack.iter().filter(|o| matches!(o.tag, Tag::List(_) | Tag::Definition)).count().min(9) as u8;
        self.out.push(Block { range, kind, indent, boxes: self.boxes(), styles: vec![], breaks: vec![] });
    }

    /// Le texte lu depuis la dernière balise de bloc.
    fn flush(&mut self, text: &str, range: Range<usize>) {
        let piece = &text[range.clone()];
        let start = range.start + piece.len() - piece.trim_start().len();
        let end = start + piece.trim().len();
        if start == end { return }
        let kind = self.stack.iter_mut().rev().find_map(|o| Some(match &o.tag {
            Tag::Heading(n) => Kind::Heading(*n),
            Tag::Code => Kind::Code,
            Tag::Caption => Kind::Caption,
            Tag::Term => Kind::Term,
            Tag::Item(n) => if std::mem::take(&mut o.fresh) { Kind::Item(*n) } else { Kind::Paragraph },
            // La place d'une cellule est dans la balise retenue.
            Tag::Cell { head, columns, rows } => Kind::Cell { table: o.id, row: *rows, column: *columns, head: *head },
            Tag::Definition | Tag::Table => Kind::Paragraph,
            _ => return None,
        })).unwrap_or(Kind::Paragraph);
        // Une cellule appartient à son tableau, pas à elle-même.
        let kind = match (kind, self.last(|t| *t == Tag::Table)) {
            (Kind::Cell { row, column, head, .. }, Some(t)) => Kind::Cell { table: self.stack[t].id, row, column, head },
            (Kind::Cell { .. }, None) => Kind::Paragraph,
            (k, _) => k,
        };
        self.block(start..end, kind);
    }

    fn open(&mut self, name: &'static str, mut tag: Tag) {
        self.ids += 1;
        match &mut tag {
            // `<li>`, `<tr>` et `<td>` se ferment d'eux-mêmes devant le suivant.
            Tag::Item(n) => {
                if let Some(l) = self.last(|t| matches!(t, Tag::List(_))) { self.stack.truncate(l + 1); }
                match self.stack.last_mut().map(|o| &mut o.tag) {
                    Some(Tag::List(Some(next))) => { let mine = n.unwrap_or(*next); *next = mine.saturating_add(1); *n = Some(mine); }
                    _ => *n = None,
                }
            }
            Tag::Table => {
                if let Some(t) = self.last(|t| *t == Tag::Table) { self.outer.insert(self.stack[t].id); }
                self.grids.push(Grid::default());
            }
            Tag::Row => {
                if let Some(t) = self.last(|t| *t == Tag::Table) { self.stack.truncate(t + 1); }
                if let Some(g) = self.grids.last_mut() { g.next_row(); }
            }
            Tag::Cell { columns, rows, .. } => {
                if let Some(t) = self.last(|t| matches!(t, Tag::Row | Tag::Table)) { self.stack.truncate(t + 1); }
                if let Some(g) = self.grids.last_mut() { (*columns, *rows) = (g.cell(*columns, *rows), g.row); }
            }
            _ => {}
        }
        self.stack.push(Open { name, tag, id: self.ids, fresh: true });
    }

    fn close(&mut self, name: &str) {
        let Some(i) = self.stack.iter().rposition(|o| o.name == name) else { return };
        // Une balise fermée de trop dans une cellule n'emporte pas le tableau autour.
        if self.last(|t| *t == Tag::Table).is_some_and(|t| i < t) { return }
        if self.stack[i].tag == Tag::Table { self.grids.pop(); }
        self.stack.truncate(i);
    }
}

fn blocks(text: &str, events: &[(usize, Event)]) -> Vec<Block> {
    let mut w = Walk::default();
    let (mut inline, mut styles, mut breaks) = (Vec::<(&str, Style, usize)>::new(), Vec::<(Range<usize>, Style)>::new(), vec![]);
    // Le dessin ouvert : ses légendes ne font qu'un bloc.
    let (mut start, mut drawing) = (0, None::<Arc<str>>);
    for (at, event) in events {
        let at = *at;
        match event {
            Event::End("svg") => if let Some(d) = drawing.take() {
                w.block(start..start + text[start..at].trim_end().len(), Kind::Figure(d));
                start = at;
            },
            _ if drawing.is_some() => {}
            Event::Break => breaks.push(at),
            Event::Start(name, Tag::Style(s)) => inline.push((name, *s, at)),
            Event::End(name) if inline.iter().any(|x| x.0 == *name) => {
                let i = inline.iter().rposition(|x| x.0 == *name).unwrap_or(0);
                let (_, s, from) = inline.remove(i);
                styles.push((from..at, s));
            }
            // Un `</span>` sans rôle, un `</b>` de trop : le paragraphe continue.
            Event::End(name) if matches!(named(name), Some((_, Tag::Style(_)))) => {}
            other => {
                w.flush(text, start..at);
                start = at;
                match other {
                    Event::Start(_, Tag::Figure(d)) => drawing = Some(d.clone()),
                    Event::Start(name, tag) => w.open(name, tag.clone()),
                    Event::End(name) => w.close(name),
                    Event::Rule => w.block(at..at, Kind::Rule),
                    Event::Picture(src, wide) => w.block(at..at, Kind::Picture(src.clone(), *wide)),
                    Event::Break => {}
                }
            }
        }
    }
    w.flush(text, start..text.len());
    for b in &mut w.out { if matches!(b.kind, Kind::Cell { table, .. } if w.outer.contains(&table)) { b.kind = Kind::Paragraph; } }
    styles.extend(inline.into_iter().map(|(_, s, from)| (from..text.len(), s)));
    dress(text, &mut w.out, styles, &breaks);
    w.out
}

/// Donne à chaque bloc ses styles et ses retours à la ligne, comptés dans le texte entier.
fn dress(text: &str, blocks: &mut [Block], mut styles: Vec<(Range<usize>, Style)>, breaks: &[usize]) {
    styles.sort_by_key(|s| (s.0.start, std::cmp::Reverse(s.0.end)));
    let (mut next, mut live) = (0, Vec::<(Range<usize>, Style)>::new());
    for b in blocks.iter_mut().filter(|b| !b.range.is_empty()) {
        while styles.get(next).is_some_and(|s| s.0.start < b.range.end) { live.push(styles[next].clone()); next += 1; }
        live.retain(|s| s.0.end > b.range.start);
        for (r, s) in &live {
            let (from, to) = (r.start.max(b.range.start), r.end.min(b.range.end));
            let to = from + text[from..to].trim_end().len();
            if from < to { b.styles.push((from..to, *s)); }
        }
        let (from, to) = (breaks.partition_point(|x| *x <= b.range.start), breaks.partition_point(|x| *x < b.range.end));
        b.breaks.extend(&breaks[from..to.max(from)]);
    }
}

/// Les pages d'une page web comme l'index les coupe, et leurs blocs. Un texte qui n'est pas celui de l'index
/// (un fichier changé depuis) se voit à `text`.
pub fn layout(source: &str, o: &ExtractOptions) -> Vec<Laid> {
    let m = marked(source, &HashSet::new(), true);
    let mut all = blocks(&m.text, &m.events).into_iter().peekable();
    let (mut from, mut rest) = (0, None::<Block>);
    from_source(source, o).pages.into_iter().map(|p| {
        let end = from + p.text.len();
        let whole = m.text.get(from..end) == Some(p.text.as_str());
        let mut mine = vec![];
        let here = |b: &Block| b.range.start < end || end == m.text.len();
        while whole && let Some(mut b) = rest.take().or_else(|| all.next_if(here)) {
            // Un paragraphe coupé par la page continue sur la suivante, sans sa puce.
            let over = b.range.end > end;
            let shift = |r: &Range<usize>| r.start.max(from) - from..r.end.min(end) - from;
            let part = Block {
                range: shift(&b.range), kind: b.kind.clone(), indent: b.indent, boxes: b.boxes.clone(),
                styles: b.styles.iter().map(|(r, s)| (shift(r), *s)).filter(|s| s.0.start < s.0.end).collect(),
                breaks: b.breaks.iter().filter(|x| (from..end).contains(x)).map(|x| x - from).collect(),
            };
            mine.push(part);
            if over {
                if matches!(b.kind, Kind::Item(_) | Kind::Figure(_)) { b.kind = Kind::Paragraph; }
                b.range.start = end;
                b.styles.retain(|s| s.0.end > end);
                b.breaks.retain(|x| *x >= end);
                rest = Some(b);
                break;
            }
        }
        from = end;
        Laid { page: p.page, text: p.text, blocks: mine }
    }).collect()
}
