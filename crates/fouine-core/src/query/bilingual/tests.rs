use super::*;
use crate::query::explain::{self, Evidence, Explanation};
use crate::query::{FacetKey, parser};
use crate::store::testing;

fn both(input: &str) -> SearchQuery { SearchQuery { bilingual: true, ..parser::query(input).unwrap() } }
fn also(input: &str) -> Vec<(String, String)> {
    let q = both(input);
    q.in_both_languages().also.as_ref().map(|a| a.translations()).unwrap_or_default().into_iter().map(|t| (t.typed, t.also.join(" / "))).collect()
}
fn fts(input: &str) -> String { both(input).in_both_languages().also.as_ref().map(|a| a.fts.clone()).unwrap_or_default() }
fn pair(a: &str, b: &str) -> (String, String) { (a.into(), b.into()) }

#[test]
fn le_terme_le_plus_long_dans_les_deux_sens() {
    assert_eq!(also("transition vitreuse"), [pair("transition vitreuse", "glass transition")]);
    assert_eq!(also("Transitions vitreuses"), [pair("Transitions vitreuses", "glass transition")]);
    assert_eq!(also("glass transitions"), [pair("glass transitions", "transition vitreuse")]);
    assert_eq!(also("équation d'état de l’azote"), [pair("équation état", "equation of state"), pair("azote", "nitrogen")]);
}

#[test]
fn ce_qui_n_a_pas_de_traduction_reste_exige_sauf_les_mots_outils() {
    assert_eq!(fts("rôle de l'hydrolyse du polyester"), "(\"role\" OR \"roles\") AND (\"hydrolysis\" OR \"hydrolyses\") AND (\"polyester\" OR \"polyesters\")");
    assert_eq!(fts("transition vitreuse"), "(\"glass transition\" OR \"glass transitions\")");
    assert_eq!(fts("equation of state"), "(\"equation d etat\" OR \"equations d etat\")");
}

#[test]
fn guillemets_prefixe_et_proximite_ne_se_traduisent_pas() {
    for q in ["\"transition vitreuse\"", "polymère*", "pres:5 azote polymère", "azote \"énergie libre\"", "nom:azote", "xyzzy", "azote spectro*"] {
        assert!(also(q).is_empty(), "{q}");
    }
    // Une exclusion et un filtre, eux, valent pour les deux moitiés.
    let q = both("azote -polymères ext:pdf");
    let half = q.in_both_languages().other_half().unwrap();
    assert_eq!((half.negative.as_deref(), half.exts.len()), (Some("(\"polymères\" OR \"polymere\")"), 1));
    assert!(SearchQuery { bilingual: false, ..both("azote") }.in_both_languages().also.is_none());
}

#[test]
fn les_deux_langues_alternent_et_comptent_ensemble() {
    let db = testing::db();
    let fr = db.doc("cours.pdf", &["La transition vitreuse.", "La transition vitreuse des verres.", "Rien."]);
    let en = db.doc("book.pdf", &["The glass transition.", "Glass transitions of polymers.", "Nothing.", "Another glass transition."]);
    let q = both("transition vitreuse");
    let r = db.search(&q).unwrap();
    assert_eq!((r.total_pages, r.total_docs), (5, 2));
    assert_eq!(r.hits.iter().map(|h| h.doc_id).collect::<Vec<_>>(), [fr, en, fr, en, en]);
    assert_eq!(r.hits.iter().map(|h| h.translated).collect::<Vec<_>>(), [false, true, false, true, true]);
    assert!(r.hits.iter().all(|h| h.snippet.contains('«')), "{:?}", r.hits);
    assert_eq!(r.translations, [Translation { typed: "transition vitreuse".into(), also: vec!["glass transition".into()] }]);
    // Les tranches se suivent sans trou ni doublon.
    let paged: Vec<_> = (0..5).flat_map(|offset| db.search(&SearchQuery { offset, limit: 1, ..q.clone() }).unwrap().hits).map(|h| (h.doc_id, h.page)).collect();
    assert_eq!(paged, r.hits.iter().map(|h| (h.doc_id, h.page)).collect::<Vec<_>>());
    // Facettes, comptes, carte du livre et surlignage : la requête rendue comme la requête tapée.
    let widened = r.widened.unwrap();
    for asked in [&q, &*widened] {
        assert_eq!(db.facets(asked, FacetKey::Ext).unwrap(), [("pdf".to_owned(), 5)]);
        assert_eq!(db.matched_page_counts(asked).unwrap()[&en], 3);
        assert_eq!(db.matched_pages(asked, en).unwrap(), [1, 2, 4]);
        assert_eq!(db.marked_forms(asked, en, &[1, 2]).unwrap(), ["glass transition", "glass transitions"]);
    }
    // Un filtre changé sur la requête rendue vaut pour les deux langues.
    assert_eq!(db.counts(&SearchQuery { exts: vec!["md".into()], ..*widened.clone() }, &[]).unwrap().1.len(), 0);
    let off = db.search(&SearchQuery { bilingual: false, ..*widened }).unwrap();
    assert_eq!((off.total_pages, off.translations.len(), off.widened.is_none()), (2, 0, true));
}

#[test]
fn une_page_dans_les_deux_langues_ne_vient_qu_une_fois() {
    let db = testing::db();
    let id = db.doc("resume.pdf", &["Résumé : la cristallisation. Abstract: crystallization.", "Crystallisation of ice."]);
    let r = db.search(&both("cristallisation")).unwrap();
    assert_eq!(r.hits.iter().map(|h| (h.doc_id, h.page, h.translated)).collect::<Vec<_>>(), [(id, 1, false), (id, 2, true)]);
    assert_eq!(r.total_pages, 2);
}

#[test]
fn peu_de_pages_les_deux_langues_se_relachent() {
    let db = testing::db();
    let id = db.doc("book.pdf", &["Hydrolysis of polyester fibres: the role of ageing.", "Nitrogen."]);
    let r = db.search(&both("rôle de l'eau dans l'hydrolyse du polyester")).unwrap();
    assert_eq!(r.hits.iter().map(|h| (h.doc_id, h.page)).collect::<Vec<_>>(), [(id, 1)]);
    assert!(r.quorum && r.widened.unwrap().also.is_some());
}

#[test]
fn le_pourquoi_dit_la_traduction() {
    let q = both("transition vitreuse polyester").in_both_languages().into_owned();
    let say = |page: &str, translated| explain::explain_in(&q, &explain::words_of("transition vitreuse polyester"), page, 0, Evidence::WholePage, translated);
    let found = |missing: &[&str]| Some(Explanation::Translated {
        terms: vec![Translation { typed: "transition vitreuse".into(), also: vec!["glass transition".into()] }], missing: missing.iter().map(|m| m.to_string()).collect() });
    assert_eq!(say("Glass transitions of polyester.", None), found(&[]));
    assert_eq!(say("The glass transition.", None), found(&["polyester"]));
    assert!(matches!(say("La transition vitreuse du polyester (glass transition).", None), Some(Explanation::Exact { .. })));
    assert_eq!(found(&["polyester"]).unwrap().json(false).to_string(),
               r#"{"kind":"translated","typed":"transition vitreuse","found":"glass transition","terms_missing":["polyester"]}"#);
}
