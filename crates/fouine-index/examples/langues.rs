//! Compare la langue détectée ici à celle qu'un autre index a retenue, sans rien afficher du
//! contenu : `cargo run --release -p fouine-index --example langues -- <fouine.db>`.
use fouine_core::{PageSource, PageText};
use std::collections::BTreeMap;

fn main() {
    let path = std::env::args().nth(1).expect("une base");
    let db = rusqlite::Connection::open(format!("file:{path}?immutable=1")).unwrap();
    let docs: Vec<(i64, String)> = db.prepare("SELECT id, lang FROM docs WHERE state = 1 AND lang IS NOT NULL AND lang <> ''").unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect();
    let mut pages = db.prepare("SELECT rowid % 100000, body FROM page_fts WHERE rowid BETWEEN ?1 * 100000 AND ?1 * 100000 + 99999").unwrap();
    // Par taille de texte : (accords, total) ; et les désaccords, langue d'ici → langue de là-bas.
    let (mut by_size, mut confusion) = (BTreeMap::<usize, (usize, usize)>::new(), BTreeMap::<(String, String), usize>::new());
    for (id, theirs) in docs {
        let doc: Vec<PageText> = pages.query_map([id], |r| Ok(PageText { page: r.get::<_, i64>(0)? as u32, text: r.get(1)?, source: PageSource::Native }))
            .unwrap().map(Result::unwrap).collect();
        let size = doc.iter().map(|p| p.text.chars().count()).sum::<usize>();
        let bucket = [100, 400, 1_000, 4_000, 12_000, 100_000].into_iter().find(|b| size < *b).unwrap_or(usize::MAX);
        let ours = fouine_extract::detect_language(&doc);
        let e = by_size.entry(bucket).or_default();
        e.1 += 1;
        if ours == theirs { e.0 += 1; continue }
        // Arbitre grossier, pour le français et l'anglais seulement : les mots-outils.
        let words = |list: &[&str]| doc.iter().flat_map(|p| p.text.split(|c: char| !c.is_alphabetic())).filter(|w| list.contains(&w.to_lowercase().as_str())).count();
        let (fr, en) = (words(&["le", "la", "les", "des", "est", "une", "dans", "pour", "que", "qui", "avec", "sur"]),
                        words(&["the", "and", "of", "is", "that", "for", "with", "this", "are", "from", "which", "by"]));
        let truth = if fr > 10 && fr > 3 * en { "fr" } else if en > 10 && en > 3 * fr { "en" } else { "?" };
        let who = if ours == truth { "ici" } else if theirs == truth { "là-bas" } else { "?" };
        *confusion.entry((format!("{ours} {who}"), theirs)).or_default() += 1
    }
    let (same, all) = by_size.values().fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1));
    println!("{same}/{all} identiques");
    for (b, (s, n)) in by_size { println!("  < {b:>7} car. : {s}/{n}"); }
    let mut v: Vec<_> = confusion.into_iter().collect();
    v.sort_by_key(|x| std::cmp::Reverse(x.1));
    for ((ours, theirs), n) in v.into_iter().take(30) { println!("  ici {ours:12} là-bas {theirs:4} : {n}"); }
}
