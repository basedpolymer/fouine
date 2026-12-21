//! La Planche dans l'application, par touches : les dessins en caractères à deux couches, le signe
//! selon l'état, la jauge, les filets et le nom en capitales espacées. La lecture reste sobre : rien
//! d'ici n'entre dans la page d'un document.
use crate::theme::{self, Theme};
use crate::vue::mot;
use rune::tok::{Family, TextStyle};
use rune::{El, Span, el, rich, row};

/// Un dessin : le noir, puis l'encre, sur la même grille.
pub struct Dessin { noir: &'static str, encre: &'static str,
    /// En aplat l'encre porte toute la silhouette : elle passe sous le noir, comme au tirage, sinon elle le noie.
    dessous: bool }
/// Elle épie : rien trouvé.
pub const EPIE: Dessin = Dessin { noir: include_str!("../dessins/epie-trame-64-encre1.txt"), encre: include_str!("../dessins/epie-trame-64-encre2.txt"), dessous: false };
/// Elle bondit : la première passe, l'écran de départ.
pub const BONDIT: Dessin = Dessin { noir: include_str!("../dessins/bondit-trame-64-encre1.txt"), encre: include_str!("../dessins/bondit-trame-64-encre2.txt"), dessous: false };
/// L'encre porte toute la silhouette : le colophon.
pub const BONDIT_APLAT: Dessin = Dessin { noir: include_str!("../dessins/bondit-aplat-64-encre1.txt"), encre: include_str!("../dessins/bondit-aplat-64-encre2.txt"), dessous: true };

/// La grille des dessins est faite pour la chasse fixe de Computer Modern : 0,525 cadratin par caractère.
const CHASSE: f32 = 0.525;
const COLONNES: f32 = 64.;
pub const NOM: &str = "FOUINE";
pub const LATIN: &str = "Martes foina";

impl Dessin {
    /// Le dessin sur `largeur` points pour ses 64 colonnes : interligne égal au corps, les deux couches
    /// l'une sur l'autre sans décalage, l'encre en second.
    pub fn vue(&self, largeur: f32, t: &Theme) -> El {
        let corps = largeur / (COLONNES * CHASSE);
        let f = TextStyle { family: Family::Mono, line_height: corps, features: "'liga' 0, 'calt' 0", ..TextStyle::new(corps, 400.) };
        // Chaque couche garde ses lignes vides : c'est ce qui les tient sur la même grille.
        let couche = |s: &'static str, c| mot(s.trim_end_matches('\n'), f, c).inert();
        let (dessous, dessus) = if self.dessous { ((self.encre, t.accent), (self.noir, t.encre)) } else { ((self.noir, t.encre), (self.encre, t.accent)) };
        // La boîte prend la taille de la première couche ; les deux ont les mêmes lignes.
        // Sous le noir, l'encre sort un peu du repérage, comme sur le colophon de la Planche : c'est ce qui la laisse voir.
        let (dx, dy) = if self.dessous { (largeur * 0.005, -largeur * 0.004) } else { (0., 0.) };
        el().role("img").label(t!("Fouine, drawn in characters")).child(couche(dessous.0, dessous.1)).child(couche(dessus.0, dessus.1).absolute(dx, dy))
    }
}

/// Ce que fait Fouine, en un signe d'une ligne. Entre accolades : ce qui s'écrit dans l'accent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Signe { Repos, Travail, Fini, Dort, Rien, Erreur, Emporte }
impl Signe {
    const fn source(self) -> &'static str {
        match self {
            Self::Repos => "~~(__{°}>", Self::Travail => "~~/\\_{°}>", Self::Fini => "~~(__{^}>", Self::Dort => "~~(__{-}> {z z}",
            Self::Rien => "~~(__{°}>{?}", Self::Erreur => "~~(__{x}>", Self::Emporte => "{[=]}<{°}__)~~",
        }
    }
    /// Le texte, et les étendues en accent.
    fn parts(self) -> (String, Vec<(usize, usize)>) {
        let (mut texte, mut accents, mut debut) = (String::new(), vec![], 0);
        for c in self.source().chars() {
            match c { '{' => debut = texte.len(), '}' => accents.push((debut, texte.len())), c => texte.push(c) }
        }
        (texte, accents)
    }
    /// Le signe en chasse fixe : `doux`, et l'accent là où il change de sens. Il ne se lit pas à voix
    /// haute : ce qu'il dit est déjà écrit à côté.
    pub fn vue(self, f: TextStyle, t: &Theme) -> El { self.vue_sur(f, t.doux, t.accent) }
    pub fn vue_sur(self, f: TextStyle, fond: rune::Color, accent: rune::Color) -> El {
        let (texte, accents) = self.parts();
        rich(texte, accents.into_iter().map(|(a, b)| Span::new(a, b).color(accent)).collect()).font(f).color(fond).role("presentation").inert()
    }
}

/// La jauge en caractères : `[############::::......] 41 %`. Sans total connu, elle ne promet rien.
pub fn jauge(part: Option<f32>, cases: usize) -> String {
    let Some(p) = part else { return format!("[{}]", ":".repeat(cases)) };
    let p = p.clamp(0., 1.);
    let pleines = ((p * cases as f32).floor() as usize).min(cases);
    // Ce qui se lit en ce moment : quatre cases au plus, devant ce qui est fait.
    let front = if p < 1. { (cases - pleines).min(4) } else { 0 };
    format!("[{}{}{}] {}", "#".repeat(pleines), ":".repeat(front), ".".repeat(cases - pleines - front), crate::textes::pour_cent(f64::from(p)))
}
/// La jauge, les cases faites dans l'accent ; avec le signe du travail devant, si on le demande.
pub fn jauge_vue(part: Option<f32>, cases: usize, signe: bool, f: TextStyle, t: &Theme) -> El {
    let j = jauge(part, cases);
    let faites = j.matches('#').count();
    row().gap(f.size).items_center().children(signe.then(|| Signe::Travail.vue(f, t)))
        .child(rich(j, vec![Span::new(1, 1 + faites).color(t.accent)]).font(f).color(t.doux).inert())
}

/// Le filet d'une planche : fort (1,5 point) ou fin.
pub fn filet(fort: bool, t: &Theme) -> El { el().w_full().h(if fort { 1.5 } else { 0.75 }).fill(t.encre) }

/// Le nom en capitales romaines espacées de 0,34 cadratin.
pub fn nom(corps: f32, t: &Theme) -> El {
    // L'interlettrage suit aussi la dernière lettre : on la rattrape pour que le nom reste centré.
    mot(NOM, TextStyle { tracking: corps * 0.34, ..theme::romain(corps) }, t.encre).pl(corps * 0.34)
}

/// « Fig. n / » en sans gras, puis la légende en romain : sous une figure.
pub fn legende(n: u32, texte: impl Into<String>, t: &Theme) -> El {
    let (numero, texte) = (format!("Fig. {n} /"), texte.into());
    // Le nom latin se compose en italique, comme sous toute planche.
    let latin = texte.find(LATIN).map(|i| Span::new(i, i + LATIN.len()).italic()).into_iter().collect();
    row().gap(6.).justify_center().items_baseline().flex_wrap().child(mot(numero, theme::PETIT_FORT, t.encre)).child(rich(texte, latin).font(theme::LEGENDE).color(t.doux).wrap().shrink().min_w(0.))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn les_deux_couches_ont_la_meme_grille() {
        for d in [&EPIE, &BONDIT, &BONDIT_APLAT] {
            assert_eq!(d.noir.lines().count(), d.encre.lines().count());
            assert!(d.noir.lines().chain(d.encre.lines()).all(|l| l.chars().count() <= COLONNES as usize && l.is_ascii()));
        }
    }

    #[test]
    fn le_signe_selon_l_etat() {
        let lu = |s: Signe| { let (t, a) = s.parts(); (t.clone(), a.iter().map(|(x, y)| t[*x..*y].to_owned()).collect::<Vec<_>>()) };
        assert_eq!(lu(Signe::Repos), ("~~(__°>".into(), vec!["°".to_owned()]));
        assert_eq!(lu(Signe::Travail), ("~~/\\_°>".into(), vec!["°".to_owned()]));
        assert_eq!(lu(Signe::Dort), ("~~(__-> z z".into(), vec!["-".to_owned(), "z z".to_owned()]));
        assert_eq!(lu(Signe::Rien), ("~~(__°>?".into(), vec!["°".to_owned(), "?".to_owned()]));
        assert_eq!(lu(Signe::Emporte), ("[=]<°__)~~".into(), vec!["[=]".to_owned(), "°".to_owned()]));
        assert_eq!((lu(Signe::Fini).1, lu(Signe::Erreur).1), (vec!["^".to_owned()], vec!["x".to_owned()]));
    }

    #[test]
    fn la_jauge() {
        assert_eq!(jauge(Some(0.41), 30).split(']').next().unwrap(), "[############::::..............");
        assert_eq!(jauge(Some(0.), 10).split(']').next().unwrap(), "[::::......");
        assert_eq!(jauge(Some(0.95), 10).split(']').next().unwrap(), "[#########:");
        assert_eq!(jauge(Some(1.), 10).split(']').next().unwrap(), "[##########");
        assert_eq!(jauge(None, 6), "[::::::]");
        assert!(jauge(Some(0.41), 30).contains("41"));
    }
}
