//! La place qui reste sur le disque de l'index.
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Level { Ok, Low, Tight }

/// Ce qu'un utilisateur ordinaire peut encore écrire.
pub fn free_bytes(dir: &Path) -> Option<u64> {
    rustix::fs::statvfs(dir).ok().map(|s| s.f_bavail * s.f_frsize)
}

/// L'objet `disk_space` de `status`, `doctor` et du serveur MCP ; `null` quand le volume ne répond pas.
pub fn json(free: Option<u64>) -> serde_json::Value {
    free.map_or(serde_json::Value::Null, |f| serde_json::json!({"free_bytes": f, "level": level(f)}))
}

pub fn level(free: u64) -> Level {
    match free { 0..1_000_000_000 => Level::Tight, 1_000_000_000..5_000_000_000 => Level::Low, _ => Level::Ok }
}

/// `2.8 GB`, `50 MB`, `12 kB`.
pub fn human(bytes: u64) -> String {
    let v = bytes as f64;
    let trim = |s: String| s.trim_end_matches('0').trim_end_matches('.').to_owned();
    if v < 1e6 { format!("{:.0} kB", v / 1e3) }
    else if v < 1e9 { trim(format!("{:.1}", v / 1e6)) + " MB" }
    else { trim(format!("{:.2}", v / 1e9)) + " GB" }
}

/// La phrase d'alerte, ou rien quand il y a de la place.
pub fn warning(free: u64, index: u64) -> Option<String> {
    let (free_text, index) = (human(free), human(index));
    match level(free) {
        Level::Ok => None,
        Level::Low => Some(format!("{free_text} left on the index's disk; the index uses {index}")),
        Level::Tight => Some(format!("only {free_text} left on the index's disk and the index uses {index}: Fouine may run out of room. \
            Free up some space, or remove folders you no longer need (`fouine maintain --vacuum` gives back the space the index no longer uses)")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tailles() {
        assert_eq!([12_345, 50_000_000, 2_800_000_000].map(human), ["12 kB", "50 MB", "2.8 GB"]);
        assert_eq!([2_833_777_480, 3_000_000_000, 3_200_000_000, 274_992, 800_000_000].map(human),
                   ["2.83 GB", "3 GB", "3.2 GB", "275 kB", "800 MB"]);
        assert_eq!([5_000_000_000, 4_999_999_999, 1_000_000_000, 999_999_999].map(level), [Level::Ok, Level::Low, Level::Low, Level::Tight]);
        assert_eq!(warning(3_200_000_000, 2_830_000_000).unwrap(), "3.2 GB left on the index's disk; the index uses 2.83 GB");
        assert!(warning(6_000_000_000, 1).is_none() && warning(900_000_000, 1).unwrap().starts_with("only 900 MB"));
        assert!(free_bytes(Path::new("/")).is_some() && free_bytes(Path::new("/nulle/part")).is_none());
    }
}
