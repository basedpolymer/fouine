//! Le serveur par le vrai chemin, ce que les essais de parité (`tests/parite`) ne couvrent pas déjà.
mod support;
use fouine_core::{DocState, PageSource, PageText};
use serde_json::{Value, json};
use support::*;

const LIST: &str = r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#;

// --- Le catalogue.

#[test]
fn le_catalogue_n_a_que_des_outils_qui_lisent() {
    let b = Bench::new(Fixture::default());
    let tools = ask(&mut b.server(), LIST)["result"]["tools"].clone();
    let names: Vec<_> = tools.as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["fouine_search", "fouine_read_page", "fouine_table_of_contents", "fouine_read_pages", "fouine_list_documents", "fouine_status"]);
    for t in tools.as_array().unwrap() {
        let a = &t["annotations"];
        assert!(a["readOnlyHint"] == true && a["destructiveHint"] == false && a["idempotentHint"] == true && a["openWorldHint"] == false, "{t}");
        assert_eq!(a["title"], t["title"], "le titre annoté est celui de l'outil");
        assert!(t["inputSchema"].get("$schema").is_none() && t["outputSchema"]["$schema"].is_string());
    }
    let search = tools[0]["description"].as_str().unwrap();
    for f in ["name:X", "body:X", "path:X", "folder:X", "-folder:", "-ext:", "-name:", "-path:", "near:5", "prefix*", "fouine_read_page", "slide", "time"] {
        assert!(search.contains(f), "{f}");
    }
    assert!(!search.contains("link"));
    let linked = ask(&mut b.server_with(|o| o.links = true), LIST)["result"]["tools"][0]["description"].clone();
    assert!(linked.as_str().unwrap().contains("&page=N"));
}

// --- Le périmètre (`--folders`).

/// Deux documents dans chacune de trois racines.
fn scoped(per_folder: usize) -> Bench {
    let b = Bench::empty();
    for label in ["Livres", "M2SU", "Personnel"] { b.root(label); }
    let w = b.writer();
    for label in ["Livres", "M2SU", "Personnel"] {
        for n in 1..=per_folder {
            let id = w.upsert_doc(&record(&format!("Users/essai/{label}/doc-{n}.pdf"), label, 1_000, 2, DocState::Extracted, None)).unwrap();
            w.replace_pages(id, &[1, 2].map(|p| PageText { page: p, text: format!("electrolyse page {p} de {label}"), source: PageSource::Native })).unwrap();
        }
    }
    b
}

#[test]
fn la_recherche_et_la_lecture_ignorent_ce_qui_est_hors_du_perimetre() {
    let b = scoped(1);
    let w = b.writer();
    w.set_doc_language(1, Some("fr")).unwrap();
    w.set_doc_language(3, Some("de")).unwrap();
    let mut s = b.server_with(|o| o.folders = vec!["Livres".into()]);
    let p = call(&mut s, "fouine_search", json!({"query": "electrolyse", "limit": 50}));
    let docs = structured(&p)["documents"].as_object().unwrap();
    assert!(!docs.is_empty() && docs.values().all(|d| d["path"].as_str().unwrap().contains("/Livres/")), "{p}");
    let m = call(&mut s, "fouine_search", json!({"query": "electrolyse", "folder": "Personnel"}));
    assert!(refusal(&m).contains("Personnel") && refusal(&m).contains("Livres") && !refusal(&m).contains("M2SU"));
    let l = call(&mut s, "fouine_search", json!({"query": "electrolyse", "lang": "de"}));
    assert_eq!(refusal(&l).split("languages in this index: ").nth(1), Some("fr"));
    assert!(!structured(&call(&mut s, "fouine_search", json!({"query": "electrolyse", "lang": "fr"})))["hits"].as_array().unwrap().is_empty());
    let d = call(&mut s, "fouine_search", json!({"query": "electrolyse", "doc_ids": [3]}));
    assert!(refusal(&d).contains("unknown document id(s): 3"));
    // Mot pour mot le refus d'un identifiant inexistant.
    let hidden = call(&mut s, "fouine_read_page", json!({"doc_id": 3, "page": 1}));
    let missing = call(&mut s, "fouine_read_page", json!({"doc_id": 9999, "page": 1}));
    assert_eq!(refusal(&hidden).replace('3', "N"), refusal(&missing).replace("9999", "N"));
}

#[test]
fn la_liste_du_perimetre_compte_juste_et_pagine_sans_perte() {
    let b = scoped(3);
    let mut s = b.server_with(|o| o.folders = vec!["Livres".into(), "M2SU".into()]);
    let all = call(&mut s, "fouine_list_documents", json!({"limit": 50}));
    assert_eq!((structured(&all)["documents"].as_array().unwrap().len(), &structured(&all)["total"]), (6, &json!(6)));
    let (mut seen, mut args) = (vec![], json!({"limit": 2}));
    for _ in 0..5 {
        let p = call(&mut s, "fouine_list_documents", args.clone());
        seen.extend(structured(&p)["documents"].as_array().unwrap().iter().map(|d| d["path"].as_str().unwrap().to_owned()));
        let Some(next) = structured(&p)["next_cursor"].as_str() else { break };
        args = json!({"limit": 2, "cursor": next});
    }
    let mut sorted = seen.clone();
    sorted.sort();
    assert_eq!((seen.len(), &seen), (6, &sorted));
    assert!(!seen.iter().any(|p| p.contains("/Personnel/")));
    let out = call(&mut s, "fouine_list_documents", json!({"folder": "Personnel"}));
    assert!(refusal(&out).contains("unknown folder “Personnel”") && !refusal(&out).contains("Personnel,"));
}

// --- Une page sans texte.

#[test]
fn une_page_sans_texte_est_un_succes_qui_dit_ou_regarder() {
    let b = Bench::new(Fixture { documents: 1, pages: 1, ..Default::default() });
    let w = b.writer();
    let id = w.upsert_doc(&record("Users/essai/Livres/scan.pdf", "Livres", 1, 3, DocState::Extracted, None)).unwrap();
    w.replace_pages(id, &[PageText { page: 1, text: "couverture".into(), source: PageSource::Native }]).unwrap();
    let r = call(&mut b.server(), "fouine_read_page", json!({"doc_id": id, "page": 2, "context_pages": 1}));
    assert_eq!((structured(&r)["text"].as_str(), structured(&r)["note"].as_str()), (Some(""), Some(fouine_core::reading::ASSISTANT_MISSING)));
    assert!(text(&r).contains("(see fouine_status.ocr_queue)") && !text(&r).contains("fouine status`"));
    let long = Bench::new(Fixture { documents: 1, pages: 1, page_chars: 900, ..Default::default() });
    let t = call(&mut long.server(), "fouine_read_page", json!({"doc_id": 1, "page": 1, "max_chars": 200}));
    assert!(text(&t).ends_with("characters left: offset=200)"), "{}", text(&t));
}

// --- Les paramètres de la recherche, et les refus qui nomment ce qui existe.

#[test]
fn une_requete_refusee_est_une_erreur_d_outil() {
    let b = Bench::new(Fixture::default());
    let mut s = b.server();
    let r = call(&mut s, "fouine_search", json!({"query": "azote OR carbone"}));
    assert!(refusal(&r).starts_with("fouine_search.query: “OR” is a search operator"), "{r}");
    for q in ["-electrolyse", "spe*", "type:pdf azote", "   "] {
        assert!(refusal(&call(&mut s, "fouine_search", json!({"query": q}))).starts_with("fouine_search.query: "), "{q}");
    }
    // En minuscules, ce sont des mots ordinaires.
    assert!(call(&mut s, "fouine_search", json!({"query": "or"})).get("isError").is_none());
    let d = call(&mut s, "fouine_search", json!({"query": "electrolyse", "since": "31/01/2025"}));
    assert_eq!(refusal(&d), "fouine_search.since: write the date as YYYY-MM-DD (for example 2025-01-31)");
    assert_eq!(structured(&call(&mut s, "fouine_search", json!({"query": "electrolyse", "since": "2024-01-01"})))["total_pages"], 0);
    assert_eq!(structured(&call(&mut s, "fouine_search", json!({"query": "electrolyse", "since": "2023-01-01"})))["total_pages"], 6);
    let unknown = call(&mut s, "fouine_search", json!({"query": "electrolyse", "doc_ids": [999_999]}));
    assert_eq!(refusal(&unknown), "fouine_search: unknown document id(s): 999999 — use fouine_list_documents to find the right ones");
    // Sans racine ni langue connues, rien à contredire : les filtres passent.
    assert_eq!(structured(&call(&mut s, "fouine_search", json!({"query": "electrolyse", "folder": "X", "lang": "xx"})))["total_pages"], 0);
    let e = ask(&mut s, r#"{"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"fouine_search","arguments":{"query":"a","source":"scan"}}}"#);
    assert_eq!(refusal(&e["result"]), "fouine_search.source must be one of native, ocr, transcript");
    // Aucun fichier de ce type : zéro résultat se lirait « rien sur le sujet ».
    let absent = call(&mut s, "fouine_search", json!({"query": "electrolyse ext:djvu"}));
    assert_eq!(refusal(&absent), "fouine_search: no “djvu” file in this index — it holds: pdf");
    assert_eq!(refusal(&call(&mut s, "fouine_list_documents", json!({"ext": ".DJVU"}))), "fouine_list_documents: no “DJVU” file in this index — it holds: pdf");
    // Deux types s'additionnent : un seul présent suffit.
    assert_eq!(structured(&call(&mut s, "fouine_search", json!({"query": "electrolyse ext:djvu", "ext": "PDF"})))["total_pages"], 6);
}

/// « Refaire l'index » met un autre fichier au même chemin pendant que l'assistant travaille.
#[test]
fn un_index_remplace_se_rouvre() {
    let b = Bench::new(Fixture::default());
    let mut s = b.server();
    let pages = |s: &mut fouine_mcp::Server, q: &str| structured(&call(s, "fouine_search", json!({"query": q})))["total_pages"].clone();
    assert_eq!(pages(&mut s, "electrolyse"), 6);
    for end in ["", "-wal", "-shm"] { let _ = std::fs::remove_file(format!("{}{end}", b.db().display())); }
    assert!(refusal(&call(&mut s, "fouine_search", json!({"query": "electrolyse"}))).contains("no Fouine index"), "effacé, pas encore refait");
    let mut s = b.server_with(|o| o.ttl = std::time::Duration::ZERO);
    drop(b.writer());
    assert_eq!(pages(&mut s, "electrolyse"), 0);
    let other = Bench::new(Fixture::default());
    for end in ["-wal", "-shm"] { let _ = std::fs::remove_file(format!("{}{end}", b.db().display())); }
    drop(other.writer());
    std::fs::rename(other.db(), b.db()).unwrap();
    assert_eq!(pages(&mut s, "electrolyse"), 6, "le nouvel index, sans relancer le serveur");
}

/// Un dossier renommé dans l'application : le périmètre le dit, au lieu de rendre zéro pour toujours.
#[test]
fn un_dossier_du_perimetre_renomme_se_dit() {
    let b = Bench::new(Fixture { roots: vec!["Livres"], ..Default::default() });
    let mut s = b.server_with(|o| o.folders = vec!["Livres".into()]);
    assert_eq!(structured(&call(&mut s, "fouine_search", json!({"query": "electrolyse"})))["total_pages"], 6);
    let w = b.writer();
    w.set_root_label(w.roots().unwrap()[0].id, "Bibliothèque").unwrap();
    let r = call(&mut s, "fouine_search", json!({"query": "electrolyse"}));
    assert!(refusal(&r).contains("unknown folder “Livres” — yours are: Bibliothèque"), "{r}");
}

#[test]
fn extraits_marques_facettes_et_flou() {
    let b = Bench::new(Fixture { documents: 2, pages: 3, page_chars: 400, ..Default::default() });
    b.writer().warm_vocabulary().unwrap();
    let mut s = b.server();
    let mut words = |n: u64| {
        let r = call(&mut s, "fouine_search", json!({"query": "potentiel", "snippet_words": n, "limit": 1}));
        structured(&r)["hits"][0]["snippet"].as_str().unwrap().split_whitespace().count()
    };
    assert!(words(64) > words(8));
    for (marks, open) in [("brackets", "[potentiel]"), ("asterisks", "**potentiel**"), ("none", " potentiel "), ("guillemets", "«potentiel»")] {
        let r = call(&mut s, "fouine_search", json!({"query": "potentiel", "marks": marks, "limit": 1}));
        assert!(structured(&r)["hits"][0]["snippet"].as_str().unwrap().contains(open), "{marks}");
    }
    let f = call(&mut s, "fouine_search", json!({"query": "potentiel", "facet": "folder"}));
    assert_eq!(structured(&f)["facets"], json!({"folder": {"Livres": 6}}));
    assert!(text(&f).contains("facet folder: Livres 6"));
    let years = call(&mut s, "fouine_search", json!({"query": "potentiel", "facet": "modified_year"}));
    assert_eq!(structured(&years)["facets"], json!({"modified_year": {"2023": 6}}));
    // La facette ne se recompte pas sur une page suivante.
    let next = structured(&f)["next_cursor"].as_str().map(str::to_owned);
    if let Some(c) = next {
        assert!(structured(&call(&mut s, "fouine_search", json!({"query": "potentiel", "facet": "folder", "cursor": c}))).get("facets").is_none());
    }
    let close = call(&mut s, "fouine_search", json!({"query": "potentiell"}));
    assert!(structured(&close)["fuzzy_fallback"] == true || structured(&close)["fuzzy_expanded"] == true, "{close}");
    assert!(structured(&close)["note"].is_string() && structured(&close)["hits"][0]["why"]["kind"] == "fuzzy", "{close}");
    assert_eq!(structured(&call(&mut s, "fouine_search", json!({"query": "potentiell", "fuzzy": "off"})))["total_pages"], 0);
    let exact = call(&mut s, "fouine_search", json!({"query": "potentiel"}));
    assert!(structured(&exact).get("note").is_none() && structured(&exact)["hits"][0].get("why").is_none());
    // Un chemin par document, jamais par page.
    assert!(structured(&exact)["hits"].as_array().unwrap().iter().all(|h| h.get("path").is_none()));
}

// --- Le fil : lignes énormes, blanches, malformées, fin de l'entrée.

#[test]
fn le_fil_tient_bon() {
    let b = Bench::new(Fixture::default());
    let mut s = b.server();
    let huge = format!(r#"{{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{{"name":"fouine_search","arguments":{{"query":"electrolyse","pad":"{}"}}}}}}"#, "x".repeat(2 << 20));
    let input = format!("\n   \n{huge}\nnot json\n[1]\n{}\n{{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}}\n{{\"jsonrpc\":\"2.0\",\"id\":\"fin\",\"method\":\"ping\"}}",
                        "y".repeat(fouine_mcp::wire::MAX_LINE_BYTES + 10));
    let mut out = Vec::new();
    s.serve(input.as_bytes(), &mut out);
    let lines: Vec<Value> = String::from_utf8(out).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(lines.len(), 5, "{lines:?}");
    assert!(refusal(&lines[0]["result"]).contains("unknown argument \"pad\""), "2 Mio passent : {}", lines[0]);
    assert_eq!((lines[1]["error"]["code"].as_i64(), lines[2]["error"]["code"].as_i64(), lines[3]["error"]["code"].as_i64()), (Some(-32700), Some(-32600), Some(-32700)));
    assert!(lines[3]["error"]["data"]["reason"].as_str().unwrap().ends_with("bytes exceeds the line limit"));
    assert_eq!((&lines[4]["id"], &lines[4]["result"]), (&json!("fin"), &json!({})));
    // Un client parti : l'écriture échoue sans rien casser.
    struct Closed;
    impl std::io::Write for Closed {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> { Err(std::io::ErrorKind::BrokenPipe.into()) }
        fn flush(&mut self) -> std::io::Result<()> { Ok(()) }
    }
    s.serve(&b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}\n"[..], Closed);
}

#[test]
fn l_etat_dit_ce_qui_manque_sans_bruit() {
    let b = scoped(1);
    let mut s = b.server();
    let r = call(&mut s, "fouine_status", json!({}));
    let p = structured(&r);
    assert_eq!(p["roots"].as_array().unwrap().len(), 3);
    assert!(p["roots"].as_array().unwrap().iter().all(|r| r.get("unmounted").is_none() && r["path"].as_str().unwrap().starts_with('/')));
    assert!(p.get("disk_space").is_none() || p["disk_space"]["level"] != "ok");
    assert_eq!(p["agent"], json!({"healthy": true, "summary": "not registered"}));
    assert!(text(&r).lines().count() <= 6 && text(&r).starts_with("3 documents · 6 pages · 0 pages waiting for OCR\nindex "), "{}", text(&r));
    assert!(structured(&call(&mut s, "fouine_status", json!({"include_roots": false}))).get("roots").is_none());
}

