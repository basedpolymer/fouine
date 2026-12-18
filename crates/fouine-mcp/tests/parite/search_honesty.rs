//! SearchHonestyTests.swift : une recherche élargie ou approchée le dit, et le canal des noms obéit
//! aux mêmes filtres que les pages.
use crate::support::*;
use fouine_core::query::advice::QUORUM;
use fouine_core::{DocState, PageSource, PageText};
use serde_json::{Value, json};

fn search(b: &Bench, args: Value) -> Value { structured(&call(&mut b.server(), "fouine_search", args)).clone() }

#[test]
fn un_hit_de_quorum_n_annonce_plus_exact() {
    let b = Bench::new(Fixture { page_chars: 200, ..Default::default() });
    let p = search(&b, json!({"query": "electrolyse enthalpie chimique introuvable", "limit": 5}));
    assert_eq!(p["quorum"], true, "moins de dix pages portent tous les mots");
    let hits = p["hits"].as_array().unwrap();
    assert!(!hits.is_empty());
    for h in hits {
        let why = &h["why"];
        assert_eq!(why["kind"], "partial", "{why}");
        assert!(why.get("terms_missing").is_none(), "un extrait ne prouve aucune absence");
        assert!(!why["terms_found"].as_array().unwrap().contains(&json!("introuvable")), "{why}");
    }
    assert!(p["note"].as_str().unwrap().contains(QUORUM));
}

#[test]
fn rien_n_est_approche_et_la_cle_est_absente() {
    let p = search(&Bench::new(Fixture::default()), json!({"query": "electrolyse"}));
    assert!(["fuzzy_expanded", "quorum", "name_matches"].iter().all(|k| p.get(*k).is_none()), "{p}");
}

#[test]
fn une_orthographe_approchee_est_annoncee_et_expliquee() {
    let b = Bench::new(Fixture { documents: 1, pages: 1, ..Default::default() });
    b.writer().warm_vocabulary().unwrap();
    let p = search(&b, json!({"query": "electrolyze", "limit": 5}));
    assert_eq!(p["fuzzy_expanded"], true, "{p}");
    let h = &p["hits"][0];
    assert_eq!((h["fuzzy_distance"].as_i64(), h["why"]["kind"].as_str(), h["why"]["found"].as_str()), (Some(1), Some("fuzzy"), Some("electrolyse")));
}

#[test]
fn le_canal_des_noms_obeit_au_filtre_de_provenance() {
    let b = Bench::new(Fixture { documents: 1, pages: 1, ..Default::default() });
    let w = b.writer();
    let video = w.upsert_doc(&record("Users/essai/M2SU/document filme.mp4", "M2SU", 500, 1, DocState::Extracted, None)).unwrap();
    w.replace_pages(video, &[PageText { page: 1, text: "[00:01] electrolyse expliquee en video".into(), source: PageSource::Transcript }]).unwrap();
    let mut all: Vec<i64> = search(&b, json!({"query": "document", "limit": 5}))["name_matches"].as_array().unwrap().iter().map(|v| v.as_i64().unwrap()).collect();
    all.sort();
    assert_eq!(all, [1, video]);
    assert_eq!(search(&b, json!({"query": "document", "limit": 5, "source": "transcript"}))["name_matches"], json!([video]),
               "un PDF sans page de parole ne répond pas à une requête qui n'en veut que");
}

#[test]
fn le_canal_des_noms_obeit_aussi_a_la_date() {
    let b = Bench::new(Fixture { documents: 1, pages: 1, ..Default::default() });
    assert!(search(&b, json!({"query": "document", "limit": 5, "since": "2030-01-01"})).get("name_matches").is_none());
}
