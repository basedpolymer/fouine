//! La grande page : le document, ses pages, le plan du livre, citer.
use crate::etat::{Etat, Panneau};
use crate::lecture::ECART;
use crate::moteur::{Contenu, Doc, Mise};
use crate::theme::{self, Theme};
use crate::vue::{barre, bouton, marques, message, milliers, mot};
use rune::tok::TextStyle;
use rune::{Align, BlendMode, Color, Cursor, El, GrowthSpec, IntersectionSpec, ScrollSpec, Side, Tx, col, el, positioned_text, row};

const NOMS: f32 = 168.;

pub fn droite(s: &Etat, t: &Theme, l: f32) -> El {
    let Some(d) = &s.lect.doc else { return col().key("droite").grow(1.).h_full() };
    let large = l >= 1250.;
    let n = d.touches.len();
    let i = d.touches.partition_point(|p| *p < s.lect.page);
    let rang = if d.touches.get(i) == Some(&s.lect.page) { format!("{} / {}", milliers(i as i64 + 1), milliers(n as i64)) } else { format!("– / {}", milliers(n as i64)) };
    let fleche = |cle: &str, f: &str, dit: &str, pas: isize| row().key(cle).role("button").label(dit).focusable(true).size(30., 30.).center().radius(6.).hover(t.encre.alpha(0.08))
        .cursor(Cursor::Pointer).keeps_text_selection().child(mot(f, theme::CORPS, t.encre)).on_press(move |s: &mut Etat, tx: &mut Tx| s.saute(pas, tx));
    let mut tete = row().key("tete").w_full().h(50.).px(16.).gap(14.).items_center().child(row().grow(1.).min_w(0.).gap(12.).items_center()
        .child(mot(d.titre.clone(), theme::FORT, t.encre).truncate().key("titre")
            // Un long nom de chapitre cède la place au titre.
            .min_w((d.titre.chars().count() as f32 * 8.5).min(150.)))
        .children(d.chapitre(s.lect.page).map(|c| mot(c.title.clone(), theme::CORPS, t.doux).truncate().key("chapitre").role("group")))
        .children((d.n > 1).then(|| mot(d.lieu(s.lect.page), theme::CORPS, t.doux).key("lieu"))));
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
        .on_selection_change(|s: &mut Etat, c, tx| { if c.dragging { tx.live_only(); } s.lect.choisi = c.selection().map_or_else(String::new, |x| x.text().to_owned()); })
        .child(barre(defile, t).w_full().grow(1.).min_h(0.))
}

fn papier(l: f32, t: &Theme) -> El { col().w(l).fill(t.papier).shadow(1., 3., Color::BLACK.alpha(if t.sombre { 0.4 } else { 0.14 })) }

fn page_pdf(s: &Etat, i: usize, t: &Theme) -> El {
    let [l, h] = s.taille(i);
    // Le papier d'un PDF reste blanc : c'est son image.
    let mut p = papier(l, t).h(h).key(format!("f{i}")).fill(Color::WHITE);
    if let Some(f) = s.lect.feuilles.get(&(i as u32 + 1)) {
        p = p.pixels(&f.image);
        if let Some(x) = &f.texte {
            let mut m = marques(&f.marques, t.surligneur, None);
            if let Some(k) = s.occurrences_page(i as u32 + 1).1 && let Some(o) = f.occurrences().get(k) && let Some(h) = m.get_mut(o.0) { h.ring = Some((Color::BLACK, 2.)); }
            p = p.child(positioned_text(x).key(format!("t{i}")).w_full().h_full().selection_color(Color::srgb(0x3f7fbf).alpha(0.32)).text_highlights(m)
                // Comme un feutre : l'encre reste noire sous la couleur.
                .blend_mode(BlendMode::Multiply));
        }
    }
    row().w_full().h(h + ECART).justify_center().child(p)
}

fn page_texte(s: &Etat, i: usize, t: &Theme) -> El {
    let Some(d) = &s.lect.doc else { return el() };
    let Contenu::Texte { pages, mise } = &d.contenu else { return el() };
    let Some((n, texte)) = pages.get(i) else { return el() };
    let (n, l) = (*n, s.largeur());
    let marge = (l * 0.1).clamp(22., 90.);
    let code = *mise == Mise::Code;
    let police = if code { theme::CODE } else { theme::LECTURE };
    let police = TextStyle { size: police.size * s.lect.zoom, line_height: police.line_height * s.lect.zoom, ..police };
    let mut f = papier(l, t).key(format!("f{i}")).px(marge).pt(marge * 0.75).pb(26.).gap(if code { 0. } else { 12. });
    // Chaque mot touché porte une clé : c'est là que mènent un saut vers cette page et Ctrl G.
    let (mut k, ici) = (0, s.occurrences_page(n).1);
    f = f.children(blocs(texte, *mise).into_iter().enumerate().map(|(j, b)| {
        let mut m = marques(&d.formes.dans(&b), t.surligneur, Some(t.sur));
        for h in &mut m {
            h.key = Some(format!("o{i}-{k}"));
            if ici == Some(k) { h.ring = Some((t.encre, 2.)); }
            k += 1;
        }
        mot(b, police, t.encre).key(format!("b{i}-{j}")).wrap().w_full().selectable(true).selection_color(Color::srgb(0x3f7fbf).alpha(0.32)).text_highlights(m)
    }));
    if d.n > 1 { f = f.child(mot(d.lieu(n), theme::PETIT, t.doux).self_center().pt(16.)); }
    let ligne = IntersectionSpec::new().root("defile").root_margin([-s.lect.zone[1] * 0.3, 0., -s.lect.zone[1] * 0.69, 0.]);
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
    let h = (s.lect.zone[1] - 24.).max(80.);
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
        .child(el().key("ici").absolute(-5., y(s.lect.page) * h - 1.).w(40.).h(3.).radius(1.5).fill(t.encre))
        // Par-dessus le repère : on voit que la page courante est touchée.
        .children(traits)
        .on_drag(move |s: &mut Etat, g, tx| {
            let Some(d) = &s.lect.doc else { return };
            let p = (1. + (g.y / g.h.max(1.)).clamp(0., 0.9999) * d.n as f32) as u32;
            // Près d'un trait, on va au trait.
            let pas = (d.n as f32 / g.h * 5.).ceil() as u32;
            let p = d.touches.iter().copied().filter(|x| x.abs_diff(p) <= pas).min_by_key(|x| x.abs_diff(p)).unwrap_or(p);
            let touchee = d.touches.contains(&p);
            if p != s.lect.page { tx.instant(); if touchee { s.va(p, tx) } else { s.va_en_haut(p, tx) } }
        });
    let mut r = row().key("plan").h_full().pt(4.).pr(18.).gap(12.);
    if large && parties.len() > 1 {
        let ici = parties.iter().rfind(|c| c.page <= s.lect.page).map(|c| c.page);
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

/// La référence du document, en clair et en BibTeX.
pub fn citer(s: &Etat, t: &Theme, boite: El) -> El {
    let (c, bib) = (s.citation().unwrap_or_default(), s.bibtex());
    boite.w(470.).gap(10.).anchored_fit("citer", Side::Bottom, Align::End, 6.)
        .child(mot(c, theme::CITATION, t.encre).wrap().w_full().selectable(true))
        .child(col().w_full().padding(10.).radius(6.).fill(t.bureau).child(mot(bib.trim_end(), theme::PETIT_CODE, t.encre).wrap().w_full().selectable(true)))
        .child(row().gap(8.)
            .child(bouton("cop-ref", "Copier la référence", t).on_press(|s: &mut Etat, tx: &mut Tx| { let c = s.citation().unwrap_or_default(); s.panneau = None; s.copie(c, "Référence copiée.", tx); }))
            .child(bouton("cop-bib", "Copier le BibTeX", t).on_press(|s: &mut Etat, tx: &mut Tx| { let b = s.bibtex(); s.panneau = None; s.copie(b, "BibTeX copié.", tx); })))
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
    }
}
