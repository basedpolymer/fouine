use super::parser::query;
use super::*;
use crate::store::testing::*;
use crate::*;

fn find(db: &Store, q: &str) -> SearchResults { db.search(&query(q).unwrap()).unwrap() }
fn pages(r: &SearchResults) -> Vec<(i64, u32)> { r.hits.iter().map(|h| (h.doc_id, h.page)).collect() }
fn docs(r: &SearchResults) -> Vec<i64> { let mut v: Vec<_> = r.hits.iter().map(|h| h.doc_id).collect(); v.dedup(); v }

#[test]
fn mots_accents_phrase_et_exclusion_du_document() {
    let db = db();
    let a = db.doc("a.pdf", &["Les polymères réticulés", "biologie"]);
    let b = db.doc("b.pdf", &["polymère simple", "le gaz parfait", "parfait, ce gaz"]);
    assert_eq!(docs(&find(&db, "polymere")).len(), 2);
    assert_eq!(pages(&find(&db, "\"gaz parfait\"")), [(b, 2)]);
    assert_eq!(docs(&find(&db, "polymere -biologie")), [b], "le document entier est écarté");
    assert_eq!(pages(&find(&db, "reticule")), [(a, 1)], "singulier → pluriel");
    let r = find(&db, "polymere");
    assert!(r.hits[0].snippet.contains('«'));
    assert_eq!((r.total_pages, r.total_docs, r.totals_approximate), (2, 2, false));
}

#[test]
fn la_phrase_puis_le_voisinage_remontent() {
    let db = db();
    let filler = "mot ".repeat(40);
    let far = db.doc("1.pdf", &[&format!("energie {filler} libre x")]);
    let near = db.doc("2.pdf", &[&format!("energie tres libre {filler}")]);
    let phrase = db.doc("3.pdf", &[&format!("energie libre {filler} x")]);
    assert_eq!(docs(&find(&db, "energie libre")), [phrase, near, far]);
    let flat = SearchQuery { ranking_boosts: false, ..query("energie libre").unwrap() };
    let s: Vec<f64> = db.search(&flat).unwrap().hits.iter().map(|h| h.score).collect();
    assert!((s[0] - s[2]).abs() < 1e-9, "sans bonus, trois pages de même longueur se valent");
}

#[test]
fn la_forme_tapee_avant_l_autre() {
    let db = db();
    let plural = db.doc("1.pdf", &["les entropies du gaz"]);
    let typed = db.doc("2.pdf", &["l entropie du gaz"]);
    assert_eq!(docs(&find(&db, "entropie")), [typed, plural]);
}

#[test]
fn quatrieme_page_du_meme_document_retrogradee() {
    let db = db();
    let big = db.doc("gros.pdf", &["azote azote azote"; 6]);
    let small = db.doc("petit.pdf", &["azote azote gaz"]);
    let r = find(&db, "azote");
    assert_eq!(r.hits.iter().position(|h| h.doc_id == small), Some(3));
    let q = query("azote").unwrap();
    let r = db.search(&SearchQuery { diversify_documents: false, ..q.clone() }).unwrap();
    assert_eq!(r.hits.iter().position(|h| h.doc_id == small), Some(6));
    let r = db.search(&SearchQuery { in_doc_ids: vec![big], ..q }).unwrap();
    assert!(r.hits.windows(2).all(|w| w[0].score == w[1].score), "dans un seul document, rien à diversifier");
}

#[test]
fn quorum_et_compte_de_ce_qui_est_montre() {
    let db = db();
    let all = db.doc("a.pdf", &["chaleur degagee reaction"]);
    let two = db.doc("b.pdf", &["chaleur de reaction", "chaleur seule"]);
    let r = find(&db, "chaleur degagee reaction");
    assert!(r.quorum && !r.fuzzy_fallback);
    assert_eq!((pages(&r), r.total_pages), (vec![(all, 1), (two, 1)], 2));
    assert_eq!(db.matched_page_counts(r.widened.as_ref().unwrap()).unwrap().len(), 2);
    assert!(!find(&db, "\"chaleur degagee\" reaction").quorum);
    assert_eq!(pages(&db.search(&SearchQuery { limit: 1, offset: 1, ..query("chaleur degagee reaction").unwrap() }).unwrap()), [(two, 1)]);
}

#[test]
fn faute_sur_une_page_reconnue_puis_repli_partout() {
    let db = db();
    let scan = db.upsert_doc(&record("scan.pdf")).unwrap();
    db.complete_ocr(scan, 1, &ocr_page("la thermodynamlque des gaz reels", 0.8)).unwrap();
    let text = db.doc("t.pdf", &["la thermodynamique", "un catalyseur"]);
    db.warm_vocabulary().unwrap();
    let r = find(&db, "thermodynamique");
    assert_eq!((pages(&r), r.hits[1].fuzzy_distance, r.hits[1].source), (vec![(text, 1), (scan, 1)], 1, PageSource::Ocr));
    assert!(r.fuzzy_expanded() && !r.fuzzy_fallback && r.hits[1].snippet.contains("«thermodynamlque»"));
    let r = find(&db, "catalysuer");
    assert!(r.fuzzy_fallback && pages(&r) == [(text, 2)], "la faute est dans la requête : toutes les pages comptent");
    assert_eq!(db.facets(r.widened.as_ref().unwrap(), FacetKey::Ext).unwrap(), [("pdf".to_owned(), 1)]);
    let off = SearchQuery { fuzzy: FuzzyMode::Off, ..query("catalysuer").unwrap() };
    assert_eq!(db.search(&off).unwrap().total_pages, 0);
    // Aucune branche à ajouter dans un `pres:` : la requête ne doit pas casser.
    assert_eq!(find(&db, "pres:5 catalysuer gaz").total_pages, 0);
}

#[test]
fn filtres() {
    let db = db();
    let a = db.doc("Stage/Offres/Polymères/a.pdf", &["azote"]);
    let b = db.doc("Stage/b.md", &["azote"]);
    db.set_doc_language(a, Some("fr")).unwrap();
    let scan = db.upsert_doc(&record("scan.png")).unwrap();
    db.complete_ocr(scan, 1, &ocr_page("de l azote sur une page scannee", 0.8)).unwrap();
    for (q, want) in [("ext:pdf azote", vec![a]), ("-ext:pdf -ext:png azote", vec![b]), ("chemin:offres azote", vec![a]),
        ("chemin:\"polymeres\" azote", vec![a]), ("-chemin:Offres -nom:scan azote", vec![b]), ("dossier:Absent azote", vec![]),
        ("nom:b azote", vec![b])] {
        assert_eq!(docs(&find(&db, q)), want, "{q}");
    }
    let q = query("azote").unwrap();
    for (q, want) in [(SearchQuery { langs: vec!["FR".into()], ..q.clone() }, vec![a]),
        (SearchQuery { sources: vec![PageSource::Ocr], ..q.clone() }, vec![scan]),
        (SearchQuery { in_doc_ids: vec![b], ..q.clone() }, vec![b]),
        (SearchQuery { modified_after: Some(2e9), ..q.clone() }, vec![])] {
        assert_eq!(docs(&db.search(&q).unwrap()), want);
    }
    let native = SearchQuery { sources: vec![PageSource::Native], ..q.clone() };
    assert_eq!(db.search(&native).unwrap().total_docs, 2);
    let mut lang = db.facets(&q, FacetKey::Lang).unwrap();
    lang.sort();
    assert_eq!(lang, [("fr".to_owned(), 1), ("und".to_owned(), 2)]);
    assert_eq!(db.facets(&q, FacetKey::Source).unwrap(), [("native".to_owned(), 2), ("ocr_accurate".to_owned(), 1)]);
}

#[test]
fn noms() {
    let db = db();
    let a = db.doc("Cours/IP2022__Analyse_JB.pdf", &["rien"]);
    db.doc("Cours/autre.pdf", &["rien"]);
    let r = find(&db, "IP2022");
    assert_eq!((r.hits.len(), r.name_matches.iter().map(|d| d.id).collect::<Vec<_>>()), (0, vec![a]));
    assert!(find(&db, "cours").name_matches.is_empty(), "le dossier parent n'est pas le nom");
    assert!(find(&db, "texte:IP2022").name_matches.is_empty());
    let r = find(&db, "nom:\"analyse jb\"");
    assert_eq!((pages(&r), r.hits[0].snippet.as_str(), r.total_docs), (vec![(a, 1)], "IP2022__Analyse_JB.pdf", 1));
    assert_eq!(find(&db, "chemin:Cours").total_docs, 2);
    assert_eq!(db.facets(&query("chemin:Cours").unwrap(), FacetKey::Ext).unwrap(), [("pdf".to_owned(), 2)]);
}

#[test]
fn le_sommaire_descend_sans_disparaitre() {
    let db = db();
    let toc: String = (1..20).map(|n| format!("Entropie {n} ........ {n}\n")).collect();
    let d = db.doc("a.pdf", &[&toc, &format!("Un paragraphe ordinaire où il est question d'entropie et de {}", "bien d'autres choses encore ".repeat(20))]);
    let r = find(&db, "entropie");
    assert_eq!(pages(&r), [(d, 2), (d, 1)]);
    assert!(r.hits[1].table_of_contents);
}

#[test]
fn totaux_bornes() {
    let db = db();
    db.doc("a.pdf", &["azote"; 30]);
    let r = db.search(&SearchQuery { approximate_threshold: 10, ..query("azote").unwrap() }).unwrap();
    assert_eq!((r.total_pages, r.totals_approximate, r.hits.len()), (10, true, 30));
}

#[test]
fn fts5_brut() {
    let db = db();
    let a = db.doc("a.pdf", &["polymere azote"]);
    let raw = |fts: &str| db.search(&SearchQuery { fts: fts.into(), ..Default::default() });
    assert_eq!(docs(&raw("body:polymere OR carbone").unwrap()), [a]);
    assert!(matches!(raw("azote AND"), Err(FouineError::Database(_))));
}

#[test]
fn copies_chapitres_et_digest() {
    let db = db();
    let store = |name: &str| {
        let id = db.upsert_doc(&record(name)).unwrap();
        db.store_extraction(id, &Extraction { pages: vec![page(1, "preface"), page(2, "le benzene")], page_count: 2, ocr_candidates: vec![],
            meta: DocMeta { fingerprint: Some("f1".into()), title: Some("Chimie".into()), page_labels: vec![(2, "xii".into())],
                chapters: vec![Chapter { page: 1, level: 1, title: "Un".into() }, Chapter { page: 2, level: 2, title: "Un.a".into() }],
                ..Default::default() } }, 1).unwrap();
        id
    };
    let (a, b) = (store("a.pdf"), store("copie.pdf"));
    assert_eq!((db.copies_of(a).unwrap(), db.duplicate_groups().unwrap()), (vec![b], vec![vec![a, b]]));
    assert_eq!(chapter_path(&db.chapters(a).unwrap(), 2).iter().map(|c| &c.title[..]).collect::<Vec<_>>(), ["Un", "Un.a"]);
    let d = db.digest(&query("benzene").unwrap(), &explain::words_of("benzene"), Default::default()).unwrap();
    let j = d.json();
    assert_eq!((d.hits.len(), &j["hits"][0]["page_label"], &j["hits"][0]["chapter"]), (1, &"xii".into(), &"Un.a".into()));
    assert_eq!(j["documents"][a.to_string()]["copies"], serde_json::json!([b]));
    assert!(d.text().contains(&format!("— same text as [{b}]\n  p.2 (printed “xii”) 100% le «benzene»")), "{}", d.text());
    let r = db.read_page(a, 2, 4, 0, 5).unwrap();
    assert_eq!((r.page.text.as_str(), r.page.next_offset(), r.page.locator(), r.context.len()), ("le b", Some(4), "p. xii".into(), 1));
    assert!(db.read_page(a, 3, 10, 0, 0).is_err() && db.read_page(99, 1, 10, 0, 0).is_err());
    // Pour un assistant : un curseur, pas de temps moteur, une troncature dite, une autre note.
    let mut d = d;
    (d.cursor, d.truncated, d.timed) = (Some("c1".into()), true, false);
    let (j, t) = (d.json(), d.text());
    assert!(j.get("elapsed_ms").is_none() && j["next_cursor"] == "c1" && j["truncated"] == true, "{j}");
    assert!(t.starts_with("2 pages in 2 documents\n") && t.ends_with("(shortened to fit the size limit)\nmore: cursor=\"c1\""), "{t}");
    let r = db.read_page(a, 2, 4, 0, 0).unwrap();
    assert!(r.text_with("x", |n| format!("offset={n}")).ends_with("(6 characters left: offset=4)"));
    assert_eq!(db.schema_version().unwrap(), Some(crate::schema::VERSION));
    assert_eq!(db.matched_pages(&query("benzene").unwrap(), b).unwrap(), [2]);
}

#[test]
fn le_carnet_survit_au_document() {
    let db = db();
    let a = db.doc("a.pdf", &["le benzene"]);
    let p = db.keep_passage(a, 1, " le benzene \n", Some("à relire")).unwrap();
    assert!(db.keep_passage(a, 1, " ", None).is_err() && db.keep_passage(99, 1, "x", None).is_err());
    db.relocate_docs(&[DocRelocation { id: a, rel_path: "b.pdf".into(), top_folder: "Livres".into(), ext: "pdf".into(), inode: 0 }]).unwrap();
    assert_eq!(db.passages(Some(a)).unwrap()[0].rel_path, "b.pdf");
    db.remove_docs(&[a]).unwrap();
    let kept = db.passages(None).unwrap();
    assert_eq!((kept[0].doc_id, kept[0].rel_path.as_str(), kept[0].note.as_deref()), (None, "b.pdf", Some("à relire")));
    let back = db.doc("b.pdf", &["le benzene"]);
    assert_eq!(db.passages(Some(back)).unwrap().len(), 1);
    assert_eq!(cite::markdown(&db.passages(None).unwrap()), "## b\n\n`b.pdf`\n\n> le benzene\n\n— p. 1\n\nà relire\n");
    db.set_passage_note(p, None).unwrap();
    db.remove_passage(p).unwrap();
    assert!(db.remove_passage(p).is_err());
}

#[test]
fn le_carnet_survit_a_l_index() {
    let mut db = db();
    let path = db.path().to_owned();
    let fill = |db: &TempDb, rel: &str, print: &str| {
        let id = db.upsert_doc(&record(rel)).unwrap();
        let meta = DocMeta { fingerprint: Some(print.into()), ..Default::default() };
        db.store_extraction(id, &Extraction { pages: vec![page(1, "le benzene")], page_count: 1, meta, ..Default::default() }, 1).unwrap();
        id
    };
    let (a, b) = (fill(&db, "a.pdf", "AA"), fill(&db, "b.pdf", "BB"));
    for d in [a, b] { db.keep_passage(d, 1, "le benzene", None).unwrap(); }
    // Échangés : chacun garde le sien.
    let to = |id, rel: &str| DocRelocation { id, rel_path: rel.into(), top_folder: "Livres".into(), ext: "pdf".into(), inode: 0 };
    db.relocate_docs(&[to(a, "b.pdf"), to(b, "a.pdf")]).unwrap();
    assert_eq!((db.passages(Some(a)).unwrap()[0].id, db.passages(Some(b)).unwrap()[0].id), (1, 2));
    // Index supprimé puis refait, l'un des deux déplacé entre-temps.
    db.store = Store::open(&db.dir.path().join("autre.db")).unwrap();
    for s in ["", "-wal", "-shm"] { let _ = std::fs::remove_file(format!("{}{s}", path.display())); }
    db.store = Store::open(&path).unwrap();
    assert_eq!(db.passages(None).unwrap().iter().filter(|p| p.doc_id.is_none()).count(), 2);
    let (b, a) = (fill(&db, "a.pdf", "BB"), fill(&db, "rangé/b.pdf", "AA"));
    let kept = db.passages(Some(a)).unwrap();
    assert_eq!((kept.len(), kept[0].id, kept[0].rel_path.as_str()), (1, 1, "rangé/b.pdf"));
    assert_eq!(db.passages(Some(b)).unwrap()[0].id, 2);
    let ro = Store::open_read_only(&path).unwrap();
    ro.keep_passage(b, 1, "gardé par un lecteur", None).unwrap();
    assert_eq!(db.passages(None).unwrap().len(), 3);
    let copy = tempfile::tempdir().unwrap();
    assert!(db.backup(&copy.path().join("copie.db"), false).unwrap().notebook.unwrap().ends_with("copie.carnet.db"));
    assert_eq!(Store::open_read_only(&copy.path().join("copie.db")).unwrap().passages(None).unwrap().len(), 3);
}

#[test]
fn un_index_sans_les_tables_ajoutees_se_lit() {
    let db = db();
    let a = db.doc("a.pdf", &["azote"]);
    db.write(|c| Ok(c.execute_batch("DROP TABLE doc_info; DROP TABLE chapters; DROP TABLE page_labels")?)).unwrap();
    let ro = Store::open_read_only(db.path()).unwrap();
    assert_eq!(ro.digest(&query("azote").unwrap(), &[], Default::default()).unwrap().hits.len(), 1);
    assert!(ro.read_page(a, 1, 10, 0, 1).is_ok() && ro.passages(None).unwrap().is_empty() && ro.duplicate_groups().unwrap().is_empty());
    assert_eq!(cite::bibtex(&ro.references(&[a]).unwrap()), "@misc{a,\n  title = {{a}},\n}\n".replace("misc{a,", "misc{document,"));
    let again = Store::open(db.path()).unwrap();
    again.keep_passage(a, 1, "azote", None).unwrap();
}

/// Un document à la main : dossier, date, langue et pages choisis.
fn placed(db: &TempDb, rel: &str, folder: &str, mtime: f64, lang: &str, pages: &[(u32, &str, PageSource)]) -> i64 {
    let id = db.upsert_doc(&DocRecord { top_folder: folder.into(), mtime, ..record(rel) }).unwrap();
    let typed: Vec<_> = pages.iter().filter(|p| p.2 != PageSource::Ocr).map(|p| PageText { page: p.0, text: p.1.into(), source: p.2 }).collect();
    db.replace_pages(id, &typed).unwrap();
    for p in pages.iter().filter(|p| p.2 == PageSource::Ocr) { db.complete_ocr(id, p.0, &ocr_page(p.1, 0.9)).unwrap(); }
    db.set_doc_language(id, Some(lang)).unwrap();
    id
}

#[test]
fn nom_seul_une_ligne_par_document() {
    let db = db();
    let annuel = placed(&db, "Livres/rapport-annuel.pdf", "Livres", 1.6e9, "fr",
                        &[(3, "Le bilan de l'azote dans le sol.", PageSource::Native), (4, "Conclusion du rapport.", PageSource::Native)]);
    let cours = placed(&db, "Cours/Rapports.docx", "Cours", 1.7e9, "fr", &[(1, "Azote et reduction, rapport de TP.", PageSource::Native)]);
    let chimie = placed(&db, "Livres/chimie.pdf", "Livres", 1.7e9, "fr", &[(1, "Le rapport stoechiometrique de l'azote.", PageSource::Native)]);
    let r = find(&db, "nom:rapport");
    let mut found = docs(&r);
    found.sort();
    assert_eq!((found, r.hits.len(), r.total_pages, r.total_docs), (vec![annuel, cours], 2, 2, 2), "chimie porte le mot dans ses pages");
    assert!(r.name_matches.is_empty());
    let first = r.hits.iter().find(|h| h.doc_id == annuel).unwrap();
    assert_eq!((first.page, first.snippet.as_str()), (3, "rapport-annuel.pdf"), "la première page qui porte du texte");
    assert_eq!(docs(&find(&db, "nom:rapport ext:docx")), [cours]);
    let mut by_folder = db.facets(&query("nom:rapport").unwrap(), FacetKey::Folder).unwrap();
    by_folder.sort();
    assert_eq!(by_folder, [("Cours".to_owned(), 1), ("Livres".to_owned(), 1)]);
    let scanned = SearchQuery { sources: vec![PageSource::Ocr], ..query("nom:rapport").unwrap() };
    assert!(db.search(&scanned).unwrap().total_docs == 0 && db.facets(&scanned, FacetKey::Folder).unwrap().is_empty());
    let typed = SearchQuery { sources: vec![PageSource::Native], ..query("nom:rapport").unwrap() };
    assert_eq!(db.search(&typed).unwrap().hits.iter().find(|h| h.doc_id == annuel).map(|h| h.page), Some(3));
    // Avec un mot de page, l'intersection.
    assert!(docs(&find(&db, "azote")).contains(&chimie));
    let r = find(&db, "nom:rapport azote");
    assert_eq!((r.total_pages, r.hits.iter().all(|h| h.doc_id != chimie)), (2, true));
    // `texte:` éteint le bandeau des noms, pas les pages.
    assert!(find(&db, "rapport").name_matches.iter().any(|d| d.id == cours));
    let r = find(&db, "texte:rapport");
    assert!(r.name_matches.is_empty() && r.total_pages == 3);
}

#[test]
fn le_bandeau_des_noms_suit_les_filtres() {
    let db = db();
    let pdf = placed(&db, "Livres/examen-2025.pdf", "Livres", 1.7e9, "fr", &[(1, "enonce de l examen de chimie", PageSource::Native)]);
    let video = placed(&db, "M2SU/examen filme.mp4", "M2SU", 1.7e9, "en", &[(1, "[00:01] consignes de l examen filme", PageSource::Transcript)]);
    let vieux = placed(&db, "Livres/examen ancien.pdf", "Livres", 1.5e9, "fr", &[(1, "enonce de l examen de chimie", PageSource::Native)]);
    let named = |f: &dyn Fn(&mut SearchQuery)| {
        let mut q = query("examen").unwrap();
        f(&mut q);
        let mut ids: Vec<_> = db.search(&q).unwrap().name_matches.iter().map(|d| d.id).collect();
        ids.sort();
        ids
    };
    assert_eq!(named(&|_| {}), [pdf, video, vieux]);
    assert_eq!(named(&|q| q.sources = vec![PageSource::Transcript]), [video], "rien que des transcriptions");
    assert_eq!(named(&|q| q.sources = vec![PageSource::Native]), [pdf, vieux]);
    assert_eq!(named(&|q| q.langs = vec!["en".into()]), [video]);
    assert_eq!(named(&|q| q.modified_after = Some(1.6e9)), [pdf, video]);
    assert_eq!(named(&|q| q.in_doc_ids = vec![vieux]), [vieux]);
    assert_eq!(named(&|q| q.folders = vec!["M2SU".into()]), [video]);
    assert_eq!(named(&|q| q.sources = PageSource::ALL.to_vec()), [pdf, video, vieux]);
}
