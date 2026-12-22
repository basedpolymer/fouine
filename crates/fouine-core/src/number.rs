//! Un nombre tel qu'une feuille de calcul le montre. La lecture écrit ainsi les cellules dans l'index,
//! et la recherche ramène à la même écriture ce qu'on tape avec plus de chiffres.
use std::fmt::Write;

/// Excel ne garde que quinze chiffres : au-delà, c'est le bruit du binaire (0.30000000000000004).
const DIGITS: usize = 15;
/// Et n'en montre pas plus de onze caractères dans une cellule sans format.
pub const WIDTH: usize = 11;

/// Un nombre écrit en décimal : 0,d₁d₂d₃… × 10^exp, sans zéro au bout.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Decimal { pub negative: bool, digits: [u8; DIGITS], len: usize, exp: i32 }

impl Decimal {
    /// « -12.5 », « 3,5E-3 » ; `None` si ce n'est pas un nombre.
    pub fn parse(raw: &str) -> Option<Self> {
        let (negative, body) = match raw.as_bytes() { [b'-', r @ ..] => (true, r), [b'+', r @ ..] => (false, r), r => (false, r) };
        let mut n = Self { negative, digits: [0; DIGITS], len: 0, exp: 0 };
        let (mut seen, mut point, mut next, mut at) = (false, false, None, 0);
        while let Some(&b) = body.get(at) {
            match b {
                b'0'..=b'9' => {
                    seen = true;
                    if n.len == 0 && b == b'0' { n.exp -= i32::from(point); }
                    else {
                        n.exp += i32::from(!point);
                        if n.len < DIGITS { n.digits[n.len] = b - b'0'; n.len += 1; } else if next.is_none() { next = Some(b); }
                    }
                }
                b'.' | b',' if !point => point = true,
                b'e' | b'E' if seen => {
                    let e: i32 = std::str::from_utf8(&body[at + 1..]).ok()?.parse().ok()?;
                    if e.abs() > 400 { return None; }
                    n.exp += e;
                    break;
                }
                _ => return None,
            }
            at += 1;
        }
        if !seen { return None; }
        if next.is_some_and(|b| b >= b'5') { n.up(); }
        n.trim();
        n.negative &= !n.is_zero();
        Some(n)
    }
    fn trim(&mut self) {
        while self.len > 0 && self.digits[self.len - 1] == 0 { self.len -= 1; }
        if self.len == 0 { self.exp = 0; }
    }
    /// Une unité de plus au dernier chiffre gardé.
    fn up(&mut self) {
        for i in (0..self.len).rev() {
            if self.digits[i] < 9 { self.digits[i] += 1; return; }
            self.digits[i] = 0;
        }
        self.digits.copy_within(0..DIGITS - 1, 1);
        self.digits[0] = 1;
        self.len = (self.len + 1).min(DIGITS);
        self.exp += 1;
    }
    /// Arrondi à ce nombre de décimales, la moitié vers le haut, comme on l'attend de 1,005.
    pub fn round(mut self, places: i32) -> Self {
        let keep = self.exp + places;
        if keep >= self.len as i32 { return self; }
        let half = keep >= 0 && self.digits[keep as usize] >= 5;
        self.len = keep.max(0) as usize;
        self.digits[self.len..].fill(0);
        if half && self.len == 0 { (self.digits[0], self.len) = (1, 1); self.exp += 1; } else if half { self.up(); }
        self.trim();
        self
    }
    /// Multiplié par cette puissance de dix.
    pub fn shift(mut self, by: i32) -> Self { if self.len > 0 { self.exp += by; } self }
    pub fn is_zero(&self) -> bool { self.len == 0 }
    pub fn abs(self) -> Self { Self { negative: false, ..self } }
    /// Combien de chiffres avant la virgule ; nul ou négatif sous un dixième.
    pub fn whole(&self) -> i32 { self.exp }
    /// Le rang de la dernière décimale ; négatif pour un multiple de dix.
    pub fn places(&self) -> i32 { self.len as i32 - self.exp }
    fn is_whole(&self) -> bool { self.len as i32 <= self.exp }
    /// Le chiffre des unités est au rang 0, celui des dizaines au rang 1, les dixièmes au rang -1.
    pub fn digit(&self, rank: i32) -> u8 { let i = self.exp - 1 - rank; if (0..self.len as i32).contains(&i) { b'0' + self.digits[i as usize] } else { b'0' } }
    pub fn value(&self) -> f64 { let mut s = String::new(); self.scientific(&mut s, '.'); s.parse().unwrap_or(0.0) }
    fn scientific(self, out: &mut String, mark: char) {
        let e = if self.is_zero() { 0 } else { self.exp - 1 };
        self.shift(-e).plain(out, mark);
        let _ = write!(out, "E{}{:02}", if e < 0 { '-' } else { '+' }, e.abs());
    }
    fn plain(self, out: &mut String, mark: char) {
        if self.negative { out.push('-'); }
        for rank in (0..self.exp.max(1)).rev() { out.push(self.digit(rank) as char); }
        if self.is_whole() { return; }
        out.push(mark);
        for rank in 1..=self.places() { out.push(self.digit(-rank) as char); }
    }
    /// Comme une cellule sans format : au plus onze caractères, un nombre entier en entier.
    pub fn general(self, out: &mut String, mark: char) {
        let whole = self.exp.max(1);
        let long = whole + 1 + self.places() > WIDTH as i32;
        if self.exp > DIGITS as i32 || self.exp < -3 && long { let e = self.exp - 1; self.shift(-e).round(5).shift(e).scientific(out, mark); }
        else { self.round((WIDTH as i32 - 1 - whole).max(0)).plain(out, mark); }
    }
}

/// Ce qu'une feuille montre de ce nombre tapé, s'il s'y écrit autrement : trop de chiffres, ou une
/// puissance de dix. « 3.10 » reste « 3.10 » : c'est peut-être un chapitre.
pub fn as_shown(typed: &str) -> Option<String> {
    // « 2E5 » nomme peut-être une cellule, « 2E-5 » non.
    let power = typed.contains(['e', 'E']);
    if !typed.contains(['.', ',']) && !(power && typed.contains(['-', '+'])) || typed.starts_with(['.', ',', '-', '+']) { return None; }
    if typed.len() <= WIDTH && !power { return None; }
    let n = Decimal::parse(typed)?;
    let mut out = String::new();
    n.general(&mut out, ',');
    out.make_ascii_lowercase();
    (out != typed.to_ascii_lowercase().replace('.', ",")).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn general(raw: &str) -> String { let mut s = String::new(); Decimal::parse(raw).unwrap().general(&mut s, ','); s }

    #[test]
    fn le_bruit_du_binaire_disparait() {
        for (raw, read) in [("3.5000000000000001E-3", "0,0035"), ("543.55200000000002", "543,552"), ("4.9000000000000004", "4,9"), ("0.30000000000000004", "0,3"), ("44501.0", "44501"),
            ("0.26260869565217393", "0,262608696"), ("8.4364409547539484E-5", "8,43644E-05"), ("1.0000000000000001E-5", "0,00001"), ("5.7000000000000003E-5", "0,000057"), ("5.7123E-5", "0,000057123"), ("5.71234E-5", "5,71234E-05"), ("1e-10", "1E-10"), ("0", "0"), ("-0.0", "0"), ("-12.5", "-12,5"),
            ("3760012345678", "3760012345678"), ("123456789012.345", "123456789012"), ("0.99999999999999989", "1"), ("1E+20", "1E+20"), ("6.0221407600000003E+23", "6,02214E+23"), ("1.5e3", "1500"),
            ("12345678.91234", "12345678,91"), ("0.000123456789", "0,000123457"), ("9.9999999999E-6", "1E-05"), ("2.5E-7", "0,00000025"), ("-3200", "-3200"), (".5", "0,5"), ("5.", "5")] { assert_eq!(general(raw), read, "{raw}"); }
        for raw in ["", "-", ".", "NaN", "inf", "1.2.3", "12a", "1e", "1e999", "2026-01-05", "0x1F"] { assert_eq!(Decimal::parse(raw), None, "{raw}"); }
    }

    #[test]
    fn ce_qu_on_tape_devient_ce_qui_s_affiche() {
        for (typed, shown) in [("0.262608695652174", Some("0,262608696")), ("0,26260869565217393", Some("0,262608696")), ("3.5E-3", Some("0,0035")), ("0.00001", None), ("1E-3", Some("0,001")), ("5.7E-5", Some("0,000057")), ("8,43644E-05", None),
            ("0,0035", None), ("3.10", None), ("1512,50", None), ("12.04.2003", None), ("2E5", None), ("10.1021", None), ("3760012345678", None), ("0,0", None)] { assert_eq!(as_shown(typed).as_deref(), shown, "{typed}"); }
    }
}
