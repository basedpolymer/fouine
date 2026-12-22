//! Une feuille de calcul en texte : une ligne par rangée, une tabulation entre deux colonnes, chaque
//! cellule à sa place et telle qu'elle s'AFFICHE. 46027 se lit « 05/01/2026 », 3.5000000000000001E-3
//! se lit « 0,0035 ». Rendu français en dur : l'index ne dépend pas de la machine.
use crate::{date, xml::{self, GO, Node}};
use fouine_core::number::{Decimal, WIDTH};
use std::{collections::{BTreeMap, HashMap}, fmt::Write};

/// Dans une cellule, sépare ce qu'elle montre de la valeur que son format cache : « 0,00 (0,0035) ».
/// On cherche les deux ; l'application ne dessine que la première.
pub const HIDDEN: char = '\u{205F}';
/// Un retour à la ligne DANS une cellule : un vrai romprait la rangée.
pub const BREAK: char = '\u{2028}';
/// Une rangée, ou une cellule, qui en remplace trop de vides pour les écrire.
pub const SKIPPED: char = '⋮';
const MAX_BLANK_ROWS: usize = 1_000;
const MAX_BLANK_COLUMNS: usize = 200;

/// Le texte d'une feuille, écrit cellule après cellule. Ce qui est vide à la fin d'une rangée ou de la
/// feuille ne s'écrit pas.
#[derive(Default)]
pub struct Grid { pub text: String, row: usize, column: usize, begun: bool }
impl Grid {
    /// Va à cette cellule (comptée depuis 0) ; ce qu'on ajoute alors à `text` est son contenu.
    pub fn at(&mut self, row: usize, column: usize) -> &mut String {
        if row > self.row {
            let blank = row - self.row - 1;
            if blank <= MAX_BLANK_ROWS { self.text.extend(std::iter::repeat_n('\n', blank + 1)); } else { self.text.extend(['\n', SKIPPED, '\n']); }
            (self.row, self.column, self.begun) = (row, 0, false);
        }
        // Une position qui recule est fausse : la cellule suit la précédente.
        let step = column.saturating_sub(self.column).max(usize::from(self.begun));
        if step <= MAX_BLANK_COLUMNS { self.text.extend(std::iter::repeat_n('\t', step)); } else { self.text.extend(['\t', SKIPPED, '\t']); }
        (self.column, self.begun) = (self.column + step, true);
        &mut self.text
    }
}

/// Le texte d'une cellule, sur une ligne et sans tabulation.
pub fn push_text(out: &mut String, text: &str) {
    let text = text.trim();
    if !text.contains(['\n', '\r', '\t']) { return out.push_str(text); }
    for (i, line) in text.lines().map(str::trim_end).enumerate() {
        if i > 0 { out.push(BREAK); }
        out.extend(line.chars().map(|c| if matches!(c, '\t' | '\r') { ' ' } else { c }));
    }
}

/// Une cellule OpenDocument : le texte qu'elle montre, et ce que ce texte cache de sa valeur.
pub fn push_shown(out: &mut String, shown: &str, value: Option<&str>) {
    let shown = shown.trim();
    // `2026-01-05T14:30:00` : la date en entier, quel que soit le format.
    if let Some((day, time)) = value.map(|v| v.split_once('T').unwrap_or((v, ""))) && let [y, m, d] = day.split('-').collect::<Vec<_>>()[..] && y.len() == 4 {
        let _ = write!(out, "{d}/{m}/{y}");
        if let Some(time) = time.get(..5).filter(|t| *t != "00:00") { out.extend([" ", time]); }
        return;
    }
    let start = out.len();
    push_text(out, shown);
    let Some(n) = value.and_then(Decimal::parse) else { return };
    push_hidden(out, start, n);
}

/// La colonne et la rangée de « BC12 », comptées depuis 0.
pub fn position(name: &str) -> Option<(usize, usize)> {
    let letters = name.len() - name.trim_start_matches(|c: char| c.is_ascii_uppercase()).len();
    if !(1..=4).contains(&letters) { return None; }
    let column = name.bytes().take(letters).fold(0, |n, b| n * 26 + usize::from(b - b'A') + 1);
    Some((column - 1, name[letters..].parse::<usize>().ok()?.checked_sub(1)?))
}

/// Un csv, une rangée par ligne ; `None` sans séparateur : une colonne, ou un texte mal nommé.
pub fn from_csv(text: &str) -> Option<String> {
    // Excel écrit parfois le séparateur en tête : « sep=; ».
    let (told, text) = match text.strip_prefix("sep=").and_then(|r| r.split_once('\n')) { Some((s, rest)) if s.trim_end().len() == 1 => (s.bytes().next(), rest), _ => (None, text) };
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).take(200).collect();
    let having = |mark: u8| lines.iter().filter(|l| l.as_bytes().contains(&mark)).count();
    let most = b"\t;|,".iter().map(|m| having(*m)).max().filter(|n| *n * 2 >= lines.len() && *n > 0);
    // « 1,5;2,5 » porte les deux : la virgule ne sépare qu'à défaut des autres.
    let mark = told.or_else(|| most.and_then(|most| b"\t;|,".iter().copied().find(|m| having(*m) * 5 >= most * 4)))?;

    let (data, mut grid) = (text.as_bytes(), Grid { text: String::with_capacity(text.len()), ..Default::default() });
    let (mut row, mut column, mut at) = (0, 0, 0);
    while at < data.len() {
        let quoted = (data[at] == b'"').then(|| closing_quote(data, at + 1, mark)).flatten();
        let end = quoted.map_or(at, |q| q + 1);
        let end = data[end..].iter().position(|b| *b == mark || *b == b'\n').map_or(data.len(), |n| end + n);
        let raw = match quoted { Some(q) => text[at + 1..q].replace("\"\"", "\""), None => String::new() };
        let cell = if quoted.is_some() { raw.trim() } else { text[at..end].trim() };
        if !cell.is_empty() { push_plain(grid.at(row, column), cell); }
        if data.get(end) == Some(&mark) { column += 1; } else { (row, column) = (row + 1, 0); }
        at = end + 1;
    }
    Some(grid.text)
}

/// Le guillemet qui ferme celui d'avant `from` : suivi d'un séparateur ou d'une fin de ligne. Un
/// guillemet jamais fermé est un caractère comme un autre.
fn closing_quote(data: &[u8], from: usize, mark: u8) -> Option<usize> {
    let mut at = from;
    while at < data.len().min(from + (64 << 10)) {
        if data[at] == b'"' {
            match data.get(at + 1) {
                Some(b'"') => at += 1,
                None => return Some(at),
                Some(b) if *b == mark || matches!(b, b'\n' | b'\r') => return Some(at),
                _ => {}
            }
        }
        at += 1;
    }
    None
}

// Les nombres

/// Un nombre d'un csv, lisible : seulement s'il porte plus de chiffres qu'on n'en lit, ou une puissance
/// de dix. Le séparateur du fichier reste. Un entier est peut-être un numéro : on n'y touche pas.
pub fn push_plain(out: &mut String, raw: &str) {
    let exponent = raw.contains(['e', 'E']);
    let mark = raw.bytes().find(|b| matches!(b, b'.' | b','));
    match Decimal::parse(raw).filter(|_| exponent || mark.is_some() && raw.len() > WIDTH) {
        Some(n) => n.general(out, if mark == Some(b',') { ',' } else { '.' }),
        None => push_text(out, raw),
    }
}

// Les formats de cellule

#[derive(Debug, Clone, PartialEq)]
enum Piece { Text(String), Digit(char), Point, Percent, General, /// `E+00` : le signe toujours écrit ou non, et ses chiffres.
    Exponent(bool, usize) }

#[derive(Debug, Clone, PartialEq)]
enum Section {
    Date { day: bool, month: bool, year: bool, hours: bool, minutes: bool, seconds: bool, elapsed: bool },
    Fraction { whole: bool, limit: u32, fixed: bool },
    Number { pieces: Vec<Piece>, grouped: bool, /// Divisé par mille, une fois par virgule finale.
        thousands: i32 },
}

/// Un code de format : une section pour les positifs, puis les négatifs, puis zéro.
#[derive(Debug, Clone, PartialEq)]
struct Format(Vec<Section>);

#[derive(Default)]
pub struct Formats { formats: Vec<Option<Format>>, date1904: bool }

impl Formats {
    pub fn parse(styles: Option<&[u8]>, date1904: bool) -> Self {
        let (mut custom, mut formats, mut inside) = (HashMap::new(), Vec::new(), false);
        let _ = xml::walk(styles.unwrap_or_default(), |n| {
            match n {
                Node::Start("numFmt", e) => if let (Some(id), Some(code)) = (xml::number(e, "numFmtId"), xml::attr(e, "formatCode")) { custom.insert(id, code); },
                Node::Start("cellXfs", _) => inside = true,
                Node::End("cellXfs") => return xml::STOP,
                Node::Start("xf", e) if inside => formats.push(xml::number(e, "numFmtId").and_then(|id| format_of(id, custom.get(&id)))),
                _ => {}
            }
            GO
        });
        Self { formats, date1904 }
    }

    /// Les mêmes formats, rangés autrement par Excel 97 : un numéro par style, un code par numéro.
    pub fn from_styles(styles: &[usize], codes: &BTreeMap<usize, String>, date1904: bool) -> Self {
        Self { formats: styles.iter().map(|id| format_of(*id, codes.get(id))).collect(), date1904 }
    }

    /// Écrit la valeur comme la cellule la montre, puis la valeur elle-même si on ne la lit pas dedans.
    pub fn push(&self, out: &mut String, raw: &str, style: Option<usize>) {
        let Some(n) = Decimal::parse(raw) else { return push_text(out, raw) };
        let Some(format) = style.and_then(|s| self.formats.get(s)?.as_ref()) else { return n.general(out, ',') };
        let start = out.len();
        let told = format.push(out, n, self.date1904);
        // Un format qui n'écrit rien (« ;;; ») cache tout : la valeur se trouve quand même.
        if told.is_none() || out[start..].trim().is_empty() { out.truncate(start); return n.general(out, ','); }
        if told == Some(true) { push_hidden(out, start, n); }
    }
}

/// Ajoute la valeur derrière ce que la cellule montre depuis `start`, sauf si elle s'y lit déjà en
/// entier : « 2,00 » dit 2, mais « 4,50 » ne se trouve pas en cherchant 4,5.
fn push_hidden(out: &mut String, start: usize, n: Decimal) {
    if n.is_zero() { return; }
    let mut value = String::new();
    n.abs().general(&mut value, ',');
    let shown = &out[start..];
    let edge = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric());
    if shown.match_indices(&value).any(|(i, _)| edge(shown[..i].chars().next_back()) && edge(shown[i + value.len()..].chars().next())) { return; }
    out.extend([HIDDEN, '(']);
    if n.negative { out.push('-'); }
    out.push_str(&value);
    out.push(')');
}

fn format_of(id: usize, custom: Option<&String>) -> Option<Format> {
    // Formats prédéfinis (ECMA-376, § 18.8.30), en français pour les dates.
    let code = match custom {
        Some(code) if !code.is_empty() => code.as_str(),
        _ => match id {
            1 => "0", 2 => "0.00", 3 | 37 | 38 | 41 | 42 => "#,##0", 4 | 39 | 40 | 43 | 44 => "#,##0.00", 9 => "0%", 10 => "0.00%", 11 => "0.00E+00",
            12 => "# ?/?", 13 => "# ??/??", 14..=16 => "dd/mm/yyyy", 17 => "mm/yyyy", 18 | 20 => "hh:mm", 19 | 21 => "hh:mm:ss",
            22 => "dd/mm/yyyy hh:mm", 45 | 47 => "mm:ss", 46 => "[h]:mm:ss", 48 => "##0.0E+0",
            _ => return None,
        },
    };
    Format::parse(code)
}

impl Format {
    fn parse(code: &str) -> Option<Self> {
        let mut sections = vec![vec![]];
        let mut elapsed = false;
        let mut chars = code.chars().peekable();
        let mut dates = String::new(); // les lettres de date de la section courante, dans l'ordre
        let mut all_dates = vec![];
        while let Some(c) = chars.next() {
            let now = sections.last_mut()?;
            match c {
                ';' => { sections.push(vec![]); all_dates.push(std::mem::take(&mut dates)); }
                '"' => now.push(Piece::Text(chars.by_ref().take_while(|c| *c != '"').collect())),
                '\\' => now.push(Piece::Text(chars.next()?.into())),
                // L'espace large comme un caractère, et le remplissage.
                '_' | '*' => { chars.next(); }
                '[' => {
                    let inner: String = chars.by_ref().take_while(|c| *c != ']').collect();
                    // `[$€-40C]` : une monnaie et sa langue ; `[Red]` : une couleur.
                    if let Some(money) = inner.strip_prefix('$') { now.push(Piece::Text(money.split('-').next().unwrap_or_default().into())); }
                    else if inner.starts_with(['<', '>', '=']) { return None; }
                    else if !inner.is_empty() && inner.chars().all(|c| "hmsHMS".contains(c)) { elapsed = true; dates.push_str(&inner.to_lowercase()); }
                }
                'G' | 'g' if code_at(&chars, "eneral") => { chars.nth(5); now.push(Piece::General); }
                'A' | 'a' if code_at(&chars, "m/pm") => { chars.nth(3); }
                'A' | 'a' if code_at(&chars, "/p") => { chars.nth(1); }
                'E' | 'e' if matches!(chars.peek(), Some('+' | '-')) => {
                    let plus = chars.next() == Some('+');
                    let mut n = 0;
                    while chars.next_if(|c| matches!(c, '0' | '#' | '?')).is_some() { n += 1; }
                    now.push(Piece::Exponent(plus, n));
                }
                'y' | 'Y' | 'm' | 'M' | 'd' | 'D' | 'h' | 'H' | 's' | 'S' => dates.push(c.to_ascii_lowercase()),
                '0' | '#' | '?' => now.push(Piece::Digit(c)),
                '.' => now.push(Piece::Point),
                '%' => now.push(Piece::Percent),
                // Du texte ; dans la quatrième section, ce n'est pas pour un nombre.
                '@' => if sections.len() < 4 { return None },
                c => now.push(Piece::Text(c.into())),
            }
        }
        all_dates.push(dates);
        // La section du texte n'est pas pour un nombre.
        sections.truncate(3);
        Some(Self(sections.into_iter().zip(all_dates).map(|(pieces, dates)| if dates.is_empty() { number_section(pieces) } else { date_section(&dates, elapsed) }).collect()))
    }

    /// Écrit la valeur ; rend vrai pour un nombre, faux pour une date, rien s'il ne sait pas l'écrire.
    fn push(&self, out: &mut String, n: Decimal, date1904: bool) -> Option<bool> {
        let i = if n.negative && !n.is_zero() { 1 } else if n.is_zero() { 2 } else { 0 };
        let own = i < self.0.len();
        let section = self.0.get(i).or(self.0.first())?;
        // La section des négatifs écrit elle-même leur signe.
        let sign = if n.negative && !(own && i == 1) { "-" } else { "" };
        let n = n.abs();
        match section {
            Section::Date { day, month, year, hours, minutes, seconds, elapsed } => {
                if !sign.is_empty() { return None; }
                date_text(out, n.value(), [*day, *month, *year, *hours, *minutes, *seconds, *elapsed], date1904)?;
                Some(false)
            }
            Section::Fraction { whole, limit, fixed } => { out.push_str(sign); fraction(out, n, *whole, *limit, *fixed); Some(true) }
            Section::Number { pieces, grouped, thousands } => {
                let start = out.len();
                number(out, n, pieces, *grouped, *thousands);
                let lead = out[start..].len() - out[start..].trim_start().len();
                out.replace_range(start..start + lead, sign);
                out.truncate(out.trim_end().len().max(start));
                Some(true)
            }
        }
    }
}

fn code_at(chars: &std::iter::Peekable<std::str::Chars>, word: &str) -> bool {
    let mut next = chars.clone();
    word.chars().all(|w| next.next().is_some_and(|c| c.eq_ignore_ascii_case(&w)))
}

/// Un « m » après des heures ou avant des secondes compte des minutes.
fn date_section(letters: &str, elapsed: bool) -> Section {
    let mut groups: Vec<char> = letters.chars().collect();
    groups.dedup();
    let minute = |i: usize| groups[i] == 'm' && (i > 0 && groups[i - 1] == 'h' || groups.get(i + 1) == Some(&'s'));
    let has = |c| groups.contains(&c);
    let minutes = (0..groups.len()).any(minute) || (elapsed && groups == ['m']);
    let month = (0..groups.len()).any(|i| groups[i] == 'm' && !minute(i)) && !(elapsed && groups == ['m']);
    Section::Date { day: has('d'), month, year: has('y'), hours: has('h'), minutes, seconds: has('s'), elapsed }
}

fn number_section(mut pieces: Vec<Piece>) -> Section {
    let is = |p: &Piece, s: &str| matches!(p, Piece::Text(t) if t == s);
    let digit = |p: &Piece| matches!(p, Piece::Digit(_));
    if let Some(slash) = pieces.iter().position(|p| is(p, "/")).filter(|i| *i > 0 && digit(&pieces[i - 1])) {
        // « # ??/?? » cherche le dénominateur, « # ?/16 » l'impose.
        let below: String = pieces[slash + 1..].iter().map_while(|p| match p { Piece::Digit(c) => Some(*c), Piece::Text(t) => t.chars().next().filter(char::is_ascii_digit), _ => None }).collect();
        let numerator = pieces[..slash].iter().rev().take_while(|p| digit(p)).count();
        let (limit, fixed) = match below.parse::<u32>() { Ok(n) if n > 0 => (n, true), _ => (10u32.pow(below.len().clamp(1, 3) as u32) - 1, false) };
        return Section::Fraction { whole: pieces[..slash - numerator].iter().any(digit), limit, fixed };
    }
    let (first, last) = (pieces.iter().position(digit), pieces.iter().rposition(digit));
    let end = pieces.iter().position(|p| matches!(p, Piece::Point)).unwrap_or(pieces.len());
    let comma = |i: usize| is(&pieces[i], ",");
    let grouped = (0..end).any(|i| comma(i) && first.is_some_and(|f| f < i) && last.is_some_and(|l| i < l));
    let thousands = last.map_or(0, |l| (l + 1..pieces.len()).take_while(|i| comma(*i)).count()) as i32;
    let (first, last) = (first.unwrap_or(usize::MAX), last.unwrap_or(0) + thousands as usize);
    let mut i = 0;
    pieces.retain(|p| { i += 1; !(matches!(p, Piece::Text(t) if t == ",") && (first..=last).contains(&(i - 1))) });
    Section::Number { pieces, grouped, thousands }
}

/// `n` est positif.
fn number(out: &mut String, n: Decimal, pieces: &[Piece], grouped: bool, thousands: i32) {
    let count = |p: &[Piece]| p.iter().filter(|p| matches!(p, Piece::Digit(_))).count() as i32;
    let end = |found: fn(&Piece) -> bool| pieces.iter().position(found).unwrap_or(pieces.len());
    let power = end(|p| matches!(p, Piece::Exponent(..)));
    let point = end(|p| matches!(p, Piece::Point)).min(power);
    let (whole, places) = (count(&pieces[..point]), count(&pieces[point..power]));
    let full = n.shift(2 * pieces.iter().filter(|p| matches!(p, Piece::Percent)).count() as i32 - 3 * thousands);
    let mut e = 0;
    let mut shown = full;
    if power < pieces.len() && !full.is_zero() {
        // « ##0.0E+0 » : des puissances de mille.
        let step = whole.max(1);
        e = (full.whole() - 1).div_euclid(step) * step;
        shown = full.shift(-e).round(places);
        if shown.whole() > step { e += step; shown = full.shift(-e).round(places); }
    } else if whole + places > 0 { shown = full.round(places); }
    let (mut left, mut right, mut written, mut marked) = (whole, 0, false, false);
    let last = shown.places();
    let must = pieces[point..power].iter().filter(|p| matches!(p, Piece::Digit(_))).enumerate().filter(|(_, p)| **p == Piece::Digit('0')).map(|(i, _)| i as i32 + 1).last().unwrap_or(0);
    for (i, p) in pieces.iter().enumerate() {
        match p {
            Piece::Text(t) => out.push_str(t),
            Piece::Percent => out.push('%'),
            Piece::General => full.general(out, ','),
            Piece::Point => {
                if whole == 0 { for r in (0..shown.whole().max(1)).rev() { out.push(shown.digit(r) as char); } }
            }
            Piece::Exponent(plus, digits) => { let _ = write!(out, "E{}{:0digits$}", if e < 0 { "-" } else if *plus { "+" } else { "" }, e.abs()); }
            Piece::Digit(kind) if i < point => {
                left -= 1;
                // La première place prend tous les chiffres qui dépassent.
                let from = if written || left + 1 < whole { left } else { shown.whole() - 1 };
                for r in (left..=from.max(left)).rev() {
                    if r < shown.whole() || *kind == '0' { out.push(shown.digit(r) as char); written = true; }
                    // Espace ordinaire entre les milliers : celle qu'on tape.
                    if grouped && written && r > 0 && r % 3 == 0 { out.push(' '); }
                }
            }
            Piece::Digit(_) if i < power => {
                right += 1;
                if right > last.max(must) { continue; }
                if !std::mem::replace(&mut marked, true) {
                    // « #.00 » d'un nombre sous 1 : le zéro qu'Excel n'écrit pas se lit mieux.
                    if !written && whole > 0 { out.push('0'); }
                    out.push(',');
                }
                out.push(shown.digit(-right) as char);
            }
            Piece::Digit(_) => {}
        }
    }
    if whole > 0 && !written && !marked && shown.is_zero() && !pieces.contains(&Piece::Digit('?')) { out.push('0'); }
}

/// La fraction la plus proche dont le dénominateur tient dans `limit`.
fn fraction(out: &mut String, n: Decimal, whole: bool, limit: u32, fixed: bool) {
    let v = n.value();
    if v > 1e9 { return n.general(out, ','); }
    let (units, rest) = if whole { (v.floor(), v.fract()) } else { (0.0, v) };
    let top = |d: u32| (rest * f64::from(d)).round();
    let gap = |d: u32| (rest - top(d) / f64::from(d)).abs();
    let below = if fixed { limit } else { (1..=limit).fold(1, |best, d| if gap(d) + 1e-12 < gap(best) { d } else { best }) };
    let (units, over) = if whole && top(below) >= f64::from(below) { (units + 1.0, 0.0) } else { (units, top(below)) };
    let _ = if over == 0.0 { write!(out, "{units}") } else if units > 0.0 { write!(out, "{units} {over}/{below}") } else { write!(out, "{over}/{below}") };
}

/// Une date s'écrit toujours en entier, « 19-déc. » compris : c'est ainsi qu'on la cherche.
fn date_text(out: &mut String, serial: f64, [day, month, year, hours, minutes, seconds, elapsed]: [bool; 7], date1904: bool) -> Option<()> {
    if !(0.0..3_000_000.0).contains(&serial) { return None; }
    let total = (serial * 86_400.0).round() as i64;
    let (whole, second) = (total / 86_400, total % 86_400);
    if day || month || year {
        // La convention 1900 compte un 29 février qui n'a pas existé (jour 60).
        let (y, m, d) = date::civil_from_days(whole - if date1904 { 24_107 } else if whole < 60 { 25_568 } else { 25_569 });
        let _ = if day || !year { write!(out, "{d:02}/{m:02}/{y:04}") } else if month { write!(out, "{m:02}/{y:04}") } else { write!(out, "{y:04}") };
        if hours || minutes || seconds { out.push(' '); }
    }
    let (h, m, s) = (if elapsed { total / 3600 } else { second / 3600 }, second / 60 % 60, second % 60);
    let _ = match (hours, minutes || !seconds, seconds) {
        (true, _, true) => write!(out, "{h:02}:{m:02}:{s:02}"),
        (true, ..) => write!(out, "{h:02}:{m:02}"),
        (false, _, true) => write!(out, "{:02}:{s:02}", if elapsed { total / 60 } else { m }),
        (false, ..) if minutes => write!(out, "{}", if elapsed { total / 60 } else { m }),
        _ => Ok(()),
    };
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn shown(code: &str, raw: &str) -> String {
        let f = Formats { formats: vec![Format::parse(code)], date1904: false };
        let mut s = String::new();
        f.push(&mut s, raw, Some(0));
        s.replace(HIDDEN, " ")
    }

    #[test]
    fn un_csv_garde_ce_qui_se_lit_deja() {
        let plain = |raw| { let mut s = String::new(); push_plain(&mut s, raw); s };
        for (raw, read) in [("0.50", "0.50"), ("12345678901234567890", "12345678901234567890"), ("0.1234567890123456", "0.123456789"), ("-2,552281512E-5", "-2,55228E-05"), ("3.5E-3", "0.0035"),
            ("192.168.100.200", "192.168.100.200"), ("12/04/2003 10:30", "12/04/2003 10:30"), ("E5", "E5"), ("007", "007")] { assert_eq!(plain(raw), read); }
    }

    #[test]
    fn nombres_comme_excel() {
        for (code, raw, read) in [
            ("0.00", "543.552", "543,55 (543,552)"), ("0.00", "0.0035", "0,00 (0,0035)"), ("0.00", "1.0049999999999999", "1,01 (1,005)"), ("0.00", "2", "2,00"), ("0", "-0.4", "-0 (-0,4)"),
            ("#,##0.00", "-1234567.891", "-1 234 567,89 (-1234567,891)"), ("#,##0", "999.5", "1 000 (999,5)"), ("#,##0", "12", "12"), ("0.0##", "1.5", "1,5"), ("0.0##", "1.25", "1,25"), ("#.##", "0.5", "0,5"), ("#.##", "3", "3"),
            ("0%", "0.26", "26% (0,26)"), ("0%", "0.125", "13% (0,125)"), ("0.0%", "0.125", "12,5% (0,125)"), ("0.00E+00", "8.4364409547539484E-5", "8,44E-05 (8,43644E-05)"), ("0.00E+00", "9.999E5", "1,00E+06 (999900)"),
            ("##0.0E+0", "12345", "12,3E+3 (12345)"), ("0E+00", "2.0E-5", "2E-05 (0,00002)"), ("0.00E-00", "1500", "1,50E03 (1500)"),
            (r#"#,##0.00\ "m";[Red]-0"#, "1512.5", "1 512,50 m (1512,5)"), (r#"#,##0.00\ "m";[Red]-0"#, "-3", "-3"), ("0.00_ ", "418.75", "418,75"),
            (r#"_-* #,##0.00\ [$€-40C]_-;\-* #,##0.00\ [$€-40C]_-;_-* "-"??\ [$€-40C]_-;_-@_-"#, "1512.5", "1 512,50 € (1512,5)"),
            (r#"_-* #,##0.00\ [$€-40C]_-;\-* #,##0.00\ [$€-40C]_-;_-* "-"??\ [$€-40C]_-;_-@_-"#, "-22", "-22,00 €"),
            (r#"_-* #,##0.00\ [$€-40C]_-;\-* #,##0.00\ [$€-40C]_-;_-* "-"??\ [$€-40C]_-;_-@_-"#, "0", "- €"),
            (r#"_ * \(#,##0.00\)_ "#, "4", "(4,00)"), (r#"0#\ ##\ ##\ ##\ ##"#, "612345678", "06 12 34 56 78 (612345678)"), ("#0", "7", "7"), ("00000", "750", "00750 (750)"), ("#,##0,", "1234567", "1 235 (1234567)"),
            ("# ?/?", "1.5", "1 1/2 (1,5)"), ("# ?/?", "0.25", "1/4 (0,25)"), ("# ??/??", "0.3333333333333333", "1/3 (0,333333333)"), ("# ?/16", "0.5", "8/16 (0,5)"), ("# ?/?", "3", "3"), ("# ?/?", "0.1234", "1/8 (0,1234)"),
            ("General", "1.10", "1,1"), (r#"General" kg""#, "2.5", "2,5 kg"), (";;;", "42", "42"), (r#""oui";"non""#, "1", "oui (1)"), ("@", "12.50", "12,5"), ("[<100]0.0;0", "5", "5"),
            ("0.00", "texte", "texte"), ("#", "0", "0"),
        ] { assert_eq!(shown(code, raw), read, "{code} {raw}"); }
    }

    #[test]
    fn dates_et_durees() {
        for (code, raw, read) in [
            ("dd/mm/yyyy", "46027", "05/01/2026"), ("d-mmm", "46027", "05/01/2026"), ("[$-40C]d mmm yyyy hh:mm", "46027.604166667", "05/01/2026 14:30"), ("mmm-yy", "46027", "01/2026"), ("yyyy", "46027", "2026"),
            ("h:mm:ss", "0.617615740740741", "14:49:22"), ("hh:mm", "0.5", "12:00"), ("mm:ss", "0.627430555555556", "03:30"), ("[h]:mm:ss", "1.5", "36:00:00"), ("[mm]:ss", "0.5", "720:00"),
            (r#"[$-F400]h:mm:ss\ AM/PM"#, "1.8113425925925925E-2", "00:26:05"), ("dd/mm/yyyy", "-1", "-1"), ("yyyy-mm-dd", "1e300", "1E+300"), ("dd/mm/yyyy", "46027.99999999", "06/01/2026"),
        ] { assert_eq!(shown(code, raw), read, "{code} {raw}"); }
    }

    #[test]
    fn les_formats_d_un_classeur() {
        let styles = br##"<styleSheet><numFmts><numFmt numFmtId="164" formatCode="#,##0.00\ &quot;m&quot;"/></numFmts><cellStyleXfs><xf numFmtId="14"/></cellStyleXfs>
            <cellXfs><xf numFmtId="0"/><xf numFmtId="14"/><xf numFmtId="164"/><xf numFmtId="45"/></cellXfs></styleSheet>"##;
        let read = |f: &Formats, raw, style| { let mut s = String::new(); f.push(&mut s, raw, style); s };
        let f = Formats::parse(Some(styles), false);
        assert_eq!([0, 1, 2, 3, 99].map(|s| read(&f, "46027", Some(s))), ["46027", "05/01/2026", "46 027,00 m\u{205F}(46027)", "00:00", "46027"]);
        assert_eq!(read(&f, "2.5", None), "2,5");
        assert_eq!(read(&Formats::parse(Some(styles), true), "0", Some(1)), "01/01/1904");
    }

    #[test]
    fn un_csv_en_rangees() {
        let csv = |t| from_csv(t).unwrap();
        assert_eq!(csv("temps;volume\n0,5;1,25\n\n1;;x\n"), "temps\tvolume\n0,5\t1,25\n\n1\t\tx");
        assert_eq!(csv("a,b\n\"deux\nlignes, une \"\"cellule\"\"\",0.1234567890123\n\"ouvert,2\n"), format!("a\tb\ndeux{BREAK}lignes, une \"cellule\"\t0.123456789\n\"ouvert\t2"));
        assert_eq!(csv("sep=|\na|b"), "a\tb");
        assert_eq!((from_csv("un seul mot par ligne\net rien d'autre"), from_csv("")), (None, None));
    }

    #[test]
    fn chaque_cellule_a_sa_place() {
        let mut g = Grid::default();
        g.at(1, 1).push('a');
        g.at(1, 4).push('b');
        g.at(1, 2).push('c'); // une position qui recule
        g.at(4, 0).push('d');
        g.at(9_000, 0).push('e');
        g.at(9_001, 5_000).push('f');
        assert_eq!(g.text, "\n\ta\t\t\tb\tc\n\n\nd\n⋮\ne\n\t⋮\tf");
        assert_eq!((position("A1"), position("BC12"), position("XFD1048576")), (Some((0, 0)), Some((54, 11)), Some((16_383, 1_048_575))));
        assert_eq!([position("A0"), position("12"), position("A"), position("ABCDE1")], [None; 4]);
        let mut s = String::new();
        push_text(&mut s, " deux\r\nlignes\tet un blanc \n");
        assert_eq!(s, format!("deux{BREAK}lignes et un blanc"));
    }
}
