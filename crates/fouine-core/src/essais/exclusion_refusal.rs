//! `ExclusionRefusalTests.swift` : ce qui s'exclut, ce qui se refuse, et le SQL qui ne bouge pas
//! quand aucune exclusion n'est écrite.
use super::*;
use crate::query::search::{doc_clauses, name_exclude, page_filter};

#[test]
fn the_four_document_filters_still_exclude() {
    assert_eq!(q("azote -dossier:Cours").folder_excludes, ["Cours"]);
    assert_eq!(q("azote -folder:Cours").folder_excludes, ["Cours"]);
    assert_eq!(q("azote -ext:MD").ext_excludes, ["md"]);
    assert_eq!(q("azote -nom:brouillon").name_excludes, ["brouillon"]);
    assert_eq!(q("azote -name:brouillon").name_excludes, ["brouillon"]);
    assert_eq!(q("azote -chemin:Archive").path_excludes, ["Archive"]);
    assert_eq!(q("azote -path:Archive").path_excludes, ["Archive"]);
    assert_eq!(q("azote -dossier:\"Mes cours\"").folder_excludes, ["Mes cours"]);
}

#[test]
fn an_unknown_prefix_is_refused_in_the_negative_too() {
    for (input, prefix) in [("azote -type:pdf", "type:"), ("azote -dans:Livres", "dans:"), ("azote -TYPE:pdf", "type:")] {
        let e = parse(input).unwrap_err();
        assert_eq!(e, QueryError::UnknownPrefix(prefix.into()), "{input}");
        assert_eq!(e.to_string(), format!("“{prefix}” is not a filter — filters are \
            dossier:/folder:, ext:, pres:/near:, nom:/name:, texte:/body:, chemin:/path:"));
    }
}

#[test]
fn a_known_prefix_that_cannot_be_excluded_is_refused_with_the_rule() {
    for (input, prefix) in [("azote -texte:reacteur", "texte:"), ("azote -body:reactor", "body:"), ("azote -pres:5", "pres:"), ("azote -NEAR:5", "near:")] {
        let e = parse(input).unwrap_err();
        assert_eq!(e, QueryError::NotExcludable(prefix.into()), "{input}");
        assert_eq!(e.to_string(), format!("“{prefix}” cannot be excluded. The filters that can are \
            dossier:/folder:, ext:, nom:/name:, chemin:/path:. To leave out a word, write -word."));
    }
}

#[test]
fn word_exclusions_are_untouched() {
    for (input, negative) in [("azote -biologie", Some("biologie")), ("azote -10:30", Some("\"10:30\"")),
                              ("azote -https://exemple.org", Some("\"https://exemple.org\"")), ("azote -t:x", Some("\"t:x\"")),
                              ("azote -ext:", None)] {
        let plan = q(input);
        assert_eq!(plan.negative.as_deref(), negative, "{input}");
        assert_eq!(plan.fts, "azote", "{input}");
    }
    assert_eq!(parse("\"-type:pdf\"").unwrap().fts(), "\"-type:pdf\"");
}

#[test]
fn sql_is_unchanged_when_nothing_is_excluded() {
    for input in ["azote", "azote dossier:Livres", "azote ext:pdf", "azote nom:rapport", "azote chemin:Offres", "azote texte:reacteur", "pres:5 azote reacteur"] {
        let plan = q(input);
        assert!(plan.folder_excludes.is_empty() && plan.ext_excludes.is_empty() && plan.name_excludes.is_empty() && plan.path_excludes.is_empty(), "{input}");
        assert!(!doc_clauses(&plan, "").0.iter().any(|c| c.contains("NOT IN") || c.contains("= 0")), "{input}");
        assert!(!page_filter(&plan, "p.rowid").sql.contains("NOT IN"), "{input}");
        assert_eq!(name_exclude(&plan), None, "{input}");
    }
    let plain = page_filter(&q("azote"), "p.rowid");
    assert_eq!((plain.join.as_str(), plain.sql.as_str()), ("", ""));
    assert!(plain.args.is_empty());
    // Le Rust filtre la page par son rowid (le document en est le quotient) ; la clause des
    // documents est celle du Swift au caractère près.
    assert_eq!(page_filter(&q("azote dossier:Livres"), "p.rowid").sql,
               format!(" AND (p.rowid / {}) IN (SELECT id FROM docs WHERE top_folder IN (?))", crate::schema::PAGES_PER_DOC));
}
