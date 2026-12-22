//! Parcours et recherches sur cette machine. N'affiche que des nombres : les noms sont privés.
//!
//!   cargo run --release -p fouine-names --example mesure -- [fils] [home] [sauf=DOSSIER…]
//!
//! `home` : le dossier personnel seul. `sauf=` : un dossier à laisser fermé. Relit aussi tous les noms du fichier écrit avec une liste de
//! secrets tenue à part de celle du parcours : une erreur de l'une ne se cache pas derrière l'autre.
use fouine_names::{Names, Plan};
use std::time::Instant;

#[cfg(target_os = "macos")]
fn peak() -> String { format!("{} Mo", fouine_core::macos::peak_footprint(std::process::id()).unwrap_or(0) >> 20) }
#[cfg(not(target_os = "macos"))]
fn peak() -> String {
    std::fs::read_to_string("/proc/self/status").unwrap().lines().find_map(|l| l.strip_prefix("VmHWM:")).unwrap_or("?").trim().into()
}

const NAMES: &[&str] = &[".ssh", ".gnupg", ".password-store", ".aws", ".kube", "keyrings", "private-keys-v1.d", ".netrc", ".pgpass",
    ".git-credentials", "authorized_keys", "known_hosts", "key4.db", "logins.json", "cookies.sqlite", "cookies", "login data", ".env",
    "wallet.dat", "credentials", "local storage", "indexeddb", ".vault-token", ".npmrc", ".pypirc", "secring.gpg"];
const STARTS: &[&str] = &["id_rsa", "id_ed25519", "id_ecdsa", "id_dsa"];
const ENDS: &[&str] = &[".kdbx", ".pem", ".p12", ".pfx", ".ppk", ".gpg", ".ovpn", ".keystore", ".jks", ".asc", ".key"];

/// Les entrées du fichier écrit, relues octet par octet : combien, et chaque motif de secret trouvé,
/// avec « dossier » ou « fichier » et le nombre d'entrées. Les motifs sont les nôtres, pas des noms.
fn leaks(file: &std::path::Path) -> (usize, std::collections::BTreeMap<String, usize>) {
    let bytes = std::fs::read(file).unwrap();
    let w: Vec<u32> = bytes.chunks(4).map(|c| u32::from_ne_bytes(c.try_into().unwrap())).collect();
    let (n, names, raw_len) = (w[1] as usize, w[2] as usize, w[3] as usize);
    let name = &w[8 + 2 * n..8 + 3 * n];
    let raw_at = &w[8 + 3 * n..8 + 3 * n + names + 1];
    let flags_from = (8 + 3 * n + 2 * (names + 1)) * 4;
    let raw_from = flags_from + n.div_ceil(4) * 4;
    let raw = &bytes[raw_from..raw_from + raw_len];
    let mut found = std::collections::BTreeMap::new();
    for i in 0..n {
        let k = name[i] as usize;
        let lower = String::from_utf8_lossy(&raw[raw_at[k] as usize..raw_at[k + 1] as usize]).to_lowercase();
        let hit = NAMES.iter().find(|s| **s == lower).map(|s| s.to_string())
            .or_else(|| STARTS.iter().find(|s| lower.starts_with(**s)).map(|s| format!("{s}…")))
            .or_else(|| ENDS.iter().find(|s| lower.ends_with(**s)).map(|s| format!("…{s}")));
        let dir = if bytes[flags_from + i] & 1 == 1 { "dossier" } else { "fichier" };
        if let Some(h) = hit { *found.entry(format!("{h} ({dir})")).or_insert(0) += 1 }
    }
    (n, found)
}

fn main() {
    let threads = std::env::args().nth(1).and_then(|a| a.parse().ok()).unwrap_or(12);
    let mut plan = Plan::now();
    if std::env::args().any(|a| a == "home") { plan.starts = vec![plan.home.clone()]; }
    for shut in std::env::args().filter_map(|a| a.strip_prefix("sauf=").map(std::path::PathBuf::from)) { plan.starts.retain(|s| !s.starts_with(&shut)); plan.closed.insert(shut); }
    println!("{} départs, {} dossiers fermés", plan.starts.len(), plan.closed.len());
    let t = Instant::now();
    let (walked, r) = Names::walk_plan(plan, threads, &|| false).unwrap();
    println!("parcours {:?} · {r:?} · {} Mo", t.elapsed(), walked.bytes() >> 20);
    let file = std::env::temp_dir().join(format!("fouine-mesure-{}.names", std::process::id()));
    let t = Instant::now();
    walked.save(&file).unwrap();
    let (written, bytes, high) = (t.elapsed(), std::fs::metadata(&file).unwrap().len(), peak());
    drop(walked);
    let (entries, found) = leaks(&file);
    let t = Instant::now();
    let n = Names::open(&file).unwrap();
    let opened = t.elapsed();
    // Avant tout affichage : une sortie coupée (`| head`) ne laisse pas traîner les noms de la machine.
    std::fs::remove_file(&file).unwrap();
    println!("écriture {written:?} · {bytes} octets");
    println!("mémoire au plus haut {high}");
    println!("{entries} entrées relues · motifs de secret : {found:?}");
    println!("ouverture {opened:?}");
    for q in ["a", "e", "re", "fac", "facture", "facture 2025", "cours thermo", "readme", "readme md", "énergie", "factrue", "termodinamique",
              "bibliotheque generale", "lib usr python test", "zzzzqqq"] {
        let mut times: Vec<_> = (0..21).map(|_| { let t = Instant::now(); let k = n.search(q, 20).len(); (t.elapsed(), k) }).collect();
        times.sort();
        println!("{q:24} médiane {:>10.2?} · pire {:>10.2?} · {}", times[10].0, times[20].0, times[10].1);
    }
}
