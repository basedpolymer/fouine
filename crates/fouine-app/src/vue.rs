//! La page d'abord : une liste étroite, une grande page, le plan du livre.
use crate::reglages;
use crate::etat::{Colonne, ECART, Etat, Panneau};
use crate::dossiers::{Etape, Ordre};
use crate::moteur::{Mise, Carnet, Contenu, DEPUIS, Doc, Genre, Groupe};
use crate::theme::{self, Theme};
use fouine_core::cite;
use rune::tok::TextStyle;
use rune::{Align, BlendMode, Color, Cursor, Cx, El, GrowthSpec, IntersectionSpec, ScrollSpec, Side, TextHighlight, Transition, Tx, col, el, positioned_text, row, text, text_input};
use rune_kit_core::{ScrollBar, ScrollBarStyle};
use std::ops::Range;

const NOMS: f32 = 168.;

fn marques(r: &[Range<usize>], c: Color, sur: Option<Color>) -> Vec<TextHighlight> {
    r.iter().map(|r| { let mut h = TextHighlight::new(r.clone(), c).radius(3.); h.fg = sur; h }).collect()
}
pub fn mot(s: impl Into<String>, f: TextStyle, c: Color) -> El { text(s.into()).font(f).color(c) }
pub fn bouton(cle: &str, nom: &str, t: &Theme) -> El {
    row().key(cle).role("button").label(nom).focusable(true).h(32.).px(11.).center().radius(6.).fill(t.papier).border(1., t.trait_).hover(t.encre.alpha(0.06))
        .cursor(Cursor::Pointer).child(mot(nom, theme::CORPS, t.encre))
}
pub fn lien(cle: String, nom: impl Into<String>, t: &Theme) -> El {
    let nom = nom.into();
    row().key(cle).role("button").focusable(true).radius(4.).hover(t.encre.alpha(0.08)).cursor(Cursor::Pointer).child(mot(nom, theme::PETIT, t.doux))
}
pub fn barre(e: El, t: &Theme) -> El {
    let k = rune_kit_core::Kit::neutral(t.sombre);
    e.scroll_bar_styled(ScrollBarStyle::from_kit(&k))
}

pub fn vue(s: &Etat, cx: &mut Cx<Etat>) -> El {
    let t = Theme::de(s.apparence, cx.system_dark(), s.noctalia.as_ref());
    s.echelle.set(cx.env().scale);
    let (l, _) = cx.window_size();
    let liste = (l * 0.23).clamp(250., 400.);
    let fond = || col().w_full().h_full().fill(t.bureau).transition(Transition::none());
    if s.accueil() { return dit(s, &t, fond().child(reglages::accueil(s, &t, l))) }
    let mut racine = fond()
        .child(haut(s, &t))
        .child(row().key("corps").w_full().grow(1.).min_h(0.).child(gauche(s, &t, liste)).child(droite(s, &t, l)))
        .child(bas(s, &t, l));
    if let Some(p) = s.panneau {
        let voile = if p == Panneau::Reglages { Color::BLACK.alpha(0.35) } else { Color::BLACK.alpha(0.) };
        racine = racine.child(el().key("dehors").absolute(0., 0.).w_full().h_full().fill(voile).on_press(|s: &mut Etat, tx: &mut Tx| s.ferme_reglages(tx)))
            .child(panneau(s, p, &t, cx.window_size()));
    }
    dit(s, &t, racine)
}

/// Ce que Fouine répond à un geste, en bas, quelques secondes.
fn dit(s: &Etat, t: &Theme, mut racine: El) -> El {
    if let Some((dit, _)) = &s.dit {
        racine = racine.child(row().absolute(0., 0.).w_full().h_full().inert().justify_center().child(
            row().key("dit").role("status").self_end().px(14.).py(8.).max_w_frac(0.8).radius(7.).fill(t.encre).child(mot(dit.clone(), theme::CORPS, t.papier).wrap()).max_h(120.))
            .pb(46.));
    }
    racine
}

fn haut(s: &Etat, t: &Theme) -> El {
    let puces = s.filtres.iter().map(|(g, v)| {
        let g = *g;
        row().key(format!("puce-{}", g.nom())).role("button").label(format!("Retirer le filtre {v}")).focusable(true).h(28.).px(9.).gap(7.).center().radius(5.)
            .fill(t.encre).cursor(Cursor::Pointer).child(mot(v.clone(), theme::PETIT, t.papier)).child(mot("×", theme::PETIT, t.papier.alpha(0.65)))
            .on_press(move |s: &mut Etat, tx: &mut Tx| s.sans_filtre(g, tx))
    });
    row().key("haut").w_full().px(12.).py(10.).fill(t.panneau).border_sides([0., 0., 1., 0.], t.trait_).child(
        row().key("champ").grow(1.).min_w(0.).min_h(42.).pl(12.).pr(6.).gap(6.).items_center().radius(8.).fill(t.papier).border(1., t.trait_)
            .children(puces)
            .child(text_input(&s.saisie, theme::SAISIE).key("q").label("Rechercher").grow(1.).min_w(120.).color(t.encre).caret(t.encre, t.surligneur.alpha(0.55))
                .placeholder("Un mot, une phrase entre guillemets, un nom de fichier", t.doux)
                .on_edit(|s: &mut Etat| &mut s.saisie).on_input_change(|s: &mut Etat, _| s.saisie_changee()))
            .child(row().key("filtrer").role("button").focusable(true).h(30.).px(9.).center().radius(5.).hover(t.encre.alpha(0.07)).cursor(Cursor::Pointer)
                .child(mot("Filtrer", theme::CORPS, t.doux)).on_press(|s: &mut Etat| s.bascule(Panneau::Filtres))))
}

// La liste

fn gauche(s: &Etat, t: &Theme, l: f32) -> El {
    let onglet = |cle: &str, nom: String, c: Colonne| {
        let ici = s.colonne == c;
        col().key(cle).role("tab").focusable(true).pb(6.).border_sides([0., 0., 2., 0.], if ici { t.encre } else { t.encre.alpha(0.) }).cursor(Cursor::Pointer)
            .child(mot(nom, if ici { theme::FORT } else { theme::CORPS }, if ici { t.encre } else { t.doux }))
            .on_press(move |s: &mut Etat| s.colonne = c)
    };
    let r = &s.reponse;
    let nom = if r.vide { "Récents".into() } else if r.erreur.is_some() { "Résultats".into() } else { format!("Résultats {}{}", if r.environ { "≈ " } else { "" }, milliers(r.docs)) };
    let corps = if s.colonne == Colonne::Carnet { carnet(s, t) } else { resultats(s, t) };
    col().key("gauche").w(l).h_full().fill(t.panneau).border_sides([0., 1., 0., 0.], t.trait_)
        .child(row().role("tablist").px(18.).pt(12.).gap(18.).child(onglet("o-res", nom, Colonne::Resultats)).child(onglet("o-car", format!("Carnet {}", s.passages.len()), Colonne::Carnet)))
        .child(corps).children((s.colonne == Colonne::Resultats).then(|| ailleurs(s, t)).flatten())
}

/// Les fichiers trouvés par leur nom ailleurs sur la machine : une ligne sous la liste, dépliée à la
/// demande, ou d'elle-même quand aucune page ne répond.
fn ailleurs(s: &Etat, t: &Theme) -> Option<El> {
    if s.ailleurs.is_empty() || s.reponse.vide { return None }
    let ouvert = s.ailleurs_deplie || s.rien_trouve();
    let n = s.ailleurs.len() as i64;
    let mut e = col().key("ailleurs").w_full().px(8.).py(6.).border_sides([1., 0., 0., 0.], t.trait_)
        .child(row().key("ailleurs-titre").role("button").focusable(true).w_full().px(10.).py(5.).gap(8.).justify_between().radius(7.).hover(t.choix.alpha(0.55)).cursor(Cursor::Pointer)
            .child(mot("Ailleurs, par leur nom", theme::PETIT, t.doux)).child(mot(if ouvert { "⌄".into() } else { n.to_string() }, theme::PETIT, t.doux))
            .on_press(|s: &mut Etat| s.ailleurs_deplie ^= true));
    if ouvert {
        e = e.children(s.ailleurs.iter().enumerate().map(|(i, a)| {
            let nom = if a.est_dossier { format!("{}/", a.nom) } else { a.nom.clone() };
            row().key(format!("ailleurs-{i}")).role("button").label(format!("Ouvrir {nom}")).focusable(true).w_full().px(10.).py(6.).gap(10.).items_center().radius(7.)
                .hover(t.choix.alpha(0.55)).cursor(Cursor::Pointer).on_press(move |s: &mut Etat| s.ouvre_ailleurs(i, false))
                .child(col().grow(1.).min_w(0.).child(mot(nom, theme::CORPS, t.encre).truncate_middle()).child(mot(a.dossier.clone(), theme::PETIT, t.doux).truncate_middle()))
                .children((!a.est_dossier).then(|| lien(format!("ailleurs-d{i}"), "Dossier", t).on_press(move |s: &mut Etat| s.ouvre_ailleurs(i, true))))
        }));
    }
    Some(e)
}

fn milliers(n: i64) -> String {
    let s = n.to_string();
    s.as_bytes().rchunks(3).rev().map(|c| std::str::from_utf8(c).unwrap_or("")).collect::<Vec<_>>().join("\u{202f}")
}

pub fn pluriel(n: i64, nom: &str) -> String { format!("{} {nom}{}", milliers(n), if n > 1 { "s" } else { "" }) }

fn defilant(cle: &str, t: &Theme, contenu: El) -> El {
    barre(col().key(cle).scroll(ScrollSpec { stick_bottom: false }).grow(1.).min_h(0.).w_full().p8().child(contenu), t).grow(1.).min_h(0.).w_full()
}
trait Huit { fn p8(self) -> Self; }
impl Huit for El { fn p8(self) -> Self { self.px(8.).py(8.) } }

fn resultats(s: &Etat, t: &Theme) -> El {
    let r = &s.reponse;
    if let Some(e) = &r.erreur { return message(t, "La recherche n’a pas abouti.", e, None) }
    if r.groupes.is_empty() && r.noms.is_empty() && s.avancement.is_some() {
        return message(t, "Rien encore.", "Fouine lit tes documents, les plus petits d’abord. La liste se remplit au fur et à mesure.", None)
    }
    if r.groupes.is_empty() && r.noms.is_empty() && r.vide {
        return message(t, "Aucun document.", "Les dossiers choisis n’en contiennent pas que Fouine sache lire.", None)
    }
    if r.groupes.is_empty() && r.noms.is_empty() && r.requete.is_some() {
        let action = (!s.filtres.is_empty()).then(|| lien("sans".into(), "Chercher sans filtre", t).on_press(|s: &mut Etat| { s.filtres.clear(); s.relance(); }));
        return message(t, "Aucun document ne correspond.", if s.filtres.is_empty() { "Vérifie l’orthographe, ou enlève un mot." } else { "Un filtre est posé." }, action)
    }
    let mut rangs = col().w_full();
    if let Some(m) = r.elargie { rangs = rangs.child(mot(m, theme::PETIT, t.doux).wrap().w_full().px(10.).pb(8.)); }
    let th = *t;
    rangs = rangs.children(r.groupes.iter().map(|g| groupe(s, g, &th)));
    if !r.noms.is_empty() {
        rangs = rangs.child(col().w_full().pt(16.).px(10.).pb(4.).child(mot("Trouvés par leur nom", theme::PETIT, t.doux)))
            .children(r.noms.iter().map(|d| {
                let id = d.id;
                rang(format!("n{id}"), s.doc.as_ref().is_some_and(|x| x.id == id), t).on_press(move |s: &mut Etat| s.ouvre(id, None))
                    .child(mot(d.file_name(), theme::CORPS, t.encre).wrap().w_full())
                    .child(mot(d.rel_path.rsplit_once('/').map_or("", |x| x.0), theme::PETIT, t.doux).truncate_middle())
            }));
    }
    defilant("liste", t, rangs)
}

fn rang(cle: String, ici: bool, t: &Theme) -> El {
    let e = col().key(cle).role("button").focusable(true).w_full().px(10.).py(9.).gap(2.).radius(7.).cursor(Cursor::Pointer);
    if ici { e.fill(t.choix).border(1., t.trait_) } else { e.hover(t.choix.alpha(0.55)) }
}

fn groupe(s: &Etat, g: &Groupe, t: &Theme) -> El {
    let (id, page) = (g.doc, g.page);
    let compte = if g.pages > 1 { format!("{} pages", milliers(g.pages)) } else { g.ext.to_uppercase() };
    let mut e = rang(format!("g{id}"), s.doc.as_ref().is_some_and(|d| d.id == id), t).on_press(move |s: &mut Etat| s.ouvre(id, Some(page)))
        .child(mot(g.titre.clone(), theme::FORT, t.encre).max_lines(2).w_full())
        .child(row().w_full().gap(10.).justify_between().child(mot(g.lieu.clone(), theme::PETIT, t.doux).truncate()).child(mot(compte, theme::PETIT, t.doux)));
    if !g.extrait.is_empty() {
        e = e.child(mot(g.extrait.clone(), theme::EXTRAIT, t.encre).max_lines(2).w_full().pt(2.).text_highlights(marques(&g.marques, t.surligneur, Some(t.sur))));
    }
    if g.copies.is_empty() { return e }
    let n = g.copies.len();
    let mut c = col().w_full().px(10.).pb(8.).child(lien(format!("c{id}"), if n > 1 { format!("{n} copies identiques") } else { "1 copie identique".into() }, t)
        .self_start().on_press(move |s: &mut Etat| if !s.copies.remove(&id) { s.copies.insert(id); }));
    if s.copies.contains(&id) { c = c.children(g.copies.iter().map(|p| mot(p.clone(), theme::PETIT_CODE, t.doux).wrap().w_full())); }
    col().w_full().child(e).child(c)
}

fn message(t: &Theme, titre: &str, suite: &str, action: Option<El>) -> El {
    col().w_full().grow(1.).px(18.).py(16.).gap(4.).child(mot(titre, theme::FORT, t.encre).wrap().w_full()).child(mot(suite, theme::CORPS, t.doux).wrap().w_full())
        .children(action.map(|a| a.self_start()))
}

fn carnet(s: &Etat, t: &Theme) -> El {
    if s.passages.is_empty() { return message(t, "Le carnet est vide.", "Sélectionne une phrase dans une page, puis « Garder » (Ctrl D).", None) }
    let notes = s.passages.iter().map(|p| {
        let (id, doc, page) = (p.id, p.doc_id, p.page);
        col().key(format!("note{id}")).w_full().px(10.).py(10.).gap(5.).border_sides([0., 0., 1., 0.], t.trait_)
            .child(row().w_full().gap(10.).child(el().w(3.).self_stretch().radius(1.5).fill(t.surligneur)).child(mot(p.text.clone(), theme::CITATION, t.encre).wrap().grow(1.).min_w(0.).selectable(true)))
            .child(row().w_full().gap(10.).justify_between()
                .child(row().key(format!("va{id}")).role("button").focusable(true).grow(1.).min_w(0.).radius(4.).hover(t.encre.alpha(0.08)).cursor(Cursor::Pointer)
                    .child(mot(p.reference.display_title(), theme::PETIT, t.doux).truncate().shrink().min_w(0.))
                    .child(mot(format!(", {}", cite::locator(page, p.page_label.as_deref(), None)), theme::PETIT, t.doux))
                    .on_press(move |s: &mut Etat| if let Some(d) = doc { s.ouvre(d, Some(page)); }))
                .child(lien(format!("ote{id}"), "Retirer", t).on_press(move |s: &mut Etat| s.moteur.carnet(Carnet::Retire(id)))))
    });
    let tout = col().w_full().child(row().w_full().px(10.).py(6.).gap(8.).flex_wrap()
        .child(bouton("md", "Copier en Markdown", t).on_press(|s: &mut Etat, tx: &mut Tx| { let m = cite::markdown(&s.passages); s.copie(m, "Passages copiés.", tx); }))
        .child(bouton("bib", "Copier la bibliographie", t).on_press(|s: &mut Etat, tx: &mut Tx| {
            let r: Vec<_> = s.passages.iter().map(|p| p.reference.clone()).collect();
            s.copie(cite::bibtex(&r), "Bibliographie copiée.", tx);
        })));
    defilant("carnet", t, tout.children(notes))
}

// Le document

fn droite(s: &Etat, t: &Theme, l: f32) -> El {
    let Some(d) = &s.doc else { return col().key("droite").grow(1.).h_full() };
    let large = l >= 1250.;
    let n = d.touches.len();
    let i = d.touches.partition_point(|p| *p < s.page);
    let rang = if d.touches.get(i) == Some(&s.page) { format!("{} / {}", milliers(i as i64 + 1), milliers(n as i64)) } else { format!("– / {}", milliers(n as i64)) };
    let fleche = |cle: &str, f: &str, dit: &str, pas: isize| row().key(cle).role("button").label(dit).focusable(true).size(30., 30.).center().radius(6.).hover(t.encre.alpha(0.08))
        .cursor(Cursor::Pointer).keeps_text_selection().child(mot(f, theme::CORPS, t.encre)).on_press(move |s: &mut Etat, tx: &mut Tx| s.saute(pas, tx));
    let mut tete = row().key("tete").w_full().h(50.).px(16.).gap(14.).items_center().child(row().grow(1.).min_w(0.).gap(12.).items_center()
        .child(mot(d.titre.clone(), theme::FORT, t.encre).truncate().key("titre")
            // Un long nom de chapitre cède la place au titre.
            .min_w((d.titre.chars().count() as f32 * 8.5).min(150.)))
        .children(d.chapitre(s.page).map(|c| mot(c.title.clone(), theme::CORPS, t.doux).truncate().key("chapitre").role("group")))
        .children((d.n > 1).then(|| mot(d.lieu(s.page), theme::CORPS, t.doux).key("lieu"))));
    if n > 0 { tete = tete.child(row().gap(4.).items_center().child(fleche("avant", "↑", "Passage précédent", -1)).child(mot(rang, theme::CORPS, t.doux)).child(fleche("apres", "↓", "Passage suivant", 1))); }
    tete = tete.child(bouton("garder", if large { "Garder ce passage" } else { "Garder" }, t).keeps_text_selection().on_press(|s: &mut Etat, tx: &mut Tx| s.garde(tx)))
        .child(bouton("citer", "Citer", t).on_press(|s: &mut Etat| s.bascule(Panneau::Citer)))
        .child(bouton("ouvrir", "Ouvrir", t).on_press(|s: &mut Etat, tx: &mut Tx| s.ouvre_dehors(tx)));
    let mut zone = row().key("zone").w_full().grow(1.).min_h(0.).child(pages(s, d, t));
    if d.n > 1 { zone = zone.child(plan(s, d, t, large)); }
    col().key("droite").grow(1.).min_w(0.).h_full().child(tete).child(zone)
}

fn pages(s: &Etat, d: &Doc, t: &Theme) -> El {
    let th = *t;
    let rangs = match &d.contenu {
        Contenu::Attente => el(),
        Contenu::Texte { pages, .. } if pages.is_empty() => return col().key("pages").grow(1.).h_full().child(message(t, "Rien à lire ici.", "Fouine n’a pas trouvé de texte dans ce document. « Ouvrir » le montre dans son application.", None)),
        Contenu::Pdf { tailles } => col().key(format!("doc{}", d.id)).w_full().growth(GrowthSpec::default())
            .virtual_rows(tailles.len(), 1000., |_: &Etat, i| format!("p{i}").into(), move |s: &Etat, i| page_pdf(s, i, &th))
            .virtual_row_heights(|s: &Etat, i| s.taille(i)[1] + ECART).virtual_row_heights_version((s.largeur().to_bits(), d.id)),
        Contenu::Texte { pages, .. } => col().key(format!("doc{}", d.id)).w_full().growth(GrowthSpec::default())
            .virtual_rows(pages.len(), 900., |_: &Etat, i| format!("p{i}").into(), move |s: &Etat, i| page_texte(s, i, &th)),
    };
    let poignee = crate::poignee();
    let defile = col().key("defile").scroll(ScrollSpec { stick_bottom: false }).w_full().grow(1.).min_h(0.)
        .on_layout_tx(|s: &mut Etat, r, tx| s.redimensionne([r[2], r[3]], tx))
        .on_scroll_offset(move |p| if let Some(h) = &poignee { let y = p.offset[1]; h.update_if(move |s, tx| { tx.instant(); s.defile(y, tx) }); })
        .child(rangs);
    col().key("pages").grow(1.).min_w(0.).h_full().selection_group(true)
        .on_selection_change(|s: &mut Etat, c, tx| { if c.dragging { tx.live_only(); } s.choisi = c.selection().map_or_else(String::new, |x| x.text().to_owned()); })
        .child(barre(defile, t).w_full().grow(1.).min_h(0.))
}

fn papier(l: f32, t: &Theme) -> El { col().w(l).fill(t.papier).shadow(1., 3., Color::BLACK.alpha(if t.sombre { 0.4 } else { 0.14 })) }

fn page_pdf(s: &Etat, i: usize, t: &Theme) -> El {
    let [l, h] = s.taille(i);
    // Le papier d'un PDF reste blanc : c'est son image.
    let mut p = papier(l, t).h(h).key(format!("f{i}")).fill(Color::WHITE);
    if let Some(f) = s.feuilles.get(&(i as u32 + 1)) {
        p = p.pixels(&f.image);
        if let Some(x) = &f.texte {
            p = p.child(positioned_text(x).key(format!("t{i}")).w_full().h_full().selection_color(Color::srgb(0x3f7fbf).alpha(0.32)).text_highlights(marques(&f.marques, t.surligneur, None))
                // Comme un feutre : l'encre reste noire sous la couleur.
                .blend_mode(BlendMode::Multiply));
        }
    }
    row().w_full().h(h + ECART).justify_center().child(p)
}

fn page_texte(s: &Etat, i: usize, t: &Theme) -> El {
    let Some(d) = &s.doc else { return el() };
    let Contenu::Texte { pages, mise } = &d.contenu else { return el() };
    let Some((n, texte)) = pages.get(i) else { return el() };
    let (n, l) = (*n, s.largeur());
    let marge = (l * 0.1).clamp(22., 90.);
    let code = *mise == Mise::Code;
    let police = if code { theme::CODE } else { theme::LECTURE };
    let police = TextStyle { size: police.size * s.zoom, line_height: police.line_height * s.zoom, ..police };
    let mut f = papier(l, t).key(format!("f{i}")).px(marge).pt(marge * 0.75).pb(26.).gap(if code { 0. } else { 12. });
    // Le premier mot touché porte une clé : c'est là que mène un saut vers cette page.
    let mut cle = Some(format!("m{i}"));
    f = f.children(blocs(texte, *mise).into_iter().enumerate().map(|(j, b)| {
        let mut m = marques(&d.formes.dans(&b), t.surligneur, Some(t.sur));
        if let Some(h) = m.first_mut() && let Some(c) = cle.take() { h.key = Some(c); }
        mot(b, police, t.encre).key(format!("b{i}-{j}")).wrap().w_full().selectable(true).selection_color(Color::srgb(0x3f7fbf).alpha(0.32)).text_highlights(m)
    }));
    if d.n > 1 { f = f.child(mot(d.lieu(n), theme::PETIT, t.doux).self_center().pt(16.)); }
    let ligne = IntersectionSpec::new().root("defile").root_margin([-s.zone[1] * 0.3, 0., -s.zone[1] * 0.69, 0.]);
    row().w_full().pb(ECART).justify_center().child(f.on_intersection(ligne, move |s: &mut Etat, e, tx| if e.is_intersecting { let t = tx.clock(); s.lit(n, t) }))
}

/// Les paragraphes d'une page. Un texte coupé à la largeur d'une page se recolle, sauf après une
/// ligne courte (titre, vers, fin de paragraphe) et avant une liste.
fn blocs(texte: &str, mise: Mise) -> Vec<String> {
    match mise {
        Mise::Code => return vec![texte.trim_end().to_owned()],
        Mise::Paragraphes => return texte.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_owned).collect(),
        Mise::Coupee => {}
    }
    let mut out: Vec<String> = vec![];
    for b in texte.split("\n\n").map(str::trim).filter(|b| !b.is_empty()) {
        let lignes: Vec<&str> = b.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
        let large = lignes.iter().map(|l| l.chars().count()).max().unwrap_or(0);
        let mut p = String::new();
        for (i, l) in lignes.iter().enumerate() {
            p.push_str(l);
            let Some(suite) = lignes.get(i + 1) else { break };
            let coupee = large > 55 && l.chars().count() * 5 >= large * 3 && !suite.starts_with(['-', '*', '•', '–', '#', '|', '>', '\\']);
            p.push(if coupee { ' ' } else { '\n' });
        }
        out.push(p);
    }
    out
}

/// Le livre entier sur un côté : ses chapitres, et un trait par page touchée.
fn plan(s: &Etat, d: &Doc, t: &Theme, large: bool) -> El {
    let n = d.n.max(1) as f32;
    let y = |p: u32| (p.saturating_sub(1)) as f32 / n;
    let h = (s.zone[1] - 24.).max(80.);
    let parties = d.parties();
    let bornes: Vec<u32> = std::iter::once(1).chain(parties.iter().map(|c| c.page).filter(|p| *p > 1 && *p <= d.n)).collect();
    let segments = bornes.iter().enumerate().map(|(i, p)| {
        let fin = bornes.get(i + 1).copied().unwrap_or(d.n + 1);
        el().absolute(0., y(*p) * h).w_full().h(((y(fin) - y(*p)) * h - 2.).max(1.)).radius(2.).fill(t.papier)
    });
    // Au plus un trait par pixel : un gros livre en aurait des milliers.
    let mut derniere = -9.;
    let epais = (h / n - 2.).clamp(2., 14.);
    let traits = d.touches.iter().filter_map(|p| { let v = (y(*p) * h).round(); (v - derniere >= 1.).then(|| { derniere = v; v }) }).collect::<Vec<_>>().into_iter()
        .map(|v| el().absolute(0., v).w_full().h(epais).fill(t.surligneur));
    let bande = el().key("bande").role("slider").label("Plan du document").w(30.).h(h).cursor(Cursor::Pointer).children(segments)
        .child(el().key("ici").absolute(-5., y(s.page) * h - 1.).w(40.).h(3.).radius(1.5).fill(t.encre))
        // Par-dessus le repère : on voit que la page courante est touchée.
        .children(traits)
        .on_drag(move |s: &mut Etat, g, tx| {
            let Some(d) = &s.doc else { return };
            let p = (1. + (g.y / g.h.max(1.)).clamp(0., 0.9999) * d.n as f32) as u32;
            // Près d'un trait, on va au trait.
            let pas = (d.n as f32 / g.h * 5.).ceil() as u32;
            let p = d.touches.iter().copied().filter(|x| x.abs_diff(p) <= pas).min_by_key(|x| x.abs_diff(p)).unwrap_or(p);
            let touchee = d.touches.contains(&p);
            if p != s.page { tx.instant(); if touchee { s.va(p, tx) } else { s.va_en_haut(p, tx) } }
        });
    let mut r = row().key("plan").h_full().pt(4.).pr(18.).gap(12.);
    if large && parties.len() > 1 {
        let ici = parties.iter().rfind(|c| c.page <= s.page).map(|c| c.page);
        let mut bas = -99.;
        let noms: Vec<El> = parties.iter().filter_map(|c| {
            let v = (y(c.page) * h).min(h - 18.);
            // Deux noms ne se recouvrent jamais ; le chapitre courant a la priorité.
            if v - bas < 19. && ici != Some(c.page) { return None }
            bas = v;
            let (p, fort) = (c.page, ici == Some(c.page));
            Some(row().key(format!("ch{p}")).role("button").focusable(true).absolute(0., v - 2.).w(NOMS).justify_end().cursor(Cursor::Pointer).fill(t.bureau)
                .child(mot(c.title.clone(), if fort { theme::PETIT_FORT } else { theme::PETIT }, if fort { t.encre } else { t.doux }).truncate().help_when_truncated(c.title.clone()))
                .on_press(move |s: &mut Etat, tx: &mut Tx| s.va_en_haut(p, tx)))
        }).collect();
        r = r.child(el().w(NOMS).h(h).children(noms));
    }
    r.child(bande)
}

fn bas(s: &Etat, t: &Theme, l: f32) -> El {
    let touche = |k: &str, dit: &str| row().gap(6.).items_center().child(row().px(5.).radius(4.).border(1., t.trait_).child(mot(k, theme::PETIT, t.doux))).child(mot(dit, theme::PETIT, t.doux));
    let mut r = row().key("bas").w_full().px(16.).py(5.).gap(16.).items_center().fill(t.panneau).border_sides([1., 0., 0., 0.], t.trait_);
    if l >= if s.avancement.is_some() { 1250. } else { 820. } { r = r.child(touche("↑ ↓", "document")).child(touche("Entrée", "passage suivant")).child(touche("Ctrl D", "garder")).child(touche("Ctrl B", "carnet")).child(touche("Échap", "effacer")); }
    let compte = if s.reponse.requete.is_some() { format!("{}{}, {:.0} ms", if s.reponse.environ { "≈ " } else { "" }, pluriel(s.reponse.pages, "page"), s.reponse.ms) }
                 else if s.reponse.vide && s.reponse.docs > 0 { pluriel(s.reponse.docs, "document") } else { String::new() };
    r.child(el().key("ressort").grow(1.)).children(avancement(s, t).map(|a| a.child(lien("arret".into(), "Arrêter", t).on_press(|s: &mut Etat| s.ordonne(Ordre::Arret)))))
        .child(mot(compte, theme::PETIT, t.doux).key("compte")).child(lien("reglages".into(), "Réglages", t).on_press(|s: &mut Etat| s.bascule(Panneau::Reglages)))
}

/// Où en est la passe, en toutes lettres et d'un trait.
pub fn avancement(s: &Etat, t: &Theme) -> Option<El> {
    let a = s.avancement?;
    let dit = match a.etape {
        Etape::Parcours => "Parcours des dossiers…".into(),
        Etape::Lecture => format!("{} / {} lus", milliers(a.fait as i64), milliers(a.total as i64)),
        Etape::Rangement => "Rangement de l’index…".into(),
        Etape::Attente => "Un autre programme écrit dans l’index…".into(),
    };
    let part = if a.total == 0 { 0. } else { a.fait as f32 / a.total as f32 };
    Some(row().key("avancement").role("status").gap(10.).items_center().child(mot(dit, theme::PETIT, t.encre))
        .children((a.etape == Etape::Lecture).then(|| el().w(96.).h(4.).radius(2.).fill(t.trait_).child(el().absolute(0., 0.).w(96. * part).h(4.).radius(2.).fill(t.encre)))))
}

// Ce qui s'ouvre par-dessus

fn panneau(s: &Etat, p: Panneau, t: &Theme, fenetre: (f32, f32)) -> El {
    let boite = |e: El| e.key("panneau").radius(9.).padding(14.).fill(t.papier).border(1., t.trait_).shadow(8., 28., Color::BLACK.alpha(if t.sombre { 0.5 } else { 0.18 }));
    let ligne = |cle: String, nom: &str, n: Option<i64>, ici: bool| row().key(cle).role("button").focusable(true).w_full().min_w(120.).px(8.).py(4.).gap(22.).justify_between().radius(5.)
        .fill(if ici { t.bureau } else { t.bureau.alpha(0.) }).hover(t.encre.alpha(0.06)).cursor(Cursor::Pointer)
        .child(mot(nom, if ici { theme::FORT } else { theme::CORPS }, t.encre)).children(n.map(|n| mot(milliers(n), theme::CORPS, t.doux)));
    match p {
        Panneau::Filtres => {
            let mut b = boite(row()).gap(24.).anchored_fit("filtrer", Side::Bottom, Align::End, 12.);
            let depuis = (Genre::Depuis, DEPUIS.iter().map(|d| (d.0.to_owned(), 0)).collect::<Vec<_>>());
            for (g, valeurs) in s.reponse.facettes.iter().chain([&depuis]).filter(|f| !f.1.is_empty()) {
                let g = *g;
                b = b.child(col().child(mot(g.nom(), theme::PETIT, t.doux).px(8.).pb(4.)).children(valeurs.iter().map(|(v, n)| {
                    let f = (g, v.clone());
                    ligne(format!("f-{}-{v}", g.nom()), v, (*n > 0).then_some(*n), s.filtres.contains(&f)).on_press(move |s: &mut Etat, tx: &mut Tx| s.filtre(f.clone(), tx))
                })));
            }
            b
        }
        Panneau::Citer => {
            let (c, bib) = (s.citation().unwrap_or_default(), s.bibtex());
            boite(col()).w(470.).gap(10.).anchored_fit("citer", Side::Bottom, Align::End, 6.)
                .child(mot(c, theme::CITATION, t.encre).wrap().w_full().selectable(true))
                .child(col().w_full().padding(10.).radius(6.).fill(t.bureau).child(mot(bib.trim_end(), theme::PETIT_CODE, t.encre).wrap().w_full().selectable(true)))
                .child(row().gap(8.)
                    .child(bouton("cop-ref", "Copier la référence", t).on_press(|s: &mut Etat, tx: &mut Tx| { let c = s.citation().unwrap_or_default(); s.panneau = None; s.copie(c, "Référence copiée.", tx); }))
                    .child(bouton("cop-bib", "Copier le BibTeX", t).on_press(|s: &mut Etat, tx: &mut Tx| { let b = s.bibtex(); s.panneau = None; s.copie(b, "BibTeX copié.", tx); })))
        }
        Panneau::Reglages => reglages::panneau(s, t, boite(col()).padding(0.), fenetre),
    }
}

#[cfg(test)]
mod tests {
    use super::Mise;
    #[test]
    fn paragraphes_recolles_mais_pas_les_vers() {
        let long = "une ligne assez longue pour venir d’un paragraphe coupé au bord de la page";
        assert_eq!(super::blocs(&format!("{long}\n{long}\n\ncourt\nvers"), Mise::Coupee), [format!("{long} {long}"), "court\nvers".into()]);
        assert_eq!(super::blocs(&format!("Titre\n{long}\n- point"), Mise::Coupee), [format!("Titre\n{long}\n- point")]);
        assert_eq!(super::blocs("Titre\nSuite", Mise::Paragraphes), ["Titre", "Suite"]);
        assert_eq!(super::milliers(1234567), "1\u{202f}234\u{202f}567");
    }
}
