//! La relecture (`query/rerank.rs`) : chaque cas compare l'ordre de bm25 et le sien, sur des pages où
//! bm25 se trompe ou ne sait pas choisir. Elle ne change QUE l'ordre.
use super::*;

const FILLER: &str = "la mesure se fait dans un bain dont on suit le niveau avec soin et que l'on note a chaque pas pour le bilan";

fn order(db: &Store, input: &str, rerank: bool) -> Vec<(i64, u32)> {
    db.search(&SearchQuery { rerank, ..q(input) }).unwrap().hits.iter().map(|h| (h.doc_id, h.page)).collect()
}
fn pages(db: &Store, input: &str) -> Vec<u32> { order(db, input, true).iter().map(|x| x.1).collect() }
fn one_doc(texts: &[&str]) -> (TempDb, i64) {
    let db = db();
    let doc = add(&db, "Users/alice/Cours/notes.pdf");
    set_pages(&db, doc, &texts.iter().zip(1..).map(|(t, n)| (n, *t)).collect::<Vec<_>>());
    (db, doc)
}

#[test]
fn des_mots_qui_se_suivent_passent_devant_les_memes_eparpilles() {
    let (db, _) = one_doc(&[&format!("ici l'energie {FILLER} {FILLER} reste libre"),
                            &format!("ici l'energie, de ce bain {FILLER} libre {FILLER}"),
                            &format!("ici l'energie libre {FILLER} {FILLER}")]);
    assert_eq!(pages(&db, "energie libre"), [3, 2, 1]);
    assert_eq!(sorted(&order(&db, "energie libre", false)), sorted(&order(&db, "energie libre", true)));
}

#[test]
fn la_page_dont_c_est_le_titre_passe_devant_celle_qui_en_parle() {
    let (db, _) = one_doc(&[&format!("{FILLER} et la viscosite de la viscosite\n{FILLER}"), &format!("Viscosite\n{FILLER}\n{FILLER} et")]);
    assert_eq!(order(&db, "viscosite", false)[0].1, 1);
    assert_eq!(pages(&db, "viscosite"), [2, 1]);
}

#[test]
fn le_chapitre_ou_se_trouve_la_page_compte() {
    let text = format!("{FILLER}, ou la viscosite intervient, {FILLER}");
    let (db, doc) = one_doc(&[&format!("{text} premier"), &format!("{text} deuxieme"), &format!("{text} troisieme")]);
    assert_eq!(pages(&db, "viscosite"), [1, 2, 3]);
    let chapter = |page, title: &str| Chapter { page, level: 1, title: title.into() };
    db.put_chapters(doc, &[chapter(1, "Introduction"), chapter(2, "La viscosite"), chapter(3, "Annexes")]);
    assert_eq!(pages(&db, "viscosite"), [2, 1, 3]);
}

/// « Atkins enthalpie » : l'auteur n'est écrit que sur la couverture et dans le nom du fichier.
#[test]
fn un_mot_du_nom_du_fichier_vaut_pour_toutes_ses_pages() {
    let db = db();
    let other = add(&db, "Users/alice/Livres/divers.pdf");
    let book = add(&db, "Users/alice/Livres/Atkins - Chimie physique.pdf");
    set_pages(&db, other, &[(1, &format!("un renvoi a atkins {FILLER} {FILLER} puis enthalpie"))]);
    set_pages(&db, book, &[(1, &format!("l'enthalpie {FILLER}")), (2, FILLER)]);
    let r = find(&db, "atkins enthalpie");
    assert_eq!(r.hits.iter().map(|h| (h.doc_id, h.page)).collect::<Vec<_>>(), [(book, 1), (other, 1)]);
    assert_eq!((r.total_pages, r.total_docs), (2, 2));
    // Les comptes voient les mêmes pages, et la page qui ne porte rien n'y est pas.
    assert_eq!(db.matched_page_counts(&q("atkins enthalpie")).unwrap(), std::collections::HashMap::from([(book, 1), (other, 1)]));
    assert_eq!(db.matched_pages(&q("atkins enthalpie"), book).unwrap(), [1]);
    assert_eq!(db.facets(&q("atkins enthalpie"), FacetKey::Folder).unwrap(), [("Livres".to_owned(), 2)]);
}

#[test]
fn le_dossier_du_document_compte_aussi_mais_pas_pour_une_requete_ecrite_a_la_main() {
    let db = db();
    let doc = add(&db, "Users/alice/Cours/Thermodynamique/chap3.pdf");
    set_pages(&db, doc, &[(1, &format!("l'enthalpie {FILLER}"))]);
    assert_eq!(docs_of(&find(&db, "thermodynamique enthalpie")), [doc]);
    for strict in ["\"thermodynamique\" enthalpie", "texte:thermodynamique enthalpie", "pres:5 thermodynamique enthalpie", "thermodyn* enthalpie"] {
        assert_eq!(find(&db, strict).total_pages, 0, "{strict}");
    }
    assert_eq!(find(&db, "thermodynamique").total_pages, 0, "un mot seul se cherche dans les pages : les noms ont leur bandeau");
}

#[test]
fn bibliographies_sommaires_et_exercices_reculent() {
    let prose = "La diffusion est le transport de la matiere dans un milieu au repos, et la loi de Fick en donne le flux par le gradient.";
    let refs = "Crank, J. The diffusion of matter, 1975.\nCussler, E. L. Diffusion in fluids, 1997.\nFick, A. On diffusion, 1855.\nVrentas, J. S. Diffusion, 1977.";
    let toc = "Diffusion ............ 12\nDiffusion libre ............ 15\nDiffusion forcee ............ 21\nDiffusion lente ............ 34";
    let index = "diffusion, 12, 45, 78\ndiffusion lente, 15, 19\nflux, 7, 21\ngradient, 3, 9, 14\nmatiere, 2, 5";
    let asked = "Exercice 1. Calculer la diffusion ?\nExercice 2. Determiner la diffusion ?\nExercice 3. Calculer la diffusion lente ?";
    let (db, _) = one_doc(&[refs, toc, index, asked, prose]);
    assert_ne!(order(&db, "diffusion", false)[0].1, 5);
    assert_eq!(pages(&db, "diffusion")[0], 5);
}

/// Deux éditions, une copie dans un autre dossier : la même page ne prend pas deux des premières places.
#[test]
fn la_copie_d_une_page_recule() {
    let db = db();
    let ids: Vec<i64> = ["un", "deux", "autre"].iter().map(|n| add(&db, &format!("Users/alice/Livres/{n}.pdf"))).collect();
    let page = format!("La viscosite se mesure au rheometre. {FILLER}.");
    set_pages(&db, ids[0], &[(1, &page)]);
    set_pages(&db, ids[1], &[(1, &format!("{page} fin"))]);
    // Une autre page, qui vaut un peu moins : les mêmes mots, à l'envers.
    let other: Vec<&str> = FILLER.split(' ').rev().collect();
    set_pages(&db, ids[2], &[(1, &format!("{} et la viscosite se mesure au rheometre", other.join(" ")))]);
    let hits = find(&db, "viscosite").hits;
    assert_eq!(hits.iter().map(|h| h.doc_id).collect::<Vec<_>>(), [ids[0], ids[2], ids[1]]);
    let bare = db.search(&SearchQuery { rerank: false, ..q("viscosite") }).unwrap().hits;
    assert_eq!(sorted(&bare[..2].iter().map(|h| h.doc_id).collect::<Vec<_>>()), sorted(&ids[..2]));
}

#[test]
fn les_mots_de_liaison_ne_sont_pas_exiges() {
    let (db, _) = one_doc(&[&format!("viscosite, polymere : {}", repeat("valeur", 8))]);
    for asked in ["comment mesurer la viscosite d'un polymere", "la viscosite du polymere", "viscosite of polymere"] {
        assert_eq!(find(&db, asked).total_pages, 1, "{asked}");
    }
    assert_eq!(find(&db, "comment").total_pages, 0);
    assert_eq!(find(&db, "\"viscosite du polymere\"").total_pages, 0, "entre guillemets, tout compte");
}

#[test]
fn une_page_trouvee_par_une_faute_passe_apres_la_meme_sans_faute() {
    let db = db();
    let doc = add(&db, "Users/alice/Scans/scan.pdf");
    let ocr = |n, w: &str, end: &str| PageText { page: n, text: format!("la {w} chimique {FILLER} {end}"), source: PageSource::Ocr };
    db.replace_pages(doc, &[ocr(1, "thermodynamlque", "un"), ocr(2, "thermodynamique", "deux")]).unwrap();
    db.warm_vocabulary().unwrap();
    let r = db.search(&SearchQuery { fuzzy: FuzzyMode::On, ..q("thermodynamique chimique") }).unwrap();
    assert_eq!(r.hits.iter().map(|h| (h.page, h.fuzzy_distance)).collect::<Vec<_>>(), [(2, 0), (1, 1)]);
}

/// Guillemets, préfixe et proximité se relisent aussi ; une expression FTS5 libre garde l'ordre de bm25.
#[test]
fn les_requetes_ecrites_se_relisent_aussi() {
    let (db, _) = one_doc(&[&format!("{FILLER} l'energie libre et l'energie libre {FILLER}"), &format!("Energie libre\n{FILLER} {FILLER}")]);
    for asked in ["\"energie libre\"", "energ* libre", "pres:5 energie libre"] {
        assert_eq!(order(&db, asked, false)[0].1, 1, "{asked}");
        assert_eq!(pages(&db, asked), [2, 1], "{asked}");
    }
    let raw = SearchQuery { fts: "energie OR libre".into(), fuzzy: FuzzyMode::Off, ..Default::default() };
    assert_eq!(pages_of(&db.search(&raw).unwrap()), pages_of(&db.search(&SearchQuery { rerank: false, ..raw.clone() }).unwrap()));
}

/// Au-delà des pages relues, l'ordre de bm25 continue : aucune tranche ne répète ni ne perd de page.
#[test]
fn les_tranches_se_suivent_au_dela_des_pages_relues() {
    let db = db();
    let n = 330u32;
    for d in 0..3 {
        let doc = add(&db, &format!("Users/alice/Livres/{d}.pdf"));
        let texts: Vec<String> = (0..n / 3).map(|p| format!("diffusion {} {FILLER} page{d}x{p}", repeat("diffusion", (p % 7) as usize))).collect();
        set_pages(&db, doc, &texts.iter().zip(1..).map(|(t, n)| (n, t.as_str())).collect::<Vec<_>>());
    }
    let whole = db.search(&SearchQuery { limit: 1000, ..q("diffusion") }).unwrap();
    assert_eq!((whole.hits.len(), whole.total_pages), (n as usize, i64::from(n)));
    let key = |h: &Hit| (h.doc_id, h.page);
    let all: Vec<_> = whole.hits.iter().map(key).collect();
    assert_eq!(all.iter().collect::<std::collections::HashSet<_>>().len(), n as usize);
    let mut paged = Vec::new();
    for offset in (0..n as usize).step_by(45) { paged.extend(db.search(&SearchQuery { limit: 45, offset, ..q("diffusion") }).unwrap().hits.iter().map(key)); }
    assert_eq!(paged, all);
    assert!(whole.hits.windows(2).all(|w| w[0].score <= w[1].score), "les scores suivent l'ordre");
    assert!(whole.hits.iter().all(|h| h.score <= 0.0));
}

#[test]
fn les_comptes_ne_dependent_pas_de_la_relecture() {
    let db = db();
    let book = add_doc(&db, "Users/alice/Livres/traite.pdf", "pdf", "Livres", 1_700_000_000.0, None);
    let note = add_doc(&db, "Users/alice/Cours/note.pdf", "pdf", "Cours", 1_700_000_000.0, None);
    set_pages(&db, book, &[(1, "les polymeres"), (2, "le polymere"), (3, "des polymeres")]);
    set_pages(&db, note, &[(1, "un polymere")]);
    let (on, off) = (q("polymere"), SearchQuery { rerank: false, ..q("polymere") });
    let (a, b) = (db.search(&on).unwrap(), db.search(&off).unwrap());
    assert_eq!((a.total_pages, a.total_docs), (4, 2));
    assert_eq!((b.total_pages, b.total_docs), (4, 2));
    assert_eq!(sorted(&db.facets(&on, FacetKey::Folder).unwrap()), sorted(&db.facets(&off, FacetKey::Folder).unwrap()));
    assert_eq!(db.matched_page_counts(&on).unwrap(), db.matched_page_counts(&off).unwrap());
}
