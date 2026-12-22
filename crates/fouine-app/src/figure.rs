//! Les dessins SVG d'une page web. Rune les remplit hors de tout navigateur : ni script, ni réseau, ni fichier. Ils
//! gardent leurs couleurs claires sur un papier blanc, comme une page de PDF.
use crate::theme;
use ab_glyph::Font;
use rune::SvgRasterOptions;
use std::{collections::HashMap, fmt::Write, sync::{Arc, LazyLock}};

/// Ce que les feuilles de style disent aux dessins : la valeur claire de chaque variable, et les règles.
#[derive(Debug, Default)]
pub struct Feuille { variables: HashMap<String, String>, regles: Vec<(String, String)> }

impl Feuille {
    pub fn de(css: &str) -> Self {
        let mut f = Self::default();
        let css = sans_commentaires(css);
        let mut reste = css.as_str();
        while let Some(o) = reste.find('{') {
            let selecteur = reste[..o].rsplit(['}', ';']).next().unwrap_or("").trim();
            let Some(fin) = fermante(&reste[o..]) else { break };
            let corps = &reste[o + 1..o + fin];
            reste = &reste[o + fin + 1..];
            // Un `@media` ne redit que le sombre, l'imprimé ou l'étroit.
            if selecteur.starts_with('@') { continue }
            for d in corps.split(';') {
                let Some((nom, valeur)) = d.split_once(':') else { continue };
                // La première valeur est celle du thème clair.
                if let Some(nom) = nom.trim().strip_prefix("--") { f.variables.entry(nom.to_owned()).or_insert_with(|| valeur.trim().to_owned()); }
            }
            f.regles.extend(selecteur.split(',').map(|s| (s.trim().to_owned(), corps.trim().to_owned())));
        }
        f
    }

    /// `var(--x, repli)` par sa valeur. Une variable inconnue devient l'encre.
    fn resout(&self, s: &str) -> String {
        let (mut s, mut tours) = (s.to_owned(), 0);
        while let Some(i) = s.find("var(") {
            tours += 1;
            let Some(f) = s[i..].find('(').and_then(|o| parenthese(&s[i + o..]).map(|f| i + o + f)) else { break };
            let dedans = &s[i + 4..f];
            let (nom, repli) = dedans.split_once(',').map_or((dedans, None), |(n, r)| (n, Some(r)));
            let v = self.variables.get(nom.trim().trim_start_matches("--")).map(String::as_str).or(repli).unwrap_or(ENCRE).trim();
            // Une variable qui se cite elle-même ne tourne pas sans fin.
            let v = if tours > 20_000 || v.contains(nom.trim()) { ENCRE.to_owned() } else { v.to_owned() };
            // La valeur peut tomber dans un attribut, entre guillemets doubles.
            s.replace_range(i..=f, &v.replace('"', "'"));
        }
        s
    }

    /// Les règles qui visent une classe du dessin. Ce qui l'entoure dans la page est supposé là, sauf un état.
    fn regles_de(&self, svg: &str) -> String {
        let classes: Vec<&str> = svg.split("class=").skip(1).filter_map(|s| s[1..].split(s.chars().next()?).next()).flat_map(str::split_whitespace).collect();
        let mut out = String::new();
        if classes.is_empty() { return out }
        for (selecteur, corps) in &self.regles {
            let Some(dernier) = selecteur.split([' ', '>']).rfind(|x| !x.is_empty()) else { continue };
            if !dernier.split('.').skip(1).any(|c| classes.contains(&c.split([':', '[', '#']).next().unwrap_or(""))) { continue }
            let vise: Vec<&str> = selecteur.split_whitespace().skip_while(|x| x.starts_with('#') || matches!(*x, "svg" | "figure" | ".jouet" | ">")).collect();
            let _ = writeln!(out, "{} {{ {} }}", vise.join(" "), corps);
        }
        out
    }
}

const ENCRE: &str = "#1b1616";

fn sans_commentaires(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut reste = css;
    while let Some(i) = reste.find("/*") {
        out.push_str(&reste[..i]);
        reste = reste[i + 2..].split_once("*/").map_or("", |x| x.1);
    }
    out + reste
}
fn paire(s: &str, ouvre: u8, ferme: u8) -> Option<usize> {
    let mut n = 0;
    s.bytes().position(|b| { if b == ouvre { n += 1 } else if b == ferme { n -= 1; return n == 0 } false })
}
fn fermante(s: &str) -> Option<usize> { paire(s, b'{', b'}') }
fn parenthese(s: &str) -> Option<usize> { paire(s, b'(', b')') }

/// Le dessin d'une page web en fichier SVG : son espace de noms, ses couleurs, ses règles et ses signes nommés.
fn autonome(svg: &str, f: &Feuille) -> Option<String> {
    let ouvre = svg.find('>')?;
    let (tete, suite) = svg.split_at(if svg[..ouvre].ends_with('/') { ouvre - 1 } else { ouvre });
    let mut out = String::with_capacity(svg.len() + 512);
    out.push_str(tete);
    let mut pose = |nom: &str, valeur: &str| if !tete.contains(&format!(" {nom}=")) { let _ = write!(out, " {nom}=\"{valeur}\""); };
    pose("xmlns", "http://www.w3.org/2000/svg");
    pose("font-size", "16");
    if svg.contains("xlink:") { pose("xmlns:xlink", "http://www.w3.org/1999/xlink"); }
    let regles = f.regles_de(svg);
    match suite.split_once('>') {
        Some((bord, dedans)) if !regles.is_empty() => { let _ = write!(out, "{bord}><style>{regles}</style>{dedans}"); }
        _ => out.push_str(suite),
    }
    Some(signes(&noms(&f.resout(&out)).replace("currentColor", ENCRE).replace("currentcolor", ENCRE)))
}

/// Rune écrit un texte dans une seule police : « ₀ », « ⁻³ » et « → », absents de celle des dessins, passent dans
/// celle des symboles.
fn signes(svg: &str) -> String {
    static DEUX: LazyLock<Option<[ab_glyph::FontRef<'static>; 2]>> = LazyLock::new(|| Some([ab_glyph::FontRef::try_from_slice(theme::POLICES[0]).ok()?, ab_glyph::FontRef::try_from_slice(theme::POLICES[10]).ok()?]));
    let Some([sans, symboles]) = DEUX.as_ref() else { return svg.to_owned() };
    let ailleurs = |c: char| !c.is_ascii() && sans.glyph_id(c).0 == 0 && symboles.glyph_id(c).0 != 0;
    let mut out = String::with_capacity(svg.len());
    let mut reste = svg;
    while let Some(i) = reste.find("<text") {
        let fin = reste[i..].find("</text>").map_or(reste.len(), |f| i + f);
        out.push_str(&reste[..i]);
        let mut texte = &reste[i..fin];
        while let Some(b) = texte.find('>') {
            let (balise, suite) = texte.split_at(b + 1);
            out.push_str(balise);
            let ecrit = &suite[..suite.find('<').unwrap_or(suite.len())];
            for morceau in ecrit.split_inclusive(|c| !ailleurs(c)) {
                let n = morceau.find(|c| !ailleurs(c)).unwrap_or(morceau.len());
                if n > 0 { let _ = write!(out, "<tspan font-family=\"Fouine Modern Symbols\">{}</tspan>", &morceau[..n]); }
                out.push_str(&morceau[n..]);
            }
            texte = &suite[ecrit.len()..];
        }
        out.push_str(texte);
        reste = &reste[fin..];
    }
    out + reste
}

/// `&nbsp;` et `&middot;` sont de l'HTML : en SVG, seuls cinq noms existent.
fn noms(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut reste = s;
    while let Some(i) = reste.find('&') {
        out.push_str(&reste[..i]);
        reste = &reste[i..];
        let fin = reste.bytes().take(12).position(|b| b == b';');
        let entier = fin.map(|f| &reste[..=f]);
        match entier {
            Some(e) if e.starts_with("&#") || matches!(e, "&amp;" | "&lt;" | "&gt;" | "&quot;" | "&apos;") => out.push_str(e),
            Some(e) if fouine_extract::unescape(e) != e => out.push_str(&fouine_extract::unescape(e)),
            _ => { out.push_str("&amp;"); reste = &reste[1..]; continue }
        }
        reste = &reste[entier.map_or(1, str::len)..];
    }
    out + reste
}

static POLICES: LazyLock<Vec<Arc<[u8]>>> = LazyLock::new(|| [0, 1, 2, 3, 4, 10].iter().map(|i| Arc::from(theme::POLICES[*i])).collect());

/// La taille d'un dessin dans sa page, en points : sa largeur demandée, et les proportions de son cadre.
pub fn taille(svg: &str) -> Option<[f32; 2]> {
    let corps = &svg[4.min(svg.len())..svg.find('>')?];
    let cote = |a: &str| fouine_extract::attribute(a, corps).and_then(|v| v.trim().trim_end_matches("px").parse::<f32>().ok()).filter(|x| *x > 0.);
    let cadre: Option<Vec<f32>> = fouine_extract::attribute("viewBox", corps).map(|v| v.split([' ', ',']).filter_map(|x| x.parse().ok()).collect());
    let cadre = cadre.filter(|c| c.len() == 4 && c[2] > 0. && c[3] > 0.).map(|c| [c[2], c[3]]);
    let [l, h] = match (cote("width"), cote("height"), cadre) {
        (Some(l), _, Some(c)) => [l, l * c[1] / c[0]],
        (Some(l), Some(h), None) => [l, h],
        (None, Some(h), Some(c)) => [h * c[0] / c[1], h],
        (None, _, Some(c)) => c,
        _ => return None,
    };
    (l.is_finite() && h.is_finite() && h < 20_000.).then_some([l, h])
}

/// `cote` : le plus grand côté à remplir, en pixels.
pub fn remplit(svg: &str, f: &Feuille, cote: u32) -> Result<(u32, u32, Vec<u8>), String> {
    let svg = autonome(svg, f).ok_or("vide")?;
    let mut o = SvgRasterOptions::new(cote.clamp(16, 4_096)).fallback_family("Fouine Modern Sans");
    for p in POLICES.iter() { o = o.font_bytes(p.clone()); }
    let (l, h, rgba) = rune::svg_rgba_with_options(svg.as_bytes(), &o).map_err(|e| e.to_string())?;
    // Un cadre que la page devait remplir par un script : rien à montrer.
    if rgba.as_chunks::<4>().0.iter().all(|p| p[..] == rgba[..4]) { return Err("blanc".into()) }
    Ok((l, h, rgba))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn un_dessin_prend_ses_couleurs_de_la_page() {
        let f = Feuille::de("/* a { } */ :root { --bleu: #2563a8; --bord: var(--bleu); --boucle: var(--boucle); --police: \"C625 Sans\", serif }
            @media (prefers-color-scheme: dark) { :root { --bleu: #6aa5e8 } } #carte .trait { stroke: var(--bord) } .ouvert .trait { stroke: red } .page p { color: red }");
        assert_eq!(f.resout("fill:var(--bord) var(--rien, var(--bleu)) var(--rien) var(--boucle) var(--police) var("), "fill:#2563a8 #2563a8 #1b1616 #1b1616 'C625 Sans', serif var(");
        let s = autonome("<svg viewBox=\"0 0 100 50\" width=100><path class=\"trait gros\" d=\"M0 0H9\"/><text x=\"1\">V₀&nbsp;&middot;&lt; a & b</text></svg>", &f).unwrap();
        assert!(s.starts_with("<svg viewBox=\"0 0 100 50\" width=100 xmlns=\"http://www.w3.org/2000/svg\" font-size=\"16\"><style>.trait { stroke: #2563a8 }\n.ouvert .trait { stroke: red }\n</style><path"), "{s}");
        assert!(s.contains("V<tspan font-family=\"Fouine Modern Symbols\">₀</tspan>\u{a0}·&lt; a &amp; b</text>"), "{s}");
    }

    #[test]
    fn un_dessin_se_remplit_ou_se_refuse() {
        let f = Feuille::default();
        let (l, h, v) = remplit("<svg viewBox=\"0 0 100 50\" width=\"100\"><rect width=\"50\" height=\"50\" fill=\"var(--rouge, #c0392b)\"/><text x=\"55\" y=\"30\">é₀</text></svg>", &f, 400).unwrap();
        assert_eq!((l, h, &v[..4]), (400, 200, &[0xc0, 0x39, 0x2b, 255][..]));
        assert_eq!(taille("<svg width=200 viewBox='0 0 100 50'>"), Some([200., 100.]));
        assert_eq!((taille("<svg width=\"100%\" viewBox=\"0,0,100,50\"/>"), taille("<svg>"), taille("")), (Some([100., 50.]), None, None));
        for s in ["", "<svg", "<svg>", "<svg viewBox=\"0 0 9 9\"></svg>", "<svg viewBox=\"0 0 9 9\"><g></svg>", "pas du svg>"] { assert!(remplit(s, &f, 100).is_err(), "{s}"); }
    }
}
