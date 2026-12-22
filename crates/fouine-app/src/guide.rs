//! Le guide (`docs/guide.md`, `docs/fr/guide.md`), dans sa propre fenêtre : F1, ou l'onglet À propos.
//! Comme le `GuideLocator` du Swift : le français pour une interface française, l'anglais sinon.
use crate::etat::Etat;
use crate::textes::{Langue, langue};
use crate::theme::{self, Theme};
use crate::vue::barre;
use rune::{Cx, El, ScrollSpec, Tx, col};

const EN: &str = include_str!("../../../docs/guide.md");
const FR: &str = include_str!("../../../docs/fr/guide.md");
/// Ce qui se dit autrement sur un Mac : des parties entières, chacune à la place de celle dont le rang est dans `MAC`.
#[cfg(any(target_os = "macos", test))]
const DU_MAC: [&str; 2] = [include_str!("../../../docs/guide-mac.md"), include_str!("../../../docs/fr/guide-mac.md")];
/// Dossiers, Lecture, Zone de notification, Liens, Quand quelque chose cloche.
#[cfg(any(target_os = "macos", test))]
const RANGS: [usize; 5] = [5, 6, 7, 8, 10];

pub fn source(l: Langue) -> String {
    let texte = if l == Langue::Francais { FR } else { EN };
    #[cfg(target_os = "macos")]
    return mac(texte, DU_MAC[usize::from(l == Langue::Francais)]);
    #[cfg(not(target_os = "macos"))]
    texte.to_owned()
}

#[cfg(any(target_os = "macos", test))]
fn mac(texte: &str, autres: &str) -> String {
    let mut parties: Vec<String> = texte.split("\n## ").map(|p| crate::touches::du_mac(p)).collect();
    for (rang, p) in RANGS.into_iter().zip(format!("\n{autres}").split("\n## ").skip(1)) { parties[rang] = p.to_owned(); }
    parties.join("\n## ")
}

impl Etat {
    pub fn guide(&mut self, _tx: &mut Tx) {
        let Some(h) = crate::poignee() else { return };
        if let Some(w) = self.reg.fenetre_guide.take() { w.close(); }
        let spec = rune::SharedWindowSpec::new("guide", t!("Fouine Guide"), (640., 820.), vue).chrome(crate::vue::TITREE);
        self.reg.fenetre_guide = Some(h.open_shared_window(spec));
    }
}

fn vue(s: &Etat, cx: &mut Cx<Etat>) -> El {
    let t = Theme::de(s.reg.apparence, cx.system_dark(), s.reg.noctalia.as_ref(), s.reg.prefs.accent);
    let blocs = crate::markdown::blocs(&source(langue())).into_iter().map(|b| crate::page::bloc_md(b, theme::CORPS, &t, 1., &mut |e, _| e));
    barre(col().key("guide").scroll(ScrollSpec { stick_bottom: false }).w_full().h_full().fill(t.papier)
        .child(col().w_full().max_w(720.).px(36.).py(30.).gap(12.).children(blocs)), &t).w_full().h_full()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Le Swift : GuideLocator. Le guide suit la langue de l'interface, l'anglais sinon ; livré dans
    /// le programme, il ne peut pas manquer. Il n'a aucun lien qui mènerait hors de sa fenêtre.
    #[test]
    fn le_guide_suit_la_langue_et_ne_mene_nulle_part_ailleurs() {
        assert_eq!(source(Langue::Francais).lines().next(), FR.lines().next());
        assert_eq!(source(Langue::Anglais).lines().next(), EN.lines().next());
        for g in [EN, FR, DU_MAC[0], DU_MAC[1]] { assert!(!g.contains("](") && !g.contains("<a "), "un lien dans le guide"); }
    }

    #[test]
    fn les_deux_guides_ont_les_memes_parties() {
        // Une partie ajoutée d'un côté s'ajoute de l'autre.
        let titres = |s: &str| crate::markdown::blocs(s).iter().filter(|b| matches!(b.sorte, crate::markdown::Sorte::Titre(_))).count();
        assert_eq!(titres(EN), titres(FR));
        assert!(titres(EN) > 5);
    }

    #[test]
    fn le_guide_du_mac_parle_du_mac() {
        for (texte, autres) in [(EN, DU_MAC[0]), (FR, DU_MAC[1])] {
            let g = mac(texte, autres);
            assert_eq!(g.matches("\n## ").count(), texte.matches("\n## ").count());
            assert_eq!(autres.matches("## ").count(), RANGS.len());
            for x in ["Ctrl", "F1", "fouine-app", "Alt ", "tray", "notification", "desktop", "gestionnaire de fichiers", "file manager"] { assert!(!g.contains(x), "{x}"); }
            assert!(g.contains("⌘G") && g.contains("⌥←") && g.contains("⌥⌘F"));
        }
    }
}
