//! `TableOfContentsProbeTests.swift` : la sonde des sommaires. Les extraits réels restent dans le
//! fichier Swift, d'où cet essai les relit : mêmes données, jamais recopiées.
use crate::query::toc::{ends_with_number, is_table_of_contents, signs};
use std::collections::BTreeMap;

struct Pages { tables: BTreeMap<String, String>, prose: BTreeMap<String, String>, own_contents: String }

fn pages() -> Pages {
    let swift = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../Tests/FouineCoreTests/TableOfContentsProbeTests.swift")).unwrap();
    let unescape = |s: &str| s.replace("\\n", "\n");
    let table = |name: &str| -> BTreeMap<String, String> {
        let start = swift.find(&format!("static let {name}: [String: String] = [")).unwrap();
        swift[start..].lines().skip(1).take_while(|l| l.trim() != "]")
            .filter_map(|l| l.trim().strip_prefix('"')?.strip_suffix("\",")?.split_once("\": \"").map(|(k, v)| (k.into(), unescape(v))))
            .collect()
    };
    let own = swift.lines().find_map(|l| l.trim().strip_prefix("static let proseStartingWithItsOwnContents = \"")).unwrap();
    Pages { tables: table("tables"), prose: table("prose"), own_contents: unescape(own.strip_suffix('"').unwrap()) }
}
fn count(text: &str) -> usize { signs(text).iter().filter(|s| **s).count() }

#[test]
fn real_tables_of_contents_are_recognised() {
    let p = pages();
    assert_eq!(p.tables.len(), 7);
    for key in ["445/9", "121/13", "791/7", "804/14"] { assert!(is_table_of_contents(&p.tables[key]), "{key}"); }
}

#[test]
fn the_tables_the_probe_misses() {
    let p = pages();
    for key in ["445/10", "764/177"] { assert!(!is_table_of_contents(&p.tables[key]), "{key}"); }
    assert!(signs(&p.tables["787/13"])[0], "787/13 : les lignes numérotées");
}

#[test]
fn no_prose_page_is_taken_for_a_table_of_contents() {
    let p = pages();
    for (key, text) in &p.prose { assert!(!is_table_of_contents(text), "{key}"); }
    assert_eq!(p.prose.len(), 20);
}

#[test]
fn a_prose_page_whose_head_is_a_contents_block() { assert!(is_table_of_contents(&pages().own_contents)); }

#[test]
fn numbered_lines_sign_alone() {
    assert!(signs("Chapitre premier 12\nChapitre second 24\nChapitre troisieme 36")[0]);
    assert!(!signs("La reaction degage 36 kilojoules par mole de reactif consomme, ce qui se mesure au calorimetre isotherme.")[0]);
}

#[test]
fn leader_dots_sign_alone() {
    assert!(signs("Spectroscopie ................................................ 351")[1]);
    assert!(!signs("La chaleur, l'entropie, etc. se mesurent au calorimetre a pression constante dans un vase de Dewar bien isole.")[1]);
}

#[test]
fn list_shape_sign_alone() {
    assert!(signs("chromatographie gazeuse\nchromatographie liquide\nchromatographie planaire\nspectroscopie atomique")[2]);
    assert!(!signs(&pages().prose["145/51"])[2]);
}

#[test]
fn one_sign_is_not_enough() {
    let exercises = "Calculer l'enthalpie standard de la reaction de combustion du methane 298\n\
                     En deduire la chaleur degagee par mole de gaz brule dans l'air ambiant 25\n\
                     Comparer le resultat obtenu avec la valeur tabulee dans le manuel 1000";
    assert!(signs(exercises)[0]);
    assert_eq!(count(exercises), 1);
    assert!(!is_table_of_contents(exercises));
}

#[test]
fn an_empty_page_is_not_a_table_of_contents() {
    assert!(!is_table_of_contents("") && !is_table_of_contents("   \n\n  \n"));
    assert_eq!(count(""), 0);
}

#[test]
fn ends_with_number_cases() {
    for yes in ["Questions and Problems 143", "284", "Preface 12."] { assert!(ends_with_number(yes), "{yes}"); }
    for no in ["Page vii", "la molecule H2O", "5.0", ""] { assert!(!ends_with_number(no), "{no}"); }
}
