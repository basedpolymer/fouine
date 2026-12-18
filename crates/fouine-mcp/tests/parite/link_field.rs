//! LinkFieldTests.swift : les liens `fouine://`, sous `--links` seulement.
use crate::support::*;
use fouine_core::deeplink::{DeepLink, Target};
use fouine_core::query::entry::DocumentEntry;
use fouine_core::{DocState, DocumentListing, PageSource, PageText};
use serde_json::{Value, json};

fn readable(v: &Value) -> DeepLink { DeepLink::parse(v.as_str().expect("un lien")).expect("un lien relisible") }

/// Un vrai dossier sous une racine : son volume est monté, le lien porte le chemin absolu.
#[test]
fn the_link_uses_the_absolute_path_when_the_volume_is_mounted() {
    let b = Bench::empty();
    b.root("Livres");
    let dir = b.dir.path().join("racines/Livres");
    std::fs::write(dir.join("document.pdf"), "x").unwrap();
    let r = fouine_core::volumes::resolve(&dir.join("document.pdf")).unwrap();
    let w = b.writer();
    let id = w.upsert_doc(&fouine_core::DocRecord { vol_uuid: r.volume.uuid.clone(), ..record(&r.rel_path, "Livres", 1, 1, DocState::Extracted, None) }).unwrap();
    w.replace_pages(id, &[PageText { page: 1, text: "electrolyse".into(), source: PageSource::Native }]).unwrap();
    let s = call(&mut b.server_with(|o| o.links = true), "fouine_search", json!({"query": "electrolyse"}));
    let d = &structured(&s)["documents"][id.to_string()];
    assert!(d.get("unmounted").is_none(), "{d}");
    assert!(d["link"].as_str().unwrap().starts_with("fouine://open?path="), "{d}");
    assert_eq!(readable(&d["link"]), DeepLink::Open { target: Target::Path(d["path"].as_str().unwrap().into()), page: None, query: None, time: None });
}

#[test]
fn the_link_falls_back_to_the_document_when_the_volume_is_away() {
    let b = Bench::new(Fixture { documents: 1, ..Default::default() });
    let s = call(&mut b.server_with(|o| o.links = true), "fouine_search", json!({"query": "electrolyse"}));
    let d = &structured(&s)["documents"]["1"];
    assert_eq!((d["unmounted"].as_bool(), d["path"].as_str(), d["link"].as_str()),
               (Some(true), Some("Users/essai/Livres/document-1.pdf"), Some("fouine://open?doc=1")));
}

/// Sans ligne en base, le document se désigne encore par son numéro.
#[test]
fn a_missing_document_row_still_produces_a_document_link() {
    assert_eq!(DeepLink::open(None, 9, None).to_string(), "fouine://open?doc=9");
}

#[test]
fn a_document_listing_links_without_a_page() {
    let row = DocumentListing { id: 4, vol_uuid: "TEST-VOL".into(), rel_path: "Users/essai/Livres/document.pdf".into(), ext: "pdf".into(),
                                top_folder: "Livres".into(), n_pages: 3, mtime: 1_700_000_000.0, state: DocState::Extracted, err: None, doc_date: None };
    let e = DocumentEntry::new(&row, None, 0, true);
    assert_eq!((e.json["link"].as_str(), e.json["unmounted"].as_bool()), (Some("fouine://open?doc=4"), Some(true)));
}

#[test]
fn under_links_each_document_of_a_search_carries_a_readable_link() {
    let b = Bench::new(Fixture::default());
    let s = call(&mut b.server_with(|o| o.links = true), "fouine_search", json!({"query": "electrolyse", "limit": 3}));
    let docs = structured(&s)["documents"].as_object().unwrap().clone();
    assert!(!docs.is_empty());
    for (id, d) in &docs {
        assert_eq!(readable(&d["link"]), DeepLink::Open { target: Target::Doc(id.parse().unwrap()), page: None, query: None, time: None });
    }
    assert!(structured(&s)["hits"].as_array().unwrap().iter().all(|h| h.get("link").is_none()));
    assert!(text(&s).contains("  link: fouine://open?doc=1"));
}

#[test]
fn without_links_no_tool_carries_one() {
    let b = Bench::new(Fixture::default());
    let mut s = b.server();
    for (tool, args) in [("fouine_search", json!({"query": "electrolyse", "limit": 3})), ("fouine_read_page", json!({"doc_id": 1, "page": 2})),
                         ("fouine_list_documents", json!({}))] {
        assert!(!call(&mut s, tool, args).to_string().contains("fouine://"), "{tool}");
    }
}

#[test]
fn under_links_read_page_carries_the_link_of_the_page() {
    let b = Bench::new(Fixture::default());
    let r = call(&mut b.server_with(|o| o.links = true), "fouine_read_page", json!({"doc_id": 1, "page": 2, "context_pages": 1}));
    assert_eq!(structured(&r)["link"], "fouine://open?doc=1&page=2");
    assert_eq!(text(&r).lines().nth(1), Some("link: fouine://open?doc=1&page=2"), "{}", text(&r));
}

#[test]
fn under_links_list_documents_carries_a_link_without_a_page() {
    let b = Bench::new(Fixture::default());
    let r = call(&mut b.server_with(|o| o.links = true), "fouine_list_documents", json!({}));
    let links: Vec<_> = structured(&r)["documents"].as_array().unwrap().iter().map(|d| d["link"].as_str().unwrap().to_owned()).collect();
    assert_eq!(links, ["fouine://open?doc=1", "fouine://open?doc=2"]);
}
