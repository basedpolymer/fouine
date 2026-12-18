//! `P8RealVocabularyTests.swift` : budget de l'expansion floue (10 ms par terme en médiane) sur
//! une réplique du vocabulaire réel. Sauté sans `FOUINE_P8_DB`, comme le Swift ; la réplique est
//! ouverte immuable, donc jamais écrite. Construction : voir l'en-tête du fichier Swift.
//! Lancer en release : `FOUINE_P8_DB=replica.db cargo test --release -p fouine-core p8 -- --nocapture`.
use crate::query::{fuzzy, search::FUZZY_VARIANT_CAP};
use rusqlite::{Connection, OpenFlags};
use std::time::Instant;

const SERIES: [&str; 8] = ["enthalpie", "polymere", "catalyseur", "chromatographie", "conversion",
                           "spectroscopie", "thermodynamique", "equilibre"];

#[test]
fn expansion_budget_on_real_vocabulary() {
    let Some(path) = std::env::var_os("FOUINE_P8_DB").filter(|p| !p.is_empty()) else {
        eprintln!("FOUINE_P8_DB non défini : mesure sur vocabulaire réel sautée");
        return;
    };
    let uri = format!("file:{}?immutable=1", path.to_string_lossy());
    let c = Connection::open_with_flags(uri, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI).unwrap();
    let mut breaches = vec![];
    for term in SERIES {
        let (mut samples, mut neighbours) = (vec![], 0);
        for run in 0..6 {
            let t0 = Instant::now();
            let out = fuzzy::expand(&c, term, FUZZY_VARIANT_CAP, 2).unwrap();
            let ms = t0.elapsed().as_secs_f64() * 1000.0;
            if run == 0 { continue }
            samples.push(ms);
            neighbours = out.len() - 1;
        }
        samples.sort_by(f64::total_cmp);
        let median = samples[samples.len() / 2];
        println!("P8réel — {term:<16} méd {median:6.2} ms · max {:6.2} ms · {neighbours} voisin(s)", samples[samples.len() - 1]);
        if median > 10.0 { breaches.push(format!("{term} {median:.1} ms")); }
    }
    assert!(breaches.is_empty(), "P8 : expansion > 10 ms par terme — {breaches:?}");
}
