//! La vraie fenêtre, montée sans écran à sa plus petite taille (`min_size`, 640 × 420) avec les
//! phrases les plus longues qu'elle puisse dire : rien ne la fait déborder, le champ de recherche
//! reste à portée (le Swift : ColumnOverflow). Le témoin prouve que le harnais voit un débordement.
use crate::dossiers::{Dossier, Dossiers};
use crate::etat::Etat;
use crate::moteur::{Contenu, Doc, Mise, Moteur, Nouvelle};
use crate::dessin::File;
use crate::resultats::{InfoDoc, Touche, Tranche};
use fouine_core::{Chapter, PageSource};
use rune::{Cx, El, Env, Runtime, TextEdit, col, row, text};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

const PETITE: (f32, f32) = (640., 420.);
const LONG: &str = "Relevés phytosociologiques des berges de l’étang de la Tour, quadrats permanents 2019–2024, protocole complet";

/// Un état sans index (le moteur n'en trouve pas, ses réponses se perdent) : la fenêtre ne montre que
/// ce que l'essai lui donne.
fn etat(dir: &Path) -> Etat {
    let base = dir.join("fouine.db");
    let mut s = Etat::new(Moteur::demarre(base.clone(), |_| {}), File::default(), Dossiers::demarre(base, |_| {}), "");
    s.reg.dossiers = Some(vec![Dossier { id: 1, nom: LONG.into(), chemin: format!("~/{LONG}"), reel: format!("/home/x/{LONG}"), docs: 4,
                                         attente: 0, refuses: 0, scans: 52_770, souci: None, regles: vec![] }]);
    s
}

fn monte<S: 'static>(s: S, vue: fn(&S, &mut Cx<S>) -> El, taille: (f32, f32)) -> Runtime<S> {
    let mut rt = Runtime::new(s, vue, taille, Env::new(false, 1.));
    for p in crate::theme::POLICES { rt.add_static_font(p); }
    rt.set_font_families(crate::theme::FAMILLES.0, crate::theme::FAMILLES.1);
    for i in 0..4 { rt.frame(f64::from(i) / 60.); }
    rt
}

/// Quatre documents aux noms et aux extraits sans fin, et tous les avis de la liste à la fois.
fn tranche(generation: u64) -> Tranche {
    let mut infos = HashMap::new();
    let touches = (1..=4).map(|id| {
        infos.insert(id, InfoDoc { rel: format!("{LONG}/{LONG} {id}.pdf"), titre: format!("{LONG} {id}"), ext: "pdf".into(), racine: LONG.into(), n_pages: 1_412, ..Default::default() });
        Touche { doc: id, page: 3, score: 1., extrait: format!("{LONG} {LONG}"), marques: vec![(0..7, 0)], distance: 1, source: PageSource::Ocr, lieu: format!("{LONG}, p. 3"), temps: None }
    }).collect();
    Tranche { generation, touches, infos, bruts: 4, pages: 1_203_456, docs: 4, environ: true, flou: true, quorum: true, ms: 12.,
              requete: Some(Arc::new(fouine_core::query("relevés").unwrap())), ..Default::default() }
}

/// Un texte de douze pages sans fichier (le disque est débranché), au titre et au plan sans fin.
fn document() -> Doc {
    Doc { id: 1, cle: "V:a.md".into(), sans_page: false, titre: LONG.into(), ext: "md".into(), chemin: None, n: 12, touches: vec![3, 7], formes: Default::default(), etiquettes: HashMap::new(),
          chapitres: (1..=3).map(|i| Chapter { title: format!("{i}. {LONG}"), level: 1, page: i * 3 }).collect(),
          reference: Default::default(), tableaux: vec![], toile: None, duree: false, premiere: 1, pourquoi: Some((3, LONG.into())), illisible: None, dossier: LONG.into(), date: Some(1.6e9),
          anki: None, densite: HashMap::new(),
          // Une suite sans espace (une clé, un encodage) se coupe à la largeur de la page (le Swift : TextSoftBreaks).
          contenu: Contenu::Texte { pages: (1..=12).map(|p| (p, Arc::from(format!("{LONG}\n\n{}\n\n{LONG}", "x7Qz".repeat(400))))).collect(), mise: Mise::Paragraphes } }
}

fn fenetre(dir: &Path, taille: (f32, f32)) -> Runtime<Etat> {
    let mut rt = monte(etat(dir), crate::vue::vue, taille);
    rt.update(|s, tx| {
        // Une phrase au guillemet ouvert : l'avis du champ s'ajoute sous lui.
        s.rech.saisie = TextEdit::new(format!("\"{LONG} {LONG}"));
        s.rech.filtres = (0..4).map(|i| (crate::resultats::Genre::Dossier, format!("{LONG} {i}"))).collect();
        let g = s.rech.generation;
        s.recoit(Nouvelle::Tranche(tranche(g)), tx);
        s.recoit(Nouvelle::Doc(Box::new(document()), 3), tx);
    });
    for i in 4..10 { rt.frame(f64::from(i) / 60.); }
    rt
}

/// Ce qui dépasse : un élément qui sort de la fenêtre hors d'un défilement horizontal, ou un texte
/// ni replié ni tronqué plus large que sa boîte.
fn debordements<S>(rt: &Runtime<S>, (l, _): (f32, f32)) -> Vec<String> {
    let e = rt.elements();
    let defile = |mut i: Option<usize>| { while let Some(k) = i { if e[k].scroll_axes[0] { return true } i = e[k].parent; } false };
    e.iter().filter(|x| !x.exiting && x.opacity > 0.).filter(|x| {
        // `rect` : x, y, largeur, hauteur.
        let dehors = (x.rect[0] + x.rect[2] > l + 0.5 || x.rect[0] < -0.5) && !defile(x.parent);
        let large = x.rect[2] - x.inset[0] - x.inset[2];
        // Un champ d'une ligne défile sous le curseur : son texte peut être plus large que lui.
        let champ = matches!(x.role, "textbox" | "searchbox");
        let coupe = !champ && x.text_size.is_some_and(|t| !x.wrap && !x.truncate && t[0] > large + 0.5);
        dehors || coupe
    }).map(|x| format!("{} {:?} {:?}", x.path, x.text.as_deref().unwrap_or(""), x.rect)).collect()
}

fn rect<S>(rt: &Runtime<S>, cle: &str) -> [f32; 4] {
    rt.elements().into_iter().find(|x| x.key.as_deref() == Some(cle)).unwrap_or_else(|| panic!("pas de « {cle} »")).rect
}

/// Le premier lancement, et chaque onglet des réglages, à la plus petite fenêtre.
#[test]
fn l_accueil_et_les_reglages_tiennent_aussi() {
    use crate::reglages::Onglet;
    let d = tempfile::tempdir().unwrap();
    let mut rt = monte(etat(d.path()), crate::vue::vue, PETITE);
    rt.update(|s, _| {
        s.reg.dossiers = Some(vec![]);
        s.reg.proposes = (0..6).map(|i| (std::path::PathBuf::from(format!("/home/x/{LONG} {i}")), i == 0)).collect();
    });
    for i in 0..4 { rt.frame(1. + f64::from(i) / 60.); }
    assert!(debordements(&rt, PETITE).is_empty(), "accueil : {:#?}", debordements(&rt, PETITE));
    for o in [Onglet::General, Onglet::Index, Onglet::Dossiers, Onglet::Contenus, Onglet::Assistant, Onglet::Apropos] {
        let mut rt = fenetre(d.path(), PETITE);
        rt.update(move |s, _| { s.bascule(crate::etat::Panneau::Reglages); s.reg.onglet = o; });
        for i in 0..4 { rt.frame(1. + f64::from(i) / 60.); }
        let v = debordements(&rt, PETITE);
        assert!(v.is_empty(), "onglet {o:?}: {v:#?}");
        let p = rect(&rt, "panneau");
        assert!(p[1] >= 0. && p[1] + p[3] <= PETITE.1 + 0.5, "le panneau sort de la fenêtre : {p:?}");
    }
}

#[test]
fn le_harnais_voit_un_texte_qui_deborde() {
    // Deux fois le titre : la police est étroite, une seule tient dans la plus petite fenêtre.
    fn fige(_: &(), _: &mut Cx<()>) -> El { col().w_full().child(row().w(200.).child(text(format!("{LONG} {LONG}")).key("fige"))) }
    fn replie(_: &(), _: &mut Cx<()>) -> El { col().w_full().child(row().w(200.).child(text(LONG).key("fige").wrap().w_full())) }
    assert!(!debordements(&monte((), fige, PETITE), PETITE).is_empty(), "le harnais ne voit plus le débordement");
    assert!(debordements(&monte((), replie, PETITE), PETITE).is_empty());
}

#[test]
fn rien_ne_deborde_de_la_plus_petite_fenetre() {
    let d = tempfile::tempdir().unwrap();
    for taille in [PETITE, (944., 1025.)] {
        let rt = fenetre(d.path(), taille);
        let v = debordements(&rt, taille);
        assert!(v.is_empty(), "{taille:?} : {v:#?}");
        // Le champ en entier dans la fenêtre, la liste et la page gardent leur place, la barre du
        // bas reste au bas.
        let q = rect(&rt, "q");
        assert!(q[0] >= 0. && q[1] >= 0. && q[0] + q[2] <= taille.0 + 0.5 && q[1] + q[3] <= taille.1, "{q:?}");
        let corps = rect(&rt, "corps");
        let haut: Vec<String> = rt.elements().iter().filter(|x| x.path.starts_with("#0/haut") && x.path.matches('/').count() <= 3).map(|x| format!("{} {:?}", x.path, x.rect)).collect();
        assert!(corps[3] >= 150., "{taille:?} : la liste et la page n'ont plus que {} pt\n{haut:#?}", corps[3]);
        let bas = rect(&rt, "bas");
        assert!(bas[1] + bas[3] <= taille.1 + 0.5, "{bas:?}");
        // Le fichier absent (disque débranché) se dit au-dessus du texte gardé.
        for cle in ["quorum", "flou", "titre", "ouvrir", "absent"] { rect(&rt, cle); }
    }
}

/// Un compte par mot cherché, dans la couleur du mot, et rien dans l'en-tête ne se recouvre : étroit, il
/// perd d'abord les noms, puis les comptes, puis les flèches. Un clic va au prochain de CE mot.
#[test]
fn l_en_tete_compte_chaque_mot_sans_se_recouvrir() {
    use crate::surligne::{Formes, Termes};
    let d = tempfile::tempdir().unwrap();
    let mots = ["quadrats", "protocole", "étang", "berges", "relevés"];
    // Ce qu'on voit : les mots comptés un par un, le total, les flèches.
    for (taille, combien, vus) in [((1500., 950.), 5, (true, true, true)), ((1500., 950.), 2, (true, false, true)), ((944., 1025.), 5, (true, true, true)),
                                   ((944., 1025.), 1, (false, true, true)), ((760., 600.), 5, (false, false, true)), (PETITE, 5, (false, false, false))] {
        let mut rt = fenetre(d.path(), taille);
        rt.update(|s, _| s.lect.doc.as_mut().unwrap().formes = Formes::new(&mots[..combien], Termes::new(&mots[..combien].join(" "), None)));
        for i in 0..4 { rt.frame(1. + f64::from(i) / 60.); }
        let e = rt.elements();
        let a = |cle: &str| e.iter().any(|x| x.key.as_deref() == Some(cle));
        let tete = e.iter().position(|x| x.key.as_deref() == Some("tete")).unwrap();
        let mut v: Vec<[f32; 4]> = e.iter().filter(|x| x.parent == Some(tete)).map(|x| x.rect).collect();
        // Le titre et le lieu partagent la première case.
        let premier = e.iter().position(|x| x.parent == Some(tete)).unwrap();
        v.remove(0);
        v.extend(e.iter().filter(|x| x.parent == Some(premier)).map(|x| x.rect));
        v.sort_by(|a, b| a[0].total_cmp(&b[0]));
        assert!(v.windows(2).all(|w| w[0][0] + w[0][2] <= w[1][0] + 0.5) && v.last().unwrap()[0] + v.last().unwrap()[2] <= taille.0, "{taille:?} {combien} : {v:?}");
        assert_eq!((a("mot0"), a("mots"), a("avant")), vus, "{taille:?} {combien}");
        // Trois mots au plus, puis le total.
        assert!(!a("mot3"));
        if !vus.0 { continue }
        rt.update(|s, tx| {
            let (termes, _) = s.occurrences_page(s.lect.page);
            s.occurrence_de(1, tx);
            let k = s.lect.occurrence.unwrap().1;
            assert_eq!((termes[k], termes[..k].contains(&1)), (1, false));
            s.occurrence_de(1, tx);
            assert_eq!(s.lect.occurrence.unwrap().1, k + 1 + termes[k + 1..].iter().position(|t| *t == 1).unwrap());
        });
    }
}

/// Le champ vidé, la page reste ouverte mais ne surligne plus les mots d'une recherche passée, et
/// sa carte ne marque plus rien.
#[test]
fn le_champ_vide_la_page_ne_surligne_plus_rien() {
    let d = tempfile::tempdir().unwrap();
    let mut rt = fenetre(d.path(), (944., 1025.));
    rt.update(|s, tx| {
        let doc = s.lect.doc.as_mut().unwrap();
        doc.formes = crate::surligne::Formes::new(["quadrats"], Default::default());
        doc.densite = HashMap::from([(3, vec![(0, 2)])]);
        assert!(!doc.formes.dans(LONG).is_empty());
        let g = s.rech.generation;
        s.recoit(Nouvelle::Tranche(Tranche { generation: g, vide: true, docs: 4, ..Default::default() }), tx);
        let doc = s.lect.doc.as_ref().expect("la page reste ouverte");
        assert!(doc.formes.dans(LONG).is_empty() && doc.touches.is_empty() && doc.densite.is_empty());
        assert!(s.lect.feuilles.values().all(|f| f.marques.is_empty()));
    });
}

/// Le Swift : HitReference. Le lien d'une page, relu par ce qui les ouvre, dit cette page ; d'un
/// enregistrement, il dit aussi le moment du mot trouvé.
#[test]
fn le_lien_de_la_page_mene_a_la_page() {
    use fouine_core::deeplink::{DeepLink, Target};
    let d = tempfile::tempdir().unwrap();
    let mut rt = fenetre(d.path(), (944., 1025.));
    rt.update(|s, _| {
        s.lect.page = 7;
        s.lect.doc.as_mut().unwrap().chemin = Some("/tmp/Cours (2)/a b.md".into());
        let l = s.lien_lu().unwrap();
        assert!(!l.contains(['(', ')', ' ']), "{l}");
        let lu = |l: &str| match DeepLink::parse(l) { Some(DeepLink::Open { target: Target::Path(p), page, time, .. }) => (p, page, time), x => panic!("{x:?}") };
        assert_eq!(lu(&l), ("/tmp/Cours (2)/a b.md".into(), Some(7), None));
        assert_eq!(s.reference_lue().unwrap(), format!("a.md, {}\n{l}", s.lect.doc.as_ref().unwrap().lieu(7)));
        let doc = s.lect.doc.as_mut().unwrap();
        doc.duree = true;
        doc.formes = crate::surligne::Formes::new(["fluage"], Default::default());
        doc.contenu = Contenu::Texte { pages: vec![(7, "[01:10:00] Bonjour. [01:10:41] Le fluage.".into())], mise: Mise::Transcription };
        assert_eq!(lu(&s.lien_lu().unwrap()).2, Some(4241));
        assert!(s.reference_lue().unwrap().contains(&crate::transcription::moment(4241)));
        // Choisi dans la liste, il s'ouvre à la seconde que la ligne annonce, pas au premier mot de la page.
        (s.rech.reponse.groupes[0].page, s.rech.reponse.groupes[0].temps) = (7, Some(4200));
        s.ouvre(1, Some(7));
        assert_eq!(s.moment_lu(), Some(4200));
        s.ouvre(1, None);
        assert_eq!(s.moment_lu(), Some(4241));
    });
}

/// Un document à côté : une fenêtre par document, avec les mots cherchés et la mémoire des pages de la
/// principale, sans sa liste ; à sa plus petite taille rien ne dépasse.
#[test]
fn un_document_s_ouvre_a_cote_une_seule_fois() {
    use rune::{App, AppSpec, Key, KeyEvent, Mods};
    let d = tempfile::tempdir().unwrap();
    let poignee = || App::new(AppSpec::new("Fouine", PETITE, || unreachable!(), crate::fenetre::vue_seconde)).handle();
    let mut rt = fenetre(d.path(), (944., 1025.));
    rect(&rt, "a-cote");
    rt.update(|s, tx| {
        s.fen.moi = Some(poignee());
        let entree = KeyEvent { key: Key::Enter, mods: Mods { cmd: true, ..Default::default() } };
        assert!(s.touche(&entree, tx) && s.touche(&entree, tx));
        assert_eq!(s.fen.ouverts(), [1]);
        s.ouvre_fenetre(2, None, tx);
        assert_eq!(s.fen.ouverts(), [1, 2]);
        s.ferme_autres();
        assert!(s.fen.ouverts().is_empty());
    });
    let mut seconde = None;
    rt.update(|s, _| seconde = Some(s.compagne(&poignee(), poignee(), 1, Some(3), s.rech.reponse.groupes.first().cloned())));
    let mut s = seconde.unwrap();
    assert!(s.rech.reponse.requete.is_some() && s.choisi() == Some(1) && s.rech.memoire == Default::default());
    // Elle n'en ouvre pas d'autre.
    let petite = (480., 420.);
    s.lect.page = 3;
    let mut rt2 = monte(s, crate::fenetre::vue_seconde, petite);
    rt2.update(|s, tx| { s.recoit(Nouvelle::Doc(Box::new(document()), 3), tx); s.ouvre_fenetre(2, None, tx); assert!(s.fen.ouverts().is_empty()); });
    for i in 4..10 { rt2.frame(f64::from(i) / 60.); }
    let v = debordements(&rt2, petite);
    assert!(v.is_empty(), "{v:#?}");
    let tete = rect(&rt2, "tete");
    assert!(tete[0] == 0. && tete[2] == petite.0 && rt2.elements().iter().all(|x| !matches!(x.key.as_deref(), Some("q" | "a-cote"))));
    // Le clic droit : ce qui vaut pour la page, sans la liste ni une troisième fenêtre.
    rt2.update(|s, tx| s.menu_page(rune::PointerPress { x: 200., y: 200. }, tx));
    for i in 10..16 { rt2.frame(f64::from(i) / 60.); }
    let a = |k: &str| rt2.elements().iter().any(|e| e.key.as_deref() == Some(k));
    assert!(a("m-lien") && !a("m-fenetre") && !a("m-dedans"));
    rt2.update(|s, _| s.panneau = None);
    // Une page lue à côté est lue pour les deux.
    rt2.update(|s, tx| s.feuillette(1, tx));
    rt.update(|s, _| assert_eq!(s.lect.pages.borrow().de("V:a.md"), Some(4)));
}

/// Un lien suivi au lancement, même quand Fouine reprend la dernière recherche, ou qui en porte une : la réponse qui arrive après lui n'ouvre pas
/// son premier document à la place.
#[test]
fn la_reponse_n_ecrase_pas_ce_que_montre_un_lien() {
    use crate::systeme::Action;
    let d = tempfile::tempdir().unwrap();
    for (vide, reprise) in [(true, None), (false, None), (false, Some((1, 3)))] {
        let mut s = etat(d.path());
        s.rech.reprise = reprise;
        let mut rt = monte(s, crate::vue::vue, (944., 1025.));
        rt.update(|s, tx| {
            let g = s.rech.generation;
            s.suit_lien(Action::Page { doc: 9, page: 2, manquante: None, temps: None }, tx);
            s.recoit(Nouvelle::Tranche(Tranche { vide, ..tranche(g) }), tx);
            assert_eq!(s.choisi(), Some(9));
            // Une recherche tapée ensuite reprend la main.
            s.remplace("autre");
            s.recoit(Nouvelle::Tranche(tranche(s.rech.generation)), tx);
            assert_eq!(s.choisi(), Some(1));
        });
    }
}

/// Le Swift : AboutCredits. À propos dit la licence telle qu'elle est (pas une licence libre), où
/// restent les documents, et mène à la licence, aux composants tiers et au code source public.
#[test]
fn a_propos_dit_la_licence_et_mene_au_code() {
    let d = tempfile::tempdir().unwrap();
    let mut rt = fenetre(d.path(), (944., 1025.));
    rt.update(|s, _| { s.bascule(crate::etat::Panneau::Reglages); s.reg.onglet = crate::reglages::Onglet::Apropos; });
    for i in 0..4 { rt.frame(1. + f64::from(i) / 60.); }
    let textes: String = rt.elements().iter().filter_map(|x| x.text.clone()).collect::<Vec<_>>().join("\n");
    for x in [t!("Fouine reads your documents on this computer and nothing leaves it."), t!("Read the licence"), t!("Third-party components"), t!("Source code")] {
        assert!(textes.contains(x), "{x}");
    }
    assert!(textes.contains(t!("Source-available licence: you may read, build and modify Fouine for your own use, or to propose a contribution. You may not redistribute it.")));
    assert!(!textes.contains("AGPL") && !textes.contains("GPL"));
    for cle in ["licence", "source"] { rect(&rt, cle); }
    assert_eq!(crate::apropos::SOURCE, "https://github.com/basedpolymer/fouine");
}

/// La phrase « trouvé parce que » vaut pour sa page : ailleurs dans le document, elle se tait (le
/// Swift : HitExplanation) ; sur sa page, le lecteur d'écran l'entend avec la ligne.
#[test]
fn la_phrase_du_pourquoi_ne_parle_que_de_sa_page() {
    let d = tempfile::tempdir().unwrap();
    let mut rt = fenetre(d.path(), (944., 1025.));
    let ligne = |rt: &Runtime<Etat>| rt.elements().into_iter().find(|x| x.key.as_deref() == Some("g1")).and_then(|x| x.label).unwrap();
    assert!(rt.elements().iter().any(|x| x.key.as_deref() == Some("pourquoi")));
    assert!(ligne(&rt).ends_with(&format!(". {LONG}")), "{}", ligne(&rt));
    rt.update(|s, _| s.lect.page = 7);
    for i in 0..3 { rt.frame(1. + f64::from(i) / 60.); }
    assert!(!rt.elements().iter().any(|x| x.key.as_deref() == Some("pourquoi")));
    assert!(!ligne(&rt).contains(&format!(". {LONG}")));
}

/// La petite fenêtre (le Swift : MenuBarSearchModel) : huit lignes au plus, chacune d'une ligne
/// d'extrait, les totaux dessous ; une erreur ou rien de trouvé se disent. Rien ne déborde.
#[test]
fn la_petite_fenetre_dit_ce_qu_elle_a_trouve() {
    let d = tempfile::tempdir().unwrap();
    let taille = crate::systeme::TAILLE_RAPIDE;
    let mut rt = monte(etat(d.path()), crate::systeme::vue_rapide, taille);
    let etat_dit = |rt: &Runtime<Etat>| rt.elements().into_iter().find(|x| x.key.as_deref() == Some("etat-rapide")).and_then(|x| x.text);
    rt.update(|s, tx| {
        let g = s.rech.generation;
        let mut t = tranche(g);
        // Douze documents : huit lignes seulement.
        for id in 5..=12 { t.infos.insert(id, t.infos[&1].clone()); t.touches.push(Touche { doc: id, ..t.touches[0].clone() }); }
        t.touches.iter_mut().for_each(|h| h.extrait = format!("{LONG}\n{LONG}"));
        s.recoit(Nouvelle::Tranche(t), tx);
    });
    for i in 0..4 { rt.frame(1. + f64::from(i) / 60.); }
    let lignes = rt.elements().iter().filter(|x| x.key.as_deref().is_some_and(|k| k.starts_with('r') && k[1..].parse::<i64>().is_ok())).count();
    assert_eq!(lignes, 8);
    assert!(etat_dit(&rt).is_some_and(|e| e.contains(&crate::aide::a_voix_haute(&tn!(4, "{n} document", "{n} documents")))));
    let v = debordements(&rt, taille);
    assert!(v.is_empty(), "{v:#?}");
    rt.update(|s, tx| { let g = s.rech.generation; s.recoit(Nouvelle::Tranche(Tranche { generation: g, requete: tranche(0).requete, ..Default::default() }), tx); });
    rt.frame(2.);
    assert_eq!(etat_dit(&rt), Some(t!("No result for “{query}”", query = "")));
    rt.update(|s, tx| { let g = s.rech.generation; s.recoit(Nouvelle::Tranche(Tranche { generation: g, erreur: Some("x".into()), ..Default::default() }), tx); });
    rt.frame(3.);
    assert_eq!(etat_dit(&rt), Some(t!("The search failed: {error}", error = "x")));
}

/// La Planche entre par touches : le signe dit l'état dans le champ, les résultats sont numérotés,
/// rien trouvé montre la figure légendée « Fig. 0 », une passe sur un index vide la jauge.
#[test]
fn la_planche_entre_par_touches() {
    let d = tempfile::tempdir().unwrap();
    let textes = |rt: &Runtime<Etat>| rt.elements().into_iter().filter_map(|x| x.text).collect::<Vec<_>>();
    let signe = |rt: &Runtime<Etat>| rt.elements().into_iter().find(|x| x.key.as_deref() == Some("signe")).and_then(|x| x.text).unwrap();
    for taille in [PETITE, (944., 1025.)] {
        let mut rt = fenetre(d.path(), taille);
        // Au repos, ou bondissante si la fin de la liste est à l'écran et que la suite se charge.
        assert!(["~~(__°>", "~~/\\_°>"].contains(&signe(&rt).as_str()));
        assert!(textes(&rt).iter().any(|t| t == "[1]") && textes(&rt).iter().any(|t| t == "[4]"), "les résultats sont numérotés");
        // Rien trouvé : le document se ferme, elle épie à sa place.
        rt.update(|s, tx| { let g = s.rech.generation; s.recoit(Nouvelle::Tranche(Tranche { generation: g, requete: tranche(0).requete, ..Default::default() }), tx); });
        for i in 0..4 { rt.frame(1. + f64::from(i) / 60.); }
        assert_eq!(signe(&rt), "~~(__°>?");
        assert!(textes(&rt).iter().any(|t| t == "Fig. 0 /") && textes(&rt).iter().any(|t| t.contains(".##########")), "{:?}", textes(&rt));
        assert!(debordements(&rt, taille).is_empty(), "rien trouvé : {:#?}", debordements(&rt, taille));
        // Une erreur : le signe la dit, sans figure.
        rt.update(|s, tx| { let g = s.rech.generation; s.recoit(Nouvelle::Tranche(Tranche { generation: g, erreur: Some("x".into()), ..Default::default() }), tx); });
        rt.frame(2.);
        assert_eq!(signe(&rt), "~~(__x>");
        assert!(!textes(&rt).iter().any(|t| t.starts_with("Fig.")));
        // L'index vide pendant une passe : elle bondit, la jauge dessous.
        rt.update(|s, tx| {
            let g = s.rech.generation;
            s.recoit(Nouvelle::Tranche(Tranche { generation: g, vide: true, ..Default::default() }), tx);
            s.reg.comptes = Some(Box::new(crate::dossiers::Comptes { stats: None, derniere: None, verrou: fouine_core::LockStatus::Free, libre: None, service: crate::sante::Service::Inconnu, sans_lecteur: false }));
            s.reg.avancement = Some(crate::dossiers::Avancement { etape: crate::dossiers::Etape::Lecture, fait: 41, total: 100 });
        });
        for i in 0..4 { rt.frame(3. + f64::from(i) / 60.); }
        let t = textes(&rt);
        assert!(t.iter().any(|x| x.starts_with("[############::::..............]")) && t.iter().any(|x| x == "~~/\\_°>"), "{t:?}");
        assert!(debordements(&rt, taille).is_empty(), "passe : {:#?}", debordements(&rt, taille));
    }
}

/// Après un clic sur un résultat, le focus est sur sa ligne : Entrée va au passage suivant, comme le
/// dit la barre du bas.
#[test]
fn entree_sur_le_resultat_ouvert_avance_dans_la_page() {
    use rune::{Key, KeyEvent, Mods};
    let d = tempfile::tempdir().unwrap();
    let mut rt = fenetre(d.path(), (944., 1025.));
    let mut entree = |vide: bool, maj: bool, t: f64| {
        rt.update(move |s, tx| { s.rech.reponse.vide = vide; tx.focus("g1", true) });
        for i in 0..3 { rt.frame(t + f64::from(i) / 60.); }
        let vu = std::rc::Rc::new(std::cell::Cell::new((false, 0)));
        let v = vu.clone();
        rt.update(move |s, tx| {
            assert_eq!(tx.focused(), Some("g1"));
            let pris = s.touche(&KeyEvent { key: Key::Enter, mods: Mods { shift: maj, ..Default::default() } }, tx);
            v.set((pris, s.lect.page));
        });
        vu.get()
    };
    // Le document 1 est ouvert à sa page 3 ; ses mots sont aux pages 3 et 7.
    assert_eq!(entree(false, false, 2.), (true, 7));
    assert_eq!(entree(false, true, 3.), (true, 3));
    assert!(!entree(true, false, 4.).0, "sans mots cherchés, pas de passage : le bouton de la ligne répond");
}

/// Un vrai clic sur un autre résultat lui donne le focus, copies identiques ou non : la ligne n'est pas
/// encore celle du document choisi, la seule qui le prenne d'elle-même. Les flèches le font suivre.
#[test]
fn cliquer_un_autre_resultat_lui_donne_le_focus() {
    let d = tempfile::tempdir().unwrap();
    let mut rt = fenetre(d.path(), (944., 1025.));
    rt.update(|s, _| s.rech.reponse.groupes[1].copies = vec!["Livres/copie.pdf".into()]);
    for i in 0..3 { rt.frame(1. + f64::from(i) / 60.); }
    let focus = |rt: &Runtime<Etat>| rt.elements().into_iter().find(|x| x.focused).and_then(|x| x.key).map(|k| k.to_string());
    for (n, (cle, doc)) in [("g3", 3), ("g2-doc", 2), ("g3", 3)].into_iter().enumerate() {
        let r = rect(&rt, cle);
        let (x, y) = (r[0] + r[2] / 2., r[1] + 14.);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        for i in 0..3 { rt.frame(2. + n as f64 + f64::from(i) / 60.); }
        assert_eq!(focus(&rt).as_deref(), Some(cle));
        rt.update(move |s, _| assert_eq!(s.choisi(), Some(doc)));
    }
    rt.update(|s, tx| s.voisin(-1, tx));
    for i in 0..3 { rt.frame(6. + f64::from(i) / 60.); }
    assert_eq!(focus(&rt).as_deref(), Some("g2-doc"));
}

/// Retirer un dossier dit ce que l'oublier coûte, et tient dans la plus petite fenêtre.
#[test]
fn retirer_un_dossier_dit_les_pages_reconnues() {
    let d = tempfile::tempdir().unwrap();
    let mut rt = fenetre(d.path(), PETITE);
    rt.update(|s, _| { s.bascule(crate::etat::Panneau::Reglages); s.reg.onglet = crate::reglages::Onglet::Dossiers; s.reg.a_retirer = Some(1); });
    for i in 0..4 { rt.frame(1. + f64::from(i) / 60.); }
    let dit = |cle: &str| rt.elements().into_iter().find(|x| x.key.as_deref() == Some(cle)).and_then(|x| x.text.map(|t| t.to_string()));
    assert!(dit("cout").is_some_and(|t| t.starts_with("That includes") && t.contains("770")), "{:?}", dit("cout"));
    assert!(debordements(&rt, PETITE).is_empty(), "{:#?}", debordements(&rt, PETITE));
}

/// La rangée des dossiers : rien pour un seul ; les comptes d'avant restent jusqu'aux nouveaux ; un clic choisit, le
/// même clic retire, un autre remplace. Trente noms sans fin tiennent dans la petite fenêtre.
#[test]
fn les_dossiers_se_choisissent_d_un_clic() {
    use crate::resultats::{Comptes, Genre};
    let d = tempfile::tempdir().unwrap();
    let mut rt = fenetre(d.path(), PETITE);
    let a = |rt: &Runtime<Etat>, cle: &str| rt.elements().into_iter().any(|x| x.key.as_deref() == Some(cle));
    let pose = |rt: &mut Runtime<Etat>, v: Vec<(String, Option<i64>)>, t: f64| {
        rt.update(move |s, tx| { let g = s.rech.generation; s.rech.filtres.clear(); s.recoit(Nouvelle::Tranche(Tranche { dossiers: v, ..tranche(g) }), tx) });
        for i in 0..4 { rt.frame(t + f64::from(i) / 60.); }
    };
    pose(&mut rt, vec![("Livres".into(), None)], 1.);
    assert!(!a(&rt, "dossiers"));
    let deux = || vec![("Livres".to_owned(), None), ("Cours".to_owned(), None)];
    pose(&mut rt, deux(), 2.);
    rt.update(|s, tx| { let g = s.rech.generation; s.recoit(Nouvelle::Comptes(Comptes { generation: g, dossiers: vec![("Livres".into(), Some(285)), ("Cours".into(), Some(40))], ..Default::default() }), tx) });
    pose(&mut rt, deux(), 3.);
    let textes = |rt: &Runtime<Etat>| rt.elements().into_iter().filter(|x| x.path.contains("/dossiers/")).filter_map(|x| x.text).collect::<Vec<_>>();
    assert_eq!(textes(&rt), [t!("All"), "325", "Livres", "285", "Cours", "40"]);
    let choisis = std::rc::Rc::new(std::cell::RefCell::new(vec![]));
    for (n, cle) in ["d-Cours", "d-Livres", "d-Livres"].into_iter().enumerate() {
        let r = rect(&rt, cle);
        rt.pointer_down(r[0] + 5., r[1] + 5.);
        rt.pointer_up(r[0] + 5., r[1] + 5.);
        for i in 0..3 { rt.frame(4. + n as f64 + f64::from(i) / 60.); }
        let c = choisis.clone();
        rt.update(move |s, _| c.borrow_mut().push(s.rech.filtres.clone()));
    }
    assert_eq!(*choisis.borrow(), [vec![(Genre::Dossier, "Cours".to_owned())], vec![(Genre::Dossier, "Livres".to_owned())], vec![]]);
    // Retour arrière retire le dossier tant que le focus est sur la rangée, pas depuis ailleurs.
    let efface = |rt: &mut Runtime<Etat>, focus: &'static str, t: f64| {
        rt.update(|s, tx| { s.rech.saisie.text = "".into(); s.rech.filtres = vec![(Genre::Dossier, "Cours".to_owned())]; tx.focus(focus, false) });
        rt.frame(t);
        let reste = std::rc::Rc::new(std::cell::Cell::new(9));
        let r = reste.clone();
        rt.update(move |s, tx| { s.touche(&rune::KeyEvent { key: rune::Key::Backspace, mods: rune::Mods::default() }, tx); r.set(s.rech.filtres.len()) });
        reste.get()
    };
    assert_eq!((efface(&mut rt, "d-Cours", 7.), efface(&mut rt, "etat-index", 7.2)), (0, 1));
    pose(&mut rt, (0..30).map(|i| (format!("{i} {LONG}"), Some(i))).collect(), 8.);
    assert!(a(&rt, "d-autres"));
    assert!(debordements(&rt, PETITE).is_empty(), "{:#?}", debordements(&rt, PETITE));
}

/// Un dossier filtré que la rangée ne montre pas (retiré, renommé, repris d'une session) garde son étiquette,
/// et « Tout » ne se dit pas choisi : sinon rien n'explique une liste vide.
#[test]
fn un_dossier_hors_de_la_rangee_reste_visible() {
    use crate::resultats::Genre;
    let d = tempfile::tempdir().unwrap();
    let mut rt = fenetre(d.path(), PETITE);
    let mut vu = |nom: &'static str, t: f64| {
        rt.update(move |s, tx| {
            let g = s.rech.generation;
            s.rech.filtres = vec![(Genre::Dossier, nom.to_owned())];
            s.recoit(Nouvelle::Tranche(Tranche { dossiers: vec![("Livres".into(), None), ("Cours".into(), None)], ..tranche(g) }), tx);
        });
        for i in 0..4 { rt.frame(t + f64::from(i) / 60.); }
        let e = rt.elements();
        let par = |cle: &str| e.iter().find(|x| x.key.as_deref() == Some(cle));
        (par("puce-0").is_some(), par("d-tout").unwrap().fill.a > 0.5)
    };
    assert_eq!(vu("Ancien", 1.), (true, false));
    assert_eq!(vu("Cours", 2.), (false, false));
}

/// Alt ← revient au lieu qu'on lisait, Alt → y retourne ; ce que les flèches n'ont fait que montrer ne compte pas.
#[test]
fn alt_fleche_revient_ou_l_on_lisait() {
    use rune::{Key, KeyEvent, Mods};
    let d = tempfile::tempdir().unwrap();
    let mut rt = fenetre(d.path(), (944., 1025.));
    rt.update(|s, tx| {
        let alt = |k: Key| KeyEvent { key: k, mods: Mods { alt: true, ..Default::default() } };
        // La page 3 du document 1 s'est ouverte seule : la quitter ne laisse pas de trace.
        s.quitte(true);
        s.va_en_haut(6, tx);
        assert!(s.lect.retour.is_empty());
        // Tourner les pages, c'est lire, sans être un saut.
        s.touche(&KeyEvent { key: Key::PageDown, mods: Mods::default() }, tx);
        s.touche(&KeyEvent { key: Key::PageUp, mods: Mods::default() }, tx);
        assert!(s.lect.retour.is_empty());
        // Un chapitre, puis un autre document choisi.
        s.quitte(true);
        s.va_en_haut(9, tx);
        s.choisit(2, Some(4));
        s.pose_doc(Doc { id: 2, ..document() }, 4, tx);
        // Une page seulement montrée.
        s.montre(3);
        s.pose_doc(Doc { id: 3, ..document() }, 3, tx);
        assert_eq!(s.lect.retour, [(1, 6), (1, 9), (2, 4)]);
        let revenu = |s: &mut Etat, k: Key, tx: &mut rune::Tx| {
            assert!(s.touche(&alt(k), tx));
            let id = s.choisi().unwrap();
            // Le fil du document répond avec la page demandée.
            if s.lect.doc.as_ref().unwrap().id != id { let p = if id == 2 { 4 } else { 9 }; s.pose_doc(Doc { id, ..document() }, p, tx); }
            (s.lect.doc.as_ref().unwrap().id, s.lect.page)
        };
        assert_eq!(revenu(s, Key::Left, tx), (2, 4));
        assert_eq!(revenu(s, Key::Left, tx), (1, 9));
        assert_eq!(revenu(s, Key::Left, tx), (1, 6));
        assert_eq!(revenu(s, Key::Left, tx), (1, 6), "au bout, rien ne bouge");
        assert_eq!(revenu(s, Key::Right, tx), (1, 9));
        // Un saut neuf efface ce qui était devant.
        s.quitte(true);
        s.va_en_haut(2, tx);
        assert!(s.lect.avance.is_empty());
    });
}

/// Rouvert sans page demandée ni trouvée, un document reprend où on l'avait laissé ; la page trouvée, elle, prime.
#[test]
fn un_document_reprend_a_sa_derniere_page() {
    let d = tempfile::tempdir().unwrap();
    let mut rt = fenetre(d.path(), (944., 1025.));
    rt.update(|s, tx| {
        s.quitte(true);
        s.va_en_haut(8, tx);
        let autre = || Doc { id: 2, cle: "V:b.md".into(), sans_page: true, ..document() };
        s.pose_doc(autre(), 1, tx);
        assert_eq!(s.lect.page, 1);
        s.pose_doc(Doc { sans_page: true, ..document() }, 1, tx);
        assert_eq!(s.lect.page, 8);
        s.pose_doc(autre(), 1, tx);
        s.pose_doc(document(), 3, tx);
        assert_eq!(s.lect.page, 3);
    });
}

/// Le carnet : une note et un sujet s'écrivent sous le passage, le filtre par sujet vaut pour l'export, et rien ne
/// déborde de la liste étroite. Le vrai fil écrit dans un carnet d'essai.
#[test]
fn le_carnet_note_classe_et_filtre() {
    use crate::recherche::{Champ, Colonne, Sujet};
    use fouine_core::Passage;
    let d = tempfile::tempdir().unwrap();
    let passage = |id, sujet: Option<&str>, note: Option<&str>| Passage { id, doc_id: Some(1), page: 3, page_label: None, chapter: None, text: LONG.into(),
        note: note.map(Into::into), topic: sujet.map(Into::into), reference: fouine_core::cite::Reference { title: Some(LONG.into()), ..Default::default() }, vol_uuid: "V".into(), rel_path: "a.md".into(), created_at: 0. };
    let mut rt = fenetre(d.path(), PETITE);
    rt.update(move |s, tx| {
        s.rech.colonne = Colonne::Carnet;
        s.recoit(Nouvelle::Carnet(vec![passage(1, Some(LONG), Some(LONG)), passage(2, Some("eau"), None), passage(3, None, None), passage(4, Some("eau"), None)]), tx);
        assert_eq!(s.rech.sujets(), [("eau".to_owned(), 2), (LONG.to_owned(), 1)]);
        s.rech.sujet = Sujet::Un("eau".into());
        assert_eq!(s.rech.passages_vus().iter().map(|p| p.id).collect::<Vec<_>>(), [2, 4]);
        s.rech.sujet = Sujet::Sans;
        assert_eq!(s.rech.passages_vus().iter().map(|p| p.id).collect::<Vec<_>>(), [3]);
        // Le dernier passage sans sujet en reçoit un : on revient à tous.
        s.recoit(Nouvelle::Carnet(vec![passage(1, Some(LONG), Some(LONG)), passage(2, Some("eau"), None)]), tx);
        assert_eq!(s.rech.sujet, Sujet::Tous);
    });
    for (n, champ) in [Champ::Note, Champ::Sujet].into_iter().enumerate() {
        rt.update(move |s, tx| s.redige(1, champ, tx));
        for i in 0..4 { rt.frame(1. + n as f64 + f64::from(i) / 60.); }
        rect(&rt, "redige");
        assert!(debordements(&rt, PETITE).is_empty(), "{champ:?} : {:#?}", debordements(&rt, PETITE));
    }
    rt.update(|s, _| { s.redige_fini(); assert!(s.rech.redige.is_none()); });
    for i in 0..4 { rt.frame(4. + f64::from(i) / 60.); }
    assert!(debordements(&rt, PETITE).is_empty(), "{:#?}", debordements(&rt, PETITE));
}

/// « Aussi cherché » : rien sans traduction ; un clic l'éteint pour ces mots-là seulement, le réglage pour de bon.
#[test]
fn ce_qui_a_aussi_ete_cherche_se_dit_et_s_eteint() {
    let d = tempfile::tempdir().unwrap();
    let mut rt = fenetre(d.path(), PETITE);
    let dit = |rt: &Runtime<Etat>| rt.elements().into_iter().find(|x| x.key.as_deref() == Some("autre-langue")).and_then(|x| x.label);
    assert_eq!(dit(&rt), None);
    let recoit = |rt: &mut Runtime<Etat>, v: Vec<String>, t: f64| {
        rt.update(move |s, tx| { let g = s.rech.generation; s.recoit(Nouvelle::Tranche(Tranche { traductions: v, dossiers: vec![(LONG.into(), Some(3)), ("Cours".into(), Some(1))], ..tranche(g) }), tx) });
        for i in 0..4 { rt.frame(t + f64::from(i) / 60.); }
    };
    recoit(&mut rt, vec!["glass transition".into(), LONG.into()], 1.);
    assert!(dit(&rt).is_some_and(|x| x.contains("glass transition")));
    assert!(debordements(&rt, PETITE).is_empty(), "{:#?}", debordements(&rt, PETITE));
    rt.update(|s, tx| { s.remplace("transition vitreuse"); s.autre_langue(tx); assert!(s.rech.une_langue()); });
    recoit(&mut rt, vec![], 2.);
    assert_eq!(dit(&rt).as_deref(), Some(t!("Also search in the other language")), "on peut la rallumer");
    rt.update(|s, _| { s.remplace("transition vitreuse mesure"); assert!(!s.rech.une_langue(), "d'autres mots la rallument"); s.rech.deux_langues = false; });
    recoit(&mut rt, vec!["glass transition".into()], 3.);
    assert_eq!(dit(&rt), None);
}

/// Le document choisi déplie ses pages sous lui ; la page lue y est marquée, un clic y mène, et la
/// fenêtre de six ne glisse que quand la page lue en sort.
#[test]
fn les_pages_se_deplient_sous_le_document_choisi() {
    let dir = tempfile::tempdir().unwrap();
    let mut rt = fenetre(dir.path(), PETITE);
    let cles = |rt: &Runtime<Etat>| rt.elements().iter().filter_map(|e| e.key.clone()).filter(|k| k.starts_with("h1-")).map(|k| k.as_str().to_owned()).collect::<Vec<_>>();
    let page = |p: u32| Touche { doc: 1, page: p, score: 1., extrait: format!("{LONG} {p}"), marques: vec![(0..7, 0)], distance: 0, source: PageSource::Native, lieu: format!("{LONG}, p. {p}"), temps: None };
    rt.update(|s, tx| {
        assert_eq!((s.rangs(), s.depliees()), (4, None), "la frappe ne déplie rien");
        s.deplie(1);
        let faite = s.rech.reponse.requete.clone().unwrap();
        // Les pages d'une recherche dépassée ne se montrent pas.
        s.recoit(Nouvelle::Pages { doc: 1, faite: Arc::new(fouine_core::query("autre").unwrap()), pages: vec![page(9)] }, tx);
        assert_eq!(s.depliees(), None);
        s.recoit(Nouvelle::Pages { doc: 1, faite, pages: (1..=12).map(page).collect() }, tx);
        assert_eq!((s.depliees(), s.rangs()), (Some((0, 0..6)), 4 + 7));
        s.lect.page = 9;
        assert_eq!(s.depliees(), Some((0, 3..9)), "la page 9 entre par le bas");
        s.lect.page = 5;
        assert_eq!(s.depliees(), Some((0, 3..9)), "elle y est déjà : rien ne bouge");
        s.lect.page = 2;
        assert_eq!(s.depliees(), Some((0, 1..7)));
    });
    for i in 10..16 { rt.frame(f64::from(i) / 60.); }
    assert_eq!(debordements(&rt, PETITE), Vec::<String>::new());
    assert!(!cles(&rt).is_empty());
    rt.update(|s, _| { s.toutes_les_pages(true); assert_eq!((s.depliees(), s.a_la_ligne(12), s.a_la_ligne(13), s.a_la_ligne(14)), (Some((0, 0..12)), crate::recherche::Rang::Page(11), crate::recherche::Rang::Suite, crate::recherche::Rang::Document(1))); });
}

/// Le clic droit ouvre le menu du document sous la souris, sans changer de page ; Échap le ferme.
#[test]
fn le_clic_droit_vise_un_document() {
    let dir = tempfile::tempdir().unwrap();
    let mut rt = fenetre(dir.path(), PETITE);
    rt.update(|s, tx| s.menu(crate::menu::Cible { doc: 2, page: Some(3), titre: LONG.into(), chemin: Some("/tmp/a.pdf".into()), point: rune::PointerPress { x: 600., y: 380. }, ligne: "g2".into() }, tx));
    for i in 10..16 { rt.frame(f64::from(i) / 60.); }
    let menu = rect(&rt, "panneau");
    assert!(menu[0] >= 0. && menu[1] >= 0. && menu[0] + menu[2] <= PETITE.0 && menu[1] + menu[3] <= PETITE.1, "{menu:?}");
    for k in ["m-ouvrir", "m-fenetre", "m-dossier", "m-dedans", "m-lien", "m-chemin"] { assert!(rt.elements().iter().any(|e| e.key.as_deref() == Some(k)), "{k}"); }
    rt.update(|s, tx| {
        assert_eq!(s.lect.doc.as_ref().map(|d| d.id), Some(1));
        assert!(s.touche(&rune::KeyEvent { key: rune::Key::Escape, mods: rune::Mods::default() }, tx) && s.panneau.is_none() && s.cible.is_none());
    });
    // Aux flèches puis à Entrée, comme à la souris.
    rt.update(|s, tx| s.menu(crate::menu::Cible { doc: 2, page: Some(3), titre: LONG.into(), chemin: None, point: rune::PointerPress { x: 600., y: 380. }, ligne: "g2".into() }, tx));
    for i in 16..20 { rt.frame(f64::from(i) / 60.); }
    rt.update(|_, tx| tx.focus("m-dedans", true));
    rt.frame(20. / 60.);
    rt.key(rune::KeyEvent { key: rune::Key::Enter, mods: rune::Mods::default() });
    rt.frame(21. / 60.);
    rt.update(|s, _| assert!(s.panneau.is_none() && matches!(s.rech.portee, crate::resultats::Portee::Document(2, ..))));
}

/// Une feuille de calcul de deux pages : les colonnes tombent aux mêmes endroits sur les deux, les nombres
/// à droite, une cellule vide garde sa place, une rangée se copie telle quelle, et un tableau large va de
/// côté jusqu'au mot où mène Ctrl G.
#[test]
fn une_feuille_se_dessine_en_tableau() {
    let d = tempfile::tempdir().unwrap();
    let mut rt = fenetre(d.path(), (944., 1025.));
    let large = |n: usize| (0..30).map(|c| format!("valeur {n}-{c}")).collect::<Vec<_>>().join("\t");
    // Des nombres de toutes les largeurs : leur bord droit est celui de la colonne.
    let page = |debut: usize| (debut..debut + 22).map(|n| format!("{n}\t{},{}\t\tétat {n}{}\t{}\n", n * n * 7, "5".repeat(n % 4 + 1), if n == 4 { ", une remarque".repeat(8) } else { String::new() }, large(n))).collect::<String>();
    let textes = [format!("Temps\tMasse\tVide\tRemarque\n{}", page(1)), page(23)];
    let pages: Vec<(u32, Arc<str>)> = textes.iter().enumerate().map(|(i, t)| (i as u32 + 1, Arc::from(t.as_str()))).collect();
    // Le bord d'une cellule, là où le pointeur change de colonne : la rangée est un seul texte.
    let bords = |rt: &Runtime<Etat>, cle: &str, c: usize| {
        let r = rect(rt, cle);
        let texte = rt.elements().into_iter().find(|x| x.key.as_deref() == Some(cle)).and_then(|x| x.text).unwrap();
        let avant = texte.split('\t').take(c).map(|x| x.len() + 1).sum::<usize>();
        let dans = avant..avant + texte.split('\t').nth(c).unwrap().len();
        let vus: Vec<f32> = (0..(r[2] * 2.) as usize).map(|x| x as f32 / 2.).filter(|x| rt.text_offset_at(cle, r[0] + x, r[1] + r[3] / 2.).is_some_and(|o| dans.start < o && o < dans.end)).collect();
        (r[0] + vus[0], r[0] + *vus.last().unwrap())
    };
    rt.update(|s, tx| {
        let tableaux = crate::tableau::Feuille::toutes(&pages, &[], |_| false);
        s.lect.doc = Some(Doc { ext: "csv".into(), n: 2, chapitres: vec![], touches: vec![2], tableaux, formes: crate::surligne::Formes::new(["valeur 30-25"], Default::default()),
                                contenu: Contenu::Texte { pages, mise: Mise::Tableau }, ..document() });
        s.va_en_haut(1, tx);
    });
    for i in 0..6 { rt.frame(2. + f64::from(i) / 60.); }
    let (bord, fin) = (rect(&rt, "r0-1")[0], bords(&rt, "r0-1", 1).1);
    for r in ["r0-2", "r0-9", "r0-22"] { assert!((bords(&rt, r, 1).1 - fin).abs() < 1.5, "{r} : {} et {fin}", bords(&rt, r, 1).1); }
    let remarque = bords(&rt, "r0-1", 3).0;
    assert!(remarque > fin + 20. && (bords(&rt, "r0-22", 3).0 - remarque).abs() < 1.5, "la colonne vide garde sa place");
    // De la rangée 2 à la phrase de la rangée 4, trop longue pour sa colonne : les tabulations y sont toutes.
    let (de, a) = (rect(&rt, "r0-2"), rect(&rt, "r0-4-3"));
    rt.pointer_down(de[0] + 1., de[1] + de[3] / 2.);
    rt.pointer_move(a[0] + 60., a[1] + 14.);
    rt.pointer_move(a[0] + a[2] - 1., a[1] + a[3] - 6.);
    rt.pointer_up(a[0] + a[2] - 1., a[1] + a[3] - 6.);
    rt.frame(2.5);
    assert_eq!(rt.selected_text().expect("une sélection"), textes[0].lines().skip(2).take(3).collect::<Vec<_>>().join("\n").split_once("\tvaleur 4-0").unwrap().0);
    rt.update(|s, tx| { s.va(2, tx); s.occurrence(1, tx); });
    for i in 0..6 { rt.frame(3. + f64::from(i) / 60.); }
    assert_eq!(rt.state.occurrences_page(2), (vec![0], Some(0)));
    assert!((bords(&rt, "r1-7", 1).1 - rect(&rt, "r1-7")[0] - fin + bord).abs() < 1.5, "les colonnes de la première page");
    let zone = rect(&rt, "defile");
    let (mot, r) = (bords(&rt, "r1-7", 29), rect(&rt, "r1-7"));
    assert!(mot.0 > zone[0] && mot.1 < zone[0] + zone[2] && r[1] > zone[1] && r[1] + r[3] < zone[1] + zone[3], "{mot:?}, {r:?} dans {zone:?}");
    // Le numéro de la rangée reste en vue.
    let numeros = rt.elements().into_iter().find(|x| x.text.as_deref().is_some_and(|t| t.starts_with("24\n"))).expect("les numéros").rect;
    assert!(numeros[0] >= zone[0] - 1. && numeros[0] < zone[0] + 60., "{numeros:?}");
}
