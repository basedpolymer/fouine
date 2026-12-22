//! Ce que le lexique rend de chaque ligne lue : `… | cargo run --release --example traduit`.
use fouine_core::query::{bilingual, parser};
fn main() {
    let start = std::time::Instant::now();
    let mut n = 0u32;
    for line in std::io::stdin().lines().map_while(Result::ok) {
        let Ok(q) = parser::query(&line) else { continue };
        n += 1;
        match bilingual::translate(&q.terms, true) {
            Some(o) => println!("{line} = {}", o.translations().iter().map(|t| format!("[{}] {}", t.typed, t.also.join(" / "))).collect::<Vec<_>>().join(" + ")),
            None => println!("{line} = ?"),
        }
    }
    eprintln!("{n} requêtes, {:.1} µs chacune", start.elapsed().as_secs_f64() * 1e6 / f64::from(n.max(1)));
}
