//! Parcours et recherches sur cette machine. N'affiche que des nombres : les noms sont privés.
use fouine_names::Names;
use std::time::Instant;

fn peak() -> String {
    std::fs::read_to_string("/proc/self/status").unwrap().lines().find_map(|l| l.strip_prefix("VmHWM:")).unwrap_or("?").trim().into()
}

fn main() {
    let t = Instant::now();
    let (walked, r) = Names::walk(std::env::args().nth(1).and_then(|a| a.parse().ok()).unwrap_or(12), &|| false).unwrap();
    println!("parcours {:?} · {r:?} · {} Mo", t.elapsed(), walked.bytes() >> 20);
    let file = std::env::temp_dir().join(format!("fouine-mesure-{}.names", std::process::id()));
    let t = Instant::now();
    walked.save(&file).unwrap();
    println!("écriture {:?} · {} octets", t.elapsed(), std::fs::metadata(&file).unwrap().len());
    println!("mémoire au plus haut {}", peak());
    drop(walked);
    let t = Instant::now();
    let n = Names::open(&file).unwrap();
    println!("ouverture {:?}", t.elapsed());
    std::fs::remove_file(&file).unwrap();
    for q in ["a", "e", "re", "fac", "facture", "facture 2025", "cours thermo", "readme", "readme md", "énergie", "factrue", "termodinamique",
              "bibliotheque generale", "lib usr python test", "zzzzqqq"] {
        let mut times: Vec<_> = (0..21).map(|_| { let t = Instant::now(); let k = n.search(q, 20).len(); (t.elapsed(), k) }).collect();
        times.sort();
        println!("{q:24} médiane {:>10.2?} · pire {:>10.2?} · {}", times[10].0, times[20].0, times[10].1);
    }
}
