//! SearchParametersTests.swift : les paramètres de `fouine_search` et ce qu'ils changent.
use crate::support::*;
use serde_json::{Value, json};

fn payload(b: &Bench, args: Value) -> Value { structured(&call(&mut b.server(), "fouine_search", args)).clone() }
fn snippet(b: &Bench, args: Value) -> String { payload(b, args)["hits"][0]["snippet"].as_str().unwrap_or_default().to_owned() }

#[test]
fn since_ecarte_les_documents_plus_anciens() {
    let b = Bench::new(Fixture::default());
    assert_eq!(payload(&b, json!({"query": "electrolyse", "since": "2020-01-01", "limit": 50}))["total_pages"], 6);
    assert_eq!(payload(&b, json!({"query": "electrolyse", "since": "2030-01-01", "limit": 50}))["total_pages"], 0);
}

#[test]
fn une_date_mal_formee_est_refusee_en_disant_le_format() {
    let b = Bench::new(Fixture::default());
    let r = raw_call(&mut b.server(), "fouine_search", json!({"query": "electrolyse", "since": "14/11/2023"}));
    assert!(r.get("error").is_none(), "une erreur d'outil, pas une -32602");
    assert!(refusal(&r["result"]).contains("YYYY-MM-DD"));
}

#[test]
fn fuzzy_off_ne_rend_plus_les_orthographes_proches() {
    let b = Bench::new(Fixture::default());
    b.writer().warm_vocabulary().unwrap();
    let auto = payload(&b, json!({"query": "electrolyze", "limit": 50}));
    assert_eq!(auto["fuzzy_expanded"], true, "en `auto`, la faute de frappe est rattrapée");
    assert!(!auto["hits"].as_array().unwrap().is_empty());
    let off = payload(&b, json!({"query": "electrolyze", "limit": 50, "fuzzy": "off"}));
    assert!(off["hits"].as_array().unwrap().is_empty() && off.get("fuzzy_expanded").is_none(), "{off}");
}

#[test]
fn une_facette_compte_les_resultats_par_dimension() {
    let b = Bench::new(Fixture::default());
    assert_eq!(payload(&b, json!({"query": "electrolyse", "limit": 50, "facet": "ext"}))["facets"], json!({"ext": {"pdf": 6}}));
    assert!(payload(&b, json!({"query": "electrolyse"})).get("facets").is_none());
}

#[test]
fn les_deux_annees_sont_deux_facettes_distinctes() {
    assert_ne!(fouine_core::FacetKey::from_name("modified_year"), fouine_core::FacetKey::from_name("doc_year"));
    let b = Bench::new(Fixture::default());
    let f = payload(&b, json!({"query": "electrolyse", "limit": 50, "facet": "modified_year"}));
    assert_eq!(f["facets"]["modified_year"].as_object().unwrap().values().map(|v| v.as_i64().unwrap()).sum::<i64>(), 6);
}

#[test]
fn les_chemins_sont_par_document_et_pas_par_hit() {
    let b = Bench::new(Fixture::default());
    let p = payload(&b, json!({"query": "electrolyse", "limit": 10}));
    let mut keys: Vec<String> = p["hits"].as_array().unwrap().iter().flat_map(|h| h.as_object().unwrap().keys().cloned()).collect();
    keys.sort();
    keys.dedup();
    assert_eq!(keys, ["doc_id", "page", "relevance_pct", "snippet"], "un champ absent vaut sa valeur ordinaire");
    let docs = p["documents"].as_object().unwrap();
    assert_eq!(docs.keys().collect::<Vec<_>>(), ["1", "2"]);
    let d = &docs["1"];
    assert_eq!((d["path"].as_str(), d["unmounted"].as_bool(), d["pages"].as_i64()), (Some("Users/essai/Livres/document-1.pdf"), Some(true), Some(3)));
    assert!(d.get("link").is_none(), "sans --links, pas de lien");
}

#[test]
fn compact_n_existe_plus() {
    let b = Bench::new(Fixture::default());
    assert!(raw_call(&mut b.server(), "fouine_search", json!({"query": "electrolyse", "compact": true})).get("error").is_some());
}

#[test]
fn snippet_words_elargit_l_extrait() {
    let b = Bench::new(Fixture { documents: 1, pages: 1, page_chars: 3_000, ..Default::default() });
    let len = |n: u64| snippet(&b, json!({"query": "electrolyse", "limit": 1, "snippet_words": n})).chars().count();
    assert!(len(64) > len(8));
}

#[test]
fn les_marqueurs_d_extrait_suivent_le_parametre() {
    let b = Bench::new(Fixture::default());
    assert!(snippet(&b, json!({"query": "electrolyse", "limit": 1})).contains("«electrolyse»"));
    assert!(snippet(&b, json!({"query": "electrolyse", "limit": 1, "marks": "brackets"})).contains("[electrolyse]"));
    assert!(snippet(&b, json!({"query": "electrolyse", "limit": 1, "marks": "asterisks"})).contains("**electrolyse**"));
    let bare = snippet(&b, json!({"query": "electrolyse", "limit": 1, "marks": "none"}));
    assert!(!bare.contains('«') && bare.contains("electrolyse"), "{bare}");
}

#[test]
fn le_curseur_refuse_un_autre_jeu_de_parametres() {
    let b = Bench::new(Fixture::default());
    let mut s = b.server();
    let c = structured(&call(&mut s, "fouine_search", json!({"query": "electrolyse", "limit": 2, "marks": "brackets"})))["next_cursor"].as_str().unwrap().to_owned();
    let e = raw_call(&mut s, "fouine_search", json!({"query": "electrolyse", "limit": 2, "cursor": c}));
    assert_eq!(e["error"]["data"]["reason"], "cursor does not match these arguments");
}

#[test]
fn le_message_d_une_enumeration_dit_ses_valeurs() {
    let b = Bench::new(Fixture::default());
    let e = raw_call(&mut b.server(), "fouine_search", json!({"query": "electrolyse", "source": "scanne"}));
    assert_eq!(e["error"]["message"], "Invalid params: fouine_search.source must be one of native, ocr, transcript");
    assert_eq!(e["error"]["data"]["reason"], "fouine_search.source must be one of native, ocr, transcript");
}

#[test]
fn chaque_enumeration_dit_son_type() {
    let schema = fouine_mcp::tools::input_schema("fouine_search").unwrap();
    let props = schema["properties"].as_object().unwrap();
    let mut enums: Vec<&String> = props.iter().filter(|(_, v)| v.get("enum").is_some()).map(|(k, _)| k).collect();
    enums.sort();
    assert_eq!(enums, ["facet", "fuzzy", "marks", "source"]);
    let facet: Vec<&str> = props["facet"]["enum"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
    assert_eq!(facet.first(), Some(&"doc_year"));
    assert!(!facet.contains(&"year"));
    assert!(enums.iter().all(|k| props[k.as_str()]["type"] == "string"));
}
