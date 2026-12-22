//! Le plan d'un livre, un chapitre entier, et l'image d'une page : rien de tout cela n'est au Swift.
use crate::support::*;
use fouine_core::{Chapter, DocMeta, DocState, Extraction, PageSource, PageText};
use serde_json::{Value, json};

/// Un livre de `pages` pages, trois chapitres (1, 11, 21) dont le premier a deux sections ; les
/// pages liminaires décalent les numéros imprimés de deux.
fn book(b: &Bench, folder: &str, pages: u32, chars: usize) -> i64 {
    let w = b.writer();
    let id = w.upsert_doc(&record(&format!("Users/essai/{folder}/livre.pdf"), folder, 1_000, 0, DocState::Discovered, None)).unwrap();
    let starts = [(1, 1, "Mesures"), (2, 2, "Balance"), (5, 2, "Thermomètre"), (11, 1, "Résultats"), (21, 1, "Annexes")];
    let text = |n: u32| {
        // « Résultats » ouvre sa page, « Thermomètre » commence au milieu de la sienne.
        let title = starts.iter().find(|s| s.0 == n).map_or("", |s| s.2);
        let before = if n == 5 { "la fin de la section d'avant ".repeat(20) } else { String::new() };
        format!("{before}{title}\nTexte de la page {n}. {}", "é\"".repeat(chars / 2))
    };
    let pages_of = (1..=pages).filter(|n| *n != 13).map(|page| PageText { page, text: text(page), source: PageSource::Native }).collect();
    let chapters = starts.iter().map(|(page, level, title)| Chapter { page: *page, level: *level, title: (*title).into() }).collect();
    let page_labels = (3..=pages).map(|n| (n, (n - 2).to_string())).collect();
    w.store_extraction(id, &Extraction { pages: pages_of, page_count: pages, ocr_candidates: vec![],
        meta: DocMeta { chapters, page_labels, ..Default::default() } }, 1).unwrap();
    id
}

fn shelf() -> (Bench, i64) {
    let b = Bench::empty();
    b.root("Livres");
    b.root("Personnel");
    let id = book(&b, "Livres", 30, 100);
    (b, id)
}

fn numbers(p: &Value) -> Vec<u64> { p["pages"].as_array().unwrap().iter().map(|p| p["page"].as_u64().unwrap()).collect() }

#[test]
fn the_plan_gives_numbered_chapters_with_the_printed_page() {
    let (b, id) = shelf();
    let mut s = b.server();
    let r = call(&mut s, "fouine_table_of_contents", json!({"doc_id": id}));
    let p = structured(&r);
    assert_eq!(p["chapters"].as_array().unwrap().len(), 5);
    assert_eq!(p["chapters"][3], json!({"chapter": 4, "level": 1, "title": "Résultats", "page": 11, "page_label": "9"}));
    assert!(p.get("rebuilt").is_none());
    assert!(text(&r).contains("\n  #3 Thermomètre · p.5 (printed \"3\")\n#4 Résultats · p.11 (printed \"9\")"), "{}", text(&r));
    // Les numéros sont ceux du plan entier, même quand on n'en demande que le premier niveau.
    let top = call(&mut s, "fouine_table_of_contents", json!({"doc_id": id, "levels": 1}));
    assert_eq!(structured(&top)["chapters"].as_array().unwrap().iter().map(|c| c["chapter"].as_u64().unwrap()).collect::<Vec<_>>(), [1, 4, 5]);
}

#[test]
fn a_rebuilt_plan_and_a_missing_one_say_so() {
    let b = Bench::new(Fixture { documents: 1, pages: 3, ..Default::default() });
    let mut s = b.server();
    let none = call(&mut s, "fouine_table_of_contents", json!({"doc_id": 1}));
    assert!(structured(&none)["note"].as_str().unwrap().contains("no table of contents"));
    assert!(refusal(&call(&mut s, "fouine_read_pages", json!({"doc_id": 1, "chapter": 1}))).contains("give first_page and last_page"));
    let w = b.writer();
    let doc = w.without_contents(1, 1).unwrap().remove(0);
    w.file_contents(&[(doc, vec![Chapter { page: 2, level: 1, title: "Retrouvé".into() }])]).unwrap();
    let r = call(&mut s, "fouine_table_of_contents", json!({"doc_id": 1}));
    assert_eq!(structured(&r)["rebuilt"], true);
    assert!(text(&r).contains("rebuilt by Fouine"));
}

#[test]
fn a_chapter_is_read_whole_with_its_sections() {
    let (b, id) = shelf();
    let mut s = b.server();
    let r = call(&mut s, "fouine_read_pages", json!({"doc_id": id, "chapter": 1}));
    let p = structured(&r);
    assert_eq!((numbers(p), p["last_page"].as_u64()), ((1..=10).collect(), Some(10)), "« Résultats » ouvre la page 11");
    assert!(p.get("next_cursor").is_none());
    assert_eq!((&p["pages"][0]["chapters"], &p["pages"][1]["chapters"]), (&json!(["Mesures"]), &json!(["Mesures", "Balance"])));
    assert!(p["pages"][2].get("chapters").is_none(), "redit seulement quand il change");
    // « Balance » finit en haut de la page où commence « Thermomètre ».
    assert_eq!(numbers(structured(&call(&mut s, "fouine_read_pages", json!({"doc_id": id, "chapter": 2})))), [2, 3, 4, 5]);
    let last = call(&mut s, "fouine_read_pages", json!({"doc_id": id, "chapter": 5}));
    assert_eq!(structured(&last)["last_page"], 30);
    let hole = call(&mut s, "fouine_read_pages", json!({"doc_id": id, "first_page": 12, "last_page": 14}));
    assert_eq!((numbers(structured(&hole)), &structured(&hole)["without_text"]), (vec![12, 14], &json!([13])));
    assert!(text(&hole).contains("no indexed text on p. 13"));
}

#[test]
fn a_long_run_comes_in_parts_that_lose_nothing() {
    let b = Bench::empty();
    b.root("Livres");
    // Une page qui déborde seule la réponse, puis des pages ordinaires.
    for chars in [70_000, 9_000] {
        let id = book(&b, "Livres", 30, chars);
        let mut s = b.server();
        let (mut got, mut args, mut rounds) = (std::collections::BTreeMap::<u64, String>::new(), json!({"doc_id": id, "chapter": 4}), 0);
        loop {
            let (r, size) = on_the_wire(&mut s, "fouine_read_pages", args.clone());
            assert!(size <= 60_500, "{size}");
            let p = structured(&r["result"]);
            for q in p["pages"].as_array().unwrap() { *got.entry(q["page"].as_u64().unwrap()).or_default() += q["text"].as_str().unwrap(); }
            rounds += 1;
            let Some(c) = p["next_cursor"].as_str() else { break };
            assert!(text(&r["result"]).contains("not the end: pages ") && p["next_page"].is_u64());
            args["cursor"] = c.into();
            assert!(rounds < 200);
        }
        let store = b.writer();
        let whole = (11..=20).filter(|n| *n != 13).map(|n| (u64::from(n), store.page_text(id, n).unwrap().unwrap())).collect();
        assert_eq!(got, whole);
        assert!(rounds > 1);
    }
}

#[test]
fn bad_requests_are_refused_in_words() {
    let (b, id) = shelf();
    let mut s = b.server();
    let mut no = |args: Value| refusal(&call(&mut s, "fouine_read_pages", args)).to_owned();
    for args in [json!({"doc_id": id}), json!({"doc_id": id, "chapter": 1, "first_page": 2}), json!({"doc_id": id, "last_page": 2})] {
        assert!(no(args).starts_with("give either chapter"));
    }
    assert_eq!(no(json!({"doc_id": id, "chapter": 9})), format!("no chapter #9 in document {id} (its table of contents has 5 lines, see fouine_table_of_contents)"));
    assert_eq!(no(json!({"doc_id": id, "first_page": 31})), format!("no page 31 in document {id} (it has 30 pages)"));
    assert_eq!(no(json!({"doc_id": id, "first_page": 9, "last_page": 3})), "last_page 3 comes before first_page 9");
}

#[test]
fn outside_the_scope_a_document_has_neither_plan_nor_pages_nor_picture() {
    let (b, _) = shelf();
    let hidden = book(&b, "Personnel", 30, 10);
    let mut s = b.server_with(|o| { o.folders = vec!["Livres".into()]; o.page_images = Some("/bin/false".into()); });
    for (tool, args) in [("fouine_table_of_contents", json!({})), ("fouine_read_pages", json!({"chapter": 1})), ("fouine_page_image", json!({"page": 1}))] {
        let mut ask = |id: i64| { let mut a = args.clone(); a["doc_id"] = id.into(); refusal(&call(&mut s, tool, a)).replace(&id.to_string(), "N") };
        assert_eq!(ask(hidden), ask(9_999), "{tool}");
    }
}

#[test]
fn the_picture_of_a_page_does_not_exist_unless_allowed() {
    let (b, id) = shelf();
    let list = |s: &mut fouine_mcp::Server| ask(s, r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#).to_string();
    let hello = |s: &mut fouine_mcp::Server| ask(s, r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}"#).to_string();
    let mut s = b.server();
    assert!(!list(&mut s).contains("page_image") && !hello(&mut s).contains("picture"));
    let e = raw_call(&mut s, "fouine_page_image", json!({"doc_id": id, "page": 1}));
    assert!(e["error"]["message"].as_str().unwrap().contains("unknown tool") && !e["error"]["message"].as_str().unwrap().ends_with("page_image"));
    let mut s = b.server_with(|o| o.page_images = Some("/bin/false".into()));
    assert!(list(&mut s).contains("fouine_page_image") && hello(&mut s).contains("or the picture of one page"));
    // Le fichier n'est plus là : dit en mots, et le texte reste lisible.
    assert!(refusal(&call(&mut s, "fouine_page_image", json!({"doc_id": id, "page": 1}))).starts_with("cannot draw this page: "));
}

/// Des milliers de pages sans texte, ou des chapitres emboîtés aux titres sans fin, laissent à la page
/// moins de place que ce qui la décrit : la réponse s'arrête, et la suivante avance.
#[test]
fn a_page_described_by_more_than_the_room_left_still_ends() {
    let b = Bench::empty();
    b.root("Livres");
    let w = b.writer();
    let add = |name: &str, page: u32, chapters: Vec<Chapter>| {
        let id = w.upsert_doc(&record(&format!("Users/essai/Livres/{name}.pdf"), "Livres", 1_000, 0, DocState::Discovered, None)).unwrap();
        w.store_extraction(id, &Extraction { pages: vec![PageText { page, text: "le seul texte".into(), source: PageSource::Native }], page_count: page,
            ocr_candidates: vec![], meta: DocMeta { chapters, ..Default::default() } }, 1).unwrap();
        id
    };
    let long = "x".repeat(300);
    let blank = add("vide", 2_401, vec![Chapter { page: 1, level: 1, title: long.clone() }]);
    let deep = add("profond", 1, (1..=120).map(|level| Chapter { page: 1, level, title: long.clone() }).collect());
    let (send, receive) = std::sync::mpsc::channel();
    let mut s = b.server();
    std::thread::spawn(move || for id in [blank, deep] {
        let mut args = json!({"doc_id": id, "first_page": 1});
        for _ in 0..3 {
            let r = call(&mut s, "fouine_read_pages", args.clone());
            let p = structured(&r);
            if !p["pages"].as_array().unwrap().is_empty() { send.send((id, p["pages"][0]["text"].clone())).unwrap(); break }
            args["cursor"] = p["next_cursor"].clone();
        }
    });
    for id in [blank, deep] {
        assert_eq!(receive.recv_timeout(std::time::Duration::from_secs(30)).expect("sans fin"), (id, json!("le seul texte")));
    }
}
