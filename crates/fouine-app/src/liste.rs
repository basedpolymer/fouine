//! La colonne de gauche : le champ et ses filtres en étiquettes, l'aide à la requête, la liste des
//! résultats, le carnet ; et ce qui s'ouvre depuis le champ (filtres, recherches retenues, tri).
use crate::aide::{self, Comptes, Geste};
use crate::etat::{Etat, Panneau};
use crate::moteur::Carnet;
use crate::planche::Signe;
use crate::recherche::{Champ, Colonne, DEPLIEES, Rang, Redaction, Sujet, cle_page};
use crate::resultats::{DEPUIS, Genre, Groupe, Parcours, Portee, SCANS, Tri, VALEURS};
use crate::theme::{self, Theme};
use crate::touches;
use crate::textes::{nombre, texte};
use crate::surligne::serre;
use crate::vue::{bouton, defilant, encres, entree, lien, message, mot};
use fouine_core::{FuzzyMode, PageSource, cite};
use rune::{Align, Cursor, El, GrowthSpec, IntersectionSpec, PointerPress, Side, Span, Tx, col, el, rich, row, text_input};

/// Une étiquette posée dans le champ ; la croix la retire.
fn puce(cle: String, nom: String, t: &Theme) -> El {
    // Un nom sans fin se tronque : quatre étiquettes tiennent sur deux rangs, le champ reste à portée.
    row().key(cle).role("button").label(t!("Remove the filter {name}", name = nom)).focusable(true).h(28.).max_w(260.).min_w(0.).px(9.).gap(7.).center().radius(5.)
        .fill(t.encre).cursor(Cursor::Pointer).help(nom.clone()).child(mot(nom, theme::PETIT, t.papier).truncate().min_w(0.)).child(mot("×", theme::PETIT, t.papier.alpha(0.65)))
}
/// Un mot cliquable discret, dans le champ.
fn dans_champ(cle: &str, nom: &str, t: &Theme) -> El {
    row().key(cle).role("button").focusable(true).h(30.).px(9.).center().radius(5.).hover(t.encre.alpha(0.07)).cursor(Cursor::Pointer).child(mot(nom, theme::CORPS, t.doux))
}

/// `feux` : la place des boutons de la fenêtre, posés sur cette bande par un Mac ; zéro ailleurs et en plein écran.
pub fn haut(s: &Etat, t: &Theme, feux: f32) -> El {
    let r = &s.rech;
    let portee = r.portee.etiquette().map(|nom| puce("puce-portee".into(), nom, t).on_press(|s: &mut Etat, tx: &mut Tx| { s.sans_portee(); s.focus_recherche(tx); }));
    let rangee = dossiers(s, t);
    // La rangée montre déjà le dossier choisi, s'il en est : un dossier retiré garde son étiquette.
    let montre = |d: &str| rangee.is_some() && r.reponse.dossiers.iter().any(|x| x.0 == d);
    let puces = r.filtres.iter().enumerate().filter(|(_, f)| f.0 != Genre::Dossier || !montre(&f.1)).map(|(i, f)| {
        let f2 = f.clone();
        puce(format!("puce-{i}"), f.0.etiquette(&f.1), t).on_press(move |s: &mut Etat, tx: &mut Tx| s.sans_filtre(&f2, tx))
    });
    // Le signe est l'invite : il dit d'un caractère ce que fait la recherche.
    let champ = row().key("champ").w_full().min_h(42.).pl(12.).pr(6.).py(5.).gap(8.).items_center().flex_wrap().radius(6.).fill(t.papier).border(1., t.encre)
        .child(s.signe().vue(theme::PETIT_CODE, t).key("signe"))
        .children(portee).children(puces)
        .child(text_input(&r.saisie, theme::SAISIE).single_line().key("q").label(t!("Search")).shortcut_hint(touches::indice("Ctrl+F")).grow(1.).min_w(120.).color(t.encre).caret(t.encre, t.surligneur.alpha(0.55))
            .placeholder(t!("A word, a phrase in quotes, a file name"), t.doux)
            .help(t!("Quotes for an exact phrase, an asterisk for the start of a word, a hyphen before a word to leave it out."))
            .on_edit(|s: &mut Etat| &mut s.rech.saisie).on_input_change(|s: &mut Etat, _| s.saisie_changee()))
        .child(dans_champ("recherches", t!("Searches"), t).on_press(|s: &mut Etat| s.bascule(Panneau::Recherches)))
        .child(dans_champ("filtrer", t!("Filter"), t).on_press(|s: &mut Etat| s.bascule(Panneau::Filtres)));
    let mut c = col().key("haut").w_full().pr(12.).pl(if feux > 0. { feux + 10. } else { 12. }).py(10.).gap(6.).fill(t.panneau).border_sides([0., 0., 1., 0.], t.trait_).child(champ);
    if cfg!(target_os = "macos") { c = c.window_drag(); }
    let autre = autre_langue(s, t);
    // Une seule rangée pour les deux : ce qui a aussi été cherché ne fait pas descendre la liste.
    if rangee.is_some() || autre.is_some() {
        c = c.child(row().key("sous-champ").w_full().px(4.).gap(12.).flex_wrap().items_center().children(rangee).children(autre));
    }
    if let Some(d) = aide::diagnostic(&r.saisie.text) {
        c = c.child(mot(d, theme::PETIT_FORT, t.encre).key("diagnostic").role("status").wrap().w_full().px(12.));
    }
    if let Some(nom) = &r.nom {
        c = c.child(row().key("nommer").w_full().px(4.).gap(8.).items_center().flex_wrap()
            .child(mot(t!("Search name"), theme::PETIT, t.doux))
            .child(row().grow(1.).min_w(160.).h(32.).px(10.).items_center().radius(6.).fill(t.papier).border(1., t.trait_)
                .child(text_input(nom, theme::CORPS).single_line().key("nom").label(t!("Search name")).grow(1.).min_w(0.).color(t.encre).caret(t.encre, t.surligneur.alpha(0.55))
                    .on_edit(|s: &mut Etat| s.rech.nom.get_or_insert_with(Default::default)).on_submit(|s: &mut Etat, tx| s.enregistre(tx))))
            .child(bouton("enregistrer", t!("Save"), t).on_press(|s: &mut Etat, tx: &mut Tx| s.enregistre(tx)))
            .child(lien("annuler-nom".into(), t!("Cancel"), t).on_press(|s: &mut Etat| s.rech.nom = None)));
    } else if !r.suggestions.is_empty() && r.saisie.focused {
        c = c.child(row().key("suggestions").role("group").label(t!("Words of the index")).w_full().px(8.).gap(6.).flex_wrap().children(r.suggestions.iter().map(|m| {
            let m2 = m.clone();
            row().key(format!("sugg-{m}")).role("button").label(t!("Suggestion {word}", word = m)).focusable(true).h(26.).px(8.).center().radius(5.).border(1., t.trait_)
                .hover(t.encre.alpha(0.06)).cursor(Cursor::Pointer).child(mot(m.clone(), theme::PETIT, t.encre))
                .on_press(move |s: &mut Etat, tx: &mut Tx| s.applique_suggestion(&m2, tx))
        })));
    }
    c
}

/// « Aussi cherché : glass transition » ; un clic l'éteint pour cette recherche, un autre la rallume.
fn autre_langue(s: &Etat, t: &Theme) -> Option<El> {
    let r = &s.rech;
    if !r.deux_langues || r.reponse.vide { return None }
    let (dit, aide) = if r.une_langue() { (t!("Also search in the other language").to_owned(), None) }
        else if r.reponse.traductions.is_empty() { return None }
        else { (t!("Also searched: {terms}", terms = r.reponse.traductions.join(", ")), Some(t!("Click to search only your words. The settings turn it off for good."))) };
    let e = row().key("autre-langue").role("button").label(dit.clone()).focusable(true).h(26.).px(9.).gap(7.).min_w(0.).max_w_frac(1.).items_center().radius(5.)
        .hover(t.encre.alpha(0.07)).cursor(Cursor::Pointer).child(mot(dit, theme::PETIT, t.doux).truncate().shrink().min_w(0.))
        .children(aide.map(|_| mot("×", theme::PETIT, t.doux.alpha(0.8)).shrink_by(0.)))
        .on_press(|s: &mut Etat, tx: &mut Tx| s.autre_langue(tx));
    Some(match aide { Some(a) => e.help(a), None => e })
}

/// Un choix parmi d'autres, avec son compte : un dossier, un sujet du carnet.
fn pastille(cle: String, nom: &str, n: Option<i64>, ici: bool, t: &Theme) -> El {
    let encre = if ici { t.papier } else if n == Some(0) { t.doux } else { t.encre };
    let dit = n.map_or_else(|| nom.to_owned(), |n| crate::aide::a_voix_haute(&format!("{nom}, {}", nombre(n))));
    row().key(cle).role("radio").label(dit).checked(ici).focusable(true).h(26.).max_w(220.).min_w(0.).px(9.).gap(6.).center().radius(5.).cursor(Cursor::Pointer)
        .fill(if ici { t.encre } else { t.encre.alpha(0.) }).hover(if ici { t.encre } else { t.encre.alpha(0.07) })
        .child(mot(nom, theme::PETIT, encre).truncate().shrink().min_w(0.))
        .children(n.map(|n| mot(nombre(n), theme::PETIT, if ici { t.papier.alpha(0.7) } else { t.doux }).shrink_by(0.)))
}

/// Au plus autant de dossiers sous le champ : les plus fournis, et ceux qu'on a choisis.
const RANGEE: usize = 8;

/// « Tout 340 · Livres 285 · Cours 40 » : chaque compte ignore le filtre de dossier, pour dire ce qu'on
/// trouverait à côté. Un seul dossier lu : rien à choisir.
fn dossiers(s: &Etat, t: &Theme) -> Option<El> {
    let v = &s.rech.reponse.dossiers;
    if v.len() < 2 { return None }
    let pose = |d: &str| s.rech.filtres.iter().any(|f| f.0 == Genre::Dossier && f.1 == d);
    let mut vus: Vec<&(String, Option<i64>)> = v.iter().collect();
    if v.len() > RANGEE {
        vus.sort_by_key(|d| (!pose(&d.0), std::cmp::Reverse(d.1)));
        vus.truncate(RANGEE);
        vus.sort_by_key(|d| v.iter().position(|x| x.0 == d.0));
    }
    let un = |cle: String, nom: &str, n: Option<i64>, ici: bool, d: Option<String>| pastille(cle, nom, n, ici, t)
        .on_press(move |s: &mut Etat, tx: &mut Tx| s.seul_dossier(d.clone(), tx));
    let tout = v.iter().map(|d| d.1).sum::<Option<i64>>();
    let reste = v.len() - vus.len();
    Some(row().key("dossiers").role("radiogroup").label(t!("Folder searched")).min_w(0.).max_w_frac(1.).gap(4.).flex_wrap().items_center()
        .child(un("d-tout".into(), t!("All"), tout, !s.rech.filtres.iter().any(|f| f.0 == Genre::Dossier), None))
        .children(vus.into_iter().map(|(d, n)| un(format!("d-{d}"), d, *n, pose(d), Some(d.clone()))))
        .children((reste > 0).then(|| lien("d-autres".into(), tn!(reste as i64, "{n} other…", "{n} others…"), t).on_press(|s: &mut Etat| s.bascule(Panneau::Filtres)))))
}

impl Etat {
    /// Le signe de l'invite : une erreur, rien trouvé, la suite qui se charge, ou le repos.
    pub fn signe(&self) -> Signe {
        let r = &self.rech.reponse;
        if r.erreur.is_some() { Signe::Erreur } else if self.rien_trouve() { Signe::Rien } else if r.en_route { Signe::Travail } else { Signe::Repos }
    }
}

// La liste

pub fn gauche(s: &Etat, t: &Theme, l: f32) -> El {
    let onglet = |cle: &str, nom: String, c: Colonne| {
        let ici = s.rech.colonne == c;
        col().key(cle).role("tab").label(crate::aide::a_voix_haute(&nom)).checked(ici).focusable(true).pb(6.).border_sides([0., 0., 2., 0.], if ici { t.encre } else { t.encre.alpha(0.) }).cursor(Cursor::Pointer)
            .child(mot(nom, if ici { theme::FORT } else { theme::CORPS }, if ici { t.encre } else { t.doux }))
            .on_press(move |s: &mut Etat| s.rech.colonne = c)
    };
    let r = &s.rech.reponse;
    let nom = if r.vide && r.erreur.is_none() && s.rech.illisibles { t!("Unreadable {count}", count = nombre(r.docs)) }
        else if r.vide && r.erreur.is_none() { t!("Documents {count}", count = nombre(r.docs)) }
        else if r.vide { t!("Documents").into() } else if r.erreur.is_some() { t!("Results").into() }
        // Dans un seul document, on compte ses pages.
        else if matches!(s.rech.portee, Portee::Document(..)) { t!("Pages {count}", count = nombre(r.pages)) } else { t!("Results {count}", count = nombre(r.groupes.len() as i64)) };
    let corps = if s.rech.colonne == Colonne::Carnet { carnet(s, t) } else { resultats(s, t) };
    col().key("gauche").w(l).h_full().fill(t.panneau).border_sides([0., 1., 0., 0.], t.trait_)
        .child(row().role("tablist").px(18.).pt(12.).gap(18.).child(onglet("o-res", nom, Colonne::Resultats)).child(onglet("o-car", t!("Notebook {count}", count = nombre(s.rech.passages.len() as i64)), Colonne::Carnet).shortcut_hint(touches::indice("Ctrl+B")).help(t!("The passages you kept (Ctrl B)"))))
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
            .child(mot(t!("Elsewhere, by name"), theme::PETIT, t.doux)).child(mot(if ouvert { "⌄".into() } else { n.to_string() }, theme::PETIT, t.doux))
            .on_press(|s: &mut Etat| s.rech.ailleurs_deplie ^= true));
    if ouvert {
        e = e.children(s.rech.ailleurs.iter().enumerate().map(|(i, a)| {
            let nom = if a.est_dossier { format!("{}/", a.nom) } else { a.nom.clone() };
            row().key(format!("ailleurs-{i}")).role("button").label(t!("Open {name}", name = nom)).focusable(true).w_full().px(10.).py(6.).gap(10.).items_center().radius(7.)
                .hover(t.choix.alpha(0.55)).cursor(Cursor::Pointer).on_press(move |s: &mut Etat| s.ouvre_ailleurs(i, false))
                .child(col().grow(1.).min_w(0.).child(mot(nom, theme::CORPS, t.encre).truncate_middle()).child(mot(a.dossier.clone(), theme::PETIT, t.doux).truncate_middle()))
                .children((!a.est_dossier).then(|| lien(format!("ailleurs-d{i}"), t!("Folder"), t).on_press(move |s: &mut Etat| s.ouvre_ailleurs(i, true))))
        }));
    }
    Some(e)
}

/// Une phrase sous l'en-tête de la liste.
fn note(cle: &str, texte: String, t: &Theme) -> El { mot(texte, theme::PETIT, t.doux).key(cle).wrap().w_full().px(10.).pb(6.) }

fn resultats(s: &Etat, t: &Theme) -> El {
    let (rech, r) = (&s.rech, &s.rech.reponse);
    // Sous le champ, `aide::diagnostic` dit déjà la faute de syntaxe, et la traduit.
    if let Some(e) = &r.erreur { return message(t, t!("The search failed."), if aide::diagnostic(&rech.saisie.text).is_some() { "" } else { e }, None) }
    let rien = r.groupes.is_empty() && r.noms.is_empty();
    if rien && s.reg.avancement.is_some() {
        return message(t, t!("Nothing yet."), t!("Fouine is reading your documents, the smallest first. The list fills up as it goes."), None)
    }
    if rien && r.vide && rech.illisibles { return col().w_full().grow(1.).child(parcours(s, t)).child(message(t, t!("No unreadable document."), t!("Fouine has read everything it found in your folders."), None)) }
    if rien && r.vide { return message(t, t!("No document."), t!("The chosen folders hold no document that Fouine can read."), None) }
    if rien && r.requete.is_some() { return vide(s, t) }
    let mut rangs = col().w_full();
    if r.vide { rangs = rangs.child(parcours(s, t)); }
    if !r.vide && !r.groupes.is_empty() {
        let tri = t!("Sort: {order}", order = rech.tri.court());
        // Une seule rangée : le tri, toujours vu ; le reste dans un menu, pour que la liste commence haut.
        rangs = rangs.child(row().key("commandes").w_full().px(10.).pb(6.).gap(14.).justify_between().items_center()
            .child(lien("trier".into(), tri, t).help(t!("The order of the documents found")).has_popup(rune::HasPopup::Menu).on_press(|s: &mut Etat| s.bascule(Panneau::Tri)))
            .child(lien("actions".into(), t!("Actions…"), t).help(t!("Export, copy the references, search within these results")).has_popup(rune::HasPopup::Menu)
                .on_press(|s: &mut Etat| s.bascule(Panneau::Actions))));
    }
    if !r.exclus.is_empty() {
        rangs = rangs.child(note("exclus", t!("Except {words}: a document that contains one is left out entirely.", words = r.exclus.iter().map(|e| t!("“{word}”", word = e)).collect::<Vec<_>>().join(", ")), t));
    }
    if r.environ { rangs = rangs.child(note("courant", t!("This word is very common. Add a second word to narrow the search.").into(), t)); }
    if r.flou { rangs = rangs.child(note("flou", t!("No exact match: here are the close spellings, in all the documents.").into(), t)); }
    if r.quorum { rangs = rangs.child(note("quorum", t!("Few pages hold all your words: here are also those that hold most of them.").into(), t)); }
    if s.trie_en_cours() { rangs = rangs.child(note("tri", t!("Loading all the results before sorting them…").into(), t)); }
    else if r.tri_partiel(rech.tri) { rangs = rangs.child(note("tri", t!("Sorted among the first {n} pages found; the others are not sorted.", n = nombre(r.bruts as i64)), t)); }
    else if rech.tri != Tri::Pertinence && r.plus() {
        rangs = rangs.child(note("tri", t!("Sorted by {order} over the first {loaded} results, out of {total} pages found.", order = rech.tri.court(), loaded = nombre(r.bruts as i64), total = nombre(r.pages)), t));
    }
    let th = *t;
    // Seules les lignes à l'écran se construisent : des centaines de documents trouvés coûtaient
    // des centaines de textes à mettre en forme, d'un coup, à chaque frappe.
    let n = r.groupes.len();
    rangs = rangs.child(col().key("groupes").role("list").label(t!("Documents found")).w_full().growth(GrowthSpec::default())
        .virtual_rows(s.rangs(), 96., |s: &Etat, i| cle_rang(s, i).into(), move |s: &Etat, i| match s.a_la_ligne(i) {
            Rang::Document(i) => s.rech.reponse.groupes.get(i).map_or_else(el, |g| groupe(s, g, i, arret(s, i), &th).position_in_set(i + 1, n)),
            Rang::Page(k) => page_depliee(s, k, &th),
            Rang::Suite => suite(s, &th),
        }));
    if r.plus() {
        let auto = r.auto;
        let suite = IntersectionSpec::new().root("liste").root_margin([0., 0., 300., 0.]);
        rangs = rangs.child(row().key("plus").w_full().py(8.).justify_center()
            .child(bouton("charger", &t!("Load more ({loaded} / {total})", loaded = nombre(r.bruts as i64), total = nombre(r.total())), t).label(t!("Load more ({loaded} / {total})", loaded = r.bruts, total = r.total())).on_press(|s: &mut Etat| s.charge_plus()))
            .on_intersection(suite, move |s: &mut Etat, e, _| if e.is_intersecting && auto { s.charge_plus() }));
        if !auto && rech.filtres.iter().any(|f| f.0.affichage()) {
            rangs = rangs.child(note("masque", t!("The display filter hides the last pages loaded: the rest loads when you ask.").into(), t));
        }
    }
    if !r.noms.is_empty() {
        rangs = rangs.child(col().w_full().pt(16.).px(10.).pb(4.).child(mot(aide::noms_trouves(r.noms.len(), rech.faite().trim()), theme::PETIT, t.doux).wrap().w_full()))
            .children(r.noms.iter().map(|(d, lieu)| {
                let id = d.id;
                let e = rang(format!("n{id}"), s.lect.doc.as_ref().is_some_and(|x| x.id == id), t).label(t!("Open {name}", name = d.file_name())).on_press(move |s: &mut Etat| s.choisit(id, None))
                    .on_secondary_press(move |s: &mut Etat, p: PointerPress, tx: &mut Tx| s.menu_ligne(id, None, p, tx));
                crate::menu::glisse(e, id)
                    .child(mot(d.file_name(), theme::CORPS, t.encre).wrap().w_full())
                    .child(mot(lieu.clone(), theme::PETIT, t.doux).truncate_middle())
            }));
    }
    defilant("liste", t, rangs)
}

/// Sans mots, la liste est celle de tous les documents : son ordre, et les illisibles à part.
fn parcours(s: &Etat, t: &Theme) -> El {
    let (ici, illisibles) = (s.rech.parcours, s.rech.illisibles);
    let mut e = row().key("parcours").role("group").label(t!("Order of the documents")).w_full().px(10.).pb(8.).gap(14.).flex_wrap().items_center()
        .children(Parcours::TOUS.into_iter().map(|p| {
            let fort = p == ici;
            row().key(format!("parcours-{p:?}")).role("radio").label(p.nom()).checked(fort).focusable(true).cursor(Cursor::Pointer)
                .child(mot(p.nom(), if fort { theme::PETIT_FORT } else { theme::PETIT }, if fort { t.encre } else { t.doux }))
                .on_press(move |s: &mut Etat, tx: &mut Tx| { s.parcourt(p, s.rech.illisibles); s.focus_recherche(tx) })
        }));
    let n = s.rech.reponse.illisibles;
    if illisibles {
        e = e.child(lien("tous-docs".into(), t!("All documents"), t).on_press(|s: &mut Etat, tx: &mut Tx| { s.parcourt(s.rech.parcours, false); s.focus_recherche(tx) }));
    } else if n > 0 {
        let nom = tn!(n, "{n} unreadable", "{n} unreadable");
        e = e.child(lien("illisibles".into(), nom.clone(), t).label(crate::aide::a_voix_haute(&nom)).help(t!("The documents Fouine could not read, and why")).on_press(|s: &mut Etat, tx: &mut Tx| { s.parcourt(s.rech.parcours, true); s.focus_recherche(tx) }));
    }
    e
}

/// Rien trouvé : ce qui a été cherché, les gestes qui changent encore quelque chose, un conseil.
fn vide(s: &Etat, t: &Theme) -> El {
    let gestes = aide::gestes(s.rech.fautes, s.rech.portee != Portee::Tout, !s.rech.filtres.is_empty()).into_iter().map(|g| {
        lien(format!("geste-{g:?}"), g.nom(), t).on_press(move |s: &mut Etat| match g { Geste::Fautes => s.fautes(FuzzyMode::On), Geste::Partout => s.sans_portee(), Geste::Filtres => s.sans_filtres() })
    });
    col().key("vide").w_full().grow(1.).px(18.).py(16.).gap(8.)
        .child(mot(t!("No result for “{query}”", query = s.rech.faite().trim()), theme::FORT, t.encre).wrap().w_full())
        .child(row().gap(12.).flex_wrap().children(gestes))
        .child(mot(texte(aide::CONSEIL), theme::CORPS, t.doux).key("conseil").wrap().w_full())
}

fn rang(cle: String, ici: bool, t: &Theme) -> El {
    let e = col().key(cle).role("button").focusable(true).w_full().px(10.).py(7.).gap(1.).radius(5.).cursor(Cursor::Pointer).border(1., if ici { t.encre } else { t.encre.alpha(0.) });
    if ici { e.fill(t.choix) } else { e.hover(t.choix.alpha(0.55)) }
}

/// La place du numéro d'un résultat, « [12] », en chasse fixe : elle suit le plus long de la liste.
fn marge_numero(n: usize) -> f32 { (n.max(1).ilog10() as f32 + 3.) * theme::PETIT_CODE.size * 0.525 + 7. }

/// La liste est un seul arrêt de Tab, comme une liste du Mac : le document choisi, sinon le
/// premier ; les flèches vont d'un document à l'autre. Sans cela, Tab traverse deux cents lignes.
fn arret(s: &Etat, i: usize) -> bool {
    let g = &s.rech.reponse.groupes;
    match s.choisi().and_then(|d| g.iter().position(|x| x.doc == d)) { Some(c) => c == i, None => i == 0 }
}

/// « main.tex » : le nom, son extension en gris. C'est elle qui dit ce qu'est le fichier.
fn nom_de_fichier(titre: &str, ext: &str, t: &Theme) -> El {
    // Un nom sans extension, ou qui n'est pas celui d'un fichier de ce type, se lit tel quel.
    let entier = if ext.is_empty() { titre.to_owned() } else { format!("{titre}.{ext}") };
    let gris = Span::new(titre.len(), entier.len()).color(t.doux).weight(400.);
    rich(entier, vec![gris]).font(theme::FORT).color(t.encre).max_lines(2).w_full()
}

fn groupe(s: &Etat, g: &Groupe, i: usize, arret: bool, t: &Theme) -> El {
    let (id, page, ici) = (g.doc, g.page, s.lect.doc.as_ref().is_some_and(|d| d.id == g.doc));
    let vide = s.rech.reponse.vide;
    let deplie = s.depliees().is_some_and(|(d, r)| d == i && !r.is_empty());
    let (compte, aide) = if vide { (if g.n_pages > 1 { tn!(g.n_pages, "{n} page", "{n} pages") } else { String::new() }, None) }
        else { let c = Comptes::decide(g.chargees, g.touchees, s.rech.reponse.plus()); (c.nom(), Some(c.aide())) };
    // La page d'abord, le chapitre ensuite : c'est lui que la troncature mange, pas le numéro.
    // Sans mots, il n'y a que le dossier : `g.lieu` est son chemin entier, dont la troncature mangerait la fin.
    let (chapitre, page_dite) = if vide { (None, "") } else { g.lieu.rsplit_once(", ").map_or((None, g.lieu.as_str()), |(c, p)| (Some(c), p)) };
    let mut lieu = if !vide && g.source == PageSource::Ocr { t!("{place} · scanned", place = page_dite) } else { page_dite.to_owned() };
    // Le dossier choisi, tant que la liste en mêle plusieurs, puis celui du fichier.
    let mele = s.rech.reponse.dossiers.len() > 1 && s.rech.filtres.iter().filter(|f| f.0 == Genre::Dossier).count() != 1;
    let ou = match (mele, g.ou.as_str()) { (true, "") => g.racine.clone(), (true, o) => format!("{} › {o}", g.racine), (false, o) => o.to_owned() };
    if !ou.is_empty() { lieu = if lieu.is_empty() { ou.clone() } else { format!("{lieu} · {ou}") }; }
    if let Some(c) = chapitre { lieu = format!("{lieu} · {c}"); }
    let mut lieu = mot(lieu, theme::PETIT, t.doux).truncate().shrink().min_w(0.);
    // Le chemin entier au survol, comme l'écrivait la liste du Mac.
    if let Some(p) = s.rech.reponse.infos.get(&id).and_then(|i| i.absolu.as_deref()) { lieu = lieu.help(fouine_crawl::policy::display(p)); }
    let mut ligne = row().w_full().gap(6.).justify_between().child(lieu);
    if g.distance > 0 {
        ligne = ligne.child(mot(format!("≈{}", g.distance), theme::PETIT, t.doux).help(tn!(g.distance, "Close spelling: {n} letter away from your search", "Close spelling: {n} letters away from your search")));
    }
    if !compte.is_empty() {
        let c = mot(compte, theme::PETIT, t.doux).shrink_by(0.);
        ligne = ligne.child(match aide { Some(a) => c.help(a), None => c });
    }
    let origine = (!vide).then(|| crate::resultats::origine(fouine_core::query::place::source_label(g.source)));
    // Le nom dit d'un coup la ligne entière ; Rune n'a pas de « valeur » où mettre l'extrait.
    let pourquoi = s.lect.doc.as_ref().filter(|_| ici).and_then(|d| d.pourquoi.clone()).filter(|p| p.0 == s.lect.page).map(|p| p.1);
    let nom = if g.ext.is_empty() { g.titre.clone() } else { format!("{}.{}", g.titre, g.ext) };
    let place = if ou.is_empty() { g.lieu.clone() } else { format!("{}, {ou}", g.lieu) };
    let mut dit = crate::aide::ligne_dite(&nom, &place, origine, g.distance);
    if !g.extrait.is_empty() { dit = format!("{dit}, {}", crate::aide::extrait_dit(&g.extrait)); }
    // Le lecteur d'écran entend pourquoi la page est là, avec son extrait.
    if let Some(p) = &pourquoi { dit = format!("{dit}. {p}"); }
    let menu = s.cible.as_ref().is_some_and(|c| c.doc == id);
    let e = rang(format!("g{id}"), ici, t);
    // Le document visé par le menu se voit, sans passer pour celui qu'on lit.
    let mut e = if menu && !ici { e.fill(t.encre.alpha(0.06)) } else { e }.label(if vide { crate::aide::a_voix_haute(&format!("{nom}, {}", g.lieu)) } else { dit })
        .on_press(move |s: &mut Etat, tx: &mut Tx| s.clique(id, page, tx)).focusable(arret)
        .on_double_press(move |s: &mut Etat, tx: &mut Tx| s.ouvre_fenetre(id, (!s.rech.reponse.vide).then_some(page), tx))
        .on_secondary_press(move |s: &mut Etat, p: PointerPress, tx: &mut Tx| s.menu_ligne(id, (!s.rech.reponse.vide).then_some(page), p, tx))
        .child(nom_de_fichier(&g.titre, &g.ext, t)).child(ligne);
    e = crate::menu::glisse(e, id);
    // Les résultats se numérotent comme des références ; la liste de tous les documents, non.
    if !vide {
        e = e.pl(10. + marge_numero(s.rech.reponse.groupes.len())).child(mot(format!("[{}]", i + 1), theme::PETIT_CODE, t.accent).absolute(9., 9.).inert());
    }
    if let Some(etat) = &g.etat { e = e.child(mot(etat.clone(), theme::PETIT, t.doux).key(format!("etat{id}")).max_lines(3).w_full()); }
    // Ses pages dépliées dessous portent chacune leur extrait.
    if !g.extrait.is_empty() && !deplie {
        e = e.child(mot(g.extrait.clone(), theme::EXTRAIT, t.encre).max_lines(2).w_full().pt(1.).text_highlights(encres(&g.marques, t, Some(t.sur))));
    }
    if let Some(p) = pourquoi {
        e = e.child(mot(p, theme::PETIT, t.doux).key("pourquoi").wrap().w_full().pt(2.));
    }
    if g.copies.is_empty() { return e }
    // La ligne de la liste porte la clé `g…` ; le document, lui, garde un nom à lui.
    let e = e.key(crate::recherche::cle_ligne(g));
    let n = g.copies.len();
    let mut c = col().w_full().px(10.).pb(8.).child(lien(format!("c{id}"), tn!(n, "{n} identical copy", "{n} identical copies"), t)
        .focusable(arret).self_start().on_press(move |s: &mut Etat| if !s.rech.copies.remove(&id) { s.rech.copies.insert(id); }));
    if s.rech.copies.contains(&id) { c = c.children(g.copies.iter().map(|p| mot(p.clone(), theme::PETIT_CODE, t.doux).wrap().w_full())); }
    col().w_full().child(e).child(c)
}

fn cle_rang(s: &Etat, i: usize) -> String {
    match s.a_la_ligne(i) {
        Rang::Document(i) => s.rech.reponse.groupes.get(i).map_or_else(|| format!("x{i}"), |g| format!("g{}", g.doc)),
        Rang::Page(k) => s.rech.deplie.as_ref().and_then(|d| Some(cle_page(d.doc, d.pages.get(k)?.page))).unwrap_or_else(|| format!("y{k}")),
        Rang::Suite => "suite".into(),
    }
}

/// Une page trouvée du document choisi : son numéro, et les mots autour de ce qu'on cherche.
fn page_depliee(s: &Etat, k: usize, t: &Theme) -> El {
    let Some((d, h)) = s.rech.deplie.as_ref().and_then(|d| Some((d, d.pages.get(k)?))) else { return el() };
    let (doc, page) = (d.doc, h.page);
    let ici = s.lect.doc.as_ref().is_some_and(|x| x.id == doc) && s.lect.page == page;
    let (chapitre, lieu) = h.lieu.rsplit_once(", ").map_or((None, h.lieu.as_str()), |(c, p)| (Some(c), p));
    // Le plus long numéro de la suite fait la colonne : les extraits s'alignent.
    let colonne = d.pages.iter().map(|h| h.lieu.rsplit_once(", ").map_or(h.lieu.as_str(), |x| x.1).chars().count()).max().unwrap_or(0);
    let (extrait, m) = serre(&h.extrait, &h.marques);
    // Dans un seul document, la place est à ses pages.
    let lignes = if matches!(s.rech.portee, Portee::Document(..)) { 2 } else { 1 };
    let numero = mot(lieu, if ici { theme::PETIT_FORT } else { theme::PETIT }, if ici { t.encre } else { t.doux }).w((colonne as f32 * 7.4).clamp(36., 84.)).shrink_by(0.);
    let texte = mot(extrait, theme::EXTRAIT, t.encre).max_lines(lignes).grow(1.).min_w(0.).text_highlights(encres(&m, t, Some(t.sur)));
    let mut e = row().key(cle_page(doc, page)).role("button").focusable(false).label(crate::aide::a_voix_haute(&format!("{}, {}", h.lieu, crate::aide::extrait_dit(&h.extrait)))).checked(ici)
        .w_full().pl(10. + marge_numero(s.rech.reponse.groupes.len())).pr(10.).py(2.).gap(6.).radius(5.).cursor(Cursor::Pointer)
        .on_press(move |s: &mut Etat, tx: &mut Tx| s.va_page(doc, page, tx))
        .on_double_press(move |s: &mut Etat, tx: &mut Tx| s.ouvre_fenetre(doc, Some(page), tx))
        .on_secondary_press(move |s: &mut Etat, p: PointerPress, tx: &mut Tx| s.menu_ligne(doc, Some(page), p, tx))
        .child(numero).child(texte);
    if let Some(c) = chapitre { e = e.help(c.to_owned()); }
    if ici { e.fill(t.choix) } else { e.hover(t.choix.alpha(0.55)) }
}

/// Sous les pages dépliées : les autres, et chercher dans ce document seulement.
fn suite(s: &Etat, t: &Theme) -> El {
    let Some(d) = &s.rech.deplie else { return el() };
    let (doc, n) = (d.doc, d.pages.len());
    // Déjà limité à ce document : l'étiquette du champ dit comment en sortir.
    if matches!(s.rech.portee, Portee::Document(..)) { return el().h(4.) }
    let titre = s.rech.reponse.groupes.iter().find(|g| g.doc == doc).map(|g| g.titre.clone()).unwrap_or_default();
    let toutes = (n > DEPLIEES).then(|| {
        let (nom, tout) = if d.tout { (t!("Fewer pages").to_owned(), false) } else { (tn!(n as i64, "All {n} page", "All {n} pages"), true) };
        lien("toutes".into(), nom, t).on_press(move |s: &mut Etat| s.toutes_les_pages(tout))
    });
    row().w_full().pl(10. + marge_numero(s.rech.reponse.groupes.len())).pr(10.).pb(4.).gap(14.)
        .children(toutes).child(lien("dedans".into(), t!("Search inside"), t).help(t!("Search in this document")).shortcut_hint(touches::indice("Ctrl+Shift+F")).on_press(move |s: &mut Etat, tx: &mut Tx| s.dans_document(doc, titre.clone(), tx)))
}

impl Etat {
    fn menu_ligne(&mut self, doc: i64, page: Option<u32>, point: PointerPress, tx: &mut Tx) {
        let r = &self.rech.reponse;
        let Some(i) = r.infos.get(&doc) else { return };
        let ligne = r.groupes.iter().find(|g| g.doc == doc).map_or_else(|| format!("n{doc}"), crate::recherche::cle_ligne);
        let (titre, chemin) = (i.titre.to_string(), i.absolu.clone().filter(|p| p.exists()));
        self.menu(crate::menu::Cible { doc, page, titre, chemin, point, ligne }, tx);
    }
}

fn carnet(s: &Etat, t: &Theme) -> El {
    if s.rech.passages.is_empty() { return message(t, t!("The notebook is empty."), t!("Select a sentence in a page, then “Keep” (Ctrl D)."), None) }
    let sujets = s.rech.sujets();
    let vus = s.rech.passages_vus();
    let notes = vus.iter().map(|p| {
        let (id, doc, page) = (p.id, p.doc_id, p.page);
        let redige = s.rech.redige.as_ref().filter(|r| r.passage == id);
        let mut e = col().key(format!("note{id}")).w_full().px(10.).py(10.).gap(5.).border_sides([0., 0., 1., 0.], t.trait_)
            .child(row().w_full().gap(10.).child(el().w(3.).self_stretch().radius(1.5).fill(t.surligneur)).child(mot(if crate::tex::formules(&p.text).is_empty() { p.text.clone() } else { crate::tex::sans_tex(&p.text) }, theme::CITATION, t.encre).wrap().grow(1.).min_w(0.).selectable(true)))
            .child(row().w_full().gap(10.).justify_between().items_center()
                .child(row().key(format!("va{id}")).role("button").focusable(true).grow(1.).min_w(0.).radius(4.).hover(t.encre.alpha(0.08)).cursor(Cursor::Pointer)
                    .child(mot(p.reference.display_title(), theme::PETIT, t.doux).truncate().shrink().min_w(0.))
                    .child(mot(format!(", {}", cite::locator(page, p.page_label.as_deref(), None)), theme::PETIT, t.doux))
                    .on_press(move |s: &mut Etat| if let Some(d) = doc { s.quitte(true); s.ouvre(d, Some(page)); }))
                .child(lien(format!("ote{id}"), t!("Remove"), t).on_press(move |s: &mut Etat| s.moteur.carnet(Carnet::Retire(id)))));
        // La note se lit sous le passage ; un clic la reprend.
        if let Some(n) = p.note.as_ref().filter(|_| redige.is_none_or(|r| r.champ != Champ::Note)) {
            e = e.child(col().key(format!("lue{id}")).role("button").label(t!("Edit the note: {note}", note = n)).focusable(true).w_full().py(2.).radius(4.).hover(t.encre.alpha(0.06)).cursor(Cursor::Pointer)
                .child(mot(n.clone(), theme::CORPS, t.encre).wrap().w_full()).on_press(move |s: &mut Etat, tx: &mut Tx| s.redige(id, Champ::Note, tx)));
        }
        if let Some(r) = redige { return e.child(redaction(r, &sujets, t)) }
        let sujet = p.topic.clone().map_or_else(|| t!("Add a topic").to_owned(), |x| t!("Topic: {topic}", topic = x));
        e.child(row().w_full().gap(14.).flex_wrap()
            .children(p.note.is_none().then(|| lien(format!("annote{id}"), t!("Add a note"), t).on_press(move |s: &mut Etat, tx: &mut Tx| s.redige(id, Champ::Note, tx))))
            .child(row().key(format!("sujet{id}")).role("button").label(sujet.clone()).focusable(true).min_h(24.).min_w(0.).max_w_frac(1.).items_center().radius(4.).hover(t.encre.alpha(0.08)).cursor(Cursor::Pointer)
                .child(mot(sujet, theme::PETIT, t.doux).truncate().shrink().min_w(0.)).on_press(move |s: &mut Etat, tx: &mut Tx| s.redige(id, Champ::Sujet, tx))))
    });
    let mut tout = col().w_full();
    // Sans aucun sujet, rien à trier.
    if !sujets.is_empty() {
        let un = |cle: String, nom: &str, n: i64, x: Sujet| { let ici = s.rech.sujet == x; pastille(cle, nom, Some(n), ici, t)
            .on_press(move |s: &mut Etat, tx: &mut Tx| { s.rech.sujet = if ici { Sujet::Tous } else { x.clone() }; tx.scroll_to_instant("carnet", 0., 0.); }) };
        let total = s.rech.passages.len() as i64;
        let sans = total - sujets.iter().map(|x| x.1).sum::<i64>();
        tout = tout.child(row().key("sujets").role("radiogroup").label(t!("Topic shown")).w_full().px(6.).pb(4.).gap(2.).flex_wrap().items_center()
            .child(un("s-tous".into(), t!("All"), total, Sujet::Tous))
            .children(sujets.iter().map(|(x, n)| un(format!("s-{x}"), x, *n, Sujet::Un(x.clone()))))
            .children((sans > 0).then(|| un("s-sans".into(), t!("No topic"), sans, Sujet::Sans))));
    }
    tout = tout.child(row().w_full().px(10.).py(6.).gap(8.).flex_wrap()
        .child(bouton("md", t!("Copy as Markdown"), t).help(t!("The passages shown, with their notes and topics")).on_press(|s: &mut Etat, tx: &mut Tx| { let m = cite::markdown(&s.rech.passages_vus()); s.copie(m, t!("Passages copied."), tx); }))
        .child(bouton("bib", t!("Copy the bibliography"), t).on_press(|s: &mut Etat, tx: &mut Tx| {
            let r: Vec<_> = s.rech.passages_vus().into_iter().map(|p| p.reference).collect();
            s.copie(cite::bibtex(&r), t!("Bibliography copied."), tx);
        })));
    defilant("carnet", t, tout.children(notes))
}

/// La note ou le sujet qu'on écrit, à sa place sous le passage. Pour un sujet, ceux qui existent sont à un clic.
fn redaction(r: &Redaction, sujets: &[(String, i64)], t: &Theme) -> El {
    let nom = match r.champ { Champ::Note => t!("Note"), Champ::Sujet => t!("Topic") };
    let champ = text_input(&r.texte, theme::CORPS).key("redige").label(nom).w_full().min_w(0.).color(t.encre).caret(t.encre, t.surligneur.alpha(0.55))
        .placeholder(match r.champ { Champ::Note => t!("What you think of it"), Champ::Sujet => t!("A topic, in a word or two") }, t.doux)
        .on_edit_opt(|s: &mut Etat| s.rech.redige.as_mut().map(|r| &mut r.texte)).on_submit(|s: &mut Etat, _| s.redige_fini());
    let champ = if r.champ == Champ::Sujet { champ.single_line() } else { champ.min_h(44.) };
    let mut e = col().w_full().gap(6.).child(col().w_full().px(9.).py(6.).radius(6.).fill(t.papier).border(1., t.trait_).child(champ));
    if r.champ == Champ::Sujet {
        let ecrit = fouine_core::text::fold(r.texte.text.trim());
        // Ce qu'on tape trie les sujets, sauf quand c'est déjà l'un d'eux : on vient en changer.
        let entier = sujets.iter().any(|x| fouine_core::text::fold(&x.0) == ecrit);
        e = e.child(row().w_full().gap(2.).flex_wrap().children(sujets.iter().filter(|x| entier || fouine_core::text::fold(&x.0).contains(&ecrit)).map(|(x, _)| {
            let x2 = x.clone();
            pastille(format!("prend-{x}"), x, None, *x == *r.texte.text, t).role("button").on_press(move |s: &mut Etat| {
                if let Some(r) = &mut s.rech.redige { r.texte = rune::TextEdit::new(&x2); }
                s.redige_fini();
            })
        })));
    }
    e.child(row().key("redige-boutons").gap(12.).items_center().child(bouton("redige-ok", t!("Save"), t).on_press(|s: &mut Etat| s.redige_fini()))
        .child(lien("redige-non".into(), t!("Cancel"), t).on_press(|s: &mut Etat| s.rech.redige = None)))
}

// Ce qui s'ouvre depuis le champ

fn choix(cle: String, nom: String, n: Option<i64>, ici: bool, t: &Theme) -> El {
    row().key(cle).role("checkbox").label(nom.clone()).focusable(true).w_full().min_w(120.).px(8.).py(4.).gap(22.).justify_between().radius(5.)
        .fill(if ici { t.bureau } else { t.bureau.alpha(0.) }).hover(t.encre.alpha(0.06)).cursor(Cursor::Pointer)
        .child(mot(nom, if ici { theme::FORT } else { theme::CORPS }, t.encre).truncate().shrink().min_w(0.)).children(n.map(|n| mot(nombre(n), theme::CORPS, t.doux)))
}

/// Les filtres en un clic, puis les valeurs de chaque filtre avec leur nombre de pages, puis la
/// tolérance aux fautes. Un filtre posé ne cache pas les autres valeurs de son genre.
pub fn filtres(s: &Etat, t: &Theme, boite: El, haut: f32) -> El {
    let r = &s.rech;
    let a = |g: Genre, v: &str| r.filtres.iter().any(|f| f.0 == g && f.1 == v);
    let rapide = |cle: &str, nom: &str, f: (Genre, String)| {
        // « PDF seulement » ne l'est plus quand un autre type est coché aussi.
        let ici = a(f.0, &f.1) && (f.0 != Genre::Type || r.filtres.iter().filter(|x| x.0 == Genre::Type).count() == 1);
        row().key(format!("vite-{cle}")).role("checkbox").label(nom).checked(ici).focusable(true).h(28.).px(9.).center().radius(5.).cursor(Cursor::Pointer)
            .fill(if ici { t.encre } else { t.papier }).border(1., if ici { t.encre } else { t.trait_ })
            .child(mot(nom, theme::PETIT, if ici { t.papier } else { t.encre })).on_press(move |s: &mut Etat, tx: &mut Tx| s.filtre(f.clone(), tx))
    };
    let vite = row().key("rapides").w_full().gap(6.).flex_wrap()
        .child(rapide("annee", t!("Modified this year"), (Genre::Depuis, DEPUIS[0].into())))
        .child(rapide("cinq", t!("Modified in the last 5 years"), (Genre::Depuis, DEPUIS[1].into())))
        .child(rapide("pdf", t!("PDF only"), (Genre::Type, "pdf".into())))
        .child(rapide("scans", t!("Scans only"), (Genre::Origine, SCANS.into())));
    let mut colonnes = row().w_full().gap(16.).flex_wrap();
    for (g, valeurs, total) in &r.reponse.facettes {
        let g = *g;
        // Une seule langue ne trie rien.
        if valeurs.is_empty() || g == Genre::Langue && valeurs.len() < 2 { continue }
        let mut titre = mot(g.nom(), theme::PETIT, t.doux).px(8.).pb(4.);
        if let Some(a) = g.aide() { titre = titre.help(a); }
        colonnes = colonnes.child(col().max_w(260.).child(titre).children(valeurs.iter().map(|(v, n)| {
            let f = (g, v.clone());
            choix(format!("f-{}-{v}", g.cle()), g.valeur(v), (*n > 0).then_some(*n), a(g, v), t).checked(a(g, v)).on_press(move |s: &mut Etat, tx: &mut Tx| s.filtre(f.clone(), tx))
        })).children((*total > VALEURS).then(|| mot(t!("The first {count}", count = VALEURS), theme::PETIT, t.doux).px(8.).pt(4.))));
    }
    let mode = |m: FuzzyMode, nom: &str| {
        let ici = r.fautes == m;
        row().key(format!("fautes-{m:?}")).role("radio").label(nom).checked(ici).focusable(true).h(28.).px(9.).center().radius(5.).cursor(Cursor::Pointer)
            .fill(if ici { t.encre } else { t.papier }).border(1., if ici { t.encre } else { t.trait_ })
            .child(mot(nom, theme::PETIT, if ici { t.papier } else { t.encre })).on_press(move |s: &mut Etat| s.fautes(m))
    };
    let options = row().key("fautes").w_full().gap(6.).items_center().flex_wrap()
        .child(mot(t!("Typos"), theme::PETIT, t.doux).pr(6.).help(t!("Auto: typos are tolerated only when a word gives no result.")))
        .child(mode(FuzzyMode::Off, t!("never"))).child(mode(FuzzyMode::Auto, t!("auto"))).child(mode(FuzzyMode::On, t!("always")));
    let effacer = (!r.filtres.is_empty()).then(|| lien("tout-effacer".into(), t!("Clear all"), t).on_press(|s: &mut Etat| s.sans_filtres()));
    boite.w(690.).max_w_frac(0.95).gap(14.).anchored_fit("filtrer", Side::Bottom, Align::End, 12.)
        .child(vite).child(crate::vue::barre(col().key("valeurs").scroll(rune::ScrollSpec { stick_bottom: false }).w_full().max_h((haut - 250.).max(120.)).child(colonnes), t).w_full())
        .child(row().w_full().justify_between().items_center().gap(10.).flex_wrap().child(options).children(effacer))
}

/// Les recherches enregistrées et les dernières faites, chacune à un clic.
pub fn recherches(s: &Etat, t: &Theme, boite: El) -> El {
    let m = &s.rech.memoire;
    let titre = |nom: &str| mot(nom, theme::PETIT, t.doux).px(8.).pb(2.);
    let enr = m.enregistrees.iter().enumerate().map(|(i, e)| {
        let q = e.requete.clone();
        let (q2, q3, n, nom) = (q.clone(), q.clone(), m.enregistrees.len(), e.nom.clone());
        row().key(format!("enr-{i}")).w_full().gap(6.).items_center()
            .child(choix(format!("lance-enr-{i}"), e.nom.clone(), None, false, t).role("button").help(t!("This search runs: {query}", query = q)).grow(1.).min_w(0.)
                .on_press(move |s: &mut Etat, tx: &mut Tx| s.lance(&q, tx)))
            .children((i > 0).then(|| lien(format!("monte-{i}"), "↑", t).label(t!("Move up")).on_press(move |s: &mut Etat| s.deplace(i, i - 1))))
            .children((i + 1 < n).then(|| lien(format!("descend-{i}"), "↓", t).label(t!("Move down")).on_press(move |s: &mut Etat| s.deplace(i, i + 2))))
            .child(lien(format!("renomme-{i}"), t!("Rename"), t).on_press(move |s: &mut Etat, tx: &mut Tx| { s.panneau = None; s.renomme(q3.clone(), &nom); tx.focus("nom", false); }))
            .child(lien(format!("oublie-{i}"), "×", t).label(t!("Remove {name}", name = e.nom)).on_press(move |s: &mut Etat| s.oublie(&q2)))
    });
    let hist = m.historique.iter().enumerate().map(|(i, h)| {
        let h2 = h.clone();
        choix(format!("hist-{i}"), h.clone(), None, false, t).role("button").label(t!("{query}, recent search", query = h)).on_press(move |s: &mut Etat, tx: &mut Tx| s.lance(&h2, tx))
    });
    let peut = !s.rech.faite().trim().is_empty();
    let mut c = boite.w(380.).max_w_frac(0.95).gap(10.).anchored_fit("recherches", Side::Bottom, Align::End, 12.)
        .child(row().w_full().child(bouton("enregistrer-recherche", t!("Save this search…"), t).on_press(move |s: &mut Etat, tx: &mut Tx| if peut { s.panneau = None; s.nomme(); tx.focus("nom", false); })));
    if !m.enregistrees.is_empty() {
        c = c.child(col().w_full().child(titre(t!("Saved searches"))).children(enr)
            .child(mot(t!("Only what you typed is kept, not the filters you ticked."), theme::PETIT, t.doux).wrap().w_full().px(8.).pt(4.)));
    }
    let defile = col().key("historique").scroll(rune::ScrollSpec { stick_bottom: false }).w_full().max_h(320.)
        .child(col().w_full().child(titre(t!("Recent searches"))).children(hist));
    if m.historique.is_empty() { return c.child(mot(t!("No recent search"), theme::PETIT, t.doux).px(8.)) }
    c.child(crate::vue::barre(defile, t).w_full()).child(lien("effacer-historique".into(), t!("Clear the history"), t).self_start().on_press(|s: &mut Etat| s.efface_historique()))
}

/// Ce qu'on fait des résultats : exporter, copier les références, chercher dedans.
pub fn actions(s: &Etat, t: &Theme, boite: El) -> El {
    boite.w(300.).gap(2.).anchored_fit("actions", Side::Bottom, Align::End, 6.).role("menu")
        .child(entree("exporter", t!("Export…"), Some("Ctrl E"), t).shortcut_hint(touches::indice("Ctrl+E")).help(t!("Saves the loaded results as CSV, JSON or Markdown (Ctrl E)"))
            .on_press(|s: &mut Etat, tx: &mut Tx| { s.panneau = None; s.exporte(tx) }))
        .child(entree("references", t!("Copy the references"), None, t).help(t!("One reference and its link for each loaded page"))
            .on_press(|s: &mut Etat, tx: &mut Tx| { s.panneau = None; let r = s.references(); s.copie(r, t!("References copied."), tx); }))
        .children((!matches!(s.rech.portee, Portee::Resultats(_))).then(|| entree("dans-resultats", t!("Search within these results"), None, t)
            .help(t!("Limits the next searches to the documents in the list")).on_press(|s: &mut Etat, tx: &mut Tx| { s.panneau = None; s.dans_resultats(tx) })))
}

/// L'ordre de la liste.
pub fn tri(s: &Etat, t: &Theme, boite: El) -> El {
    boite.w(330.).gap(2.).anchored_fit("trier", Side::Bottom, Align::Start, 6.).role("radiogroup").children(Tri::TOUS.into_iter().map(|o| {
        choix(format!("tri-{}", o.cle()), o.nom().into(), None, s.rech.tri == o, t).role("radio").checked(s.rech.tri == o).on_press(move |s: &mut Etat, tx: &mut Tx| {
            // Un autre ordre se lit depuis son début.
            s.panneau = None; s.trie(o); tx.scroll_to_instant("liste", 0., 0.);
        })
    }))
}
