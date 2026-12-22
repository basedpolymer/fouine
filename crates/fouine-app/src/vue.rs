//! La page d'abord : une liste étroite (`liste.rs`), une grande page (`page.rs`), et ce qui s'ouvre
//! par-dessus. Ici, l'assemblage et les pièces que tous les écrans partagent.
use crate::etat::{Etat, Panneau};
use crate::{liste, page, reglages};
use crate::planche::Signe;
use crate::surligne::Marque;
use crate::theme::{self, Theme};
use crate::touches;
use rune::tok::TextStyle;
use rune::{Color, PointerButton, Cursor, Cx, El, ScrollSpec, TextHighlight, Transition, Tx, col, el, row, text};
use rune_kit_core::{ScrollBar, ScrollBarStyle};

pub fn mot(s: impl Into<String>, f: TextStyle, c: Color) -> El { text(s.into()).font(f).color(c) }
/// Chaque mot trouvé dans la couleur de son terme. `sur` : l'encre posée dessus ; aucune sur une page dessinée,
/// dont l'encre est noire et le papier blanc.
pub fn encres(m: &[Marque], t: &Theme, sur: Option<Color>) -> Vec<TextHighlight> {
    m.iter().map(|(r, terme)| { let c = if sur.is_some() { t.surligneur_de(*terme) } else { t.surligneur_papier(*terme) }; let mut h = TextHighlight::new(r.clone(), c).radius(3.); h.fg = sur; h }).collect()
}
/// Entrée presse un bouton comme Espace, à la façon de GTK : Rune suit le Mac, où Espace est seul à le faire.
pub fn bouton(cle: &str, nom: &str, t: &Theme) -> El {
    row().key(cle).role("button").label(nom).focusable(true).press_on_return().h(32.).px(11.).center().radius(6.).fill(t.papier).border(1., t.trait_).hover(t.encre.alpha(0.06))
        .cursor(Cursor::Pointer).child(mot(nom, theme::CORPS, t.encre))
}
pub fn lien(cle: String, nom: impl Into<String>, t: &Theme) -> El {
    let nom = nom.into();
    // 24 points de haut au moins : une cible qu'on touche sans viser.
    row().key(cle).role("button").focusable(true).press_on_return().min_h(24.).items_center().radius(4.).hover(t.encre.alpha(0.08)).cursor(Cursor::Pointer).child(mot(nom, theme::PETIT, t.doux))
}
/// Une ligne de menu, et sa touche.
pub fn entree(cle: &str, nom: &str, touche: Option<&str>, t: &Theme) -> El {
    row().key(cle.to_owned()).role("menuitem").label(nom.to_owned()).focusable(true).press_on_return().w_full().px(8.).py(6.).gap(22.).justify_between().radius(5.).hover(t.encre.alpha(0.06)).cursor(Cursor::Pointer)
        .child(mot(nom, theme::CORPS, t.encre)).children(touche.map(|k| mot(touches::touche(k), theme::PETIT, t.doux)))
}
pub fn barre(e: El, t: &Theme) -> El {
    let k = rune_kit_core::Kit::neutral(t.sombre);
    e.scroll_bar_styled(ScrollBarStyle::from_kit(&k))
}

pub fn vue(s: &Etat, cx: &mut Cx<Etat>) -> El {
    rune::marks::mark("fouine.vue");
    let t = Theme::de(s.reg.apparence, cx.system_dark(), s.reg.noctalia.as_ref(), s.reg.prefs.accent);
    s.lect.echelle.set(cx.env().scale);
    let (l, _) = cx.window_size();
    // Un index qui ne s'ouvre pas passe avant l'accueil : ses dossiers ne se lisent pas.
    if let Some(e) = s.panne() { return dit(s, &t, crate::ouverture::vue(s, &t, l, e)).child(poignee_de_fenetre()) }
    let large = (l * 0.23).clamp(250., 400.);
    let fond = || col().w_full().h_full().fill(t.bureau).transition(Transition::none());
    if s.accueil() { return dit(s, &t, fond().child(crate::racines::accueil(s, &t, l)).child(poignee_de_fenetre())) }
    let mut racine = fond()
        .child(liste::haut(s, &t, cx.titlebar_inset()))
        .child(row().key("corps").w_full().grow(1.).min_h(0.).child(liste::gauche(s, &t, large)).child(page::droite(s, &t, l)))
        .child(bas(s, &t, l))
        // Les boutons de côté de la souris, comme Alt ← et Alt →.
        .on_button(|s: &mut Etat, b, tx: &mut Tx| match b {
            PointerButton::Back => { s.revient(false, tx); true }
            PointerButton::Forward => { s.revient(true, tx); true }
            _ => false,
        })
        .on_drop_files(|s: &mut Etat, p: &[std::path::PathBuf], tx: &mut Tx| s.depose(p, tx));
    if let Some(p) = s.panneau {
        racine = racine.child(voile(p)).child(panneau(s, p, &t, cx.window_size()));
    }
    dit(s, &t, racine)
}

/// La hauteur du champ et de ses marges : la barre de titre d'un Mac, avec ses boutons au milieu.
#[cfg(target_os = "macos")]
pub const BARRE: f32 = 62.;
/// Sans champ, le haut de la fenêtre la déplace.
fn poignee_de_fenetre() -> El {
    let e = el().key("poignee").role("presentation").absolute(0., 0.).w_full();
    if cfg!(target_os = "macos") { e.h(36.).window_drag() } else { e.h(0.) }
}
/// Les autres fenêtres gardent la barre de titre du système : Rune, d'office, poserait leur contenu dessous.
pub const TITREE: rune::Chrome = rune::Chrome { full_size_content: false, ..rune::Chrome::DEFAULT };

/// Sous ce qui s'ouvre par-dessus : un clic ferme. Un lecteur d'écran a Échap et le bouton Fermer.
pub fn voile(p: Panneau) -> El {
    el().key("dehors").role("presentation").absolute(0., 0.).w_full().h_full().fill(Color::BLACK.alpha(if p == Panneau::Reglages { 0.35 } else { 0. })).on_press(|s: &mut Etat, tx: &mut Tx| s.ferme_reglages(tx))
}

/// Ce que Fouine répond à un geste, en bas, quelques secondes.
pub fn dit(s: &Etat, t: &Theme, mut racine: El) -> El {
    if let Some((dit, _)) = &s.dit {
        // Sur l'encre, l'accent est celui de l'autre mode.
        let accent = if t.sombre { t.accent.mix(Color::BLACK, 0.45) } else { t.accent.mix(Color::WHITE, 0.45) };
        let signe = s.emporte.then(|| Signe::Emporte.vue_sur(theme::PETIT_CODE, t.papier.alpha(0.7), accent));
        racine = racine.child(row().absolute(0., 0.).w_full().h_full().inert().justify_center().child(
            row().key("dit").role("status").self_end().px(14.).py(8.).gap(12.).items_center().max_w_frac(0.8).radius(6.).fill(t.encre).children(signe)
                .child(mot(dit.clone(), theme::CORPS, t.papier).wrap().shrink().min_w(0.)).max_h(120.))
            .pb(46.));
    }
    racine
}

pub fn defilant(cle: &str, t: &Theme, contenu: El) -> El {
    barre(col().key(cle).scroll(ScrollSpec { stick_bottom: false }).grow(1.).min_h(0.).w_full().p8().child(contenu), t).grow(1.).min_h(0.).w_full()
}
trait Huit { fn p8(self) -> Self; }
impl Huit for El { fn p8(self) -> Self { self.px(8.).py(8.) } }

pub fn message(t: &Theme, titre: &str, suite: &str, action: Option<El>) -> El {
    col().w_full().grow(1.).px(18.).py(16.).gap(4.).child(mot(titre, theme::FORT, t.encre).wrap().w_full())
        .children((!suite.is_empty()).then(|| mot(suite, theme::CORPS, t.doux).wrap().w_full()))
        .children(action.map(|a| a.self_start()))
}

fn bas(s: &Etat, t: &Theme, l: f32) -> El {
    let touche = |k: &str, dit: &str| row().gap(6.).items_center().child(row().px(5.).radius(4.).border(1., t.trait_).child(mot(touches::touche(k), theme::PETIT, t.doux))).child(mot(dit, theme::PETIT, t.doux));
    let mut r = row().key("bas").w_full().px(16.).py(5.).gap(16.).items_center().fill(t.panneau).border_sides([1., 0., 0., 0.], t.trait_);
    let (index, parle) = crate::carte::ligne(s, t);
    r = r.child(index);
    if l >= if parle { 1250. } else { 820. } {
        r = r.child(touche("↑ ↓", t!("document"))).child(touche(t!("Return"), t!("next passage"))).child(touche("Ctrl D", t!("keep")))
            .child(touche("Ctrl B", t!("notebook")));
        // Seulement quand il y a où revenir ; étroite, la ligne n'a pas la place des deux.
        let revient = !s.lect.retour.is_empty();
        if !revient || l >= 1050. { r = r.child(touche(t!("Esc"), t!("clear"))); }
        if revient { r = r.child(touche("Alt ←", t!("back"))); }
    }
    let compte = if s.rech.reponse.requete.is_some() { format!("{}{}, {:.0} ms", if s.rech.reponse.environ { "≈ " } else { "" }, tn!(s.rech.reponse.pages, "{n} page", "{n} pages"), s.rech.reponse.ms) }
                 else if s.rech.reponse.vide && s.rech.reponse.docs > 0 { tn!(s.rech.reponse.docs, "{n} document", "{n} documents") } else { String::new() };
    r.child(el().key("ressort").grow(1.))
        .child(mot(compte, theme::PETIT, t.doux).key("compte")).child(lien("reglages".into(), t!("Settings"), t).shortcut_hint(touches::indice("Ctrl+,")).help(t!("Settings (Ctrl ,); the guide: F1")).on_press(|s: &mut Etat| s.bascule(Panneau::Reglages)))
}

// Ce qui s'ouvre par-dessus

pub fn panneau(s: &Etat, p: Panneau, t: &Theme, fenetre: (f32, f32)) -> El {
    let boite = |e: El| e.key("panneau").radius(9.).padding(14.).fill(t.papier).border(1., t.trait_).shadow(8., 28., Color::BLACK.alpha(if t.sombre { 0.5 } else { 0.18 }));
    match p {
        Panneau::Filtres => liste::filtres(s, t, boite(col()), fenetre.1),
        Panneau::Citer => page::citer(s, t, boite(col())),
        Panneau::Reglages => reglages::panneau(s, t, boite(col()).padding(0.), fenetre),
        Panneau::Recherches => liste::recherches(s, t, boite(col())),
        Panneau::Tri => liste::tri(s, t, boite(col())),
        Panneau::Actions => liste::actions(s, t, boite(col())),
        Panneau::Document => crate::menu::vue(s, t, boite(col())),
    }
}
#[cfg(test)]
#[path = "vue_tests.rs"]
mod tests;
