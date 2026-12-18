//! Reconnaît un sommaire ou un index : le mot cherché y est souvent, et rien n'y est dit.
use crate::text;
use std::collections::HashSet;

/// Deux signes sur trois, jugés sur 20 pages de prose et une dizaine de sommaires.
pub fn is_table_of_contents(page: &str) -> bool { signs(page).iter().filter(|s| **s).count() >= 2 }

/// Lignes finissant par un numéro ; points de conduite ; allure de liste.
pub(crate) fn signs(page: &str) -> [bool; 3] {
    let page = crate::relpath::normalized(page);
    let lines: Vec<&str> = page.split('\n').map(str::trim).filter(|l| !l.is_empty()).collect();
    if lines.is_empty() { return [false; 3] }
    let total = lines.len() as f64;
    let numbered = lines.iter().filter(|l| ends_with_number(l)).count();
    let (mut short, mut count, mut unique) = (0, 0, HashSet::new());
    for l in &lines {
        let before = count;
        for w in text::words(l) { count += 1; unique.insert(w.to_lowercase()); }
        if count - before < 6 { short += 1; }
    }
    let repeated = count >= 80 && unique.len() as f64 / count as f64 <= 0.5;
    [numbered as f64 / total >= 0.30, leader_share(&page) >= 0.05, repeated || f64::from(short) / total >= 0.40]
}

/// Un nombre entier, seul jeton : ni « H2O », ni « 5.0 ».
pub(crate) fn ends_with_number(line: &str) -> bool {
    let l = line.strip_suffix('.').unwrap_or(line);
    let head = l.trim_end_matches(char::is_numeric);
    head.len() < l.len() && head.chars().next_back().is_none_or(char::is_whitespace)
}

fn leader_share(page: &str) -> f64 {
    let (mut leaders, mut run, mut total) = (0, 0, 0);
    for c in text::clusters(page) {
        total += 1;
        if c == "." { run += 1; continue }
        if run >= 3 { leaders += run; }
        run = 0;
        if c == "\t" || c == "…" { leaders += 1; }
    }
    if run >= 3 { leaders += run; }
    if total == 0 { 0.0 } else { f64::from(leaders) / f64::from(total) }
}
