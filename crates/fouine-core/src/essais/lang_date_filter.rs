//! `LangDateFilterTests.swift` : facette « Langue », filtres `langs` et `modified_after`, bornes
//! de date. De vraies requêtes : les totaux bougent avec eux.
use super::*;
use crate::query::{UNDETERMINED_LANGUAGE, dates};
use jiff::{civil::date, tz::TimeZone};
use std::collections::{BTreeSet, HashMap};

/// 2022-01-01, 2024-01-01 et 2026-01-01 à minuit UTC.
const Y2022: f64 = 1_640_995_200.0;
const Y2024: f64 = 1_704_067_200.0;
const Y2026: f64 = 1_767_225_600.0;

struct Corpus { db: TempDb, fr: i64, en: i64, inconnu: i64 }

fn fixture() -> Corpus {
    let db = db();
    let fr = add_doc(&db, "Users/a/Livres/chimie.pdf", "pdf", "Livres", Y2022, Some("fr"));
    let en = add_doc(&db, "Users/a/Livres/chemistry.pdf", "pdf", "Livres", Y2024, Some("en"));
    let inconnu = add_doc(&db, "Users/a/Cours/notes.txt", "txt", "Cours", Y2026, None);
    set_pages(&db, fr, &[(1, "enthalpie libre.")]);
    set_pages(&db, en, &[(1, "enthalpie of formation.")]);
    set_pages(&db, inconnu, &[(1, "enthalpie ?")]);
    Corpus { db, fr, en, inconnu }
}

fn langs(l: &[&str]) -> SearchQuery { SearchQuery { langs: l.iter().map(|s| s.to_string()).collect(), ..q("enthalpie") } }
fn facet(db: &Store, query: &SearchQuery, key: FacetKey) -> HashMap<String, i64> { db.facets(query, key).unwrap().into_iter().collect() }

#[test]
fn facette_langue_compte_les_trois_valeurs() {
    let c = fixture();
    assert_eq!(facet(&c.db, &q("enthalpie"), FacetKey::Lang),
               HashMap::from([("fr".into(), 1), ("en".into(), 1), (UNDETERMINED_LANGUAGE.into(), 1)]));
}

#[test]
fn filtre_langue_est_une_vraie_requete() {
    let c = fixture();
    let r = c.db.search(&langs(&["fr"])).unwrap();
    assert_eq!((docs_of(&r), r.total_pages, r.total_docs), (vec![c.fr], 1, 1));
}

#[test]
fn filtre_langue_plusieurs_valeurs() {
    let c = fixture();
    let found: BTreeSet<i64> = docs_of(&c.db.search(&langs(&["fr", "en"])).unwrap()).into_iter().collect();
    assert_eq!(found, BTreeSet::from([c.fr, c.en]));
}

#[test]
fn filtre_langue_indeterminee_attrape_les_documents_sans_langue() {
    let c = fixture();
    assert_eq!(docs_of(&c.db.search(&langs(&[UNDETERMINED_LANGUAGE])).unwrap()), [c.inconnu]);
}

#[test]
fn filtre_langue_ignore_la_casse() {
    let c = fixture();
    assert_eq!(docs_of(&c.db.search(&langs(&["FR"])).unwrap()), [c.fr]);
}

#[test]
fn modified_after_filtre_sur_la_date_du_document() {
    let c = fixture();
    let r = c.db.search(&SearchQuery { modified_after: Some(Y2024), ..q("enthalpie") }).unwrap();
    assert_eq!(sorted(&docs_of(&r)), sorted(&[c.en, c.inconnu]));
    assert_eq!(r.total_pages, 2);
    assert_eq!(docs_of(&c.db.search(&SearchQuery { modified_after: Some(Y2024 + 1.0), ..q("enthalpie") }).unwrap()), [c.inconnu]);
}

#[test]
fn modified_after_nil_ne_filtre_rien() {
    let c = fixture();
    assert_eq!(c.db.search(&SearchQuery { modified_after: None, ..q("enthalpie") }).unwrap().total_docs, 3);
}

#[test]
fn langue_date_dossier_extension_se_combinent() {
    let c = fixture();
    let mut query = SearchQuery { folders: vec!["Livres".into()], exts: vec!["pdf".into()], modified_after: Some(Y2024),
                                  ..langs(&["fr", "en"]) };
    assert_eq!(docs_of(&c.db.search(&query).unwrap()), [c.en]);
    query.langs = vec!["fr".into()];
    assert_eq!(c.db.search(&query).unwrap().total_pages, 0);
}

#[test]
fn les_facettes_suivent_les_nouveaux_filtres() {
    let c = fixture();
    let dated = SearchQuery { modified_after: Some(Y2024), ..q("enthalpie") };
    assert_eq!(facet(&c.db, &dated, FacetKey::Lang), HashMap::from([("en".into(), 1), (UNDETERMINED_LANGUAGE.into(), 1)]));
    assert_eq!(c.db.facets(&langs(&["fr"]), FacetKey::Folder).unwrap().into_iter().map(|f| f.0).collect::<Vec<_>>(), ["Livres"]);
}

fn paris() -> TimeZone { TimeZone::get("Europe/Paris").unwrap() }
fn paris_midnight(y: i16, m: i8, d: i8) -> f64 { date(y, m, d).to_zoned(paris()).unwrap().timestamp().as_second() as f64 }

#[test]
fn debut_d_annee_civile() {
    let july = date(2026, 7, 14);
    assert_eq!(dates::start_of_year_in(july, 0, &paris()), Some(paris_midnight(2026, 1, 1)));
    assert_eq!(dates::start_of_year_in(july, 4, &paris()), Some(paris_midnight(2022, 1, 1)));
}

#[test]
fn debut_de_journee_iso() {
    assert_eq!(dates::start_of_day_in("2026-03-01", &paris()), Some(paris_midnight(2026, 3, 1)));
    for mauvais in ["2026-3-1", "01/03/2026", "2026-02-30", "hier", "", "2026-13-01", "2026-03-01T12:00:00"] {
        assert_eq!(dates::start_of_day_in(mauvais, &paris()), None, "{mauvais}");
    }
}

#[test]
fn comptage_par_document_suit_les_filtres() {
    let c = fixture();
    assert_eq!(c.db.matched_page_counts(&langs(&["fr"])).unwrap(), HashMap::from([(c.fr, 1)]));
}
