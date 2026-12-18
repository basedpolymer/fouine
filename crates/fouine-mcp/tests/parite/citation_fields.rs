//! CitationFieldsTests.swift : ce qu'un résultat dit pour être cité (moment, diapositive, image
//! incorporée, pertinence), et ce que la lecture d'une page porte.
use crate::support::*;
use fouine_core::{DocState, PageSource, PageText};
use serde_json::{Value, json};

/// Un PDF de la base ordinaire, un diaporama (deux diapositives, deux images lues par OCR) et une vidéo.
pub fn mixed() -> (Bench, i64, i64) {
    let b = Bench::new(Fixture { documents: 1, pages: 1, ..Default::default() });
    let w = b.writer();
    let deck = w.upsert_doc(&record("Users/essai/M2SU/cours.pptx", "M2SU", 9_000, 4, DocState::Extracted, None)).unwrap();
    w.replace_pages(deck, &[("titre du cours de genie", PageSource::Native), ("bilan de matiere du reacteur", PageSource::Native),
                            ("figure du reacteur scannee", PageSource::Ocr), ("schema du reacteur scanne", PageSource::Ocr)]
        .iter().zip(1..).map(|((t, s), p)| PageText { page: p, text: (*t).into(), source: *s }).collect::<Vec<_>>()).unwrap();
    let video = w.upsert_doc(&record("Users/essai/M2SU/solveur.mp4", "M2SU", 500_000, 1, DocState::Extracted, None)).unwrap();
    w.replace_pages(video, &[PageText { page: 1, source: PageSource::Transcript,
        text: "[00:01] Dans cette video je vais vous expliquer.\n\n[12:40] charger la commande soldeur dans le tableur.".into() }]).unwrap();
    (b, deck, video)
}

fn search(b: &Bench, args: Value) -> Value { call(&mut b.server(), "fouine_search", args) }
fn hits(r: &Value) -> Vec<Value> { structured(r)["hits"].as_array().unwrap().clone() }
fn read(b: &Bench, args: Value) -> Value { call(&mut b.server(), "fouine_read_page", args) }

#[test]
fn une_transcription_cite_son_moment_et_le_texte_le_dit() {
    let (b, _, video) = mixed();
    let r = search(&b, json!({"query": "soldeur", "limit": 5}));
    let h = &hits(&r)[0];
    assert_eq!(h["doc_id"], video);
    assert_eq!(h["time_seconds"], 12 * 60 + 40, "le marqueur qui PRÉCÈDE le mot trouvé");
    assert_eq!(h["source"], "transcript");
    assert!(text(&r).contains("p.1 (at 12:40)"), "{}", text(&r));
}

#[test]
fn sans_marqueur_dans_l_extrait_le_debut_de_la_page_prend_le_relais() {
    let (b, ..) = mixed();
    assert_eq!(hits(&search(&b, json!({"query": "video", "limit": 5, "snippet_words": 8})))[0]["time_seconds"], 1);
}

#[test]
fn une_page_non_transcrite_n_a_pas_la_cle() {
    let (b, ..) = mixed();
    let h = hits(&search(&b, json!({"query": "electrolyse", "limit": 5})));
    assert!(!h.is_empty() && h.iter().all(|h| h.get("time_seconds").is_none() && h.get("source").is_none()), "{h:?}");
}

#[test]
fn un_diaporama_distingue_ses_diapositives_de_ses_images() {
    let (b, deck, _) = mixed();
    let h = hits(&search(&b, json!({"query": "reacteur", "limit": 10})));
    let page = |p: u64| h.iter().find(|h| h["doc_id"] == deck && h["page"] == p).unwrap().clone();
    assert_eq!((page(2)["slide"].as_i64(), page(2).get("embedded_image")), (Some(2), None));
    assert_eq!((page(3)["embedded_image"].as_i64(), page(3).get("slide")), (Some(1), None), "la première image, et non « page 3 »");
    assert_eq!(page(3)["source"], "ocr", "le mot du filtre d'entrée");
}

#[test]
fn le_texte_dit_diapositive_et_image() {
    let (b, ..) = mixed();
    let t = text(&search(&b, json!({"query": "reacteur", "limit": 10}))).to_owned();
    assert!(t.contains("p.2 (slide 2)") && t.contains("p.3 (picture 1 in the file)") && t.contains("[ocr]"), "{t}");
}

#[test]
fn un_pdf_n_a_ni_diapositive_ni_image_incorporee() {
    let (b, ..) = mixed();
    assert!(hits(&search(&b, json!({"query": "electrolyse"}))).iter().all(|h| h.get("slide").is_none() && h.get("embedded_image").is_none()));
}

#[test]
fn chaque_hit_porte_sa_pertinence_relative() {
    let (b, ..) = mixed();
    let pct: Vec<i64> = hits(&search(&b, json!({"query": "reacteur", "limit": 10}))).iter().map(|h| h["relevance_pct"].as_i64().unwrap()).collect();
    assert_eq!(pct.iter().max(), Some(&100), "le mieux classé est la référence");
    assert!(pct.iter().all(|p| (0..=100).contains(p)));
}

#[test]
fn la_description_dit_toute_la_syntaxe_et_la_reserve_de_citation() {
    let d = fouine_mcp::tools::descriptor("fouine_search", false).unwrap()["description"].as_str().unwrap().to_owned();
    for f in ["name:X", "body:X", "path:X", "folder:X", "-folder:", "-ext:", "-name:", "-path:", "near:5", "prefix*", "fouine_read_page", "slide", "time"] {
        assert!(d.contains(f), "la description tait {f}");
    }
    assert!(!d.contains("link"), "sans --links, pas un mot sur un lien");
    assert!(fouine_mcp::tools::descriptor("fouine_search", true).unwrap()["description"].as_str().unwrap().contains("&page=N"));
}

#[test]
fn lire_une_diapositive_dit_que_c_en_est_une() {
    let (b, deck, _) = mixed();
    let slide = read(&b, json!({"doc_id": deck, "page": 2}));
    let s = structured(&slide);
    assert_eq!(s["slide"], 2);
    assert!(["embedded_image", "time_seconds", "page_label"].iter().all(|k| s.get(*k).is_none()), "{s}");
    let picture = read(&b, json!({"doc_id": deck, "page": 3}));
    assert_eq!((structured(&picture).get("slide"), structured(&picture)["embedded_image"].as_i64()), (None, Some(1)));
    assert!(text(&picture).starts_with(&format!("[{deck}] cours.pptx · p.3/4 · picture 1 in the file · ocr")), "{}", text(&picture));
}

#[test]
fn lire_une_transcription_donne_son_moment_et_un_lien_horodate() {
    let (b, _, video) = mixed();
    let page = read(&b, json!({"doc_id": video, "page": 1}));
    assert_eq!(structured(&page)["time_seconds"], 1);
    assert!(structured(&page).get("link").is_none(), "sans --links, pas de lien");
    let linked = call(&mut b.server_with(|o| o.links = true), "fouine_read_page", json!({"doc_id": video, "page": 1}));
    assert!(structured(&linked)["link"].as_str().unwrap().contains("&t=1"), "{linked}");
}

#[test]
fn la_lecture_ne_porte_que_ce_qui_change_sa_lecture() {
    let (b, deck, _) = mixed();
    let p = read(&b, json!({"doc_id": deck, "page": 2}));
    let mut keys: Vec<_> = structured(&p).as_object().unwrap().keys().cloned().collect();
    keys.sort();
    assert_eq!(keys, ["doc_id", "page", "page_count", "slide", "text"]);
    assert_eq!(structured(&p)["page_count"], 4);
}
