//! La colonne de gauche : le champ et ses filtres en étiquettes, la liste des résultats, le carnet.
use crate::etat::{Etat, Panneau};
use crate::moteur::{Carnet, DEPUIS, Genre, Groupe};
use crate::recherche::Colonne;
use crate::theme::{self, Theme};
use crate::vue::{bouton, defilant, lien, marques, message, milliers, mot};
use fouine_core::cite;
use rune::{Align, Cursor, El, Side, Tx, col, el, row, text_input};

pub fn haut(s: &Etat, t: &Theme) -> El {
    let puces = s.rech.filtres.iter().map(|(g, v)| {
        let g = *g;
        row().key(format!("puce-{}", g.nom())).role("button").label(format!("Retirer le filtre {v}")).focusable(true).h(28.).px(9.).gap(7.).center().radius(5.)
            .fill(t.encre).cursor(Cursor::Pointer).child(mot(v.clone(), theme::PETIT, t.papier)).child(mot("×", theme::PETIT, t.papier.alpha(0.65)))
            .on_press(move |s: &mut Etat, tx: &mut Tx| s.sans_filtre(g, tx))
    });
    row().key("haut").w_full().px(12.).py(10.).fill(t.panneau).border_sides([0., 0., 1., 0.], t.trait_).child(
        row().key("champ").grow(1.).min_w(0.).min_h(42.).pl(12.).pr(6.).gap(6.).items_center().radius(8.).fill(t.papier).border(1., t.trait_)
            .children(puces)
            .child(text_input(&s.rech.saisie, theme::SAISIE).key("q").label("Rechercher").grow(1.).min_w(120.).color(t.encre).caret(t.encre, t.surligneur.alpha(0.55))
                .placeholder("Un mot, une phrase entre guillemets, un nom de fichier", t.doux)
                .on_edit(|s: &mut Etat| &mut s.rech.saisie).on_input_change(|s: &mut Etat, _| s.saisie_changee()))
            .child(row().key("filtrer").role("button").focusable(true).h(30.).px(9.).center().radius(5.).hover(t.encre.alpha(0.07)).cursor(Cursor::Pointer)
                .child(mot("Filtrer", theme::CORPS, t.doux)).on_press(|s: &mut Etat| s.bascule(Panneau::Filtres))))
}

pub fn gauche(s: &Etat, t: &Theme, l: f32) -> El {
    let onglet = |cle: &str, nom: String, c: Colonne| {
        let ici = s.rech.colonne == c;
        col().key(cle).role("tab").focusable(true).pb(6.).border_sides([0., 0., 2., 0.], if ici { t.encre } else { t.encre.alpha(0.) }).cursor(Cursor::Pointer)
            .child(mot(nom, if ici { theme::FORT } else { theme::CORPS }, if ici { t.encre } else { t.doux }))
            .on_press(move |s: &mut Etat| s.rech.colonne = c)
    };
    let r = &s.rech.reponse;
    let nom = if r.vide { "Récents".into() } else if r.erreur.is_some() { "Résultats".into() } else { format!("Résultats {}{}", if r.environ { "≈ " } else { "" }, milliers(r.docs)) };
    let corps = if s.rech.colonne == Colonne::Carnet { carnet(s, t) } else { resultats(s, t) };
    col().key("gauche").w(l).h_full().fill(t.panneau).border_sides([0., 1., 0., 0.], t.trait_)
        .child(row().role("tablist").px(18.).pt(12.).gap(18.).child(onglet("o-res", nom, Colonne::Resultats)).child(onglet("o-car", format!("Carnet {}", s.rech.passages.len()), Colonne::Carnet)))
        .child(corps).children((s.rech.colonne == Colonne::Resultats).then(|| ailleurs(s, t)).flatten())
}

/// Les fichiers trouvés par leur nom ailleurs sur la machine : une ligne sous la liste, dépliée à la
/// demande, ou d'elle-même quand aucune page ne répond.
fn ailleurs(s: &Etat, t: &Theme) -> Option<El> {
    if s.rech.ailleurs.is_empty() || s.rech.reponse.vide { return None }
    let ouvert = s.rech.ailleurs_deplie || s.rien_trouve();
    let n = s.rech.ailleurs.len() as i64;
    let mut e = col().key("ailleurs").w_full().px(8.).py(6.).border_sides([1., 0., 0., 0.], t.trait_)
        .child(row().key("ailleurs-titre").role("button").focusable(true).w_full().px(10.).py(5.).gap(8.).justify_between().radius(7.).hover(t.choix.alpha(0.55)).cursor(Cursor::Pointer)
            .child(mot("Ailleurs, par leur nom", theme::PETIT, t.doux)).child(mot(if ouvert { "⌄".into() } else { n.to_string() }, theme::PETIT, t.doux))
            .on_press(|s: &mut Etat| s.rech.ailleurs_deplie ^= true));
    if ouvert {
        e = e.children(s.rech.ailleurs.iter().enumerate().map(|(i, a)| {
            let nom = if a.est_dossier { format!("{}/", a.nom) } else { a.nom.clone() };
            row().key(format!("ailleurs-{i}")).role("button").label(format!("Ouvrir {nom}")).focusable(true).w_full().px(10.).py(6.).gap(10.).items_center().radius(7.)
                .hover(t.choix.alpha(0.55)).cursor(Cursor::Pointer).on_press(move |s: &mut Etat| s.ouvre_ailleurs(i, false))
                .child(col().grow(1.).min_w(0.).child(mot(nom, theme::CORPS, t.encre).truncate_middle()).child(mot(a.dossier.clone(), theme::PETIT, t.doux).truncate_middle()))
                .children((!a.est_dossier).then(|| lien(format!("ailleurs-d{i}"), "Dossier", t).on_press(move |s: &mut Etat| s.ouvre_ailleurs(i, true))))
        }));
    }
    Some(e)
}

fn resultats(s: &Etat, t: &Theme) -> El {
    let r = &s.rech.reponse;
    if let Some(e) = &r.erreur { return message(t, "La recherche n’a pas abouti.", e, None) }
    if r.groupes.is_empty() && r.noms.is_empty() && s.reg.avancement.is_some() {
        return message(t, "Rien encore.", "Fouine lit tes documents, les plus petits d’abord. La liste se remplit au fur et à mesure.", None)
    }
    if r.groupes.is_empty() && r.noms.is_empty() && r.vide {
        return message(t, "Aucun document.", "Les dossiers choisis n’en contiennent pas que Fouine sache lire.", None)
    }
    if r.groupes.is_empty() && r.noms.is_empty() && r.requete.is_some() {
        let action = (!s.rech.filtres.is_empty()).then(|| lien("sans".into(), "Chercher sans filtre", t).on_press(|s: &mut Etat| { s.rech.filtres.clear(); s.relance(); }));
        return message(t, "Aucun document ne correspond.", if s.rech.filtres.is_empty() { "Vérifie l’orthographe, ou enlève un mot." } else { "Un filtre est posé." }, action)
    }
    let mut rangs = col().w_full();
    if let Some(m) = r.elargie { rangs = rangs.child(mot(m, theme::PETIT, t.doux).wrap().w_full().px(10.).pb(8.)); }
    let th = *t;
    rangs = rangs.children(r.groupes.iter().map(|g| groupe(s, g, &th)));
    if !r.noms.is_empty() {
        rangs = rangs.child(col().w_full().pt(16.).px(10.).pb(4.).child(mot("Trouvés par leur nom", theme::PETIT, t.doux)))
            .children(r.noms.iter().map(|d| {
                let id = d.id;
                rang(format!("n{id}"), s.lect.doc.as_ref().is_some_and(|x| x.id == id), t).on_press(move |s: &mut Etat| s.ouvre(id, None))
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
    let mut e = rang(format!("g{id}"), s.lect.doc.as_ref().is_some_and(|d| d.id == id), t).on_press(move |s: &mut Etat| s.ouvre(id, Some(page)))
        .child(mot(g.titre.clone(), theme::FORT, t.encre).max_lines(2).w_full())
        .child(row().w_full().gap(10.).justify_between().child(mot(g.lieu.clone(), theme::PETIT, t.doux).truncate()).child(mot(compte, theme::PETIT, t.doux)));
    if !g.extrait.is_empty() {
        e = e.child(mot(g.extrait.clone(), theme::EXTRAIT, t.encre).max_lines(2).w_full().pt(2.).text_highlights(marques(&g.marques, t.surligneur, Some(t.sur))));
    }
    if g.copies.is_empty() { return e }
    let n = g.copies.len();
    let mut c = col().w_full().px(10.).pb(8.).child(lien(format!("c{id}"), if n > 1 { format!("{n} copies identiques") } else { "1 copie identique".into() }, t)
        .self_start().on_press(move |s: &mut Etat| if !s.rech.copies.remove(&id) { s.rech.copies.insert(id); }));
    if s.rech.copies.contains(&id) { c = c.children(g.copies.iter().map(|p| mot(p.clone(), theme::PETIT_CODE, t.doux).wrap().w_full())); }
    col().w_full().child(e).child(c)
}

fn carnet(s: &Etat, t: &Theme) -> El {
    if s.rech.passages.is_empty() { return message(t, "Le carnet est vide.", "Sélectionne une phrase dans une page, puis « Garder » (Ctrl D).", None) }
    let notes = s.rech.passages.iter().map(|p| {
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
        .child(bouton("md", "Copier en Markdown", t).on_press(|s: &mut Etat, tx: &mut Tx| { let m = cite::markdown(&s.rech.passages); s.copie(m, "Passages copiés.", tx); }))
        .child(bouton("bib", "Copier la bibliographie", t).on_press(|s: &mut Etat, tx: &mut Tx| {
            let r: Vec<_> = s.rech.passages.iter().map(|p| p.reference.clone()).collect();
            s.copie(cite::bibtex(&r), "Bibliographie copiée.", tx);
        })));
    defilant("carnet", t, tout.children(notes))
}

/// Les valeurs de chaque filtre, avec le nombre de documents qu'elles gardent.
pub fn filtres(s: &Etat, t: &Theme, boite: El) -> El {
    let ligne = |cle: String, nom: &str, n: Option<i64>, ici: bool| row().key(cle).role("button").focusable(true).w_full().min_w(120.).px(8.).py(4.).gap(22.).justify_between().radius(5.)
        .fill(if ici { t.bureau } else { t.bureau.alpha(0.) }).hover(t.encre.alpha(0.06)).cursor(Cursor::Pointer)
        .child(mot(nom, if ici { theme::FORT } else { theme::CORPS }, t.encre)).children(n.map(|n| mot(milliers(n), theme::CORPS, t.doux)));
    let mut b = boite.gap(24.).anchored_fit("filtrer", Side::Bottom, Align::End, 12.);
    let depuis = (Genre::Depuis, DEPUIS.iter().map(|d| (d.0.to_owned(), 0)).collect::<Vec<_>>());
    for (g, valeurs) in s.rech.reponse.facettes.iter().chain([&depuis]).filter(|f| !f.1.is_empty()) {
        let g = *g;
        b = b.child(col().child(mot(g.nom(), theme::PETIT, t.doux).px(8.).pb(4.)).children(valeurs.iter().map(|(v, n)| {
            let f = (g, v.clone());
            ligne(format!("f-{}-{v}", g.nom()), v, (*n > 0).then_some(*n), s.rech.filtres.contains(&f)).on_press(move |s: &mut Etat, tx: &mut Tx| s.filtre(f.clone(), tx))
        })));
    }
    b
}
