//! `QueryParserTests.swift` : la table de la saisie à l'expression FTS5.
use crate::query::{folders, morphology::{self, Expansions}, parser::*};
use crate::{FouineError, SearchQuery};

fn fts(input: &str) -> Result<String, QueryError> { Ok(parse(input)?.fts()) }
fn ok(input: &str) -> String { fts(input).unwrap() }
fn err(input: &str) -> QueryError { fts(input).unwrap_err() }
fn strings(v: &[&str]) -> Vec<String> { v.iter().map(|s| s.to_string()).collect() }

#[test]
fn bare_words_become_and() { assert_eq!(ok("azote reduction"), "azote AND reduction"); }

#[test]
fn quoted_phrase_stays_a_phrase() { assert_eq!(ok("\"gaz parfait\""), "\"gaz parfait\""); }

#[test]
fn prefix_is_preserved() { assert_eq!(ok("spectro*"), "spectro*"); }

#[test]
fn negation_leaves_the_match_and_feeds_negative_fts() {
    let parsed = parse("enthalpie -biologie").unwrap();
    assert_eq!((parsed.fts().as_str(), parsed.negative().as_deref()), ("enthalpie", Some("biologie")));
    let multi = parse("enthalpie -biologie -geologie").unwrap();
    assert_eq!((multi.fts().as_str(), multi.negative().as_deref()), ("enthalpie", Some("biologie OR geologie")));
    assert_eq!(parse("enthalpie").unwrap().negative(), None);
    assert_eq!(err("-biologie"), QueryError::ExclusionOnly);
}

#[test]
fn proximity_becomes_near() {
    assert_eq!(ok("pres:5 azote reduction"), "NEAR(azote reduction, 5)");
    assert_eq!(ok("pres:10 energie libre gibbs"), "NEAR(energie libre gibbs, 10)");
}

#[test]
fn folder_filter_leaves_the_text_alone() {
    let parsed = parse("dossier:Cours enthalpie").unwrap();
    assert_eq!(parsed.fts(), "enthalpie");
    assert_eq!(parsed.folders, ["Cours"]);
    assert!(parsed.exts.is_empty());
}

#[test]
fn quoted_folder_label_with_spaces() {
    let parsed = parse("dossier:\"Mes cours\" enthalpie").unwrap();
    assert_eq!((parsed.fts().as_str(), &parsed.folders), ("enthalpie", &strings(&["Mes cours"])));
    assert_eq!(parse("enthalpie dossier:\"Mes cours").unwrap().folders, ["Mes cours"]);
    assert_eq!(parse("ext:\"pdf\" azote").unwrap().exts, ["pdf"]);
    assert_eq!(ok("\"gaz parfait\" azote"), "\"gaz parfait\" AND azote");
}

#[test]
fn extension_filter() {
    let parsed = parse("ext:PDF chromatographie").unwrap();
    assert_eq!((parsed.fts().as_str(), &parsed.exts), ("chromatographie", &strings(&["pdf"])));
}

#[test]
fn combined_filters() {
    let parsed = parse("dossier:Livres ext:pdf \"gaz parfait\" azote").unwrap();
    assert_eq!((&parsed.folders, &parsed.exts), (&strings(&["Livres"]), &strings(&["pdf"])));
    assert_eq!(parsed.fts(), "\"gaz parfait\" AND azote");
}

#[test]
fn short_prefix_is_refused() {
    for short in ["ch*", "a*", "abc*"] {
        let e = err(short);
        assert_eq!(e, QueryError::PrefixTooShort(short.trim_end_matches('*').into()));
        assert_eq!(e.to_string(), "prefix too short, give at least 4 letters");
    }
    assert_eq!(ok("abcd*"), "abcd*");
}

#[test]
fn bare_fts_operators_are_refused() {
    for word in ["AND", "OR", "NOT"] {
        let e = err(&format!("polymere {word} catalyse"));
        assert_eq!(e, QueryError::Operator(word.into()));
        assert_eq!(e.to_string(), format!("“{word}” is a search operator, not a word: Fouine combines words with AND \
            by default; to exclude a word, write -word (put it in quotes to search for the word itself)"));
        assert_eq!(err(&format!("polymere -{word}")), QueryError::Operator(word.into()));
        assert_eq!(err(&format!("pres:3 azote {word} carbone")), QueryError::Operator(word.into()));
    }
}

#[test]
fn lowercase_operators_stay_ordinary_words() {
    assert_eq!(ok("or"), "or");
    assert_eq!(ok("and not"), "and AND not");
    assert_eq!(ok("Or"), "Or");
    assert_eq!(ok("\"OR\""), "\"OR\"");
}

#[test]
fn near_is_refused_only_before_a_parenthesis() {
    assert_eq!(err("NEAR(azote carbone, 5)"), QueryError::Operator("NEAR".into()));
    assert_eq!(err("NEAR (azote carbone, 5)"), QueryError::Operator("NEAR".into()));
    assert_eq!(ok("azote NEAR carbone"), "azote AND NEAR AND carbone");
}

#[test]
fn unknown_folder_is_named_with_the_ones_that_exist() {
    let e = folders::resolve(&strings(&["Cour"]), &strings(&["M2SU", "Livres"])).unwrap_err();
    assert_eq!(e, QueryError::UnknownFolder { asked: "Cour".into(), known: strings(&["Livres", "M2SU"]) });
    assert_eq!(e.to_string(), "unknown folder “Cour” — yours are: Livres, M2SU");
    assert_eq!(folders::resolve(&strings(&["Cour"]), &[]).unwrap(), ["Cour"]);
}

#[test]
fn folder_label_is_canonicalised_by_case_only() {
    assert_eq!(folders::resolve(&strings(&["livres"]), &strings(&["Livres"])).unwrap(), ["Livres"]);
    assert_eq!(folders::resolve(&strings(&["Mes cours"]), &strings(&["Mes cours", "Livres"])).unwrap(), ["Mes cours"]);
    assert!(folders::resolve(&[], &strings(&["Livres"])).unwrap().is_empty());
    assert!(folders::resolve(&strings(&["Ecole"]), &strings(&["École"])).is_err());
}

#[test]
fn empty_query_is_refused() { assert_eq!(err("dossier:Cours"), QueryError::Empty); }

#[test]
fn special_characters_are_quoted() {
    assert_eq!(ok("c(n)"), "\"c(n)\"");
    assert_eq!(ok("a:b"), "\"a:b\"");
    assert_eq!(ok("sous-titre azote"), "\"sous-titre\" AND azote");
    assert_eq!(ok("^caret"), "\"^caret\"");
}

#[test]
fn raw_terms_are_kept_for_fuzzy_expansion() {
    let mut terms = parse("dossier:Cours enthalpie \"gaz parfait\" -biologie pres:5 azote reduction").unwrap().terms();
    terms.sort();
    assert_eq!(terms, ["azote", "enthalpie", "reduction"]);
}

#[test]
fn search_query_carries_filters_and_terms() {
    let q = SearchQuery { limit: 7, ..query("dossier:Cours ext:pdf enthalpie").unwrap() };
    assert_eq!((q.fts.as_str(), &q.folders, &q.exts, &q.terms, q.limit),
               ("enthalpie", &strings(&["Cours"]), &strings(&["pdf"]), &strings(&["enthalpie"]), 7));
}

#[test]
fn substitution_builds_or_groups_outside_phrases_and_near() {
    let table: Expansions = [("azote".to_string(), vec!["azotr".to_string()])].into();
    assert_eq!(morphology::substitute("azote AND \"gaz azote\" AND NEAR(azote reduction, 5)", &table),
               "(\"azote\" OR \"azotr\") AND \"gaz azote\" AND NEAR(azote reduction, 5)");
}

#[test]
fn substitution_is_an_identity_without_expansions() {
    assert_eq!(morphology::substitute("enthalpie AND polymere", &Expansions::new()), "enthalpie AND polymere");
}

#[test]
fn english_prefix_aliases() {
    assert_eq!(ok("near:5 azote reduction"), "NEAR(azote reduction, 5)");
    assert_eq!(ok("NEAR:5 azote reduction"), "NEAR(azote reduction, 5)");
    let folder = parse("folder:Livres energie").unwrap();
    assert_eq!((&folder.folders, folder.fts().as_str()), (&strings(&["Livres"]), "energie"));
    assert_eq!(parse("folder:\"Mes cours\" enthalpie").unwrap().folders, ["Mes cours"]);
    assert_eq!(parse("folder:Livres energie").unwrap().folders, parse("dossier:Livres energie").unwrap().folders);
}

#[test]
fn an_unknown_prefix_is_refused_and_names_the_filters() {
    for word in ["type:pdf", "dans:Livres", "TYPE:pdf"] {
        let head = word.split(':').next().unwrap().to_lowercase();
        assert_eq!(err(&format!("azote {word}")).to_string(), format!("“{head}:” is not a filter — filters are \
            dossier:/folder:, ext:, pres:/near:, nom:/name:, texte:/body:, chemin:/path:"));
    }
    assert_eq!(err("pres:5 azote type:pdf"), QueryError::UnknownPrefix("type:".into()));
}

#[test]
fn what_looks_like_a_prefix_and_is_not() {
    assert_eq!(ok("https://exemple.org"), "\"https://exemple.org\"");
    assert_eq!(ok("10:30"), "\"10:30\"");
    assert_eq!(ok("a:b"), "\"a:b\"");
    assert_eq!(ok("\"type:pdf\""), "\"type:pdf\"");
    assert!(fts("azote -type:pdf").is_err());
    assert_eq!(unknown_prefix("type:"), None);
    assert_eq!(unknown_prefix("dossier:Livres"), None);
}

#[test]
fn typographic_quotes_and_the_curly_apostrophe_are_normalized() {
    for typed in ["\u{201C}gaz parfait\u{201D}", "\u{201E}gaz parfait\u{201F}", "\u{2033}gaz parfait\u{2033}",
                  "\u{00AB}gaz parfait\u{00BB}"] {
        assert_eq!(ok(typed), "\"gaz parfait\"", "{typed}");
    }
    assert_eq!(ok("l\u{2019}azote"), ok("l'azote"));
    assert_eq!(normalize_quotes("\u{201C}a\u{201D} \u{00AB}b\u{00BB} l\u{2019}c"), "\"a\" \"b\" l'c");
}

#[test]
fn french_guillemets_with_inner_spaces_make_the_phrase() {
    assert_eq!(parse("\u{00AB} catalyse \u{00BB}").unwrap().nodes, [Node::Phrase("catalyse".into())]);
    assert_eq!(parse("dossier:\u{00AB}\u{202F}Mes cours\u{202F}\u{00BB} x").unwrap().folders, ["Mes cours"]);
}

#[test]
fn name_prefix_feeds_name_terms_and_not_the_page() {
    let plan = query("nom:rapport azote").unwrap();
    assert_eq!((&plan.name_terms, plan.fts.as_str()), (&strings(&["rapport"]), "azote"));
    assert_eq!(query("name:\"analyse JB\"").unwrap().name_terms, ["analyse JB"]);
    assert!(parse("nom:rapport").unwrap().nodes.is_empty());
    assert_eq!(parse("nom:rapport -brouillon").unwrap().negative().as_deref(), Some("brouillon"));
    assert_eq!(parse("nom:").unwrap_err(), QueryError::Empty);
}

#[test]
fn body_prefix_is_a_page_term_that_turns_the_name_off() {
    let body = query("texte:rapport annuel").unwrap();
    assert_eq!((body.fts.as_str(), &body.terms, body.name_boost), ("rapport AND annuel", &strings(&["rapport", "annuel"]), false));
    assert!(query("rapport annuel").unwrap().name_boost);
    assert_eq!(parse("body:\"gaz parfait\"").unwrap().nodes, [Node::Phrase("gaz parfait".into())]);
}

#[test]
fn amounts_carry_both_spellings() {
    assert_eq!(ok("1512,50"), "(\"1512,50\" OR \"1 512,50\")");
    assert_eq!(ok("1 512,50"), "(\"1 512,50\" OR \"1512,50\")");
    assert_eq!(ok("12345,67"), "(\"12345,67\" OR \"12 345,67\")");
    assert_eq!(ok("1512.50"), "(\"1512.50\" OR \"1 512.50\")");
    assert_eq!(ok("facture 1 512,50"), "facture AND (\"1 512,50\" OR \"1512,50\")");
}

#[test]
fn short_numbers_and_years_keep_their_single_form() {
    assert_eq!(ok("2003"), "2003");
    assert_eq!(ok("512,50"), "\"512,50\"");
    assert_eq!(ok("15125"), "15125");
    assert_eq!(ok("1 512"), "1 AND 512");
}

#[test]
fn dotted_words_are_quoted() {
    assert_eq!(ok("batch_uree.py"), "\"batch_uree.py\"");
    assert_eq!(ok("rapport v1.2"), "rapport AND \"v1.2\"");
    assert_eq!(ok("uree.py*"), "\"uree.py\"*");
    assert_eq!(parse("cuve -batch_uree.py").unwrap().negative().as_deref(), Some("\"batch_uree.py\""));
    assert_eq!(ok("batch_uree"), "batch_uree");
    assert_eq!(ok("réacteur"), "réacteur");
}

#[test]
fn dotted_words_are_valid_fts5() {
    let c = rusqlite::Connection::open_in_memory().unwrap();
    c.execute_batch("CREATE VIRTUAL TABLE t USING fts5(body); INSERT INTO t VALUES ('python3 batch_uree.py')").unwrap();
    let count = |m: &str| c.query_row("SELECT count(*) FROM t WHERE t MATCH ?", [m], |r| r.get::<_, i64>(0));
    for input in ["batch_uree.py", "uree.py", "a.b", "uree.py*", "v1.2.3"] {
        assert!(count(&ok(input)).is_ok(), "{input}");
    }
    assert_eq!(count(&ok("batch_uree.py")).unwrap(), 1);
    // Le refus d'une exclusion seule se traduit en usage (64), comme `QueryError` côté Swift.
    assert_eq!(FouineError::from(err("-biologie")).exit_code(), 64);
}
