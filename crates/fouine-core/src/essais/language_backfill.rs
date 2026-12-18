//! `LanguageBackfillTests.swift` : le rattrapage des langues depuis le texte en base. Le Rust
//! ne rend que le COMPTE des documents à faire (`documents_without_language`) : la liste se lit
//! ici en SQL. `resetLanguageIfUndetermined` n'existe pas à part : l'écriture d'une page
//! reconnue fait ce travail, et c'est ce qui est essayé.
use super::*;
use crate::query::UNDETERMINED_LANGUAGE as UND;

/// Le détecteur des essais Swift : le premier mot de la première page, `?` pour « rien ».
fn first_word(pages: &[PageText]) -> Option<String> {
    pages.first()?.text.split(' ').next().filter(|w| *w != "?" && !w.is_empty()).map(str::to_owned)
}

fn indexed(db: &Store, rel: &str, pages: &[&str], lang: Option<&str>, n_pages: Option<i64>) -> i64 {
    let id = db.upsert_doc(&DocRecord { n_pages: n_pages.unwrap_or(pages.len().max(1) as i64), state: DocState::Extracted,
                                        lang: lang.map(Into::into), ..testing::record(rel) }).unwrap();
    if !pages.is_empty() { set_pages(db, id, &pages.iter().copied().zip(1..).map(|(t, n)| (n, t)).collect::<Vec<_>>()); }
    id
}

fn lang(db: &Store, id: i64) -> Option<String> { db.doc_row(id).unwrap().unwrap().record.lang }

/// Ceux que le prochain rattrapage lirait, dans son ordre : extraits, avec du texte, sans langue.
fn waiting(db: &Store) -> Vec<i64> {
    let ids = ints(db, "SELECT id FROM docs WHERE (lang IS NULL OR lang = '') AND state = 1 AND n_pages > 0
        AND EXISTS (SELECT 1 FROM page_fts_docsize p WHERE p.id / 100000 = docs.id) ORDER BY id");
    assert_eq!(ids.len() as i64, db.documents_without_language().unwrap());
    ids
}

fn backfill(db: &Store, limit: usize) -> LanguageReport { db.backfill_languages(limit, 4_000, first_word).unwrap() }

#[test]
fn liste_bornee_et_ordonnee() {
    let db = db();
    let ids: Vec<i64> = (1..=5).map(|i| indexed(&db, &format!("Users/a/d{i}.pdf"), &["fr texte"], None, None)).collect();
    assert_eq!(db.documents_without_language().unwrap(), 5);
    // Ordonné par id : le rattrapage avance dans le fonds au lieu de repiocher les mêmes.
    backfill(&db, 3);
    assert_eq!(waiting(&db), ids[3..]);
    assert_eq!(backfill(&db, 0).scanned, 0);
}

#[test]
fn seuls_les_documents_extraits_sans_langue_sont_candidats() {
    let db = db();
    let sans = indexed(&db, "Users/a/sans.pdf", &["fr a"], None, None);
    indexed(&db, "Users/a/avec.pdf", &["fr b"], Some("fr"), None);
    db.upsert_doc(&DocRecord { n_pages: 3, ..testing::record("Users/a/neuf.pdf") }).unwrap();
    indexed(&db, "Users/a/vide.pdf", &[], None, Some(0));
    assert_eq!(waiting(&db), [sans]);
}

#[test]
fn rattrapage_ecrit_les_codes_et_le_jeton_indetermine() {
    let db = db();
    let fr = indexed(&db, "Users/a/fr.pdf", &["fr enthalpie"], None, None);
    let en = indexed(&db, "Users/a/en.pdf", &["en enthalpy"], None, None);
    let und = indexed(&db, "Users/a/court.pdf", &["? ?"], None, None);
    let r = backfill(&db, 100);
    assert_eq!((r.scanned, r.determined, r.remaining), (3, 2, 0));
    assert_eq!(r.languages, [("en".to_owned(), 1), ("fr".to_owned(), 1), (UND.to_owned(), 1)].into());
    assert_eq!((lang(&db, fr).as_deref(), lang(&db, en).as_deref()), (Some("fr"), Some("en")));
    assert_eq!(lang(&db, und).as_deref(), Some(UND), "« und » et non NULL : sinon relu à chaque passe, pour rien");
}

#[test]
fn aucun_document_n_est_relu_deux_fois() {
    let db = db();
    indexed(&db, "Users/a/court.pdf", &["? ?"], None, None);
    indexed(&db, "Users/a/blanc.pdf", &["?"], None, None);
    assert_eq!(backfill(&db, 100).scanned, 2);
    let second = backfill(&db, 100);
    assert_eq!((second.scanned, second.remaining), (0, 0), "la deuxième exécution ne trouve plus rien");
    assert!(waiting(&db).is_empty());
}

#[test]
fn limite_et_reste() {
    let db = db();
    for i in 1..=5 { indexed(&db, &format!("Users/a/d{i}.pdf"), &["fr texte"], None, None); }
    let r = backfill(&db, 2);
    assert_eq!((r.scanned, r.remaining, r.distribution().as_str()), (2, 3, "fr 2"), "au plus `limit` documents par exécution");
    let next = backfill(&db, 10);
    assert_eq!((next.scanned, next.remaining), (3, 0));
}

/// Trois régions réparties : la couverture et la bibliographie d'un livre ne décident pas seules.
#[test]
fn echantillon_reparti() {
    let db = db();
    let long = format!("fr {}", "a".repeat(300));
    indexed(&db, "Users/a/pave.pdf", &vec![long.as_str(); 20], None, None);
    let seen = std::cell::RefCell::new(vec![]);
    db.backfill_languages(1, 1_000, |p| { *seen.borrow_mut() = p.to_vec(); Some("fr".into()) }).unwrap();
    let seen = seen.into_inner();
    let read: Vec<u32> = seen.iter().map(|p| p.page).collect();
    assert!(!read.contains(&1), "la tête du document ne décide plus de la langue : {read:?}");
    assert!(read.iter().any(|p| *p <= 5) && read.iter().any(|p| (8..=13).contains(p)) && read.iter().any(|p| *p >= 16), "{read:?}");
    assert!(seen.iter().map(|p| p.text.chars().count()).sum::<usize>() <= 1_100, "l'échantillon reste borné");
}

#[test]
fn document_court_lu_d_un_bloc() {
    let db = db();
    indexed(&db, "Users/a/lettre.pdf", &["fr page 1", "fr page 2"], None, None);
    let seen = std::cell::RefCell::new(vec![]);
    db.backfill_languages(1, 1_000, |p| { *seen.borrow_mut() = p.iter().map(|p| p.page).collect(); Some("fr".into()) }).unwrap();
    assert_eq!(seen.into_inner(), [1, 2]);
}

#[test]
fn reinitialisation_de_toutes_les_langues() {
    let db = db();
    indexed(&db, "Users/a/fr.pdf", &["fr a"], Some("fr"), None);
    indexed(&db, "Users/a/hu.pdf", &["en b"], Some("hu"), None);
    indexed(&db, "Users/a/und.pdf", &["? c"], Some(UND), None);
    let brouillon = add_doc(&db, "Users/a/brouillon.pdf", "pdf", "Livres", 1_700_000_000.0, Some("fr"));
    assert_eq!(db.documents_without_language().unwrap(), 0);
    assert_eq!(db.reset_all_languages().unwrap(), 3);
    assert_eq!(db.documents_without_language().unwrap(), 3);
    let r = backfill(&db, usize::MAX);
    assert_eq!(r.scanned, 3);
    assert_eq!(r.languages, [("en".to_owned(), 1), ("fr".to_owned(), 1), (UND.to_owned(), 1)].into(), "« hu » a bien été rejugé");
    assert_eq!(lang(&db, brouillon).as_deref(), Some("fr"), "un document non lu n'est pas touché");
}

#[test]
fn facette_et_filtre_voient_null_et_und_de_la_meme_facon() {
    let db = db();
    let nul = indexed(&db, "Users/a/nul.pdf", &["enthalpie ?"], None, None);
    let und = indexed(&db, "Users/a/und.pdf", &["enthalpie ?"], Some(UND), None);
    let fr = indexed(&db, "Users/a/fr.pdf", &["enthalpie libre"], Some("fr"), None);
    assert_eq!(sorted(&db.facets(&q("enthalpie"), FacetKey::Lang).unwrap()), [("fr".to_owned(), 1), (UND.to_owned(), 2)],
               "une seule ligne « und », et non deux");
    let only = |l: &str| db.search(&SearchQuery { langs: vec![l.into()], ..q("enthalpie") }).unwrap();
    assert_eq!((sorted(&docs_of(&only(UND))), only(UND).total_docs), (vec![nul, und], 2));
    assert_eq!(docs_of(&only("fr")), [fr]);
}

#[test]
fn apres_rattrapage_la_facette_se_peuple() {
    let db = db();
    indexed(&db, "Users/a/fr.pdf", &["fr enthalpie libre"], None, None);
    indexed(&db, "Users/a/en.pdf", &["en enthalpie free"], None, None);
    indexed(&db, "Users/a/court.pdf", &["? enthalpie"], None, None);
    let facet = || sorted(&db.facets(&q("enthalpie"), FacetKey::Lang).unwrap());
    assert_eq!(facet(), [(UND.to_owned(), 3)], "avant : une seule valeur, la facette ne dit rien");
    backfill(&db, 100);
    assert_eq!(facet(), [("en".to_owned(), 1), ("fr".to_owned(), 1), (UND.to_owned(), 1)]);
}

#[test]
fn document_und_devient_null_puis_rattrape_quand_texte_ocr_est_ecrit() {
    let db = db();
    let doc = indexed(&db, "Users/a/scan.pdf", &[], Some(UND), Some(1));
    assert_eq!(db.documents_without_language().unwrap(), 0, "« und » n'est pas compté avant l'OCR");
    db.complete_ocr(doc, 1, &ocr_page("fr un texte en francais avec largement assez de caracteres pour etre utile", 0.9)).unwrap();
    assert_eq!(lang(&db, doc), None, "remise à NULL par l'OCR : le document redevient candidat");
    assert_eq!((db.documents_without_language().unwrap(), waiting(&db)), (1, vec![doc]));
    let r = backfill(&db, 100);
    assert_eq!((r.scanned, r.determined, lang(&db, doc).as_deref()), (1, 1, Some("fr")));
    assert_eq!(db.documents_without_language().unwrap(), 0);
}

#[test]
fn document_deja_fr_ne_change_pas_quand_texte_ocr_est_ecrit() {
    let db = db();
    let doc = indexed(&db, "Users/a/deja_fr.pdf", &["fr texte natif"], Some("fr"), Some(2));
    db.complete_ocr(doc, 2, &ocr_page("en some english text from OCR which should not override document language", 0.9)).unwrap();
    assert_eq!(lang(&db, doc).as_deref(), Some("fr"));
    assert_eq!(db.documents_without_language().unwrap(), 0);
}

#[test]
fn document_und_reste_und_si_texte_ocr_indeterminable_et_ne_boucle_pas() {
    let db = db();
    let doc = indexed(&db, "Users/a/charabia.pdf", &[], Some(UND), Some(1));
    db.complete_ocr(doc, 1, &ocr_page("? du bruit et des symboles sans langue reconnaissable 123456789", 0.9)).unwrap();
    assert_eq!((lang(&db, doc), db.documents_without_language().unwrap()), (None, 1));
    let r = backfill(&db, 100);
    assert_eq!((r.scanned, r.determined, lang(&db, doc).as_deref()), (1, 0, Some(UND)));
    assert_eq!(db.documents_without_language().unwrap(), 0);
    assert_eq!(backfill(&db, 100).scanned, 0, "aucun document n'est relu à la passe suivante");
}

/// `und` et la chaîne vide redeviennent NULL quand du texte reconnu arrive ; une vraie langue et
/// NULL ne bougent pas.
#[test]
fn reset_language_if_undetermined_directement() {
    let db = db();
    let mk = |name: &str, l: Option<&str>| {
        let id = indexed(&db, &format!("Users/a/{name}.pdf"), &[], l, Some(1));
        db.complete_ocr(id, 1, &ocr_page("une page reconnue assez longue pour compter", 0.9)).unwrap();
        lang(&db, id)
    };
    assert_eq!(mk("und", Some(UND)), None);
    assert_eq!(mk("empty", Some("")), None);
    assert_eq!(mk("fr", Some("fr")).as_deref(), Some("fr"));
    assert_eq!(mk("nil", None), None);
}
