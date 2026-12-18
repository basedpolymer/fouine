//! La colonne de gauche : le champ et ses filtres en étiquettes, l'aide à la requête, la liste des
//! résultats, le carnet ; et ce qui s'ouvre depuis le champ (filtres, recherches retenues, tri).
use crate::aide::{self, Comptes, Geste};
use crate::etat::{Etat, Panneau};
use crate::moteur::Carnet;
use crate::recherche::Colonne;
use crate::resultats::{DEPUIS, Genre, Groupe, Parcours, Portee, SCANS, Tri, VALEURS};
use crate::theme::{self, Theme};
use crate::vue::{bouton, defilant, lien, marques, message, milliers, mot};
use fouine_core::{FuzzyMode, PageSource, cite};
use rune::{Align, Cursor, El, IntersectionSpec, Side, Tx, col, el, row, text_input};

/// Une étiquette posée dans le champ ; la croix la retire.
fn puce(cle: String, nom: String, t: &Theme) -> El {
    row().key(cle).role("button").label(format!("Retirer le filtre {nom}")).focusable(true).h(28.).px(9.).gap(7.).center().radius(5.)
        .fill(t.encre).cursor(Cursor::Pointer).child(mot(nom, theme::PETIT, t.papier)).child(mot("×", theme::PETIT, t.papier.alpha(0.65)))
}
/// Un mot cliquable discret, dans le champ.
fn dans_champ(cle: &str, nom: &str, t: &Theme) -> El {
    row().key(cle).role("button").focusable(true).h(30.).px(9.).center().radius(5.).hover(t.encre.alpha(0.07)).cursor(Cursor::Pointer).child(mot(nom, theme::CORPS, t.doux))
}

pub fn haut(s: &Etat, t: &Theme) -> El {
    let r = &s.rech;
    let portee = r.portee.etiquette().map(|nom| puce("puce-portee".into(), nom, t).on_press(|s: &mut Etat, tx: &mut Tx| { s.sans_portee(); s.focus_recherche(tx); }));
    let puces = r.filtres.iter().enumerate().map(|(i, f)| {
        let f2 = f.clone();
        puce(format!("puce-{i}"), f.0.etiquette(&f.1), t).on_press(move |s: &mut Etat, tx: &mut Tx| s.sans_filtre(&f2, tx))
    });
    let champ = row().key("champ").w_full().min_h(42.).pl(12.).pr(6.).py(5.).gap(6.).items_center().flex_wrap().radius(8.).fill(t.papier).border(1., t.trait_)
        .children(portee).children(puces)
        .child(text_input(&r.saisie, theme::SAISIE).key("q").label("Rechercher").grow(1.).min_w(120.).color(t.encre).caret(t.encre, t.surligneur.alpha(0.55))
            .placeholder("Un mot, une phrase entre guillemets, un nom de fichier", t.doux)
            .help("Des guillemets pour une phrase exacte, une étoile pour un début de mot, un tiret devant un mot pour l’écarter.")
            .on_edit(|s: &mut Etat| &mut s.rech.saisie).on_input_change(|s: &mut Etat, _| s.saisie_changee()))
        .child(dans_champ("recherches", "Recherches", t).on_press(|s: &mut Etat| s.bascule(Panneau::Recherches)))
        .child(dans_champ("filtrer", "Filtrer", t).on_press(|s: &mut Etat| s.bascule(Panneau::Filtres)));
    let mut c = col().key("haut").w_full().px(12.).py(10.).gap(6.).fill(t.panneau).border_sides([0., 0., 1., 0.], t.trait_).child(champ);
    if let Some(d) = aide::diagnostic(&r.saisie.text) {
        c = c.child(mot(d, theme::PETIT_FORT, t.encre).key("diagnostic").role("status").wrap().w_full().px(12.));
    }
    if let Some(nom) = &r.nom {
        c = c.child(row().key("nommer").w_full().px(4.).gap(8.).items_center().flex_wrap()
            .child(mot("Nom de la recherche", theme::PETIT, t.doux))
            .child(row().grow(1.).min_w(160.).h(32.).px(10.).items_center().radius(6.).fill(t.papier).border(1., t.trait_)
                .child(text_input(nom, theme::CORPS).key("nom").label("Nom de la recherche").grow(1.).min_w(0.).color(t.encre).caret(t.encre, t.surligneur.alpha(0.55))
                    .on_edit(|s: &mut Etat| s.rech.nom.get_or_insert_with(Default::default)).on_submit(|s: &mut Etat, tx| s.enregistre(tx))))
            .child(bouton("enregistrer", "Enregistrer", t).on_press(|s: &mut Etat, tx: &mut Tx| s.enregistre(tx)))
            .child(lien("annuler-nom".into(), "Annuler", t).on_press(|s: &mut Etat| s.rech.nom = None)));
    } else if !r.suggestions.is_empty() && r.saisie.focused {
        c = c.child(row().key("suggestions").role("group").label("Mots de l’index").w_full().px(8.).gap(6.).flex_wrap().children(r.suggestions.iter().map(|m| {
            let m2 = m.clone();
            row().key(format!("sugg-{m}")).role("button").label(format!("Suggestion {m}")).focusable(true).h(26.).px(8.).center().radius(5.).border(1., t.trait_)
                .hover(t.encre.alpha(0.06)).cursor(Cursor::Pointer).child(mot(m.clone(), theme::PETIT, t.encre))
                .on_press(move |s: &mut Etat, tx: &mut Tx| s.applique_suggestion(&m2, tx))
        })));
    }
    c
}

// La liste

pub fn gauche(s: &Etat, t: &Theme, l: f32) -> El {
    let onglet = |cle: &str, nom: String, c: Colonne| {
        let ici = s.rech.colonne == c;
        col().key(cle).role("tab").label(crate::aide::a_voix_haute(&nom)).focusable(true).pb(6.).border_sides([0., 0., 2., 0.], if ici { t.encre } else { t.encre.alpha(0.) }).cursor(Cursor::Pointer)
            .child(mot(nom, if ici { theme::FORT } else { theme::CORPS }, if ici { t.encre } else { t.doux }))
            .on_press(move |s: &mut Etat| s.rech.colonne = c)
    };
    let r = &s.rech.reponse;
    let nom = if r.vide && r.erreur.is_none() { format!("{} {}", if s.rech.illisibles { "Illisibles" } else { "Documents" }, milliers(r.docs)) } else if r.vide { "Documents".into() } else if r.erreur.is_some() { "Résultats".into() } else { format!("Résultats {}", milliers(r.groupes.len() as i64)) };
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

/// Une phrase sous l'en-tête de la liste.
fn note(cle: &str, texte: String, t: &Theme) -> El { mot(texte, theme::PETIT, t.doux).key(cle).wrap().w_full().px(10.).pb(6.) }

fn resultats(s: &Etat, t: &Theme) -> El {
    let (rech, r) = (&s.rech, &s.rech.reponse);
    if let Some(e) = &r.erreur { return message(t, "La recherche n’a pas abouti.", e, None) }
    let rien = r.groupes.is_empty() && r.noms.is_empty();
    if rien && s.reg.avancement.is_some() {
        return message(t, "Rien encore.", "Fouine lit tes documents, les plus petits d’abord. La liste se remplit au fur et à mesure.", None)
    }
    if rien && r.vide && rech.illisibles { return col().w_full().grow(1.).child(parcours(s, t)).child(message(t, "Aucun document illisible.", "Fouine a lu tout ce qu’il a trouvé dans tes dossiers.", None)) }
    if rien && r.vide { return message(t, "Aucun document.", "Les dossiers choisis n’en contiennent pas que Fouine sache lire.", None) }
    if rien && r.requete.is_some() { return vide(s, t) }
    let mut rangs = col().w_full();
    if r.vide { rangs = rangs.child(parcours(s, t)); }
    if !r.vide && !r.groupes.is_empty() {
        let tri = format!("Trier : {}", rech.tri.court());
        rangs = rangs.child(row().key("commandes").w_full().px(10.).pb(8.).gap(14.).flex_wrap()
            .child(lien("trier".into(), tri, t).help("L’ordre des documents trouvés").on_press(|s: &mut Etat| s.bascule(Panneau::Tri)))
            .child(lien("exporter".into(), "Exporter…", t).help("Enregistre les résultats chargés en CSV, JSON ou Markdown (Ctrl E)").on_press(|s: &mut Etat, tx: &mut Tx| s.exporte(tx)))
            .child(lien("references".into(), "Copier les références", t).help("Une référence et son lien par page chargée")
                .on_press(|s: &mut Etat, tx: &mut Tx| { let r = s.references(); s.copie(r, "Références copiées.", tx); }))
            .children((!matches!(rech.portee, Portee::Resultats(_))).then(|| lien("dans-resultats".into(), "Dans ces résultats", t)
                .help("Limite les recherches suivantes aux documents de la liste").on_press(|s: &mut Etat, tx: &mut Tx| s.dans_resultats(tx)))));
    }
    if !r.exclus.is_empty() {
        rangs = rangs.child(note("exclus", format!("Sauf {} : un document qui en contient un est écarté en entier.", r.exclus.iter().map(|e| format!("« {e} »")).collect::<Vec<_>>().join(", ")), t));
    }
    if r.environ { rangs = rangs.child(note("courant", "Ce mot est très courant. Ajoute un second mot pour affiner la recherche.".into(), t)); }
    if r.flou { rangs = rangs.child(note("flou", "Aucune correspondance exacte : voici les orthographes proches, dans tous les documents.".into(), t)); }
    if r.quorum { rangs = rangs.child(note("quorum", "Peu de pages portent tous tes mots : voici aussi celles qui en portent la plupart.".into(), t)); }
    if s.trie_en_cours() { rangs = rangs.child(note("tri", "Chargement de tous les résultats avant de les trier…".into(), t)); }
    else if rech.tri != Tri::Pertinence && r.plus() {
        rangs = rangs.child(note("tri", format!("Tri par {} sur les {} premiers résultats, parmi {} pages trouvées.", rech.tri.court(), milliers(r.bruts as i64), milliers(r.pages)), t));
    }
    let th = *t;
    rangs = rangs.children(r.groupes.iter().map(|g| groupe(s, g, &th)));
    if r.plus() {
        let auto = r.auto;
        let suite = IntersectionSpec::new().root("liste").root_margin([0., 0., 300., 0.]);
        rangs = rangs.child(row().key("plus").w_full().py(8.).justify_center()
            .child(bouton("charger", &format!("Charger plus ({} / {})", milliers(r.bruts as i64), milliers(r.total())), t).label(crate::aide::a_voix_haute(&format!("Charger plus ({} / {})", r.bruts, r.total()))).on_press(|s: &mut Etat| s.charge_plus()))
            .on_intersection(suite, move |s: &mut Etat, e, _| if e.is_intersecting && auto { s.charge_plus() }));
        if !auto && rech.filtres.iter().any(|f| f.0.affichage()) {
            rangs = rangs.child(note("masque", "Le filtre d’affichage masque les dernières pages chargées : la suite se charge à la demande.".into(), t));
        }
    }
    if !r.noms.is_empty() {
        rangs = rangs.child(col().w_full().pt(16.).px(10.).pb(4.).child(mot(aide::noms_trouves(r.noms.len(), rech.faite().trim()), theme::PETIT, t.doux).wrap().w_full()))
            .children(r.noms.iter().map(|d| {
                let id = d.id;
                rang(format!("n{id}"), s.lect.doc.as_ref().is_some_and(|x| x.id == id), t).label(format!("Ouvrir {}", d.file_name())).on_press(move |s: &mut Etat| s.choisit(id, None))
                    .child(mot(d.file_name(), theme::CORPS, t.encre).wrap().w_full())
                    .child(mot(d.rel_path.rsplit_once('/').map_or("", |x| x.0), theme::PETIT, t.doux).truncate_middle())
            }));
    }
    defilant("liste", t, rangs)
}

/// Sans mots, la liste est celle de tous les documents : son ordre, et les illisibles à part.
fn parcours(s: &Etat, t: &Theme) -> El {
    let (ici, illisibles) = (s.rech.parcours, s.rech.illisibles);
    let mut e = row().key("parcours").role("group").label("Ordre des documents").w_full().px(10.).pb(8.).gap(14.).flex_wrap().items_center()
        .children(Parcours::TOUS.into_iter().map(|p| {
            let fort = p == ici;
            row().key(format!("parcours-{p:?}")).role("radio").label(p.nom()).focusable(true).cursor(Cursor::Pointer)
                .child(mot(p.nom(), if fort { theme::PETIT_FORT } else { theme::PETIT }, if fort { t.encre } else { t.doux }))
                .on_press(move |s: &mut Etat, tx: &mut Tx| { s.parcourt(p, s.rech.illisibles); s.focus_recherche(tx) })
        }));
    let n = s.rech.reponse.illisibles;
    if illisibles {
        e = e.child(lien("tous-docs".into(), "Tous les documents", t).on_press(|s: &mut Etat, tx: &mut Tx| { s.parcourt(s.rech.parcours, false); s.focus_recherche(tx) }));
    } else if n > 0 {
        let nom = format!("{} illisible{}", milliers(n), if n > 1 { "s" } else { "" });
        e = e.child(lien("illisibles".into(), nom.clone(), t).label(crate::aide::a_voix_haute(&nom)).help("Les documents que Fouine n’a pas pu lire, et pourquoi").on_press(|s: &mut Etat, tx: &mut Tx| { s.parcourt(s.rech.parcours, true); s.focus_recherche(tx) }));
    }
    e
}

/// Rien trouvé : ce qui a été cherché, les gestes qui changent encore quelque chose, un conseil.
fn vide(s: &Etat, t: &Theme) -> El {
    let gestes = aide::gestes(s.rech.fautes, s.rech.a_des_filtres()).into_iter().map(|g| {
        lien(format!("geste-{g:?}"), g.nom(), t).on_press(move |s: &mut Etat| match g { Geste::Fautes => s.fautes(FuzzyMode::On), Geste::Filtres => s.sans_filtres() })
    });
    col().key("vide").w_full().grow(1.).px(18.).py(16.).gap(8.)
        .child(mot(format!("Aucun résultat pour « {} »", s.rech.faite().trim()), theme::FORT, t.encre).wrap().w_full())
        .child(row().gap(12.).flex_wrap().children(gestes))
        .child(mot(aide::CONSEIL, theme::CORPS, t.doux).key("conseil").wrap().w_full())
}

fn rang(cle: String, ici: bool, t: &Theme) -> El {
    let e = col().key(cle).role("button").focusable(true).w_full().px(10.).py(9.).gap(2.).radius(7.).cursor(Cursor::Pointer);
    if ici { e.fill(t.choix).border(1., t.trait_) } else { e.hover(t.choix.alpha(0.55)) }
}

fn groupe(s: &Etat, g: &Groupe, t: &Theme) -> El {
    let (id, page, ici) = (g.doc, g.page, s.lect.doc.as_ref().is_some_and(|d| d.id == g.doc));
    let ce_doc = matches!(&s.rech.portee, Portee::Document(d, _) if *d == id);
    let compte: El = if s.rech.reponse.vide {
        mot(if g.n_pages > 1 { format!("{} pages", milliers(g.n_pages)) } else { g.ext.to_uppercase() }, theme::PETIT, t.doux)
    } else {
        let c = Comptes::decide(g.chargees, g.touchees, ce_doc);
        let nom = c.nom();
        if c.est_geste() {
            let titre = g.titre.clone();
            lien(format!("tout{id}"), nom, t).help(c.aide()).on_press(move |s: &mut Etat| s.dans_document(id, titre.clone()))
        } else { mot(nom, theme::PETIT, t.doux).help(c.aide()) }
    };
    let lieu = if g.source == PageSource::Ocr { format!("{} · scannée", g.lieu) } else { g.lieu.clone() };
    let mut ligne = row().w_full().gap(10.).justify_between().child(mot(lieu, theme::PETIT, t.doux).truncate().shrink().min_w(0.));
    if g.distance > 0 {
        let lettres = if g.distance > 1 { "lettres" } else { "lettre" };
        ligne = ligne.child(mot(format!("≈{}", g.distance), theme::PETIT, t.doux).help(format!("Orthographe proche : {} {lettres} d’écart avec ta recherche", g.distance)));
    }
    let origine = (!s.rech.reponse.vide).then(|| crate::resultats::origine(fouine_core::query::place::source_label(g.source)));
    // Le nom dit d'un coup la ligne entière ; Rune n'a pas de « valeur » où mettre l'extrait.
    let dit = if g.extrait.is_empty() { crate::aide::ligne_dite(&g.titre, &g.lieu, origine, g.distance) }
        else { format!("{}, {}", crate::aide::ligne_dite(&g.titre, &g.lieu, origine, g.distance), crate::aide::extrait_dit(&g.extrait)) };
    let mut e = rang(format!("g{id}"), ici, t).label(if s.rech.reponse.vide { crate::aide::a_voix_haute(&format!("{}, {}", g.titre, g.lieu)) } else { dit })
        .on_press(move |s: &mut Etat| s.choisit(id, Some(page)))
        .child(mot(g.titre.clone(), theme::FORT, t.encre).max_lines(2).w_full())
        .child(ligne.child(compte));
    if let Some(etat) = &g.etat { e = e.child(mot(etat.clone(), theme::PETIT, t.doux).key(format!("etat{id}")).max_lines(3).w_full()); }
    if !g.extrait.is_empty() {
        e = e.child(mot(g.extrait.clone(), theme::EXTRAIT, t.encre).max_lines(2).w_full().pt(2.).text_highlights(marques(&g.marques, t.surligneur, Some(t.sur))));
    }
    if ici && let Some(p) = s.lect.doc.as_ref().and_then(|d| d.pourquoi.clone()) {
        e = e.child(mot(p, theme::PETIT, t.doux).key("pourquoi").wrap().w_full().pt(2.));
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

// Ce qui s'ouvre depuis le champ

fn choix(cle: String, nom: String, n: Option<i64>, ici: bool, t: &Theme) -> El {
    row().key(cle).role("checkbox").label(nom.clone()).focusable(true).w_full().min_w(120.).px(8.).py(4.).gap(22.).justify_between().radius(5.)
        .fill(if ici { t.bureau } else { t.bureau.alpha(0.) }).hover(t.encre.alpha(0.06)).cursor(Cursor::Pointer)
        .child(mot(nom, if ici { theme::FORT } else { theme::CORPS }, t.encre).truncate().shrink().min_w(0.)).children(n.map(|n| mot(milliers(n), theme::CORPS, t.doux)))
}

/// Les filtres en un clic, puis les valeurs de chaque filtre avec leur nombre de pages, puis la
/// tolérance aux fautes. Un filtre posé ne cache pas les autres valeurs de son genre.
pub fn filtres(s: &Etat, t: &Theme, boite: El) -> El {
    let r = &s.rech;
    let a = |g: Genre, v: &str| r.filtres.iter().any(|f| f.0 == g && f.1 == v);
    let rapide = |cle: &str, nom: &str, f: (Genre, String)| {
        let ici = a(f.0, &f.1);
        row().key(format!("vite-{cle}")).role("checkbox").label(nom).focusable(true).h(28.).px(9.).center().radius(5.).cursor(Cursor::Pointer)
            .fill(if ici { t.encre } else { t.papier }).border(1., if ici { t.encre } else { t.trait_ })
            .child(mot(nom, theme::PETIT, if ici { t.papier } else { t.encre })).on_press(move |s: &mut Etat, tx: &mut Tx| s.filtre(f.clone(), tx))
    };
    let vite = row().key("rapides").w_full().gap(6.).flex_wrap()
        .child(rapide("annee", "Modifié cette année", (Genre::Depuis, DEPUIS[0].into())))
        .child(rapide("cinq", "Modifié ces 5 dernières années", (Genre::Depuis, DEPUIS[1].into())))
        .child(rapide("pdf", "PDF seulement", (Genre::Type, "pdf".into())))
        .child(rapide("scans", "Scans seulement", (Genre::Origine, SCANS.into())));
    let mut colonnes = row().w_full().gap(24.).flex_wrap();
    for (g, valeurs, total) in &r.reponse.facettes {
        let g = *g;
        // Une seule langue ne trie rien.
        if valeurs.is_empty() || g == Genre::Langue && valeurs.len() < 2 { continue }
        let mut titre = mot(g.nom(), theme::PETIT, t.doux).px(8.).pb(4.);
        if let Some(a) = g.aide() { titre = titre.help(a); }
        colonnes = colonnes.child(col().max_w(260.).child(titre).children(valeurs.iter().map(|(v, n)| {
            let f = (g, v.clone());
            choix(format!("f-{}-{v}", g.cle()), g.valeur(v), (*n > 0).then_some(*n), a(g, v), t).on_press(move |s: &mut Etat, tx: &mut Tx| s.filtre(f.clone(), tx))
        })).children((*total > VALEURS).then(|| mot(format!("Seules les {VALEURS} premières sont affichées"), theme::PETIT, t.doux).px(8.).pt(4.))));
    }
    let mode = |m: FuzzyMode, nom: &str| {
        let ici = r.fautes == m;
        row().key(format!("fautes-{nom}")).role("radio").label(nom).focusable(true).h(28.).px(9.).center().radius(5.).cursor(Cursor::Pointer)
            .fill(if ici { t.encre } else { t.papier }).border(1., if ici { t.encre } else { t.trait_ })
            .child(mot(nom, theme::PETIT, if ici { t.papier } else { t.encre })).on_press(move |s: &mut Etat| s.fautes(m))
    };
    let options = row().key("fautes").w_full().gap(6.).items_center().flex_wrap()
        .child(mot("Fautes de frappe", theme::PETIT, t.doux).pr(6.).help("Auto : les fautes de frappe ne sont tolérées que si un mot ne donne aucun résultat."))
        .child(mode(FuzzyMode::Off, "jamais")).child(mode(FuzzyMode::Auto, "auto")).child(mode(FuzzyMode::On, "toujours"));
    let effacer = (!r.filtres.is_empty()).then(|| lien("tout-effacer".into(), "Tout effacer", t).on_press(|s: &mut Etat| s.sans_filtres()));
    boite.w(640.).max_w_frac(0.95).gap(14.).anchored_fit("filtrer", Side::Bottom, Align::End, 12.)
        .child(vite).child(colonnes).child(row().w_full().justify_between().items_center().gap(10.).flex_wrap().child(options).children(effacer))
}

/// Les recherches enregistrées et les dernières faites, chacune à un clic.
pub fn recherches(s: &Etat, t: &Theme, boite: El) -> El {
    let m = &s.rech.memoire;
    let titre = |nom: &str| mot(nom, theme::PETIT, t.doux).px(8.).pb(2.);
    let enr = m.enregistrees.iter().enumerate().map(|(i, e)| {
        let q = e.requete.clone();
        let (q2, q3, n, nom) = (q.clone(), q.clone(), m.enregistrees.len(), e.nom.clone());
        row().key(format!("enr-{i}")).w_full().gap(6.).items_center()
            .child(choix(format!("lance-enr-{i}"), e.nom.clone(), None, false, t).role("button").help(format!("Cette recherche lance : {q}")).grow(1.).min_w(0.)
                .on_press(move |s: &mut Etat, tx: &mut Tx| s.lance(&q, tx)))
            .children((i > 0).then(|| lien(format!("monte-{i}"), "↑", t).label("Monter").on_press(move |s: &mut Etat| s.deplace(i, i - 1))))
            .children((i + 1 < n).then(|| lien(format!("descend-{i}"), "↓", t).label("Descendre").on_press(move |s: &mut Etat| s.deplace(i, i + 2))))
            .child(lien(format!("renomme-{i}"), "Renommer", t).on_press(move |s: &mut Etat, tx: &mut Tx| { s.panneau = None; s.renomme(q3.clone(), &nom); tx.focus("nom", false); }))
            .child(lien(format!("oublie-{i}"), "×", t).label(format!("Retirer {}", e.nom)).on_press(move |s: &mut Etat| s.oublie(&q2)))
    });
    let hist = m.historique.iter().enumerate().map(|(i, h)| {
        let h2 = h.clone();
        choix(format!("hist-{i}"), h.clone(), None, false, t).role("button").label(format!("Recherche récente : {h}")).on_press(move |s: &mut Etat, tx: &mut Tx| s.lance(&h2, tx))
    });
    let peut = !s.rech.faite().trim().is_empty();
    let mut c = boite.w(380.).max_w_frac(0.95).gap(10.).anchored_fit("recherches", Side::Bottom, Align::End, 12.)
        .child(row().w_full().child(bouton("enregistrer-recherche", "Enregistrer cette recherche…", t).on_press(move |s: &mut Etat, tx: &mut Tx| if peut { s.panneau = None; s.nomme(); tx.focus("nom", false); })));
    if !m.enregistrees.is_empty() {
        c = c.child(col().w_full().child(titre("Recherches enregistrées")).children(enr)
            .child(mot("Seul ce que tu as tapé est retenu, pas les filtres que tu as cochés.", theme::PETIT, t.doux).wrap().w_full().px(8.).pt(4.)));
    }
    let defile = col().key("historique").scroll(rune::ScrollSpec { stick_bottom: false }).w_full().max_h(320.)
        .child(col().w_full().child(titre("Récentes")).children(hist));
    if m.historique.is_empty() { return c.child(mot("Aucune recherche récente", theme::PETIT, t.doux).px(8.)) }
    c.child(crate::vue::barre(defile, t).w_full()).child(lien("effacer-historique".into(), "Effacer l’historique", t).self_start().on_press(|s: &mut Etat| s.efface_historique()))
}

/// L'ordre de la liste.
pub fn tri(s: &Etat, t: &Theme, boite: El) -> El {
    boite.w(330.).gap(2.).anchored_fit("trier", Side::Bottom, Align::Start, 6.).role("radiogroup").children(Tri::TOUS.into_iter().map(|o| {
        choix(format!("tri-{}", o.cle()), o.nom().into(), None, s.rech.tri == o, t).role("radio").on_press(move |s: &mut Etat| { s.panneau = None; s.trie(o); })
    }))
}
