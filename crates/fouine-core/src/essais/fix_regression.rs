//! `FixRegressionTests.swift` : `pres:` et le flou, `page_meta` par la clé primaire, exclusion
//! du document entier, flou sans page reconnue, motif d'une racine illisible.
use super::*;
use crate::query::morphology::is_substitutable;
use crate::store::{page_meta_sql, probe_root};
use std::collections::HashMap;
use std::os::unix::fs::PermissionsExt;

fn fz(input: &str, mode: FuzzyMode, scope: FuzzyScope) -> SearchQuery { SearchQuery { fuzzy: mode, fuzzy_scope: scope, ..q(input) } }

#[test]
fn near_with_fuzzy_does_not_fail_and_matches_exact_results() {
    let db = db();
    let doc = add(&db, "Users/alice/Livres/capes.pdf");
    set_pages(&db, doc, &[(1, "Énergie libre F et enthalpie libre G, ou énergie de Gibbs."), (2, "rien à voir ici")]);
    db.warm_vocabulary().unwrap();
    let input = "pres:10 energie libre gibbs";
    let off = find(&db, input);
    assert_eq!((off.total_pages, pages_of(&off)), (1, vec![1]));
    for mode in [FuzzyMode::Auto, FuzzyMode::On] {
        for scope in [FuzzyScope::OcrOnly, FuzzyScope::All] {
            let r = db.search(&fz(input, mode, scope)).unwrap();
            assert_eq!((r.total_pages, pages_of(&r), r.hits[0].fuzzy_distance), (off.total_pages, pages_of(&off), 0),
                       "{mode:?}/{scope:?}");
        }
    }
    let facets: HashMap<String, i64> = db.facets(&fz(input, FuzzyMode::On, FuzzyScope::All), FacetKey::Folder).unwrap().into_iter().collect();
    assert_eq!(facets, HashMap::from([("Livres".into(), 1)]));
}

#[test]
fn mixed_near_and_bare_term_with_fuzzy_on() {
    let db = db();
    let doc = add(&db, "Users/alice/Livres/mixte.pdf");
    set_pages(&db, doc, &[(1, "enthalpie et energie libre de gibbs reunies ici")]);
    db.warm_vocabulary().unwrap();
    let r = db.search(&fz("enthalpie pres:10 energie libre gibbs", FuzzyMode::On, FuzzyScope::All)).unwrap();
    assert_eq!((r.total_pages, r.hits[0].fuzzy_distance), (1, 0));
}

#[test]
fn is_substitutable_ignores_near_members_and_phrases() {
    let fts = "enthalpie AND \"gaz azote\" AND NEAR(energie libre gibbs, 10)";
    assert!(is_substitutable("enthalpie", fts));
    for t in ["energie", "azote", "gibbs"] { assert!(!is_substitutable(t, fts), "{t}"); }
}

#[test]
fn page_meta_plan_uses_the_primary_key() {
    let db = db();
    let doc = add(&db, "Users/alice/Livres/meta.pdf");
    set_pages(&db, doc, &[(1, "alpha"), (2, "beta")]);
    let keys: Vec<(i64, u32)> = (1..=50).map(|p| (doc, p)).collect();
    let plan: Vec<String> = db.read(|c| Ok(c.prepare(&format!("EXPLAIN QUERY PLAN {}", page_meta_sql(&keys)))?
        .query_map([], |r| r.get(3))?.collect::<std::result::Result<_, _>>()?)).unwrap();
    let plan = plan.join(" | ");
    assert!(plan.contains("PRIMARY KEY"), "{plan}");
    assert!(!plan.contains("SCAN page_src"), "{plan}");
}

#[test]
fn page_meta_returns_the_same_rows_as_before() {
    let db = db();
    let a = add(&db, "Users/alice/Livres/a.pdf");
    let b = add_doc(&db, "Users/alice/Cours/b.pdf", "pdf", "Cours", 1_700_000_000.0, None);
    set_pages(&db, a, &[(1, "un"), (2, "deux")]);
    db.complete_ocr(b, 3, &ocr_page("page reconnue par Vision", 0.9)).unwrap();
    let meta = db.page_meta(&[(a, 1), (a, 2), (b, 3), (b, 99)]).unwrap();
    assert_eq!(meta.len(), 3);
    assert_eq!(meta[&schema::rowid(a, 1)].source, PageSource::Native);
    assert_eq!((meta[&schema::rowid(b, 3)].source, meta[&schema::rowid(b, 3)].engine), (PageSource::Ocr, OcrEngineId::PaddleOcr));
}

#[test]
fn negative_term_excludes_the_whole_document() {
    let db = db();
    let a = add(&db, "Users/alice/Livres/aExclure.pdf");
    set_pages(&db, a, &[(1, "toute l'enthalpie du systeme"), (2, "un chapitre entier de biologie")]);
    let b = add(&db, "Users/alice/Livres/aGarder.pdf");
    set_pages(&db, b, &[(1, "enthalpie libre et energie de gibbs")]);
    let query = q("enthalpie -biologie");
    assert_eq!((query.fts.as_str(), query.negative.as_deref()), ("enthalpie", Some("biologie")));
    let r = db.search(&query).unwrap();
    assert_eq!((docs_of(&r), r.total_pages, r.total_docs), (vec![b], 1, 1));
    let facets: HashMap<String, i64> = db.facets(&query, FacetKey::Folder).unwrap().into_iter().collect();
    assert_eq!(facets, HashMap::from([("Livres".into(), 1)]));
    assert_eq!(sorted(&docs_of(&db.search(&SearchQuery { negative: None, ..query }).unwrap())), sorted(&[a, b]));
}

#[test]
fn several_negative_terms_exclude_any_matching_document() {
    let db = db();
    let bio = add(&db, "Users/alice/Livres/bio.pdf");
    set_pages(&db, bio, &[(1, "enthalpie"), (2, "biologie")]);
    let geo = add(&db, "Users/alice/Livres/geo.pdf");
    set_pages(&db, geo, &[(1, "enthalpie"), (2, "geologie")]);
    let keep = add(&db, "Users/alice/Livres/ok.pdf");
    set_pages(&db, keep, &[(1, "enthalpie")]);
    assert_eq!(q("enthalpie -biologie -geologie").negative.as_deref(), Some("biologie OR geologie"));
    assert_eq!(docs_of(&find(&db, "enthalpie -biologie -geologie")), [keep]);
}

#[test]
fn fuzzy_branches_honour_the_document_exclusion() {
    let db = db();
    let excluded = add_doc(&db, "Users/alice/Cours/exclu.pdf", "pdf", "Cours", 1_700_000_000.0, None);
    db.complete_ocr(excluded, 1, &ocr_page("les polymrre et la biologie", 0.9)).unwrap();
    let kept = add_doc(&db, "Users/alice/Cours/garde.pdf", "pdf", "Cours", 1_700_000_000.0, None);
    db.complete_ocr(kept, 1, &ocr_page("les polymrre thermodurcissables", 0.9)).unwrap();
    db.warm_vocabulary().unwrap();
    let r = db.search(&fz("polymere -biologie", FuzzyMode::On, FuzzyScope::OcrOnly)).unwrap();
    assert_eq!((docs_of(&r), r.hits[0].fuzzy_distance), (vec![kept], 1));
}

#[test]
fn exclusion_only_query_is_refused_with_a_clear_message() {
    for input in ["-biologie", "-a -b", "dossier:Cours -biologie"] {
        let e = parse(input).unwrap_err();
        assert_eq!(e, QueryError::ExclusionOnly, "{input}");
        assert_eq!(e.to_string(), "exclusion alone (-term): add at least one term to search for");
    }
}

#[test]
fn fuzzy_ocr_scope_without_ocr_pages_behaves_exactly() {
    let db = db();
    let doc = add(&db, "Users/alice/Livres/natif.pdf");
    set_pages(&db, doc, &[(1, "le taux de conversion mesure au reacteur")]);
    db.warm_vocabulary().unwrap();
    assert_eq!(find(&db, "converslon").total_pages, 0);
    let on = db.search(&fz("converslon", FuzzyMode::On, FuzzyScope::OcrOnly)).unwrap();
    assert_eq!((on.total_pages, on.fuzzy_fallback, on.hits[0].fuzzy_distance), (1, true, 1));
    let all = db.search(&fz("converslon", FuzzyMode::On, FuzzyScope::All)).unwrap();
    assert_eq!((all.total_pages, all.hits[0].fuzzy_distance), (1, 1));
}

fn reason(e: FouineError) -> String {
    match e { FouineError::RootUnreadable { reason, .. } => reason, other => panic!("attendu RootUnreadable, reçu {other:?}") }
}

#[test]
fn missing_root_reason_does_not_mention_tcc() {
    let dir = tempfile::tempdir().unwrap();
    let r = reason(probe_root(&dir.path().join("inexistant")).unwrap_err());
    assert_eq!(r, ROOT_MISSING);
    assert!(!is_permission_denial(&r));
    assert!(!r.contains("permission") && !r.contains("privacy"), "{r}");
}

/// ÉCART ÉCRIT (docs/rust.md) : le Swift lit un octet du premier fichier, parce que TCC laisse
/// lister ~/Documents et refuse d'en lire les fichiers. Sous Linux, un dossier qui se liste est
/// une racine valable, et chaque fichier refusé se signale à son tour pendant le parcours ; la
/// sonde n'ouvre aucun fichier. La même donnée que le Swift passe donc ici, et le refus se
/// prouve sur le dossier lui-même.
#[test]
fn permission_denied_root_is_flagged_for_tcc_gesture() {
    if rustix::process::geteuid().is_root() { return }
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("fichier.txt");
    std::fs::write(&file, "contenu").unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o000)).unwrap();
    assert!(probe_root(dir.path()).is_ok(), "un fichier illisible ne refuse pas la racine");
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o000)).unwrap();
    let r = reason(probe_root(dir.path()).unwrap_err());
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(is_permission_denial(&r), "{r}");
}

#[test]
fn is_permission_denial_classifier() {
    assert!(is_permission_denial(READ_DENIED));
    assert!(!is_permission_denial(ROOT_MISSING));
    assert!(!is_permission_denial(""));
    // Un motif d'un binaire plus ancien, en français, n'est jamais pris pour un refus.
    assert!(!is_permission_denial("dossier introuvable (déplacé, renommé ou supprimé)"));
}
