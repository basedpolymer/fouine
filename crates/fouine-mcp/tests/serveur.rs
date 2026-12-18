//! Le serveur par le vrai chemin : une ligne JSON-RPC, une réponse, sur des index jetables.
mod support;
use fouine_core::{DocState, LockRole, PageSource, PageText};
use fouine_mcp::budget::RESPONSE_CHARACTERS;
use serde_json::{Value, json};
use support::*;

const STATUS_QUICK: &str = r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"fouine_status","arguments":{"include_agent":false}}}"#;
const HELLO: &str = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{}}}"#;
const LIST: &str = r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#;

fn line_size(s: &mut fouine_mcp::Server, tool: &str, args: Value) -> (Value, usize) {
    let line = s.handle(json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": tool, "arguments": args}}).to_string().as_bytes()).unwrap();
    let v: Value = serde_json::from_str(&line).unwrap();
    (v["result"]["structuredContent"].clone(), line.chars().count())
}

// --- Le plafond : mesuré sur la ligne entière, celle qui entre dans la fenêtre du modèle.

#[test]
fn la_plus_grosse_recherche_tient_et_garde_ses_pages() {
    let b = Bench::new(Fixture { documents: 10, pages: 10, page_chars: 3_000, ..Default::default() });
    let (json, size) = line_size(&mut b.server(), "fouine_search", json!({"query": "electrolyse", "limit": 50, "snippet_words": 64}));
    assert!(size <= RESPONSE_CHARACTERS, "{size}");
    assert_eq!(json["hits"].as_array().unwrap().len(), 50);
    assert!(json.get("truncated").is_none());
}

#[test]
fn le_plus_gros_listage_tient_et_dit_s_il_a_ete_raccourci() {
    let b = Bench::new(Fixture { documents: 200, pages: 1, ..Default::default() });
    let (json, size) = line_size(&mut b.server_with(|o| o.links = true), "fouine_list_documents", json!({"state": "any", "limit": 200}));
    assert!(size <= RESPONSE_CHARACTERS, "{size}");
    if json["documents"].as_array().unwrap().len() < 200 {
        assert!(json["truncated"] == true && json["next_cursor"].is_string(), "{json}");
    }
}

#[test]
fn une_page_enorme_se_raccourcit_et_le_dit() {
    let b = Bench::new(Fixture { documents: 1, pages: 5, page_chars: 45_000, ..Default::default() });
    let mut s = b.server();
    let (json, size) = line_size(&mut s, "fouine_read_page", json!({"doc_id": 1, "page": 3, "max_chars": 40_000, "context_pages": 2}));
    assert!(size <= RESPONSE_CHARACTERS, "{size}");
    assert_eq!(json["truncated"], true);
    assert!(json["text"].as_str().unwrap().chars().count() > 1_000 && json["next_offset"].is_number());
    // Les tranches raccourcissent avant que des voisines tombent.
    assert_eq!(json["context"].as_array().unwrap().len(), 4);
    let r = call(&mut s, "fouine_read_page", json!({"doc_id": 1, "page": 3, "max_chars": 40_000, "context_pages": 2}));
    assert!(text(&r).ends_with("(shortened to fit the size limit)"));
}

#[test]
fn aucun_outil_ne_depasse_le_plafond_et_rien_n_est_dit_quand_rien_n_est_coupe() {
    let b = Bench::new(Fixture { documents: 20, pages: 20, page_chars: 6_000, failed: 5, skipped: 5, ..Default::default() });
    let mut s = b.server();
    for (tool, args) in [("fouine_status", json!({"include_agent": false})),
                         ("fouine_search", json!({"query": "electrolyse", "limit": 50, "snippet_words": 64})),
                         ("fouine_read_page", json!({"doc_id": 1, "page": 10, "max_chars": 40_000, "context_pages": 2})),
                         ("fouine_list_documents", json!({"state": "any", "limit": 200}))] {
        let (_, size) = line_size(&mut s, tool, args);
        assert!(size <= RESPONSE_CHARACTERS, "{tool}: {size}");
    }
    let small = Bench::new(Fixture::default());
    assert!(structured(&call(&mut small.server(), "fouine_search", json!({"query": "electrolyse"}))).get("truncated").is_none());
}

// --- L'ouverture tardive : la connexion tient, les outils disent le geste.

fn handshake_then_refusal(s: &mut fouine_mcp::Server, motif: &str) {
    assert_eq!(ask(s, HELLO)["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(ask(s, LIST)["result"]["tools"].as_array().unwrap().len(), 4);
    let r = ask(s, STATUS_QUICK);
    assert!(refusal(&r["result"]).contains(motif), "{r}");
}

#[test]
fn un_index_absent_ou_illisible_laisse_repondre_la_poignee_de_main() {
    let b = Bench::empty();
    handshake_then_refusal(&mut b.server(), "no Fouine index at ");
    assert!(!b.db().exists() && std::fs::read_dir(b.dir.path()).unwrap().next().is_none(), "rien n'est créé");

    let newer = Bench::new(Fixture::default());
    newer.bump_schema(99);
    handshake_then_refusal(&mut newer.server(), "written by a newer version — update the fouine binary");

    let junk = Bench::empty();
    std::fs::write(junk.db(), "pas une base").unwrap();
    handshake_then_refusal(&mut junk.server(), "");
}

#[test]
fn un_index_qui_apparait_est_servi_sans_relancer_mais_pas_avant_le_delai() {
    let b = Bench::empty();
    let mut quick = b.server_with(|o| o.ttl = quick());
    let mut patient = b.server();
    handshake_then_refusal(&mut quick, "no Fouine index at ");
    handshake_then_refusal(&mut patient, "no Fouine index at ");
    drop(b.writer());
    assert_eq!(structured(&ask(&mut quick, STATUS_QUICK)["result"])["documents"], 0);
    assert!(refusal(&ask(&mut patient, STATUS_QUICK)["result"]).contains("no Fouine index at "));
}

// --- La lecture seule.

#[test]
fn deux_cents_appels_ne_changent_rien_sur_le_disque() {
    let b = Bench::new(Fixture { failed: 1, skipped: 1, ..Default::default() });
    let before = std::fs::read(b.db()).unwrap();
    let wal = b.dir.path().join("fouine.db-wal");
    let wal_before = std::fs::metadata(&wal).ok().map(|m| m.modified().unwrap());
    let mut s = b.server_with(|o| o.ttl = quick());
    for i in 0..200 {
        let (tool, args) = match i % 4 {
            0 => ("fouine_search", json!({"query": "electrolyse", "limit": 3})),
            1 => ("fouine_read_page", json!({"doc_id": 1, "page": 2, "context_pages": 1})),
            2 => ("fouine_list_documents", json!({"state": "any"})),
            _ => ("fouine_status", json!({"include_agent": false})),
        };
        call(&mut s, tool, args);
    }
    assert!(std::fs::read(b.db()).unwrap() == before, "le .db a changé");
    // Un lecteur SQLite crée au besoin un -wal VIDE à côté d'un index en WAL ; il n'y écrit rien.
    let wal_after = std::fs::metadata(&wal).ok();
    assert!(wal_after.as_ref().is_none_or(|m| m.len() == 0 || Some(m.modified().unwrap()) == wal_before), "le -wal a changé");
    // Et le verrou d'écriture n'a jamais été pris : un écrivain l'a tout de suite.
    let w = b.writer();
    w.write_lock_timeout(LockRole::Cli, std::time::Duration::ZERO).unwrap();
}

#[test]
fn un_schema_change_sous_le_serveur_refuse_les_outils_pas_la_poignee_de_main() {
    let b = Bench::new(Fixture::default());
    let mut s = b.server_with(|o| o.ttl = quick());
    assert!(ask(&mut s, STATUS_QUICK).get("error").is_none());
    b.bump_schema(fouine_core::schema::VERSION + 3);
    let r = ask(&mut s, STATUS_QUICK);
    assert!(r.get("error").is_none() && r["result"].get("structuredContent").is_none(), "{r}");
    assert_eq!(refusal(&r["result"]), "this Fouine index was written by a newer version — update the fouine binary");
    assert!(ask(&mut s, HELLO).get("result").is_some() && ask(&mut s, LIST)["result"]["tools"].is_array());
}

#[test]
fn l_etat_nomme_celui_qui_ecrit_et_le_lache_aussitot() {
    let b = Bench::new(Fixture::default());
    let mut s = b.server();
    let w = b.writer();
    let guard = w.write_lock(LockRole::Daemon).unwrap();
    let r = call(&mut s, "fouine_status", json!({"include_agent": false}));
    let lock = &structured(&r)["write_lock"];
    assert_eq!((lock["role"].as_str(), lock["pid"].as_i64()), (Some("agent"), Some(std::process::id() as i64)), "{r}");
    assert!(lock["since"].is_string() && text(&r).contains("being written by agent"));
    assert_eq!(structured(&r)["pages_indexed"], 6);
    drop(guard);
    // Hors du cache : c'est sur ce champ qu'un agent décide de réessayer.
    assert!(structured(&call(&mut s, "fouine_status", json!({"include_agent": false}))).get("write_lock").is_none());
}

#[test]
fn le_catalogue_n_a_que_quatre_outils_qui_lisent() {
    let b = Bench::new(Fixture::default());
    let tools = ask(&mut b.server(), LIST)["result"]["tools"].clone();
    let names: Vec<_> = tools.as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["fouine_search", "fouine_read_page", "fouine_list_documents", "fouine_status"]);
    for t in tools.as_array().unwrap() {
        let a = &t["annotations"];
        assert!(a["readOnlyHint"] == true && a["destructiveHint"] == false && a["idempotentHint"] == true && a["openWorldHint"] == false, "{t}");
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
fn l_etat_ne_montre_que_le_perimetre_et_le_dit() {
    let b = scoped(2);
    let whole = call(&mut b.server(), "fouine_status", json!({}));
    assert!(structured(&whole).get("scope").is_none() && structured(&whole)["documents"] == 6);
    let r = call(&mut b.server_with(|o| o.folders = vec!["livres".into(), "M2SU".into()]), "fouine_status", json!({}));
    let p = structured(&r);
    let labels: Vec<_> = p["roots"].as_array().unwrap().iter().map(|r| r["label"].as_str().unwrap()).collect();
    assert_eq!(labels, ["Livres", "M2SU"]);
    assert_eq!((&p["scope"], &p["documents"], &p["pages_indexed"]), (&json!({"folders": ["Livres", "M2SU"]}), &json!(4), &json!(12)));
    assert!(text(&r).contains("scope: only Livres, M2SU"), "{}", text(&r));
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

#[test]
fn une_etiquette_inconnue_refuse_chaque_outil_sans_tuer_le_serveur() {
    let b = scoped(1);
    let mut s = b.server_with(|o| o.folders = vec!["Livre".into()]);
    for tool in ["fouine_status", "fouine_list_documents"] {
        let r = call(&mut s, tool, json!({}));
        assert!(refusal(&r).contains("Livre") && refusal(&r).contains("Livres"), "{r}");
    }
    assert!(ask(&mut s, LIST).get("error").is_none());
    assert_eq!(fouine_mcp::scope_refusal(&b.db(), &["Livre".into()]).unwrap(), "unknown folder “Livre” — yours are: Livres, M2SU, Personnel");
    assert_eq!(fouine_mcp::scope_refusal(&b.db(), &["m2su".into()]), None);
    assert_eq!(fouine_mcp::scope_refusal(&b.dir.path().join("absente.db"), &["X".into()]), None);
}

// --- Les liens, sous `--links` seulement.

#[test]
fn les_liens_sous_links_et_nulle_part_ailleurs() {
    let b = Bench::new(Fixture::default());
    let mut plain = b.server();
    let mut linked = b.server_with(|o| o.links = true);
    let search = call(&mut linked, "fouine_search", json!({"query": "electrolyse", "limit": 3}));
    for (id, d) in structured(&search)["documents"].as_object().unwrap() {
        assert_eq!(d["link"], format!("fouine://open?doc={id}"));
    }
    assert!(structured(&search)["hits"].as_array().unwrap().iter().all(|h| h.get("link").is_none()));
    assert!(text(&search).contains("  link: fouine://open?doc=1"));
    let read = call(&mut linked, "fouine_read_page", json!({"doc_id": 1, "page": 2, "context_pages": 1}));
    assert_eq!(structured(&read)["link"], "fouine://open?doc=1&page=2");
    assert!(text(&read).lines().nth(1) == Some("link: fouine://open?doc=1&page=2"), "{}", text(&read));
    let list = call(&mut linked, "fouine_list_documents", json!({}));
    let links: Vec<_> = structured(&list)["documents"].as_array().unwrap().iter().map(|d| d["link"].as_str().unwrap()).collect();
    assert_eq!(links, ["fouine://open?doc=1", "fouine://open?doc=2"]);
    for (tool, args) in [("fouine_search", json!({"query": "electrolyse"})), ("fouine_read_page", json!({"doc_id": 1, "page": 2})),
                         ("fouine_list_documents", json!({}))] {
        assert!(!call(&mut plain, tool, args).to_string().contains("fouine://"), "{tool}");
    }
}

// --- Ce qu'une page DÉSIGNE : diapositive, image incorporée, moment d'un enregistrement.

fn mixed() -> (Bench, i64, i64) {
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

#[test]
fn chaque_hit_dit_ce_qu_il_faut_citer() {
    let (b, deck, video) = mixed();
    let mut s = b.server();
    let r = call(&mut s, "fouine_search", json!({"query": "reacteur", "limit": 10}));
    let hits = structured(&r)["hits"].as_array().unwrap().clone();
    let of = |p: u64| hits.iter().find(|h| h["doc_id"] == deck && h["page"] == p).unwrap().clone();
    assert_eq!((of(2)["slide"].as_i64(), of(2).get("source")), (Some(2), None));
    assert_eq!((of(3)["embedded_image"].as_i64(), of(3)["source"].as_str()), (Some(1), Some("ocr")));
    assert!(hits.iter().all(|h| (0..=100).contains(&h["relevance_pct"].as_i64().unwrap())));
    assert_eq!(hits.iter().map(|h| h["relevance_pct"].as_i64().unwrap()).max(), Some(100));
    assert!(text(&r).contains("p.2 (slide 2)") && text(&r).contains("p.3 (picture 1 in the file)") && text(&r).contains("[ocr]"), "{}", text(&r));
    let t = call(&mut s, "fouine_search", json!({"query": "tableur"}));
    let hit = &structured(&t)["hits"][0];
    assert_eq!((hit["doc_id"].as_i64(), hit["time_seconds"].as_i64(), hit["source"].as_str()), (Some(video), Some(760), Some("transcript")));
    assert!(text(&t).contains("p.1 (at 12:40)"));
    // Sans marqueur dans l'extrait, le début de la page prend le relais.
    let early = call(&mut s, "fouine_search", json!({"query": "video", "snippet_words": 8}));
    assert_eq!(structured(&early)["hits"][0]["time_seconds"], 1);
}

#[test]
fn lire_une_page_ne_porte_que_ce_qui_change_sa_lecture() {
    let (b, deck, video) = mixed();
    let mut s = b.server();
    let slide = call(&mut s, "fouine_read_page", json!({"doc_id": deck, "page": 2}));
    let keys: Vec<_> = structured(&slide).as_object().unwrap().keys().cloned().collect();
    assert_eq!(keys, ["doc_id", "page", "page_count", "slide", "text"]);
    let picture = call(&mut s, "fouine_read_page", json!({"doc_id": deck, "page": 3}));
    assert!(text(&picture).starts_with(&format!("[{deck}] cours.pptx · p.3/4 · picture 1 in the file · ocr")), "{}", text(&picture));
    let moment = call(&mut b.server_with(|o| o.links = true), "fouine_read_page", json!({"doc_id": video, "page": 1}));
    assert_eq!(structured(&moment)["time_seconds"], 1);
    assert!(structured(&moment)["link"].as_str().unwrap().contains("&t=1"));
}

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
    assert_eq!(e["error"]["message"], "Invalid params: fouine_search.source must be one of native, ocr, transcript");
}

#[test]
fn dossiers_et_langues_inconnus_nomment_les_vrais() {
    let b = scoped(1);
    let w = b.writer();
    w.set_doc_language(1, Some("fr")).unwrap();
    w.set_doc_language(2, Some("en")).unwrap();
    let mut s = b.server();
    let f = call(&mut s, "fouine_search", json!({"query": "electrolyse", "folder": "Cours"}));
    assert_eq!(refusal(&f), "fouine_search: unknown folder “Cours” — yours are: Livres, M2SU, Personnel");
    let canon = call(&mut s, "fouine_search", json!({"query": "electrolyse dossier:livres"}));
    assert_eq!(structured(&canon)["total_docs"], 1);
    let l = call(&mut s, "fouine_search", json!({"query": "electrolyse", "lang": "xx"}));
    assert_eq!(refusal(&l), "fouine_search: unknown language “xx” — languages in this index: en, fr");
    assert_eq!(structured(&call(&mut s, "fouine_search", json!({"query": "electrolyse", "lang": "FR"})))["total_docs"], 1);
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

#[test]
fn les_noms_de_fichiers_repondent_a_cote_des_pages() {
    let b = Bench::new(Fixture::default());
    let mut s = b.server();
    let r = call(&mut s, "fouine_search", json!({"query": "document-2"}));
    assert_eq!(structured(&r)["name_matches"], json!([2]), "{r}");
    assert!(structured(&r)["documents"]["2"]["path"].as_str().unwrap().ends_with("document-2.pdf"));
    assert!(text(&r).contains("file names that match:") && structured(&r).get("fuzzy_fallback").is_none());
    assert!(structured(&call(&mut s, "fouine_search", json!({"query": "enthalpie"}))).get("name_matches").is_none());
}

// --- La pagination par curseur.

#[test]
fn parcourir_cent_trente_sept_pages_dix_par_dix() {
    let b = Bench::new(Fixture { documents: 1, pages: 137, ..Default::default() });
    let mut s = b.server();
    let (mut seen, mut cursor, mut rounds) = (std::collections::HashSet::new(), None::<String>, 0);
    loop {
        rounds += 1;
        let mut args = json!({"query": "electrolyse", "limit": 10});
        if let Some(c) = &cursor { args["cursor"] = c.as_str().into(); }
        let r = call(&mut s, "fouine_search", args);
        for h in structured(&r)["hits"].as_array().unwrap() { assert!(seen.insert((h["doc_id"].as_i64(), h["page"].as_i64())), "doublon"); }
        match structured(&r)["next_cursor"].as_str() { Some(c) => cursor = Some(c.into()), None => break }
        assert!(rounds < 30);
    }
    assert_eq!((seen.len(), rounds), (137, 14));
}

#[test]
fn un_curseur_ne_sert_que_sa_requete() {
    let b = Bench::new(Fixture { documents: 37, pages: 1, ..Default::default() });
    let mut s = b.server();
    let (mut ids, mut args) = (vec![], json!({"limit": 5}));
    for _ in 0..20 {
        let r = call(&mut s, "fouine_list_documents", args.clone());
        assert_eq!(structured(&r)["total"], 37);
        ids.extend(structured(&r)["documents"].as_array().unwrap().iter().map(|d| d["doc_id"].as_i64().unwrap()));
        let Some(c) = structured(&r)["next_cursor"].as_str() else { break };
        args = json!({"limit": 5, "cursor": c});
    }
    ids.dedup();
    assert_eq!(ids.len(), 37);
    let first = call(&mut s, "fouine_search", json!({"query": "electrolyse", "limit": 2}));
    let c = structured(&first)["next_cursor"].as_str().unwrap().to_owned();
    let reason = |v: Value| v["error"]["data"]["reason"].as_str().unwrap_or_default().to_owned();
    let crossed = ask(&mut s, &json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "fouine_list_documents", "arguments": {"limit": 2, "cursor": c}}}).to_string());
    assert_eq!(reason(crossed), "cursor does not match these arguments");
    let changed = ask(&mut s, &json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "fouine_search", "arguments": {"query": "electrolyse", "limit": 2, "folder": "Livres", "cursor": c}}}).to_string());
    assert_eq!(reason(changed), "cursor does not match these arguments");
    // Un argument laissé à son défaut ou écrit tel quel : la même empreinte.
    let same = call(&mut s, "fouine_search", json!({"query": "electrolyse", "limit": 2, "fuzzy": "auto", "marks": "guillemets", "cursor": c}));
    assert_eq!(structured(&same)["hits"][0]["doc_id"], 3);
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
    assert!(lines[0]["error"]["message"].as_str().unwrap().contains("unknown argument \"pad\""), "2 Mio passent : {}", lines[0]);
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

/// Un `println!` oublié, ici ou dans une bibliothèque, partirait dans /dev/null au lieu de
/// casser le flux. Éprouvé dans un processus à part, sur sa vraie sortie standard.
#[test]
fn rien_d_autre_que_le_protocole_n_atteint_stdout() {
    if std::env::var_os("FOUINE_MCP_GUARD_CHILD").is_some() {
        let mut out = fouine_mcp::wire::guard_stdout().unwrap();
        println!("égaré");
        print!("encore");
        fouine_mcp::wire::send(&mut out, r#"{"ok":1}"#);
        std::io::Write::flush(&mut std::io::stdout()).unwrap();
        std::process::exit(0);
    }
    let o = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "rien_d_autre_que_le_protocole_n_atteint_stdout", "--nocapture", "--test-threads", "1"])
        .env("FOUINE_MCP_GUARD_CHILD", "1").output().unwrap();
    let out = String::from_utf8(o.stdout).unwrap();
    assert!(o.status.success() && out.ends_with("{\"ok\":1}\n") && !out.contains("égaré") && !out.contains("encore"), "{out}");
}
