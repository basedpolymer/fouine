//! Couleurs et caractères : ceux de la « Planche ». Gris neutres, noir, et une seule encre, l'or : le
//! surligneur, et l'accent du signe, des numéros et des dessins.
use rune::tok::{Family, TextStyle};
use rune::Color;
use serde_json::Value;

/// « Fouine Modern » : New Computer Modern 8.1.1 en graisse Book, le dessin de Latin Modern au trait plus épais,
/// réduite et renommée par `Tools/polices.py`. Sans pour l'interface, romain pour ce qui se lit, chasse fixe pour le
/// code et les dessins ; les symboles que les trois n'ont pas viennent de la quatrième.
pub static POLICES: &[&[u8]] = &[
    include_bytes!("../polices/fouine-modern-sans-regular.otf"), include_bytes!("../polices/fouine-modern-sans-bold.otf"), include_bytes!("../polices/fouine-modern-sans-italic.otf"),
    include_bytes!("../polices/fouine-modern-roman-regular.otf"), include_bytes!("../polices/fouine-modern-roman-italic.otf"),
    include_bytes!("../polices/fouine-modern-roman-bold.otf"), include_bytes!("../polices/fouine-modern-roman-bolditalic.otf"),
    include_bytes!("../polices/fouine-modern-mono-regular.otf"), include_bytes!("../polices/fouine-modern-mono-italic.otf"), include_bytes!("../polices/fouine-modern-mono-bold.otf"),
    include_bytes!("../polices/fouine-modern-symbols-regular.otf"), include_bytes!("../polices/fouine-modern-symbols-bold.otf")];
pub const FAMILLES: (&str, &str) = ("Fouine Modern Sans, Fouine Modern Symbols", "Fouine Modern Mono, Fouine Modern Symbols");
const LIVRE: Family = Family::Named("Fouine Modern Roman, Fouine Modern Symbols");

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Theme {
    pub bureau: Color, pub panneau: Color, pub papier: Color, pub encre: Color, pub doux: Color, pub trait_: Color,
    pub choix: Color, pub surligneur: Color, pub sur: Color,
    /// L'encre en petit texte : le signe, les numéros, la seconde couche des dessins.
    pub accent: Color,
    pub sombre: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Choix { #[default] Systeme, Clair, Sombre, Noctalia }
impl Choix {
    /// Les noms sont des clés du catalogue.
    pub const TOUS: [(Self, &'static str); 4] = [(Self::Systeme, cle!("System")), (Self::Clair, cle!("Light")), (Self::Sombre, cle!("Dark")), (Self::Noctalia, cle!("Noctalia colours"))];
}

fn hex(c: u32) -> Color { Color::srgb(c) }

/// Les surligneurs, un par terme cherché : l'or, puis quatre encres éteintes de même clarté. Cherchées par le
/// calcul pour rester distinctes entre elles, à la vue ordinaire comme sans rouge, sans vert ou sans bleu, le
/// texte lisible dessus et, mêlées au blanc d'une page dessinée, le noir aussi.
const SURLIGNEURS: [[u32; 5]; 2] = [[0xdabf97, 0x81bdda, 0xe29cb1, 0xabe1cd, 0xdbc9fe], [0x8a6b3b, 0x2f6790, 0x924563, 0x478678, 0x7a6db2]];

fn clair() -> Theme { Theme { bureau: hex(0xeceef0), panneau: hex(0xf9fafb), papier: hex(0xffffff), encre: hex(0x1b1616), doux: hex(0x595959),
    trait_: hex(0xbfbfbf), choix: hex(0xffffff), surligneur: hex(0xdabf97), sur: hex(0x1b1616), accent: hex(0x926c33), sombre: false } }
fn sombre() -> Theme { Theme { bureau: hex(0x222222), panneau: hex(0x292929), papier: hex(0x303030), encre: hex(0xdbdbdb), doux: hex(0xa6a6a6),
    trait_: hex(0x5c5c5c), choix: hex(0x3a3a3a), surligneur: hex(0x8a6b3b), sur: hex(0xdbdbdb), accent: hex(0xcfae7a), sombre: true } }

impl Theme {
    /// La couleur d'un terme, par son rang dans la requête. Le premier garde celle du surligneur ; la teinte
    /// qui en est la plus proche (l'or, sauf si l'accent de Noctalia le remplace) ne sert pas aux autres.
    pub fn surligneur_de(&self, terme: usize) -> Color {
        match self.rang_de(terme) { None => self.surligneur, Some(n) => hex(SURLIGNEURS[self.sombre as usize][n]) }
    }
    /// La même, sur le papier blanc d'une page dessinée : l'encre y est noire, un surligneur du thème sombre la
    /// noierait. Ce sont donc les teintes claires, et un accent foncé s'éclaircit.
    pub fn surligneur_papier(&self, terme: usize) -> Color {
        match self.rang_de(terme) {
            Some(n) => hex(SURLIGNEURS[0][n]),
            None if self.surligneur == hex(SURLIGNEURS[1][0]) => hex(SURLIGNEURS[0][0]),
            None => (0..10).map(|i| self.surligneur.mix(Color::WHITE, i as f32 / 10.)).find(|c| c.luminance() >= 0.4).unwrap_or(Color::WHITE),
        }
    }
    /// Le rang d'un terme parmi les surligneurs ; `None` : celui du thème.
    fn rang_de(&self, terme: usize) -> Option<usize> {
        let palette = SURLIGNEURS[self.sombre as usize];
        let loin = |c: u32| { let (a, b) = (hex(c).to_oklab(), self.surligneur.to_oklab()); (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f32>() };
        let proche = (0..palette.len()).min_by(|a, b| loin(palette[*a]).total_cmp(&loin(palette[*b]))).unwrap_or(0);
        match terme % palette.len() { 0 => None, n => (0..palette.len()).filter(|i| *i != proche).nth(n - 1) }
    }
    /// L'or d'office, quelles que soient les couleurs ; `accent` fait suivre au surligneur et à
    /// l'accent ceux de Noctalia, s'il est là.
    pub fn de(choix: Choix, sombre: bool, noctalia: Option<&[Theme; 2]>, accent: bool) -> Self {
        let mut t = match (choix, noctalia) {
            (Choix::Clair, _) => clair(), (Choix::Sombre, _) => self::sombre(),
            (Choix::Noctalia, Some(n)) => n[sombre as usize],
            _ => if sombre { self::sombre() } else { clair() },
        };
        let source = match noctalia.filter(|_| accent) { Some(n) => n[t.sombre as usize], None => if t.sombre { self::sombre() } else { clair() } };
        (t.surligneur, t.sur, t.accent) = (source.surligneur, source.sur, source.accent);
        t
    }
}

/// La palette de Noctalia, claire puis sombre. `None` si Noctalia n'est pas là.
pub fn noctalia() -> Option<[Theme; 2]> { if cfg!(target_os = "macos") { return None } communautaire().or_else(appliquee) }

/// Les couleurs que Noctalia applique en ce moment aux applications GTK : le seul endroit où se
/// lisent ses palettes intégrées et celles tirées du fond d'écran. Un seul mode, donc deux fois le même.
fn appliquee() -> Option<[Theme; 2]> {
    let dir = std::env::var_os("XDG_CONFIG_HOME").map(Into::into).unwrap_or_else(|| fouine_core::paths::home().join(".config"));
    let t = depuis_css(&std::fs::read_to_string(dir.join("gtk-4.0/noctalia.css")).ok()?)?;
    Some([t, t])
}
fn depuis_css(css: &str) -> Option<Theme> {
    let c = |nom: &str| {
        let v = css.lines().find_map(|l| l.trim().strip_prefix("@define-color ")?.strip_prefix(nom)?.strip_prefix(' '))?;
        let n = u32::from_str_radix(v.trim().strip_prefix('#')?.get(..6)?, 16).ok()?;
        Some((hex(n), (n >> 16 & 255) * 3 + (n >> 8 & 255) * 6 + (n & 255)))
    };
    let ((fond, clarte), (encre, _), (haut, _), (accent, _), (sur, _)) =
        (c("window_bg_color")?, c("window_fg_color")?, c("card_bg_color")?, c("accent_bg_color")?, c("accent_fg_color")?);
    let sombre = clarte < 1280;
    let loin = if sombre { Color::BLACK } else { Color::WHITE };
    Some(Theme { bureau: if sombre { fond.mix(loin, 0.3) } else { haut }, panneau: if sombre { fond } else { fond.mix(haut, 0.5) }, papier: if sombre { fond.mix(haut, 0.35) } else { fond },
        encre, doux: encre.mix(fond, 0.3), trait_: fond.mix(encre, 0.16), choix: if sombre { haut } else { fond }, surligneur: accent, sur,
        // Sur son fond, l'accent de GTK se lit ; en petit texte il lui faut un peu d'encre.
        accent: accent.mix(encre, 0.25), sombre })
}

fn communautaire() -> Option<[Theme; 2]> {
    let dir = std::env::var_os("XDG_STATE_HOME").map(Into::into).unwrap_or_else(|| fouine_core::paths::home().join(".local/state")).join("noctalia");
    let reglages = std::fs::read_to_string(dir.join("settings.toml")).ok()?;
    reglages.lines().find_map(|l| l.trim().strip_prefix("source")).filter(|v| v.contains("\"community\""))?;
    let nom = reglages.lines().find_map(|l| l.trim().strip_prefix("community_palette")?.split('"').nth(1))?;
    let fichier = dir.join("community-palettes").join(format!("{}.json", nom.replace(' ', "%20")));
    let v: Value = serde_json::from_slice(&std::fs::read(fichier).ok()?).ok()?;
    let lit = |mode: &str, sombre: bool| {
        let c = |k: &str| Some(hex(u32::from_str_radix(v[mode][k].as_str()?.strip_prefix('#')?.get(..6)?, 16).ok()?));
        let (fond, encre) = (c("surface")?, c("on_surface")?);
        let loin = if sombre { Color::WHITE } else { Color::BLACK };
        // Le texte d'un bureau est discret ; celui d'un livre doit se lire des heures.
        Some(Theme { bureau: if sombre { fond } else { c("hover")? }, panneau: c("surface_container")?, papier: if sombre { fond.mix(c("hover")?, 0.5) } else { fond },
            encre: encre.mix(loin, if sombre { 0.35 } else { 0.5 }), doux: encre, trait_: c("outline_variant")?, choix: if sombre { c("hover")? } else { fond },
            surligneur: c("primary")?.mix(Color::WHITE, if sombre { 0.15 } else { 0.35 }), sur: if sombre { c("on_primary")? } else { Color::BLACK },
            accent: c("primary")?.mix(encre, 0.25), sombre })
    };
    Some([lit("light", false)?, lit("dark", true)?])
}

const fn ui(size: f32, weight: f32, line_height: f32) -> TextStyle { TextStyle { line_height, ..TextStyle::new(size, weight) } }
// Computer Modern a l'œil petit : les corps sont d'un point à deux plus grands qu'avec
// une linéale d'écran, pour la même taille apparente. Deux graisses seulement, 400 et 700.
pub const TITRE: TextStyle = ui(26., 700., 32.);
pub const SAISIE: TextStyle = ui(19., 400., 26.);
pub const CORPS: TextStyle = ui(16., 400., 21.);
pub const FORT: TextStyle = ui(16., 700., 21.);
pub const PETIT: TextStyle = ui(14.5, 400., 19.);
pub const PETIT_FORT: TextStyle = ui(14.5, 700., 19.);
pub const EXTRAIT: TextStyle = TextStyle { family: LIVRE, ..ui(15.5, 400., 21.) };
pub const LECTURE: TextStyle = TextStyle { family: LIVRE, ..ui(20., 400., 31.) };
pub const CITATION: TextStyle = TextStyle { family: LIVRE, ..ui(16.5, 400., 23.) };
pub const LEGENDE: TextStyle = TextStyle { family: LIVRE, ..ui(15., 400., 19.) };
pub const CODE: TextStyle = TextStyle { family: Family::Mono, ..ui(15.5, 400., 22.) };
pub const PETIT_CODE: TextStyle = TextStyle { family: Family::Mono, ..ui(13.5, 400., 19.) };
/// Le romain à un corps libre : le nom en capitales, les titres d'une planche.
pub const fn romain(corps: f32) -> TextStyle { TextStyle { family: LIVRE, ..ui(corps, 400., corps * 1.2) } }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn or_d_office_l_accent_de_noctalia_sur_demande() {
        let mut n = [clair(), sombre()];
        for t in &mut n { t.surligneur = hex(0x9c6c4f); t.accent = hex(0x7c4c2f); t.bureau = hex(0x2a2018); }
        for choix in [Choix::Systeme, Choix::Clair, Choix::Sombre, Choix::Noctalia] {
            for fonce in [false, true] {
                let t = Theme::de(choix, fonce, Some(&n), false);
                let planche = if t.sombre { sombre() } else { clair() };
                assert_eq!((t.surligneur, t.accent), (planche.surligneur, planche.accent), "{choix:?}");
                let suivi = Theme::de(choix, fonce, Some(&n), true);
                assert_eq!((suivi.surligneur, suivi.accent), (hex(0x9c6c4f), hex(0x7c4c2f)), "{choix:?}");
                // Sans Noctalia, l'accent demandé ne change rien.
                assert_eq!(Theme::de(choix, fonce, None, true), Theme::de(choix, fonce, None, false));
            }
        }
        // Les couleurs de Noctalia gardent leur fond, seuls le surligneur et l'accent reviennent à l'or.
        assert_eq!(Theme::de(Choix::Noctalia, false, Some(&n), false).bureau, hex(0x2a2018));
    }

    /// Le premier terme garde le surligneur, les suivants ont chacun leur teinte, puis elles se répètent.
    #[test]
    fn une_couleur_par_terme() {
        let mut accent = clair();
        accent.surligneur = hex(0x8fb8d8);
        for t in [clair(), sombre(), accent] {
            let c: Vec<Color> = (0..5).map(|n| t.surligneur_de(n)).collect();
            assert_eq!((c[0], t.surligneur_de(5), t.surligneur_de(6)), (t.surligneur, c[0], c[1]));
            for (i, a) in c.iter().enumerate() { for b in &c[i + 1..] {
                let (a, b) = (a.to_oklab(), b.to_oklab());
                let d = (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f32>().sqrt();
                assert!(d > 0.08, "{d}");
            } }
            // Le noir se lit sur chacun, posé sur une page blanche (9 pour 1), et ils restent distincts.
            let f: Vec<Color> = (0..5).map(|n| t.surligneur_papier(n)).collect();
            for (i, a) in f.iter().enumerate() {
                assert!(a.luminance() >= 0.4, "{}", a.hex());
                for b in &f[i + 1..] {
                    let (a, b) = (a.to_oklab(), b.to_oklab());
                    let d = (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f32>().sqrt();
                    assert!(d > 0.08, "{d}");
                }
            }
        }
        assert_eq!((clair().surligneur_de(1), accent.surligneur_de(1)), (hex(0x81bdda), hex(0xdabf97)), "le bleu de l'accent ne revient pas");
    }

    /// Un nom de famille qui ne serait plus celui des fichiers rendrait la main à la police du système, sans rien dire.
    #[test]
    fn les_familles_sont_celles_des_fichiers() {
        let mut rt = rune::Runtime::new((), |(), _| rune::el(), (10., 10.), rune::Env::new(false, 1.));
        let lues: Vec<String> = POLICES.iter().flat_map(|p| rt.add_static_font(p)).collect();
        let Family::Named(livre) = LIVRE else { panic!() };
        for f in [FAMILLES.0, FAMILLES.1, livre].iter().flat_map(|l| l.split(", ")) { assert!(lues.iter().any(|x| x == f), "{f} : {lues:?}"); }
    }

    /// Les couleurs de la Planche (fouine-identite/INTEGRATION.md), et des gris sans teinte.
    #[test]
    fn la_planche() {
        assert_eq!((clair().surligneur, clair().accent, sombre().surligneur, sombre().accent), (hex(0xdabf97), hex(0x926c33), hex(0x8a6b3b), hex(0xcfae7a)));
        assert_eq!((clair().doux, clair().trait_, sombre().bureau, sombre().doux), (hex(0x595959), hex(0xbfbfbf), hex(0x222222), hex(0xa6a6a6)));
    }
}
