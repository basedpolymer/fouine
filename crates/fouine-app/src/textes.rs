//! Les textes de l'interface. Le code les écrit en anglais, langue de base comme dans le Swift ;
//! `textes/fr.po` les traduit (format gettext : la clé est l'anglais). La langue est celle du
//! système, lue comme gettext la lit ; les nombres suivent la région (`LC_NUMERIC`), qui peut
//! différer de la langue.
//!
//! ```ignore
//! t!("Settings")                                  // &'static str
//! t!("Remove {name}?", name = nom)                // String
//! tn!(n, "{n} document", "{n} documents")         // accordé selon la langue, nombre groupé
//! cle!("Reading…")                                // une clé rangée dans une table, traduite plus tard par texte()
//! ```
//!
//! `cargo test -p fouine-app textes` vérifie que chaque clé du code est traduite, et la typographie.
use crate::touches::du_mac;
use std::collections::HashMap;
use std::fmt::{Display, Write};
use std::sync::OnceLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Langue { Anglais, Francais }

/// Les catalogues livrés. Ajouter une langue : son `.po`, une ligne ici, sa règle dans `forme`.
const CATALOGUES: [(Langue, &str); 1] = [(Langue::Francais, include_str!("../textes/fr.po"))];

/// La langue de l'interface, lue une fois.
pub fn langue() -> Langue {
    static L: OnceLock<Langue> = OnceLock::new();
    #[cfg(target_os = "macos")]
    return *L.get_or_init(|| choisit_mac(std::env::var("LANGUAGE").ok(), rune::system_languages));
    #[cfg(not(target_os = "macos"))]
    *L.get_or_init(|| choisit(&|k| std::env::var(k).ok()))
}

/// Une application lancée par le Finder n'a pas de `LANG`, et celui d'un terminal ne dit pas la langue du Mac :
/// ce sont les langues des Réglages Système, celle choisie pour Fouine d'abord. `LANGUAGE` force, pour un essai.
#[cfg(target_os = "macos")]
fn choisit_mac(force: Option<String>, systeme: impl FnOnce() -> Vec<String>) -> Langue {
    let forcee = force.filter(|v| !v.is_empty()).map(|v| v.split(':').map(str::to_owned).collect());
    forcee.unwrap_or_else(systeme).iter().find_map(|l| connue(l)).unwrap_or(Langue::Anglais)
}

fn connue(l: &str) -> Option<Langue> {
    match l.split(['_', '.', '@', '-']).next()? { "fr" => Some(Langue::Francais), "en" => Some(Langue::Anglais), _ => None }
}

/// Comme gettext : `LANGUAGE` (une liste) passe d'abord, sauf en locale « C » ; puis `LC_ALL`,
/// `LC_MESSAGES`, `LANG`. La première langue connue l'emporte ; l'anglais est la langue de base.
#[cfg_attr(target_os = "macos", allow(dead_code))]
fn choisit(env: &dyn Fn(&str) -> Option<String>) -> Langue {
    let locale = ["LC_ALL", "LC_MESSAGES", "LANG"].into_iter().find_map(|k| env(k).filter(|v| !v.is_empty())).unwrap_or_default();
    if locale.is_empty() || locale == "C" || locale.starts_with("C.") || locale == "POSIX" { return Langue::Anglais }
    let liste = env("LANGUAGE").unwrap_or_default();
    liste.split(':').chain([locale.as_str()]).find_map(connue).unwrap_or(Langue::Anglais)
}

/// Les formes d'une clé : une seule, ou singulier et pluriel.
type Catalogue = HashMap<String, Vec<String>>;

fn catalogue(l: Langue) -> Option<&'static Catalogue> {
    static C: OnceLock<Vec<(Langue, Catalogue)>> = OnceLock::new();
    C.get_or_init(|| {
        let mut v: Vec<(Langue, Catalogue)> = CATALOGUES.iter().map(|(l, po)| (*l, lit_po(po).into_iter().filter(|e| !e.floue).map(|e| (e.cle, e.formes)).collect())).collect();
        // Les touches s'y écrivent comme sous Linux ; sur un Mac, l'anglais a donc son catalogue aussi, tiré des clés.
        if cfg!(target_os = "macos") {
            let anglais = v.iter().flat_map(|c| c.1.keys()).filter_map(|k| Some(du_mac(k)).filter(|m| m != k).map(|m| (k.clone(), vec![m]))).collect();
            v.iter_mut().flat_map(|c| c.1.values_mut()).flatten().for_each(|f| *f = du_mac(f));
            v.push((Langue::Anglais, anglais));
        }
        v
    }).iter().find(|c| c.0 == l).map(|c| &c.1)
}

impl Langue {
    /// Le texte dans cette langue ; l'anglais faute de traduction.
    pub fn texte(self, en: &'static str) -> &'static str {
        catalogue(self).and_then(|c| c.get(en)).and_then(|f| f.first()).filter(|s| !s.is_empty()).map_or(en, String::as_str)
    }
    /// La forme qui convient à `n` : la règle est celle de la langue, jamais du code.
    pub fn compte(self, n: i64, un: &'static str, plusieurs: &'static str) -> &'static str {
        let i = self.forme(n);
        match catalogue(self).and_then(|c| c.get(un)).and_then(|f| f.get(i)).filter(|s| !s.is_empty()) {
            Some(s) => s,
            None => if Langue::Anglais.forme(n) == 0 { un } else { plusieurs },
        }
    }
    /// CLDR : le français met 0 et 1 au singulier, l'anglais 1 seulement.
    fn forme(self, n: i64) -> usize {
        match self { Self::Francais => usize::from(n.abs() > 1), Self::Anglais => usize::from(n != 1) }
    }
}

pub fn texte(en: &'static str) -> &'static str { langue().texte(en) }
pub fn compte(n: i64, un: &'static str, plusieurs: &'static str) -> &'static str { langue().compte(n, un, plusieurs) }

/// Remplace chaque `{nom}` par sa valeur, en un seul passage : une valeur n'est jamais relue.
pub fn remplit(modele: &str, valeurs: &[(&str, &dyn Display)]) -> String {
    let mut out = String::with_capacity(modele.len() + 16);
    let mut reste = modele;
    while let Some(i) = reste.find('{') {
        out.push_str(&reste[..i]);
        let apres = &reste[i + 1..];
        match apres.find('}').and_then(|j| valeurs.iter().find(|v| v.0 == &apres[..j]).map(|v| (j, v.1))) {
            Some((j, v)) => { let _ = write!(out, "{v}"); reste = &apres[j + 1..]; }
            None => { out.push('{'); reste = apres; }
        }
    }
    out.push_str(reste);
    out
}

/// Un texte de l'interface. Avec des valeurs : `t!("Remove {name}?", name = x)`.
macro_rules! t {
    ($en:literal) => { $crate::textes::texte($en) };
    ($en:literal, $($k:ident = $v:expr),+ $(,)?) => {
        $crate::textes::remplit($crate::textes::texte($en), &[$((stringify!($k), &$v as &dyn std::fmt::Display)),+])
    };
}
/// Un compte : `tn!(n, "{n} page", "{n} pages")`. `{n}` reçoit le nombre groupé à la façon de la région.
macro_rules! tn {
    ($n:expr, $un:literal, $plus:literal $(, $k:ident = $v:expr)* $(,)?) => {{
        let n = ($n) as i64;
        $crate::textes::remplit($crate::textes::compte(n, $un, $plus),
            &[("n", &$crate::textes::nombre(n) as &dyn std::fmt::Display) $(, (stringify!($k), &$v as &dyn std::fmt::Display))*])
    }};
}
/// Une clé rangée pour plus tard (une table, une constante) : `texte(cle)` la traduira.
macro_rules! cle { ($en:literal) => { $en }; }

// Les nombres

/// Séparateur de milliers et virgule décimale de la région.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Chiffres { pub milliers: char, pub decimale: char, /// Ce qui précède « % ».
    pub avant_pour_cent: &'static str }

pub fn chiffres() -> Chiffres {
    static C: OnceLock<Chiffres> = OnceLock::new();
    // Le format des nombres se règle à part de la langue : un Mac en anglais, en France, écrit « 1 527,5 ».
    #[cfg(target_os = "macos")]
    return *C.get_or_init(|| { let (milliers, decimale) = crate::macos::separateurs(); de_separateurs(milliers, decimale) });
    #[cfg(not(target_os = "macos"))]
    *C.get_or_init(|| region(&["LC_ALL", "LC_NUMERIC", "LANG"].into_iter().find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty())).unwrap_or_default()))
}

#[cfg_attr(target_os = "macos", allow(dead_code))]
fn region(locale: &str) -> Chiffres {
    let l = locale.split(['_', '.', '@', '-']).next().unwrap_or("");
    let (milliers, decimale) = match l {
        "fr" => ('\u{202f}', ','),
        "de" | "es" | "it" | "nl" | "pt" | "da" | "tr" | "id" => ('.', ','),
        "sv" | "nb" | "nn" | "fi" | "ru" | "uk" | "pl" | "cs" | "sk" => ('\u{a0}', ','),
        _ => (',', '.'),
    };
    de_separateurs(milliers, decimale)
}

fn de_separateurs(milliers: char, decimale: char) -> Chiffres {
    Chiffres { milliers, decimale, avant_pour_cent: match (milliers, decimale) { ('\u{202f}', _) => "\u{202f}", (_, ',') => "\u{a0}", _ => "" } }
}

/// Un entier groupé dès quatre chiffres : « 1 527 » comme « 408 951 », jamais l'un sans l'autre.
pub fn nombre(n: i64) -> String { groupe(n, chiffres()) }
fn groupe(n: i64, c: Chiffres) -> String {
    let s = n.unsigned_abs().to_string();
    let mut out = String::from(if n < 0 { "-" } else { "" });
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) { out.push(c.milliers); }
        out.push(ch);
    }
    out
}
/// Un nombre à `decimales` chiffres après la virgule.
pub fn decimal(x: f64, decimales: usize) -> String {
    let c = chiffres();
    let s = format!("{:.*}", decimales, x.abs());
    let (ent, frac) = s.split_once('.').unwrap_or((&s, ""));
    let mut out = groupe(ent.parse().unwrap_or(0), c);
    if x < 0. && x.abs() >= 0.5 * 10f64.powi(-(decimales as i32)) { out.insert(0, '-'); }
    if !frac.is_empty() { out.push(c.decimale); out.push_str(frac); }
    out
}
/// « 3,2 Go », « 50 Mo », « 12 ko » : les unités de la langue, la virgule de la région.
pub fn octets(n: u64) -> String {
    let v = n as f64;
    let (x, unite) = if v < 1e6 { (v / 1e3, t!("kB")) } else if v < 1e9 { (v / 1e6, t!("MB")) } else { (v / 1e9, t!("GB")) };
    let mut s = decimal(x, usize::from(x < 100. && v >= 1e6));
    // « 2 Go » plutôt que « 2,0 Go ».
    if let Some(r) = s.strip_suffix('0').and_then(|r| r.strip_suffix(chiffres().decimale)) { s = r.to_owned(); }
    format!("{s}\u{202f}{unite}")
}
/// « 45 % » ou « 45% » selon la région : le signe n'a rien à faire dans une clé.
pub fn pour_cent(part: f64) -> String { format!("{}{}%", nombre((part * 100.).round() as i64), chiffres().avant_pour_cent) }

// Le catalogue

pub(crate) struct Entree { pub cle: String, pub pluriel: Option<String>, pub formes: Vec<String>, pub floue: bool,
    #[cfg_attr(not(test), allow(dead_code))] pub ligne: usize }

/// Lit un `.po` : `msgid`, `msgid_plural`, `msgstr`, `msgstr[i]`, lignes de suite, commentaires.
/// L'en-tête (clé vide) est laissé de côté.
pub(crate) fn lit_po(po: &str) -> Vec<Entree> {
    let mut out = vec![];
    let mut e: Option<Entree> = None;
    let mut floue = false;
    // Le champ en cours : 0 msgid, 1 msgid_plural, 2+i msgstr[i].
    let mut champ = 0;
    let ferme = |e: &mut Option<Entree>, out: &mut Vec<Entree>| if let Some(x) = e.take() && !x.cle.is_empty() { out.push(x) };
    for (n, ligne) in po.lines().enumerate() {
        let l = ligne.trim();
        if l.is_empty() { ferme(&mut e, &mut out); continue }
        if let Some(c) = l.strip_prefix("#,") { floue |= c.split(',').any(|f| f.trim() == "fuzzy"); continue }
        if l.starts_with('#') { continue }
        let (mot, reste) = l.split_once(' ').unwrap_or((l, ""));
        let valeur = if l.starts_with('"') { chaine(l) } else { chaine(reste.trim()) };
        match mot {
            "msgid" => {
                ferme(&mut e, &mut out);
                e = Some(Entree { cle: valeur, pluriel: None, formes: vec![], floue: std::mem::take(&mut floue), ligne: n + 1 });
                champ = 0;
            }
            "msgid_plural" => { if let Some(x) = &mut e { x.pluriel = Some(valeur); } champ = 1; }
            _ if mot.starts_with("msgstr") => {
                let i = mot.strip_prefix("msgstr[").and_then(|r| r.strip_suffix(']')).and_then(|i| i.parse().ok()).unwrap_or(0);
                if let Some(x) = &mut e { if x.formes.len() <= i { x.formes.resize(i + 1, String::new()); } x.formes[i] = valeur; }
                champ = 2 + i;
            }
            _ if l.starts_with('"') => if let Some(x) = &mut e {
                match champ { 0 => x.cle.push_str(&valeur), 1 => if let Some(p) = &mut x.pluriel { p.push_str(&valeur) }, i => if let Some(f) = x.formes.get_mut(i - 2) { f.push_str(&valeur) } }
            },
            _ => {}
        }
    }
    ferme(&mut e, &mut out);
    out
}

/// Le contenu d'une chaîne entre guillemets, échappements C compris.
fn chaine(s: &str) -> String {
    let s = s.strip_prefix('"').and_then(|s| s.strip_suffix('"')).unwrap_or(s);
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c != '\\' { out.push(c); continue }
        match it.next() { Some('n') => out.push('\n'), Some('t') => out.push('\t'), Some(c) => out.push(c), None => {} }
    }
    out
}

#[cfg(test)]
#[path = "textes_tests.rs"]
mod tests;
