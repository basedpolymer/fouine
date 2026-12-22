//! Les formules, dessinées : RaTeX (KaTeX récrit en Rust) les compose, et leurs contours se remplissent à l'encre
//! du thème. Rien ne s'exécute : ni macros, ni réseau. Une formule refusée reste en TeX, telle qu'écrite.
use crate::theme;
use ab_glyph::{Font, FontRef, OutlineCurve, Point, point};
use ab_glyph_rasterizer::Rasterizer;
use ratex_types::{DisplayItem, DisplayList, PathCommand};
use rune::{Color, Pixels};
use std::{borrow::Cow, cell::RefCell, collections::HashMap, sync::LazyLock};

/// Une formule prête à poser sur une ligne, en points : ce qu'elle a de large, de haut et de profond.
#[derive(Clone)]
pub struct Image { pub pixels: Pixels, pub large: f32, pub haut: f32, pub bas: f32, /// Ce qui déborde de chaque bord.
    pub marge: f32 }

#[derive(PartialEq, Eq, Hash, Clone)]
struct Cle { tex: String, seule: bool, corps: u32, encre: [u8; 4], echelle: u32 }

thread_local! { static FAITES: RefCell<HashMap<Cle, Option<Image>>> = RefCell::default(); }
/// Au-delà, on oublie tout : ce qui est à l'écran se redessine aussitôt.
const GARDEES: usize = 3_000;

/// `seule` : une formule sur sa ligne, aux grands signes. `corps` : la taille du texte autour, en points.
pub fn image(tex: &str, seule: bool, corps: f32, encre: Color, echelle: f32) -> Option<Image> {
    let [r, v, b] = octets(encre);
    let cle = Cle { tex: tex.trim().to_owned(), seule, corps: corps.to_bits(), encre: [r, v, b, 255], echelle: echelle.to_bits() };
    if let Some(f) = FAITES.with_borrow(|f| f.get(&cle).cloned()) { return f }
    let faite = compose(&cle.tex, seule).and_then(|d| remplit(&d, corps, [r, v, b], echelle));
    FAITES.with_borrow_mut(|f| { if f.len() >= GARDEES { f.clear(); } f.insert(cle, faite.clone()); });
    faite
}

/// Une couleur en rouge, vert et bleu, de 0 à 255.
pub fn octets(c: Color) -> [u8; 3] { let [_, r, v, b] = u32::from_str_radix(&c.hex()[1..7], 16).unwrap_or(0).to_be_bytes(); [r, v, b] }

/// Ce que RaTeX en fait, ou rien : trop long, trop imbriqué pour la pile, ou pas du TeX.
fn compose(tex: &str, seule: bool) -> Option<DisplayList> {
    if tex.is_empty() || tex.len() > 4_096 || imbriquee(tex) > 48 { return None }
    if ["\\def", "\\gdef", "\\edef", "\\let", "\\newcommand", "\\renewcommand", "\\includegraphics"].iter().any(|m| tex.contains(m)) { return None }
    let source = if seule { tex.to_owned() } else { format!("\\textstyle {tex}") };
    let d = std::panic::catch_unwind(|| ratex_parser::parse(&source).ok().map(|n| ratex_layout::to_display_list(&ratex_layout::layout(&n, &Default::default())))).ok()??;
    let fini = [d.width, d.height, d.depth].iter().all(|x| x.is_finite() && (0. ..400.).contains(x));
    (fini && !d.items.is_empty()).then_some(d)
}

/// Le plus d'accolades, de fractions ou de racines ouvertes à la fois.
fn imbriquee(tex: &str) -> usize {
    let (mut ouvertes, mut plus, mut suite) = (0usize, 0, 0);
    for (i, c) in tex.char_indices() {
        match c {
            '{' | '^' | '_' => { ouvertes += usize::from(c == '{'); suite += usize::from(c != '{'); }
            '}' => { ouvertes = ouvertes.saturating_sub(1); suite = 0; }
            // `\sqrt\sqrt\sqrt x` s'imbrique sans accolades.
            '\\' => suite += usize::from(["\\sqrt", "\\frac", "\\left", "\\begin", "\\bar", "\\hat"].iter().any(|m| tex[i..].starts_with(m))),
            _ if c.is_whitespace() => {}
            _ => {}
        }
        plus = plus.max(ouvertes);
    }
    plus.max(suite / 8)
}

type Police = FontRef<'static>;
thread_local! { static POLICES: RefCell<HashMap<ratex_font::FontId, Option<Police>>> = RefCell::default(); }
/// Celles du livre, pour une lettre que KaTeX n'a pas : « é », « œ ».
static SECOURS: LazyLock<Vec<Police>> = LazyLock::new(|| [3, 10].iter().filter_map(|i| FontRef::try_from_slice(theme::POLICES[*i]).ok()).collect());

fn police(id: ratex_font::FontId) -> Option<Police> {
    POLICES.with_borrow_mut(|p| p.entry(id).or_insert_with(|| match ratex_katex_fonts::ttf_bytes(&format!("KaTeX_{}.ttf", id.as_str()))? {
        Cow::Borrowed(b) => FontRef::try_from_slice(b).ok(),
        Cow::Owned(_) => None,
    }).clone())
}

/// Le contour d'un signe, et ce qui le met à un cadratin de haut.
fn contour(nom: &str, code: u32) -> Option<(Vec<OutlineCurve>, f32)> {
    let id = ratex_font::FontId::parse(nom).unwrap_or(ratex_font::FontId::MainRegular);
    let c = ratex_font::katex_ttf_glyph_char(id, code);
    police(id).into_iter().chain(SECOURS.iter().cloned()).find_map(|p| {
        let g = p.glyph_id(c);
        if g.0 == 0 { return None }
        Some((p.outline(g).map_or_else(Vec::new, |o| o.curves), 1. / p.units_per_em()?))
    })
}

/// Dans la largeur du plan : au-delà, le remplisseur continue sur la ligne d'en dessous.
fn borne(p: Point, l: usize) -> Point { point(p.x.clamp(0., l as f32 - 0.01), p.y) }

/// Un plan d'encre : ce qui est rempli d'une même couleur, de 0 à 1 par pixel.
struct Plan { l: usize, h: usize, rgba: Vec<u8>, traits: Rasterizer, encre: [u8; 3], sale: bool }
impl Plan {
    /// Verse ce qui est tracé, par-dessus ce qui est déjà versé.
    fn verse(&mut self) {
        if !std::mem::take(&mut self.sale) { return }
        let (rgba, encre) = (&mut self.rgba, self.encre);
        self.traits.for_each_pixel(|i, a| {
            let a = a.min(1.);
            if a <= 0.004 { return }
            let p = &mut rgba[i * 4..i * 4 + 4];
            let dessous = f32::from(p[3]) / 255.;
            let tout = a + dessous * (1. - a);
            for (c, neuf) in p.iter_mut().zip(encre) { *c = ((f32::from(neuf) * a + f32::from(*c) * dessous * (1. - a)) / tout).round() as u8; }
            p[3] = (tout * 255.).round() as u8;
        });
        self.traits.clear();
    }
    fn prend(&mut self, encre: [u8; 3]) { if self.encre != encre { self.verse(); self.encre = encre; } self.sale = true; }
    fn rectangle(&mut self, x: f32, y: f32, l: f32, h: f32) {
        let (x0, x1) = (x.clamp(0., self.l as f32), (x + l).clamp(0., self.l as f32));
        let (y0, y1) = (y.clamp(0., self.h as f32), (y + h).clamp(0., self.h as f32));
        self.traits.draw_line(point(x0, y0), point(x0, y1));
        self.traits.draw_line(point(x1, y1), point(x1, y0));
    }
}

fn remplit(d: &DisplayList, corps: f32, encre: [u8; 3], echelle: f32) -> Option<Image> {
    const MARGE: f32 = 2.;
    let em = corps * echelle;
    // La ligne de base tombe sur un pixel entier : deux formules d'une même ligne ont le même appui.
    let (haut, bas) = ((d.height as f32 * em).ceil(), (d.depth as f32 * em).ceil());
    let (l, h) = ((d.width as f32 * em).ceil() + 2. * MARGE, haut + bas + 2. * MARGE);
    if l > 8_192. || h > 4_096. || l * h > 6e6 { return None }
    let (dx, dy) = (MARGE, MARGE + haut - d.height as f32 * em);
    let (l, h) = (l as usize, h as usize);
    let mut p = Plan { l, h, rgba: vec![0; l * h * 4], traits: Rasterizer::new(l, h), encre, sale: false };
    // Le noir de KaTeX est l'encre du texte ; une couleur demandée reste ce qu'elle est.
    let teinte = |c: &ratex_types::Color| if c.r + c.g + c.b == 0. { encre } else { [c.r, c.g, c.b].map(|x| (x.clamp(0., 1.) * 255.).round() as u8) };
    for i in &d.items {
        match i {
            DisplayItem::GlyphPath { x, y, scale, font, char_code, color } => {
                let (courbes, unite) = contour(font, *char_code)?;
                p.prend(teinte(color));
                let k = em * *scale as f32 * unite;
                let (x, y) = (*x as f32 * em + dx, *y as f32 * em + dy);
                let m = |q: Point| borne(point(x + q.x * k, y - q.y * k), l);
                for c in courbes { trace(&mut p.traits, c, m); }
            }
            DisplayItem::Line { x, y, width, thickness, color, .. } => {
                p.prend(teinte(color));
                let t = (*thickness as f32 * em).max(1.);
                p.rectangle(*x as f32 * em + dx, *y as f32 * em + dy - t / 2., *width as f32 * em, t);
            }
            DisplayItem::Rect { x, y, width, height, color } => {
                p.prend(teinte(color));
                p.rectangle(*x as f32 * em + dx, *y as f32 * em + dy, *width as f32 * em, *height as f32 * em);
            }
            DisplayItem::Path { x, y, commands, fill, color } => {
                let (x, y) = (*x as f32 * em + dx, *y as f32 * em + dy);
                chemin(&mut p, commands, *fill, teinte(color), |a, b| borne(point(x + *a as f32 * em, y + *b as f32 * em), l), 0.04 * em);
            }
        }
    }
    p.verse();
    let pixels = Pixels::from_rgba(l as u32, h as u32, p.rgba);
    let marge = MARGE / echelle;
    Some(Image { pixels, large: l as f32 / echelle - 2. * marge, haut: haut / echelle, bas: bas / echelle, marge })
}

fn trace(r: &mut Rasterizer, c: OutlineCurve, m: impl Fn(Point) -> Point) {
    match c {
        OutlineCurve::Line(a, b) => r.draw_line(m(a), m(b)),
        OutlineCurve::Quad(a, b, c) => r.draw_quad(m(a), m(b), m(c)),
        OutlineCurve::Cubic(a, b, c, d) => r.draw_cubic(m(a), m(b), m(c), m(d)),
    }
}

/// Un tracé : racine, accolade, flèche. Chacun de ses morceaux se verse seul, car deux morceaux tournés en sens
/// contraires s'effaceraient. Un trait non rempli a l'épaisseur `trait_`.
fn chemin(p: &mut Plan, commandes: &[PathCommand], rempli: bool, encre: [u8; 3], m: impl Fn(&f64, &f64) -> Point, trait_: f32) {
    let (mut debut, mut ici) = (point(0., 0.), point(0., 0.));
    let ligne = |p: &mut Plan, a: Point, b: Point| {
        if rempli { return p.traits.draw_line(a, b) }
        let (dx, dy) = (b.x - a.x, b.y - a.y);
        let n = trait_.max(1.) / 2. / (dx * dx + dy * dy).sqrt().max(1e-3);
        let (nx, ny) = (-dy * n, dx * n);
        let coins = [point(a.x + nx, a.y + ny), point(b.x + nx, b.y + ny), point(b.x - nx, b.y - ny), point(a.x - nx, a.y - ny)];
        for i in 0..4 { p.traits.draw_line(coins[i], coins[(i + 1) % 4]); }
    };
    p.verse();
    for c in commandes {
        p.prend(encre);
        match c {
            PathCommand::MoveTo { x, y } => {
                if rempli && ici != debut { p.traits.draw_line(ici, debut); }
                p.verse();
                (debut, ici) = (m(x, y), m(x, y));
            }
            PathCommand::LineTo { x, y } => { let b = m(x, y); ligne(p, ici, b); ici = b; }
            PathCommand::QuadTo { x1, y1, x, y } => { let b = m(x, y); if rempli { p.traits.draw_quad(ici, m(x1, y1), b); } else { ligne(p, ici, b); } ici = b; }
            PathCommand::CubicTo { x1, y1, x2, y2, x, y } => { let b = m(x, y); if rempli { p.traits.draw_cubic(ici, m(x1, y1), m(x2, y2), b); } else { ligne(p, ici, b); } ici = b; }
            PathCommand::Close => { ligne(p, ici, debut); ici = debut; }
        }
    }
    if rempli && ici != debut { p.traits.draw_line(ici, debut); }
    p.verse();
}

#[cfg(test)]
mod tests {
    use super::*;
    fn faite(tex: &str) -> Option<Image> { image(tex, false, 20., Color::BLACK, 2.) }
    fn encree(i: &Image) -> usize { i.pixels.rgba().chunks(4).filter(|p| p[3] > 128).count() }

    #[test]
    fn une_formule_se_pose_sur_la_ligne() {
        let (x, frac) = (faite("x").unwrap(), faite(r"\frac{a}{b}").unwrap());
        assert!(x.bas < 1. && x.haut > 6. && x.haut < 14. && x.large > 8. && x.large < 14., "{} {} {}", x.large, x.haut, x.bas);
        assert!(frac.bas > 4. && frac.haut > x.haut && encree(&frac) > encree(&x));
        // Sur sa ligne, une somme prend de la hauteur.
        assert!(image(r"\sum_{i=1}^n i", true, 20., Color::BLACK, 1.).unwrap().haut > image(r"\sum_{i=1}^n i", false, 20., Color::BLACK, 1.).unwrap().haut);
        // « é » n'est pas dans KaTeX : il vient de la police du livre.
        assert!(encree(&faite(r"\text{é}").unwrap()) > encree(&faite(r"\text{e}").unwrap()));
        assert!(encree(&faite(r"\sqrt{x}").unwrap()) > encree(&x));
    }

    #[test]
    fn une_formule_refusee_ne_casse_rien() {
        for t in ["", " ", r"\pasunecommande{x}", r"\frac{a", "}", r"\def\a{\a}\a", r"\begin{matrix}"] { assert!(faite(t).is_none(), "{t}"); }
        for t in ["{".repeat(3_000), r"\sqrt".repeat(800) + " x", "x^".repeat(2_000), r"\left(".repeat(600), "a".repeat(5_000)] { let _ = faite(&t); }
        assert_eq!(imbriquee("{{a}{b{c}}}"), 3);
    }
}
