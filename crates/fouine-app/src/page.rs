//! La grande page : le document, ses pages, le plan du livre, citer.
use crate::etat::{Etat, Panneau};
use crate::lecture::ECART;
use crate::code::{Genre, Langage, morceaux};
use crate::markdown;
use crate::occurrences::comptes;
use crate::moteur::{Contenu, Densite, Doc, Mise, Parts};
use crate::planche;
use crate::sante::Statut;
use crate::theme::{self, Theme};
use crate::touches;
use crate::textes::nombre;
use crate::vue::{barre, bouton, encres, message, mot};
use std::ops::Range;
use rune::tok::TextStyle;
use rune::{Align, BlendMode, Color, Cursor, El, GrowthSpec, IntersectionSpec, ScrollSpec, Side, Span, Tx, col, el, positioned_text, rich, row};

const NOMS: f32 = 168.;

/// Le code en nuances d'encre : la seule couleur de la page reste celle du surligneur.
fn couleurs(texte: &str, l: &Langage, t: &Theme) -> Vec<Span> { teintes(&morceaux(texte, l), 0..texte.len(), t) }

/// Les nuances des morceaux qui tombent dans `ligne`, comptées depuis son début.
fn teintes(morceaux: &[(Range<usize>, Genre)], ligne: Range<usize>, t: &Theme) -> Vec<Span> {
    morceaux.iter().filter(|(r, _)| r.start < ligne.end && r.end > ligne.start).map(|(r, g)| {
        let s = Span::new(r.start.max(ligne.start) - ligne.start, r.end.min(ligne.end) - ligne.start);
        match g {
            Genre::MotCle | Genre::Balise => s.weight(700.),
            Genre::Commentaire => s.color(t.doux).italic(),
            Genre::Chaine => s.color(t.encre.mix(t.doux, 0.55)),
            Genre::Cle => s.weight(700.),
            Genre::Variable => s.italic(),
            Genre::Nombre => s.color(t.encre.mix(t.doux, 0.3)),
        }
    }).collect()
}

pub fn droite(s: &Etat, t: &Theme, l: f32) -> El {
    let Some(d) = &s.lect.doc else { return sans_document(s, t, l - (l * 0.23).clamp(250., 400.)) };
    let large = l >= 1250.;
    let n = d.touches.len();
    // Ce que la barre a de large, la liste ôtée. Très étroite, elle garde le lieu et les boutons : Entrée
    // et Ctrl G mènent toujours aux passages.
    let place = l - (l * 0.23).clamp(250., 400.);
    let chapitre = d.chapitre(s.lect.page).filter(|_| l >= 1100.);
    let i = d.touches.partition_point(|p| *p < s.lect.page);
    // Sur une page touchée, son rang ; ailleurs, combien il y en a : jamais de tiret à deviner.
    let rang = if d.touches.get(i) == Some(&s.lect.page) { t!("{current} of {total}", current = nombre(i as i64 + 1), total = nombre(n as i64)) }
        else { tn!(n as i64, "{n} passage", "{n} passages") };
    let fleche = |cle: &str, f: &str, dit: &str, pas: isize| row().key(cle).role("button").label(dit).focusable(true).size(30., 30.).center().radius(6.).hover(t.encre.alpha(0.08))
        .cursor(Cursor::Pointer).keeps_text_selection().child(mot(f, theme::CORPS, t.encre)).on_press(move |s: &mut Etat, tx: &mut Tx| s.saute(pas, tx));
    let mut tete = row().key("tete").w_full().h(50.).px(16.).gap(14.).items_center().child(row().grow(1.).min_w(0.).gap(12.).items_center()
        .child(mot(d.titre.clone(), theme::FORT, t.encre).truncate().key("titre")
            // L'info-bulle à la souris, la même phrase au lecteur d'écran.
            .help(sous_titre(&d.dossier, d.date)).description(sous_titre(&d.dossier, d.date))
            // Un long nom de chapitre cède la place au titre ; étroite, la barre le tronque plus tôt (la
            // liste le montre en entier), pour que les compteurs et le lieu gardent leur place.
            .min_w((d.titre.chars().count() as f32 * 8.5).min(if l >= 1100. { 150. } else { 64. })))
        // Étroite, la barre n'a pas la place d'un chapitre lisible : le plan à droite le montre.
        .children(chapitre.map(|c| mot(c.title.clone(), theme::CORPS, t.doux).truncate().min_w(90.).key("chapitre").role("group")))
        .children((d.n > 1).then(|| mot(d.lieu(s.lect.page), theme::CORPS, t.doux).key("lieu").shrink_by(0.))));
    let fleches = n > 0 && place >= 480.;
    if fleches {
        tete = tete.child(row().key("passages").gap(4.).items_center()
            .child(fleche("avant", "↑", t!("Previous passage"), -1).shortcut_hint(touches::indice("Shift+Return")).help(t!("Previous passage (Shift Return)")))
            .child(mot(rang, theme::CORPS, t.doux).key("rang").help(t!("The pages where your search appears; Return goes to the next one")))
            .child(fleche("apres", "↓", t!("Next passage"), 1).shortcut_hint(touches::indice("Return")).help(t!("Next passage (Return)"))));
    }
    // Dans sa propre fenêtre, un document n'en ouvre pas une autre.
    let cote = !s.seconde() && place >= 480.;
    let prises = 74. + if cote { 36. } else { 0. } + if large { 262. } else { 184. } + if d.anki.is_some() { 124. } else { 0. } + if l >= 1100. { 150. } else { 64. } + if chapitre.is_some() { 102. } else { 0. }
        + if d.n > 1 { 12. + 8.5 * d.lieu(s.lect.page).chars().count() as f32 } else { 0. } + if fleches { 132. } else { 0. };
    tete = tete.children(comptes_vus(s, d, place - prises, t));
    // Chaque bouton dit sa touche : au survol, et au lecteur d'écran.
    tete = tete.child(bouton("garder", if large { t!("Keep this passage") } else { t!("Keep") }, t).shortcut_hint(touches::indice("Ctrl+D")).help(t!("Keeps the selected sentence, or the passage, in the notebook (Ctrl D)"))
            .keeps_text_selection().on_press(|s: &mut Etat, tx: &mut Tx| s.garde(tx)))
        .child(bouton("citer", t!("Cite"), t).shortcut_hint(touches::indice("Ctrl+I")).help(t!("The reference of this page, to copy (Ctrl I)")).on_press(|s: &mut Etat| s.bascule(Panneau::Citer)))
        // Un paquet Anki recopié : l'application d'où il vient, si elle est là (le Swift : SourceLink).
        .children(d.anki.clone().map(|a| bouton("anki", t!("Open in Anki"), t).help(t!("Opens Anki, where this deck comes from"))
            .on_press(move |s: &mut Etat| s.moteur.dehors(crate::moteur::Dehors { chemin: a.clone(), page: None, dossier: false, programme: true, temps: None }))))
        // « À cette page » seulement pour un document que son application sait ouvrir à une page.
        .child(row().gap(4.).children(cote.then(|| a_cote(d.id, t)))
            .child(bouton("ouvrir", t!("Open"), t).shortcut_hint(touches::indice("Ctrl+O")).help(if crate::lecture::pagine(&d.ext) { t!("Opens the document at this page in its application (Ctrl O)") } else { t!("Opens the document in its application (Ctrl O)") }).on_press(|s: &mut Etat, tx: &mut Tx| s.ouvre_dehors(tx))));
    let mut zone = row().key("zone").w_full().grow(1.).min_h(0.).on_layout_tx(|s: &mut Etat, r, _| s.lect.corps = r[3])
        .on_secondary_press(|s: &mut Etat, p: rune::PointerPress, tx: &mut Tx| s.menu_page(p, tx)).child(pages(s, d, t));
    if d.n > 1 { zone = zone.child(plan(s, d, t, large)); }
    col().key("droite").grow(1.).min_w(0.).h_full().child(tete).child(zone)
}

/// Ouvre ce document à côté, dans une seconde fenêtre : deux feuilles, l'une devant l'autre.
fn a_cote(doc: i64, t: &Theme) -> El {
    let feuille = |x: f32, y: f32| el().absolute(x, y).size(11., 13.).radius(2.).fill(t.papier).border(1.4, t.encre);
    row().key("a-cote").role("button").label(t!("Open in its own window")).focusable(true).size(32., 32.).center().radius(6.).fill(t.papier).border(1., t.trait_)
        .hover(t.encre.alpha(0.06)).cursor(Cursor::Pointer).shortcut_hint(touches::indice("Ctrl+Return")).help(t!("Shows this document in its own window, to read another one next to it (Ctrl Return)"))
        .child(el().size(17., 17.).child(feuille(6., 0.)).child(feuille(0., 4.))).on_press(move |s: &mut Etat, tx: &mut Tx| s.ouvre_a_cote(doc, tx))
}

/// Au plus autant de mots comptés un par un dans l'en-tête ; au-delà, le total les suit.
const MOTS: usize = 3;
/// Combien de fois chaque mot cherché est sur la page, ou leur total s'il n'y en a qu'un : Ctrl G va au
/// suivant, dans l'ordre où on lit, un clic sur un mot au prochain de ce mot. `reste` : la place. Les
/// noms partent d'abord (la couleur dit le mot, l'info-bulle et le lecteur d'écran aussi), puis les mots.
fn comptes_vus(s: &Etat, d: &Doc, reste: f32, t: &Theme) -> Option<El> {
    let (termes, ici) = s.occurrences_page(s.lect.page);
    let (n, noms) = (termes.len(), d.formes.termes.noms());
    if n == 0 { return None }
    let mut par_mot = if noms.len() > 1 { comptes(&termes, ici) } else { vec![] };
    let en_tout = par_mot.is_empty() || par_mot.len() > MOTS;
    par_mot.truncate(MOTS);
    let bref = |k: Option<usize>, n: usize| k.map_or_else(|| nombre(n as i64), |k| format!("{}/{}", nombre(k as i64), nombre(n as i64)));
    let (dit, voix) = match ici {
        Some(k) => (t!("occurrence {current} of {total}", current = nombre(k as i64 + 1), total = nombre(n as i64)),
                    t!("Occurrence {current} of {total} on this page", current = nombre(k as i64 + 1), total = nombre(n as i64))),
        None => (tn!(n as i64, "{n} occurrence", "{n} occurrences"), tn!(n as i64, "{n} occurrence on this page", "{n} occurrences on this page")),
    };
    let mots: Vec<(usize, &str, String, String)> = par_mot.into_iter().filter_map(|(terme, n, k)| {
        let nom = d.formes.termes.noms().nth(terme)?;
        let voix = match k {
            Some(k) => t!("“{word}”: occurrence {current} of {total} on this page", word = nom, current = nombre(k as i64), total = nombre(n as i64)),
            None => t!("“{word}”: {count} on this page", word = nom, count = nombre(n as i64)),
        };
        Some((terme, nom, bref(k, n), voix))
    }).collect();
    let long = |x: &str| x.chars().count() as f32;
    let large = mots.iter().map(|m| 18. + 6. * long(m.1).min(19.) + 7. * long(&m.2)).sum::<f32>() + if en_tout { 12. + 6.7 * long(&dit) } else { 0. };
    let courte = 36. * mots.len() as f32 + if en_tout { 44. } else { 0. };
    let nommes = large <= reste;
    if reste < 44. { return None }
    let bouton = |cle: String, voix: &str| row().key(cle).role("button").label(crate::aide::a_voix_haute(voix)).focusable(true).h(30.).px(5.).center().radius(6.)
        .hover(t.encre.alpha(0.08)).cursor(Cursor::Pointer);
    let souligne = |nom: Option<&str>, combien: &str, c: Color| col().gap(1.).min_w(16.)
        .child(row().gap(5.).justify_center().children(nom.map(|n| mot(n, theme::PETIT, t.encre).truncate().max_w(116.))).child(mot(combien, theme::PETIT, t.doux)))
        .child(el().w_full().h(3.).radius(1.5).fill(c));
    let total = en_tout.then(|| bouton("mots".into(), &voix).shortcut_hint(touches::indice("Ctrl+G")).help(t!("Next word: Ctrl G; previous: Shift Ctrl G"))
        // Un filet gris : tous les mots.
        .child(if nommes || (mots.is_empty() && 12. + 6.7 * long(&dit) <= reste) { mot(dit, theme::PETIT, t.doux) } else { souligne(None, &bref(ici.map(|k| k + 1), n), t.trait_) })
        .on_press(|s: &mut Etat, tx: &mut Tx| s.occurrence(1, tx)));
    let mots = mots.into_iter().filter(|_| nommes || courte <= reste).map(|(terme, nom, combien, voix)| bouton(format!("mot{terme}"), &voix)
        .help(t!("{count}. A click goes to the next one; Ctrl G goes through all the words", count = voix))
        .child(souligne(nommes.then_some(nom), &combien, t.surligneur_de(terme))).on_press(move |s: &mut Etat, tx: &mut Tx| s.occurrence_de(terme, tx)));
    Some(row().key("comptes").gap(2.).items_center().shrink_by(0.).children(mots).children(total))
}

/// Rien d'ouvert à droite : c'est là que la Planche entre. Rien trouvé : elle épie, « Fig. 0 ». La
/// première passe : elle bondit, la jauge dessous. Un index encore vide : la planche de départ.
fn sans_document(s: &Etat, t: &Theme, place: f32) -> El {
    let large = (place - 64.).clamp(180., 440.);
    let base = col().key("droite").grow(1.).min_w(0.).h_full().center().gap(14.).px(24.).py(24.).fill(t.panneau);
    let r = &s.rech.reponse;
    if r.erreur.is_some() { return base }
    if s.rien_trouve() {
        return base.child(planche::EPIE.vue(large, t)).child(planche::legende(0, t!("Nothing under “{query}”.", query = s.rech.faite().trim()), t).max_w(large + 60.))
    }
    // Avant la première réponse, rien : une figure qui passe un instant au lancement gênerait.
    if !r.vide || !r.groupes.is_empty() { return base }
    if let Some(p) = passe(s, t, large) { return base.children(p) }
    base.child(col().w(large).gap(12.).items_center().child(planche::filet(true, t)).child(planche::nom(24., t)).child(planche::filet(false, t))
        .child(planche::BONDIT.vue(large, t).py(8.)).child(planche::legende(1, t!("Martes foina (Erxleben, 1777), leaping over the line it found."), t)).child(planche::filet(true, t)))
}

/// La passe en cours, en figure : elle bondit, ce qui est lu, la jauge en caractères. Rien si l'index ne lit pas.
fn passe(s: &Etat, t: &Theme, large: f32) -> Option<[El; 3]> {
    let (_, _, Statut::Travail { progres, .. }) = s.statut() else { return None };
    let fait = progres.map(|p| mot(t!("{done} / {total} documents", done = nombre(p.fait as i64), total = nombre(p.total as i64)), theme::LEGENDE, t.doux));
    Some([planche::BONDIT.vue(large, t), col().items_center().gap(2.).child(mot(t!("Fouine is reading your disk."), theme::PETIT_FORT, t.encre)).children(fait),
          planche::jauge_vue(progres.map(|p| p.part()), 30, true, theme::PETIT_CODE, t).key("jauge")])
}

fn pages(s: &Etat, d: &Doc, t: &Theme) -> El {
    let th = *t;
    let rangs = match &d.contenu {
        Contenu::Attente => el(),
        Contenu::Texte { pages, .. } if pages.is_empty() => {
            let pas_encore = crate::resultats::pas_encore_lu();
            // Pas encore lu parce que la passe y travaille : c'est elle qu'on montre.
            if d.illisible.as_deref() == Some(pas_encore) && let Some(p) = passe(s, t, (s.largeur() - 64.).clamp(180., 440.)) {
                return col().key("pages").grow(1.).min_w(0.).h_full().center().gap(14.).px(24.).py(24.).fill(t.panneau).children(p)
            }
            let (titre, texte) = match &d.illisible {
                Some(r) if r == pas_encore => (pas_encore, t!("“Open” shows it in its application.").into()),
                Some(r) => (t!("Fouine could not read this document."), t!("{reason} “Open” shows it in its application.", reason = r)),
                None => (t!("Nothing to read here."), t!("Fouine found no text in this document. “Open” shows it in its application.").into()),
            };
            return col().key("pages").grow(1.).h_full().child(message(t, titre, &texte, None))
        }
        Contenu::Dessin { tailles } => col().key(format!("doc{}", d.id)).w_full().growth(GrowthSpec::default())
            .virtual_rows(tailles.len(), 1000., |_: &Etat, i| format!("p{i}").into(), move |s: &Etat, i| page_dessin(s, i, &th))
            .virtual_row_heights(|s: &Etat, i| s.taille(i)[1] + ECART).virtual_row_heights_version((s.largeur().to_bits(), d.id)),
        Contenu::Texte { pages, .. } => col().key(format!("doc{}", d.id)).w_full().growth(GrowthSpec::default())
            .virtual_rows(pages.len(), d.tableau(0).map_or(900., |f| f.haute(s.lect.zoom)), |_: &Etat, i| format!("p{i}").into(), move |s: &Etat, i| page_texte(s, i, &th)),
    };
    let poignee = s.fen.moi.clone();
    let defile = col().key("defile").scroll(ScrollSpec { stick_bottom: false });
    // Un tableau large défile aussi de côté.
    let defile = if d.tableaux.is_empty() { defile } else { defile.scroll_xy() }.w_full().grow(1.).min_h(0.)
        .on_layout_tx(|s: &mut Etat, r, tx| s.redimensionne([r[2], r[3]], tx))
        .on_scroll_offset(move |p| if let Some(h) = &poignee { let y = p.offset[1]; h.update_if(move |s, tx| { tx.instant(); s.defile(y, tx) }); })
        .child(rangs);
    // Le fichier n'est pas là (un disque débranché) : ce qu'on lit est le texte gardé par l'index, et on le dit.
    let absent = d.chemin.is_none().then(|| mot(t!("The file is not there (is its disk plugged in?): here is the text Fouine kept."), theme::PETIT, t.doux)
        .key("absent").role("status").wrap().w_full().px(16.).py(6.).fill(t.panneau).border_sides([0., 0., 1., 0.], t.trait_));
    col().key("pages").grow(1.).min_w(0.).h_full().selection_group(true)
        .on_selection_change(|s: &mut Etat, c, tx| { if c.dragging { tx.live_only(); } s.lect.choisi = c.selection().map_or_else(String::new, |x| x.text().to_owned()); })
        .children(absent)
        .children(crate::enregistrement::barre(s, d, t))
        .child(barre(defile, t).w_full().grow(1.).min_h(0.))
}

fn papier(l: f32, t: &Theme) -> El { col().w(l).fill(t.papier).shadow(1., 3., Color::BLACK.alpha(if t.sombre { 0.4 } else { 0.14 })) }

fn page_dessin(s: &Etat, i: usize, t: &Theme) -> El {
    let [l, h] = s.taille(i);
    // Le papier d'une page dessinée reste blanc : c'est son image.
    let mut p = papier(l, t).h(h).key(format!("f{i}")).label(t!("Page {page}", page = i + 1)).fill(Color::WHITE);
    if let Some(f) = s.lect.feuilles.get(&(i as u32 + 1)) {
        p = p.pixels(&f.image);
        if let Some(x) = &f.texte {
            let m = encres(&f.marques, t, None);
            let ici = s.occurrences_page(i as u32 + 1).1.map_or_else(Vec::new, |k| f.cadres(k));
            p = p.child(positioned_text(x).key(format!("t{i}")).w_full().h_full().selection_color(Color::srgb(0x3f7fbf).alpha(0.32)).text_highlights(m)
                // Comme un feutre : l'encre reste noire sous la couleur.
                .blend_mode(BlendMode::Multiply));
            // Le cadre de l'occurrence où Ctrl G vient de mener : Rune n'en dessine pas sur un texte posé.
            let k = match s.lect.doc.as_ref().map(|d| &d.contenu) { Some(Contenu::Dessin { tailles }) => l / tailles[i].0.max(1.), _ => 1. };
            p = p.children(ici.into_iter().map(|[x, y, w, h]| el().absolute(x * k - 3., y * k - 3.).w(w * k + 6.).h(h * k + 6.).radius(4.).border(2., Color::BLACK).inert()));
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
    let langage = code.then(|| Langage::de(&d.ext)).flatten();
    let police = if code { theme::CODE } else { theme::LECTURE };
    let police = TextStyle { size: police.size * s.lect.zoom, line_height: police.line_height * s.lect.zoom, ..police };
    let tableau = d.tableau(i);
    let mut f = match tableau {
        Some(x) => papier(x.large(s.lect.zoom).max(l), t).px(crate::tableau::MARGE).pt(16.).pb(20.),
        None => papier(l, t).px(marge).pt(marge * 0.75).pb(26.).gap(if code { 0. } else { 12. }),
    }.key(format!("f{i}"));
    // Chaque mot touché porte une clé : c'est là que mènent un saut vers cette page et Ctrl G.
    let (mut k, ici) = (0, s.occurrences_page(n).1);
    let mut habille = |v: Vec<crate::surligne::Marque>| {
        let mut m = encres(&v, t, Some(t.sur));
        for h in &mut m {
            h.key = Some(format!("o{i}-{k}"));
            if ici == Some(k) { h.ring = Some((t.encre, 2.)); }
            k += 1;
        }
        m
    };
    let mut surligne = |b: &str| habille(d.formes.marques(b));
    let lisible = |e: El, j: usize| e.key(format!("b{i}-{j}")).wrap().w_full().selectable(true).selection_color(Color::srgb(0x3f7fbf).alpha(0.32));
    if let Some(x) = tableau {
        f = f.child(x.page(i, texte, &d.formes, t, s.lect.zoom, surligne));
    } else if let Some(x) = &d.toile {
        f = f.children(crate::toile::page(s, i, texte, x, &d.formes, police, t, l - 2. * marge, &mut habille));
    } else if *mise == Mise::Transcription {
        // Chaque paragraphe s'ouvre sur son moment : un clic l'écoute. Celui qu'on entend a son trait.
        let blocs = crate::transcription::blocs(texte);
        let ecoute = s.temps_ecoute(d.id).and_then(|t| crate::transcription::en_cours(&blocs, t, crate::transcription::debut(n + 1, d.premiere)));
        f = f.children(blocs.into_iter().enumerate().map(|(j, (sec, b))| {
            let m = surligne(&b);
            let corps = lisible(mot(b, police, t.encre), j).text_highlights(m);
            let Some(sec) = sec else { return corps };
            let quand = crate::transcription::moment(sec);
            let entendu = ecoute == Some(j);
            col().key(format!("s{i}-{j}")).w_full().gap(4.)
                .children(entendu.then(|| el().key("entendu").absolute(-14., 0.).w(3.).h_full().radius(1.5).fill(t.accent)))
                .child(row().key(format!("t{i}-{j}")).role("button").label(t!("Listen from {time}", time = quand)).focusable(true).self_start().px(6.).py(2.).gap(6.).radius(5.)
                    .hover(t.encre.alpha(0.08)).cursor(Cursor::Pointer).help(t!("Plays the recording from this moment"))
                    .child(mot("▶", theme::PETIT, if entendu { t.encre } else { t.doux })).child(mot(quand, theme::PETIT, if entendu { t.encre } else { t.doux }))
                    .on_press(move |s: &mut Etat, tx: &mut Tx| s.ecoute(sec, tx)))
                .child(corps)
        }));
    } else if *mise == Mise::Markdown {
        let mut j = 0;
        let mut pose = |e: El, morceau: &str| { let m = surligne(morceau); j += 1; lisible(e, j).text_highlights(m) };
        let faits: Vec<El> = markdown::blocs(texte).into_iter().map(|b| bloc_md(b, police, t, s.lect.zoom, &mut pose)).collect();
        f = f.children(faits);
    } else if code {
        // Une ligne par élément : une ligne trop longue continue sous son propre retrait, deux crans
        // plus loin. Repartir du bord ferait croire à une ligne moins indentée.
        let source = texte.trim_end();
        let genres = langage.as_ref().map(|l| morceaux(source, l)).unwrap_or_default();
        let avance = rune::text::measure("0000000000", &[], police, None).0 / 10.;
        let mut debut = 0;
        f = f.children(source.split('\n').enumerate().map(|(j, ligne)| {
            let r = debut..debut + ligne.len();
            debut = r.end + 1;
            let colonnes: usize = ligne.chars().take_while(|c| c.is_whitespace()).map(|c| if c == '\t' { 4 } else { 1 }).sum();
            let m = surligne(ligne);
            lisible(rich(ligne.to_owned(), teintes(&genres, r, t)).font(police).color(t.encre), j).text_highlights(m)
                // Un long appel sans espace se coupe où il faut plutôt que de sortir de la page.
                .wrap_anywhere().hanging_indent(((colonnes + 8) as f32 * avance).min((l - 2. * marge) * 0.5)).min_h(police.line_height)
        }));
    } else {
        f = f.children(blocs(texte, *mise).into_iter().enumerate().map(|(j, b)| { let m = surligne(&b); lisible(mot(b, police, t.encre), j).text_highlights(m) }));
    }
    if d.n > 1 {
        let lieu = mot(d.lieu(n), theme::PETIT, t.doux).pt(16.);
        f = f.child(if tableau.is_some() { lieu.self_start().sticky_left(crate::tableau::MARGE) } else { lieu.self_center() });
    }
    let ligne = IntersectionSpec::new().root("defile").root_margin([-s.lect.zone[1] * 0.3, 0., -s.lect.zone[1] * 0.69, 0.]);
    // Plus large que la fenêtre, un tableau part du bord : au centre, son début serait hors de vue.
    let place = match tableau {
        Some(x) => row().pl(((s.lect.zone[0] - x.large(s.lect.zoom).max(l)) / 2.).max(0.)),
        None => row().w_full().justify_center(),
    };
    place.pb(ECART).child(f.on_intersection(ligne, move |s: &mut Etat, e, tx| if e.is_intersecting { s.lit(n, tx) }))
}

/// Un bloc Markdown, dans les caractères du livre ; le code en chasse fixe. `pose` donne à chaque
/// morceau de texte sa clé et ses mots surlignés, dans l'ordre où `markdown::morceaux` les compte.
pub(crate) fn bloc_md(b: markdown::Bloc, police: TextStyle, t: &Theme, zoom: f32, pose: &mut impl FnMut(El, &str) -> El) -> El {
    use markdown::{Sorte, Style};
    let spans: Vec<Span> = b.styles.iter().map(|(r, st)| {
        let s = Span::new(r.start, r.end);
        match st { Style::Gras => s.weight(700.), Style::Italique => s.italic(), Style::Code => s.mono().size(police.size * 0.85), Style::Lien => s.underline(t.doux) }
    }).collect();
    let tout = |s: Span| std::iter::once(s).chain(spans.iter().cloned()).collect::<Vec<_>>();
    let mut texte = |p: TextStyle, spans: Vec<Span>| pose(rich(b.texte.clone(), spans).font(p).color(t.encre), &b.texte);
    match &b.sorte {
        Sorte::Titre(n) => {
            let f = [1.6, 1.35, 1.17, 1.05, 1., 1.][(*n as usize - 1).min(5)];
            let p = TextStyle { size: police.size * f, line_height: police.line_height * f, ..police };
            col().w_full().pt(6.).child(texte(p, tout(Span::new(0, b.texte.len()).weight(700.))))
        }
        Sorte::Paragraphe => texte(police, spans.clone()),
        Sorte::Puce(r) | Sorte::Numero(_, r) => {
            let signe = match &b.sorte { Sorte::Numero(n, _) => format!("{n}."), _ => "•".into() };
            row().w_full().pl(*r as f32 * 22. * zoom).gap(10. * zoom).child(mot(signe, police, t.doux)).child(col().grow(1.).min_w(0.).child(texte(police, spans.clone())))
        }
        Sorte::Citation => row().w_full().gap(14.).child(el().w(3.).self_stretch().radius(1.5).fill(t.trait_))
            .child(col().grow(1.).min_w(0.).child(texte(police, tout(Span::new(0, b.texte.len()).italic())))),
        Sorte::Code(langue) => {
            let fixe = TextStyle { size: theme::CODE.size * zoom, line_height: theme::CODE.line_height * zoom, ..theme::CODE };
            let gris = Langage::de(markdown::extension(langue)).map(|l| couleurs(&b.texte, &l, t)).unwrap_or_default();
            col().w_full().padding(12.).radius(6.).fill(t.bureau.alpha(0.6)).child(pose(rich(b.texte.clone(), gris).font(fixe).color(t.encre), &b.texte))
        }
        Sorte::Tableau => {
            // Chaque colonne prend la largeur de sa plus longue case, dans des bornes raisonnables.
            let rangees: Vec<Vec<&str>> = b.texte.lines().map(|r| r.split('\t').collect()).collect();
            let n = rangees.iter().map(Vec::len).max().unwrap_or(1);
            let larges: Vec<f32> = (0..n).map(|c| rangees.iter().filter_map(|r| r.get(c)).map(|x| x.chars().count()).max().unwrap_or(0).clamp(4, 40) as f32).collect();
            let somme: f32 = larges.iter().sum();
            let p = TextStyle { size: police.size * 0.9, line_height: police.line_height * 0.9, ..police };
            col().w_full().children(rangees.iter().enumerate().map(|(r, cases)| {
                let ligne = row().w_full().children(cases.iter().enumerate().map(|(c, x)| {
                    let gras = if r == 0 { vec![Span::new(0, x.len()).weight(700.)] } else { vec![] };
                    col().w_frac(larges[c] / somme).min_w(0.).px(8.).py(5.).child(pose(rich(x.to_string(), gras).font(p).color(t.encre), x))
                }).collect::<Vec<_>>());
                let ligne = if r == 0 { ligne.fill(t.bureau.alpha(0.6)) } else { ligne };
                col().w_full().child(ligne).child(el().w_full().h(1.).fill(t.trait_))
            }).collect::<Vec<_>>())
        }
        Sorte::Regle => el().w_full().h(1.).fill(t.trait_),
    }
}

/// Les paragraphes d'une page. Un texte coupé à la largeur d'une page se recolle, sauf après une
/// ligne courte (titre, vers, fin de paragraphe) et avant une liste.
fn blocs(texte: &str, mise: Mise) -> Vec<String> {
    match mise {
        Mise::Code | Mise::Markdown | Mise::Transcription => return vec![texte.trim_end().to_owned()],
        // D'un classeur, il ne vient ici que le texte de ses images.
        Mise::Paragraphes | Mise::Tableau | Mise::Toile => return texte.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_owned).collect(),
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
const LARGEUR_BANDE: f32 = 30.;

/// Le dossier, et la date que porte le document (le Swift : `PreviewModel.subtitle`).
pub fn sous_titre(dossier: &str, date: Option<f64>) -> String {
    match date.and_then(date_dite) {
        Some(d) if dossier.is_empty() => d,
        Some(d) => format!("{dossier} · {d}"),
        None => dossier.to_owned(),
    }
}

/// « daté du 12 avril 2003 », ou « daté de 2003 » : une année seule s'écrit au 1er janvier, et ce
/// jour-là dit donc l'année, pour ne pas inventer une précision qu'on citerait de bonne foi. Le jour
/// se lit en UTC, comme il est écrit.
fn date_dite(secondes: f64) -> Option<String> {
    const MOIS: [&str; 12] = [cle!("January"), cle!("February"), cle!("March"), cle!("April"), cle!("May"), cle!("June"),
        cle!("July"), cle!("August"), cle!("September"), cle!("October"), cle!("November"), cle!("December")];
    let jour = fouine_core::query::dates::day(secondes);
    let mut p = jour.split('-').map(|x| x.parse::<u32>().ok());
    let (Some(Some(an)), Some(Some(m)), Some(Some(j))) = (p.next(), p.next(), p.next()) else { return None };
    if an == 0 || !(1..=12).contains(&m) { return None }
    if (m, j) == (1, 1) { return Some(t!("dated {year}", year = an)) }
    Some(t!("dated {month} {day}, {year}", month = crate::textes::texte(MOIS[m as usize - 1]), day = j, year = an))
}

/// Les occurrences par page, moyennées sur une fenêtre d'un soixantième du livre : le trait d'une
/// page dit où le sujet se concentre, pas le hasard d'une page. À dix pages, chaque page compte seule.
fn lissee(comptes: &Densite, n: u32) -> Vec<f32> {
    let r = (n / 120) as usize;
    let mut cumul = vec![0u64; n as usize + 2];
    for p in 1..=n as usize { cumul[p] = cumul[p - 1] + comptes.get(&(p as u32)).map_or(0, |v| v.iter().map(|c| u64::from(c.1)).sum::<u64>()); }
    (0..=n as usize).map(|p| {
        if p == 0 { return 0. }
        let (a, b) = (p.saturating_sub(r).max(1), (p + r).min(n as usize));
        (cumul[b] - cumul[a - 1]) as f32 / (b + 1 - a) as f32
    }).collect()
}

/// La part de chaque terme dans un trait, de gauche à droite : (terme, début, fin). Seize arrêts au plus
/// dans un dégradé : les huit premiers termes.
fn partage(v: &[(usize, u32)]) -> Vec<(usize, f32, f32)> {
    let v = &v[..v.len().min(8)];
    let total = v.iter().map(|x| x.1).sum::<u32>().max(1) as f32;
    let mut a = 0.;
    v.iter().map(|(t, n)| { let d = a; a += *n as f32 / total; (*t, d, a) }).collect()
}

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
    let epais = (h / n - 2.).clamp(2., 14.);
    let densite = lissee(&d.densite, d.n);
    // Au plus un trait par pixel, le plus dense de ses pages : un gros livre en aurait des milliers.
    let mut seaux: Vec<(f32, f32, Parts)> = vec![];
    for p in &d.touches {
        let (v, c, termes) = ((y(*p) * h).round(), densite.get(*p as usize).copied().unwrap_or(0.), d.densite.get(p).map_or(&[][..], |v| v));
        match seaux.last_mut() {
            Some((w, k, deja)) if v - *w < 1. => {
                *k = k.max(c);
                for (t, n) in termes { match deja.iter_mut().find(|x| x.0 == *t) { Some(x) => x.1 += n, None => deja.push((*t, *n)) } }
                deja.sort_by_key(|x| x.0);
            }
            _ => seaux.push((v, c, termes.to_vec())),
        }
    }
    let plus = seaux.iter().map(|x| x.1).fold(0., f32::max);
    // Chaque page touchée garde son trait ; sa longueur dit la densité autour d'elle. Avant que le
    // compte n'arrive, tous les traits sont pleins.
    let longueur = move |c: f32| if plus <= 0. { LARGEUR_BANDE } else { 5. + (LARGEUR_BANDE - 5.) * c / plus };
    // Plusieurs mots sur ces pages : le trait se partage entre leurs couleurs, selon leurs comptes.
    let traits = seaux.into_iter().map(|(v, c, termes)| {
        let e = el().absolute(0., v).w(longueur(c)).h(epais);
        match &termes[..] {
            // Pas encore compté : on ne sait pas quel mot.
            [] => e.fill(if d.formes.termes.noms().len() > 1 { t.doux.alpha(0.4) } else { t.surligneur }),
            [(terme, _)] => e.fill(t.surligneur_de(*terme)),
            v => e.linear_gradient(std::f32::consts::FRAC_PI_2, partage(v).into_iter().flat_map(|(terme, a, b)| [(a, t.surligneur_de(terme)), (b, t.surligneur_de(terme))]).collect::<Vec<_>>()),
        }
    });
    // À la souris seulement : le clavier a déjà Page précédente, Page suivante et Entrée.
    let bande = el().key("bande").role("group").label(t!("Document outline: page {page} of {count}", page = s.lect.page, count = d.n)).w(LARGEUR_BANDE).h(h).cursor(Cursor::Pointer).children(segments)
        .child(el().key("ici").absolute(-5., y(s.lect.page) * h - 1.).w(40.).h(3.).radius(1.5).fill(t.encre))
        // Par-dessus le repère : on voit que la page courante est touchée.
        .children(traits)
        .on_drag(move |s: &mut Etat, g, tx| {
            // Un seul retour par geste, quel que soit le chemin de la souris.
            if g.phase == rune::Phase::Down { s.quitte(true); }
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
                .on_press(move |s: &mut Etat, tx: &mut Tx| { s.quitte(true); s.va_en_haut(p, tx) }))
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
        .child(row().w_full().gap(8.).flex_wrap()
            .child(bouton("cop-ref", t!("Copy the reference"), t).on_press(|s: &mut Etat, tx: &mut Tx| { let c = s.citation().unwrap_or_default(); s.panneau = None; s.copie(c, t!("Reference copied."), tx); }))
            .child(bouton("cop-bib", t!("Copy the BibTeX"), t).on_press(|s: &mut Etat, tx: &mut Tx| { let b = s.bibtex(); s.panneau = None; s.copie(b, t!("BibTeX copied."), tx); }))
            .child(bouton("cop-lien", t!("Copy the link"), t).help(t!("A link that opens Fouine at this page. Shift Ctrl C copies the name and the page with it"))
                .on_press(|s: &mut Etat, tx: &mut Tx| { s.panneau = None; s.copie_lien(tx); })))
}

#[cfg(test)]
mod tests {
    use super::{Densite, Mise};
    #[test]
    fn un_trait_se_partage_entre_ses_mots() {
        assert_eq!(super::partage(&[(0, 1), (2, 3)]), [(0, 0., 0.25), (2, 0.25, 1.)]);
        assert_eq!(super::partage(&(0..12).map(|t| (t, 1)).collect::<Vec<_>>()).len(), 8);
    }

    #[test]
    fn le_titre_dit_son_dossier_et_sa_date() {
        use super::sous_titre;
        let jour = |s: &str| fouine_core::query::dates::start_of_day(s).unwrap() + 43_200.;
        assert_eq!(sous_titre("Livres/Chimie", None), "Livres/Chimie");
        let s = sous_titre("Livres/Chimie", Some(jour("2003-04-12")));
        assert!(s.starts_with("Livres/Chimie · ") && s.contains("2003") && s.contains("12"), "{s}");
        // Une année seule : ni jour ni mois inventés.
        let s = sous_titre("Livres", Some(jour("2003-01-01")));
        assert!(s.contains("2003") && !s.contains('1'), "{s}");
        assert_ne!(sous_titre("Livres", Some(jour("2003-04-01"))), "Livres");
    }

    #[test]
    fn la_densite_se_lisse_sur_un_gros_livre_pas_sur_un_petit() {
        let petit: Densite = [(2, vec![(0, 1), (1, 3)]), (5, vec![(0, 1)])].into();
        assert_eq!(super::lissee(&petit, 10)[1..].to_vec(), [0., 4., 0., 0., 1., 0., 0., 0., 0., 0.]);
        // Un chapitre dense au milieu d'un livre de 1 200 pages : une occurrence par page partout,
        // dix dans les pages 500 à 599. Le profil monte au chapitre, et reste plat ailleurs.
        let gros: Densite = (1..=1200).map(|p| (p, vec![(0, if (500..600).contains(&p) { 10 } else { 1 })])).collect();
        let l = super::lissee(&gros, 1200);
        assert_eq!((l[100], l[550], l[1100]), (1., 10., 1.));
        assert!(l[495] > 1. && l[495] < 10.);
    }

    #[test]
    fn paragraphes_recolles_mais_pas_les_vers() {
        let long = "une ligne assez longue pour venir d’un paragraphe coupé au bord de la page";
        assert_eq!(super::blocs(&format!("{long}\n{long}\n\ncourt\nvers"), Mise::Coupee), [format!("{long} {long}"), "court\nvers".into()]);
        assert_eq!(super::blocs(&format!("Titre\n{long}\n- point"), Mise::Coupee), [format!("Titre\n{long}\n- point")]);
        assert_eq!(super::blocs("Titre\nSuite", Mise::Paragraphes), ["Titre", "Suite"]);
    }
}
