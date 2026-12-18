//! `SearchTests.swift` : accents, exclusion, proximité, `--in`, facettes, filtres, pagination,
//! regroupement, totaux bornés, repli en flou, canal des noms, montants, quorum, sommaires.
use super::*;
use crate::query::{grouping, search::quorum_expression};
use std::collections::HashMap;

fn fixture() -> (TempDb, i64, i64) {
    let db = db();
    let chimie = add_doc(&db, "Users/alice/Livres/chimie.pdf", "pdf", "Livres", 1_600_000_000.0, None);
    let bio = add_doc(&db, "Users/alice/Cours/bio.docx", "docx", "Cours", 1_700_000_000.0, None);
    set_pages(&db, chimie, &[
        (1, "Le polymère est une macromolécule. Chromatographie sur papier."),
        (2, "Énergie libre F et enthalpie libre G, ou énergie de Gibbs."),
        (3, "azote et reduction dans un même paragraphe."),
        (4, "azote suivi de beaucoup de mots inutiles avant la reduction finale"),
    ]);
    set_pages(&db, bio, &[(1, "enthalpie et biologie dans la même page."), (2, "chromatographie appliquée à la biologie.")]);
    (db, chimie, bio)
}

fn facet(db: &Store, q: &SearchQuery, key: FacetKey) -> HashMap<String, i64> { db.facets(q, key).unwrap().into_iter().collect() }

#[test]
fn accent_insensitive_search() {
    let (db, chimie, _) = fixture();
    let unaccented = find(&db, "polymere");
    let accented = find(&db, "polymère");
    assert_eq!(unaccented.total_pages, 1);
    assert_eq!((unaccented.hits[0].doc_id, unaccented.hits[0].page), (chimie, 1));
    assert_eq!(pages_of(&accented), pages_of(&unaccented));
    assert!(unaccented.hits[0].snippet.contains('«'));
}

#[test]
fn not_excludes_the_whole_document() {
    let (db, chimie, _) = fixture();
    assert_eq!(find(&db, "enthalpie").total_pages, 2);
    let filtered = find(&db, "enthalpie -biologie");
    assert_eq!((filtered.total_pages, filtered.hits[0].doc_id), (1, chimie));
}

#[test]
fn near_respects_distance() {
    let (db, chimie, _) = fixture();
    let close = find(&db, "pres:10 energie libre gibbs");
    assert_eq!((close.hits[0].doc_id, close.hits[0].page), (chimie, 2));
    assert_eq!(find(&db, "azote reduction").total_pages, 2);
    assert_eq!(pages_of(&find(&db, "pres:3 azote reduction")), [3]);
    assert_eq!(sorted(&pages_of(&find(&db, "pres:12 azote reduction"))), [3, 4]);
}

#[test]
fn in_doc_ids_restricts_results() {
    let (db, chimie, bio) = fixture();
    assert_eq!(find(&db, "chromatographie").total_docs, 2);
    let one = db.search(&SearchQuery { in_doc_ids: vec![chimie], ..q("chromatographie") }).unwrap();
    assert_eq!((one.total_pages, docs_of(&one)), (1, vec![chimie]));
    let two = db.search(&SearchQuery { in_doc_ids: vec![chimie, bio], ..q("chromatographie") }).unwrap();
    assert_eq!((two.total_docs, sorted(&docs_of(&two))), (2, sorted(&[chimie, bio])));
}

#[test]
fn folder_and_extension_filters_apply_inside_the_subquery() {
    let (db, chimie, bio) = fixture();
    let folder = find(&db, "dossier:Cours chromatographie");
    assert_eq!((docs_of(&folder), folder.total_pages), (vec![bio], 1));
    assert_eq!(docs_of(&find(&db, "ext:pdf chromatographie")), [chimie]);
    let paged = SearchQuery { limit: 1, folders: vec!["Cours".into()], ..q("chromatographie") };
    let first = db.search(&paged).unwrap();
    assert_eq!((first.total_pages, docs_of(&first)), (1, vec![bio]));
}

#[test]
fn pagination_is_stable_across_offsets() {
    let db = db();
    let doc = add(&db, "Users/alice/Livres/pagination.pdf");
    let texts: Vec<String> = (1..=10).map(|n| format!("chromatographie page {n}")).collect();
    set_pages(&db, doc, &texts.iter().zip(1..).map(|(t, n)| (n, t.as_str())).collect::<Vec<_>>());
    let mut paged = SearchQuery { limit: 4, ..q("chromatographie") };
    let first = db.search(&paged).unwrap();
    assert_eq!((first.total_pages, first.hits.len()), (10, 4));
    paged.offset = 8;
    let last = db.search(&paged).unwrap();
    assert_eq!((last.total_pages, last.hits.len()), (10, 2));
}

#[test]
fn facets() {
    let (db, _, _) = fixture();
    let query = q("chromatographie");
    assert_eq!(facet(&db, &query, FacetKey::Folder), HashMap::from([("Livres".into(), 1), ("Cours".into(), 1)]));
    assert_eq!(facet(&db, &query, FacetKey::Ext), HashMap::from([("pdf".into(), 1), ("docx".into(), 1)]));
    let years = db.facets(&query, FacetKey::ModifiedYear).unwrap();
    assert_eq!(years.iter().map(|y| y.1).sum::<i64>(), 2);
    assert!(years.iter().all(|y| y.0.len() == 4));
    assert_eq!(facet(&db, &query, FacetKey::Source), HashMap::from([("native".into(), 2)]));
}

#[test]
fn source_facet_separates_ocr_from_native() {
    let db = db();
    let doc = add_doc(&db, "Users/alice/Cours/mixte.pdf", "pdf", "Cours", 1_700_000_000.0, None);
    set_pages(&db, doc, &[(1, "conversion native")]);
    db.complete_ocr(doc, 2, &ocr_page("conversion reconnue par Vision", 0.9)).unwrap();
    assert_eq!(facet(&db, &q("conversion"), FacetKey::Source),
               HashMap::from([("native".into(), 1), ("ocr_accurate".into(), 1)]));
}

#[test]
fn hit_carries_source_and_relative_path() {
    let db = db();
    let doc = add_doc(&db, "Users/alice/Cours/scan.pdf", "pdf", "Cours", 1_700_000_000.0, None);
    db.complete_ocr(doc, 4, &ocr_page("le taux de conversion mesuré", 0.9)).unwrap();
    let h = find(&db, "conversion").hits.remove(0);
    assert_eq!((h.path.as_str(), h.page, h.source, h.fuzzy_distance), ("Users/alice/Cours/scan.pdf", 4, PageSource::Ocr, 0));
}

#[test]
fn grouping_uses_best_page_plus_spread_formula() {
    let mut hits: Vec<Hit> = (1..=7).map(|p| hit(1, "a.pdf", p, -(p as f64))).collect();
    hits.push(hit(2, "b.pdf", 1, -1.0));
    let groups = grouping::group(&hits);
    assert_eq!(groups.len(), 2);
    assert_eq!((groups[0].doc_id, groups[0].hits.len(), groups[0].first_page), (1, 7, 1));
    assert!((groups[0].score - -7.0 * (1.0 + 0.15 * 8f64.log2())).abs() < 1e-9);
    assert!((groups[1].score - -1.0 * (1.0 + 0.15 * 2f64.log2())).abs() < 1e-9);
}

#[test]
fn excellent_note_beats_average_treatise() {
    let note = [hit(1, "note.pdf", 1, -10.0), hit(1, "note.pdf", 2, -10.0)];
    let treatise: Vec<Hit> = (1..=5).map(|p| hit(2, "treatise.pdf", p * 100, -5.0)).collect();
    let groups = grouping::group(&[treatise, note.to_vec()].concat());
    assert_eq!(groups.iter().map(|g| g.doc_id).collect::<Vec<_>>(), [1, 2]);
}

#[test]
fn equal_scores_are_broken_by_doc_id_whatever_the_input_order() {
    let (a, b) = (hit(10, "a.pdf", 1, -5.0), hit(20, "b.pdf", 1, -5.0));
    let ids = |h: &[Hit]| grouping::group(h).iter().map(|g| g.doc_id).collect::<Vec<_>>();
    assert_eq!(ids(&[a.clone(), b.clone()]), [10, 20]);
    assert_eq!(ids(&[b, a]), [10, 20]);
}

#[test]
fn a_hundred_shuffles_of_tied_documents_give_the_same_order() {
    let mut hits: Vec<Hit> = (1..=10).map(|d| hit(d, &format!("d{d}.pdf"), 1, -5.0)).collect();
    let mut seed: u64 = 0x2545_F491_4F6C_DD1D;
    for _ in 0..100 {
        // Fisher-Yates sur un générateur congruentiel : pas besoin d'une caisse pour mélanger.
        for i in (1..hits.len()).rev() {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            hits.swap(i, (seed >> 33) as usize % (i + 1));
        }
        assert_eq!(grouping::group(&hits).iter().map(|g| g.doc_id).collect::<Vec<_>>(), (1..=10).collect::<Vec<_>>());
    }
}

#[test]
fn single_document_remains_unchanged() {
    let groups = grouping::group(&[hit(42, "doc.pdf", 10, -3.0), hit(42, "doc.pdf", 2, -8.0), hit(42, "doc.pdf", 5, -1.0)]);
    assert_eq!(groups.len(), 1);
    assert_eq!((groups[0].doc_id, groups[0].hits.len(), groups[0].first_page), (42, 3, 2));
    assert_eq!(groups[0].hits.iter().map(|h| h.page).collect::<Vec<_>>(), [2, 5, 10]);
    assert!((groups[0].score - -8.0 * (1.0 + 0.15 * 4f64.log2())).abs() < 1e-9);
}

#[test]
fn empty_query_returns_nothing_without_throwing() {
    let db = db();
    let r = db.search(&SearchQuery { fts: "   ".into(), ..Default::default() }).unwrap();
    assert_eq!(r.total_pages, 0);
    assert!(r.hits.is_empty());
}

#[test]
fn approximate_totals_above_threshold() {
    let db = db();
    let d1 = add_doc(&db, "Users/alice/doc1.pdf", "pdf", "Cours", 1_700_000_000.0, None);
    let d2 = add_doc(&db, "Users/alice/doc2.pdf", "pdf", "Cours", 1_700_000_000.0, None);
    let mut p1: Vec<PageText> = (1..=40).map(|p| page(p, &format!("page {p} : reaction chimique avec catalyseur metallique"))).collect();
    p1.extend((41..=50).map(|p| page(p, &format!("page {p} : depot de platine pur"))));
    db.replace_pages(d1, &p1).unwrap();
    db.replace_pages(d2, &(1..=30).map(|p| page(p, &format!("page {p} : synthese organique et catalyseur acide"))).collect::<Vec<_>>()).unwrap();
    let under = db.search(&SearchQuery { fts: "platine".into(), approximate_threshold: 50, ..Default::default() }).unwrap();
    assert_eq!((under.total_pages, under.total_docs, under.totals_approximate), (10, 1, false));
    let over = db.search(&SearchQuery { fts: "catalyseur".into(), approximate_threshold: 50, ..Default::default() }).unwrap();
    assert_eq!((over.total_pages, over.total_docs, over.totals_approximate), (50, 2, true));
}

#[test]
fn approximate_threshold_is_per_query() {
    let db = db();
    let doc = add_doc(&db, "Users/alice/doc.pdf", "pdf", "Docs", 1_700_000_000.0, None);
    db.replace_pages(doc, &(1..=30).map(|p| page(p, &format!("page {p} : polymere lineaire"))).collect::<Vec<_>>()).unwrap();
    let bounded = db.search(&SearchQuery { fts: "polymere".into(), approximate_threshold: 25, ..Default::default() }).unwrap();
    assert_eq!((bounded.total_pages, bounded.totals_approximate), (25, true));
    let exact = db.search(&SearchQuery { fts: "polymere".into(), ..Default::default() }).unwrap();
    assert_eq!((exact.total_pages, exact.totals_approximate), (30, false));
}

fn typo_corpus() -> (TempDb, i64) {
    let db = db();
    let doc = add_doc(&db, "Users/alice/Cours/rapport.docx", "docx", "Cours", 1_700_000_000.0, None);
    set_pages(&db, doc, &[(1, "Le laboratoire de Villeurbanne accueille la conference."),
                          (2, "Une autre page qui parle de chimie analytique.")]);
    db.warm_vocabulary().unwrap();
    (db, doc)
}

fn fuzzy(input: &str, mode: FuzzyMode, scope: FuzzyScope) -> SearchQuery {
    SearchQuery { fuzzy: mode, fuzzy_scope: scope, ..q(input) }
}

#[test]
fn fuzzy_fallback_when_the_exact_search_finds_nothing() {
    let (db, doc) = typo_corpus();
    let r = db.search(&fuzzy("Villeurbane", FuzzyMode::Auto, FuzzyScope::OcrOnly)).unwrap();
    assert!(r.fuzzy_fallback);
    assert_eq!((docs_of(&r), r.hits[0].fuzzy_distance, r.total_pages), (vec![doc], 1, 1));
}

#[test]
fn no_fallback_when_the_exact_search_answers() {
    let (db, doc) = typo_corpus();
    let r = db.search(&fuzzy("Villeurbanne", FuzzyMode::Auto, FuzzyScope::OcrOnly)).unwrap();
    assert!(!r.fuzzy_fallback);
    assert_eq!((docs_of(&r), r.hits[0].fuzzy_distance), (vec![doc], 0));
}

#[test]
fn fuzzy_off_never_falls_back() {
    let (db, _) = typo_corpus();
    let r = db.search(&fuzzy("Villeurbane", FuzzyMode::Off, FuzzyScope::OcrOnly)).unwrap();
    assert!(r.hits.is_empty() && !r.fuzzy_fallback && r.total_pages == 0);
}

#[test]
fn a_fallback_query_is_not_replayed_again() {
    let (db, _) = typo_corpus();
    assert!(!db.search(&fuzzy("Villeurbanx", FuzzyMode::On, FuzzyScope::All)).unwrap().fuzzy_fallback);
}

#[test]
fn name_channel_answers_when_only_the_file_name_matches() {
    let db = db();
    let named = add(&db, "Users/alice/Livres/IP2022__Analyse.pdf");
    set_pages(&db, named, &[(1, "Une page dont le texte ne porte pas le sigle du titre.")]);
    let r = find(&db, "IP2022");
    assert!(r.hits.is_empty());
    assert_eq!(r.total_pages, 0);
    assert_eq!(r.name_matches.iter().map(|d| d.id).collect::<Vec<_>>(), [named]);
    assert_eq!(r.name_matches[0].rel_path, "Users/alice/Livres/IP2022__Analyse.pdf");
}

#[test]
fn name_channel_and_text_channel_both_answer() {
    let db = db();
    let named = add(&db, "Users/alice/Livres/enthalpie-cours.pdf");
    set_pages(&db, named, &[(1, "L'enthalpie libre G est definie ici.")]);
    let r = find(&db, "enthalpie");
    assert_eq!(docs_of(&r), [named]);
    assert_eq!(r.name_matches.iter().map(|d| d.id).collect::<Vec<_>>(), [named]);
    assert_eq!(r.total_pages, 1);
}

#[test]
fn name_channel_honours_filters_and_the_three_letter_rule() {
    let db = db();
    let livre = add(&db, "Users/alice/Livres/polymere.pdf");
    add_doc(&db, "Users/alice/Cours/polymere.docx", "docx", "Cours", 1_700_000_000.0, None);
    set_pages(&db, livre, &[(1, "texte quelconque")]);
    assert_eq!(find(&db, "polymere").name_matches.len(), 2);
    assert_eq!(find(&db, "dossier:Livres polymere").name_matches.iter().map(|d| d.id).collect::<Vec<_>>(), [livre]);
    let by_ext = find(&db, "ext:docx polymere");
    assert_eq!((by_ext.name_matches.len(), by_ext.name_matches[0].ext.as_str()), (1, "docx"));
    assert!(find(&db, "po").name_matches.is_empty());
}

#[test]
fn an_amount_is_found_typed_with_or_without_its_thousands_space() {
    let db = db();
    let doc = add(&db, "Users/alice/Livres/facture.pdf");
    set_pages(&db, doc, &[(1, "Total du mois : 1\u{202F}512,50 € toutes taxes comprises."),
                          (2, "Acompte de 1512,50 € verse le meme jour.")]);
    assert_eq!(sorted(&pages_of(&find(&db, "1512,50"))), [1, 2]);
    assert_eq!(sorted(&pages_of(&find(&db, "1 512,50"))), [1, 2]);
    assert_eq!(find(&db, "1512,51").total_pages, 0);
}

fn quorum_fixture() -> TempDb {
    let db = db();
    let doc = add(&db, "Users/alice/Livres/thermo.pdf");
    set_pages(&db, doc, &[
        (1, "la chaleur degagee par une reaction se mesure au calorimetre"),
        (2, "chaleur degagee lors du melange, mesure au calorimetre"),
        (3, "la chaleur produite par une reaction exothermique"),
        (4, "energie degagee par la reaction de combustion"),
        (5, "la chaleur specifique de l eau"),
    ]);
    db
}

#[test]
fn quorum_shows_the_pages_carrying_most_of_the_words() {
    let db = quorum_fixture();
    let mut query = SearchQuery { quorum: false, ..q("chaleur degagee reaction") };
    let strict = db.search(&query).unwrap();
    assert_eq!(pages_of(&strict), [1]);
    assert!(!strict.quorum);
    query.quorum = true;
    let relaxed = db.search(&query).unwrap();
    assert!(relaxed.quorum);
    assert_eq!(relaxed.hits[0].page, 1);
    assert_eq!(sorted(&pages_of(&relaxed)), [1, 2, 3, 4]);
    assert_eq!(relaxed.total_pages, 4);
}

#[test]
fn quorum_stays_silent_when_the_strict_search_is_enough() {
    let db = db();
    let doc = add(&db, "Users/alice/Livres/manuel.pdf");
    let mut texts: Vec<(u32, String)> = (1..=schema::QUORUM_TRIGGER as u32)
        .map(|n| (n, format!("chaleur degagee reaction numero {n}"))).collect();
    texts.push((99, "chaleur degagee seulement".into()));
    set_pages(&db, doc, &texts.iter().map(|(n, t)| (*n, t.as_str())).collect::<Vec<_>>());
    let strict = db.search(&SearchQuery { quorum: false, ..q("chaleur degagee reaction") }).unwrap();
    let armed = db.search(&q("chaleur degagee reaction")).unwrap();
    assert!(!armed.quorum);
    assert_eq!((pages_of(&armed), armed.total_pages), (pages_of(&strict), strict.total_pages));
}

#[test]
fn disarmed_quorum_changes_nothing() {
    let db = quorum_fixture();
    let query = SearchQuery { quorum: false, ..q("chaleur degagee reaction") };
    let before = db.search(&query).unwrap();
    assert_eq!(pages_of(&before), [1]);
    assert!(!before.quorum);
    assert_eq!(quorum_expression(&query, 0), None);
}

fn table_of_contents_fixture() -> TempDb {
    let db = db();
    let doc = add(&db, "Users/alice/Livres/analyse.pdf");
    set_pages(&db, doc, &[
        (1, "Table des matieres\n1 Spectroscopie infrarouge 12\n2 Spectroscopie de masse 24\n3 Spectroscopie RMN 36\n\
             4 Spectroscopie UV 48\n5 Spectroscopie Raman 60"),
        (2, "La spectroscopie infrarouge mesure l absorption des liaisons chimiques par le rayonnement, et sert a \
             identifier les groupes."),
        (3, "En spectroscopie de masse, l echantillon est ionise puis separe selon le rapport masse sur charge des \
             fragments."),
    ]);
    db
}

#[test]
fn table_of_contents_goes_behind_the_other_results() {
    let db = table_of_contents_fixture();
    let mut query = SearchQuery { demote_table_of_contents: false, ..q("spectroscopie") };
    let before = db.search(&query).unwrap();
    assert_eq!(before.hits[0].page, 1);
    assert!(!before.hits.iter().any(|h| h.table_of_contents));
    query.demote_table_of_contents = true;
    let after = db.search(&query).unwrap();
    assert_eq!(after.hits.last().unwrap().page, 1);
    assert_eq!(sorted(&pages_of(&after)), sorted(&pages_of(&before)));
    assert_eq!(after.total_pages, before.total_pages);
    assert_eq!(after.hits.iter().filter(|h| h.table_of_contents).map(|h| h.page).collect::<Vec<_>>(), [1]);
}

#[test]
fn demotion_keeps_the_order_of_the_other_pages() {
    let db = table_of_contents_fixture();
    let others = |demote: bool| -> Vec<u32> {
        let r = db.search(&SearchQuery { demote_table_of_contents: demote, ..q("spectroscopie") }).unwrap();
        pages_of(&r).into_iter().filter(|p| *p != 1).collect()
    };
    assert_eq!(others(true), others(false));
}
