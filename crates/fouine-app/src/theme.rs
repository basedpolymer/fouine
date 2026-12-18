//! Couleurs et caractères. La seule couleur vive est celle du surligneur.
use rune::tok::{Family, TextStyle};
use rune::Color;
use serde_json::Value;

pub static POLICES: &[&[u8]] = &[include_bytes!("../polices/interface.ttf"), include_bytes!("../polices/mono.ttf"),
    include_bytes!("../polices/texte.ttf"), include_bytes!("../polices/texte-italique.ttf")];
pub const FAMILLES: (&str, &str) = ("Atkinson Hyperlegible Next", "Atkinson Hyperlegible Mono");
const LIVRE: Family = Family::Named("Literata");

#[derive(Clone, Copy, PartialEq)]
pub struct Theme {
    pub bureau: Color, pub panneau: Color, pub papier: Color, pub encre: Color, pub doux: Color, pub trait_: Color,
    pub choix: Color, pub surligneur: Color, pub sur: Color, pub sombre: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Choix { #[default] Systeme, Clair, Sombre, Noctalia }
impl Choix {
    /// Les noms sont des clés du catalogue.
    pub const TOUS: [(Self, &'static str); 4] = [(Self::Systeme, cle!("System")), (Self::Clair, cle!("Light")), (Self::Sombre, cle!("Dark")), (Self::Noctalia, cle!("Noctalia colours"))];
    /// À côté de l'index : les essais, qui ont le leur, ne touchent pas au choix de Mathis.
    fn fichier() -> std::path::PathBuf { fouine_core::paths::database().with_extension("app.json") }
    pub fn lu() -> Self {
        let v: Option<Value> = std::fs::read(Self::fichier()).ok().and_then(|b| serde_json::from_slice(&b).ok());
        v.and_then(|v| Self::TOUS.into_iter().find(|c| v["apparence"] == format!("{:?}", c.0)).map(|c| c.0)).unwrap_or_default()
    }
    pub fn garde(self) -> std::io::Result<()> { std::fs::write(Self::fichier(), serde_json::json!({ "apparence": format!("{self:?}") }).to_string()) }
}

fn hex(c: u32) -> Color { Color::srgb(c) }

fn clair() -> Theme { Theme { bureau: hex(0xdfe4e6), panneau: hex(0xedf0f1), papier: hex(0xffffff), encre: hex(0x1a2225), doux: hex(0x566368),
    trait_: hex(0xc5cdd0), choix: hex(0xffffff), surligneur: hex(0xffd02e), sur: hex(0x1a2225), sombre: false } }
fn sombre() -> Theme { Theme { bureau: hex(0x101517), panneau: hex(0x171d20), papier: hex(0x1e2629), encre: hex(0xdde3e4), doux: hex(0x93a1a5),
    trait_: hex(0x2f3a3e), choix: hex(0x273135), surligneur: hex(0xf2c53a), sur: hex(0x15191a), sombre: true } }

impl Theme {
    pub fn de(choix: Choix, sombre: bool, noctalia: Option<&[Theme; 2]>) -> Self {
        match choix {
            Choix::Clair => clair(), Choix::Sombre => self::sombre(),
            Choix::Noctalia if noctalia.is_some() => noctalia.unwrap()[sombre as usize],
            _ => if sombre { self::sombre() } else { clair() },
        }
    }
}

/// La palette de Noctalia, claire puis sombre. `None` si Noctalia n'est pas là.
pub fn noctalia() -> Option<[Theme; 2]> { communautaire().or_else(appliquee) }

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
        encre, doux: encre.mix(fond, 0.3), trait_: fond.mix(encre, 0.16), choix: if sombre { haut } else { fond }, surligneur: accent, sur, sombre })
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
            surligneur: c("primary")?.mix(Color::WHITE, if sombre { 0.15 } else { 0.35 }), sur: if sombre { c("on_primary")? } else { Color::BLACK }, sombre })
    };
    Some([lit("light", false)?, lit("dark", true)?])
}

const fn ui(size: f32, weight: f32, line_height: f32) -> TextStyle { TextStyle { line_height, ..TextStyle::new(size, weight) } }
pub const TITRE: TextStyle = ui(24., 650., 31.);
pub const SAISIE: TextStyle = ui(18., 500., 26.);
pub const CORPS: TextStyle = ui(15., 400., 21.);
pub const FORT: TextStyle = ui(15., 650., 21.);
pub const PETIT: TextStyle = ui(13.5, 400., 19.);
pub const PETIT_FORT: TextStyle = ui(13.5, 650., 19.);
pub const EXTRAIT: TextStyle = TextStyle { family: LIVRE, ..ui(14., 400., 21.) };
pub const LECTURE: TextStyle = TextStyle { family: LIVRE, ..ui(18., 400., 30.) };
pub const CITATION: TextStyle = TextStyle { family: LIVRE, ..ui(15., 400., 23.) };
pub const CODE: TextStyle = TextStyle { family: Family::Mono, ..ui(14.5, 400., 22.) };
pub const PETIT_CODE: TextStyle = TextStyle { family: Family::Mono, ..ui(12.5, 400., 19.) };
