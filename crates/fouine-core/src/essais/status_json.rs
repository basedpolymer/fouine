//! `StatusJSONTests.swift` (4) et `JSONNumberTests.swift` (2) : l'objet `disk_space`, les seuils
//! de place, la phrase d'alerte, les tailles ; des nombres JSON sans artefact binaire.
use crate::disk::{self, Level};
use crate::rounded;

#[test]
fn the_disk_space_object_carries_the_free_bytes_and_the_level() {
    assert_eq!(disk::json(Some(3_200_000_000)), serde_json::json!({"free_bytes": 3_200_000_000u64, "level": "low"}));
    assert!(disk::json(None).is_null(), "un volume qui ne répond pas n'a pas de niveau");
}

#[test]
fn the_thresholds_are_the_app_ones() {
    assert_eq!([200_000_000_000, 5_000_000_000, 4_999_999_999, 1_000_000_000, 999_999_999].map(disk::level),
               [Level::Ok, Level::Ok, Level::Low, Level::Low, Level::Tight]);
}

#[test]
fn the_sentence_speaks_only_when_room_is_short() {
    assert_eq!(disk::warning(29_000_000_000, 2_830_000_000), None);
    assert_eq!(disk::warning(3_200_000_000, 2_830_000_000).unwrap(), "3.2 GB left on the index's disk; the index uses 2.83 GB");
    let tight = disk::warning(800_000_000, 2_830_000_000).unwrap();
    assert!(tight.starts_with("only 800 MB left") && tight.contains("fouine maintain --vacuum"), "{tight}");
}

#[test]
fn sizes_read_like_the_finder() {
    assert_eq!([2_833_777_480, 3_000_000_000, 3_200_000_000, 274_992, 800_000_000].map(disk::human),
               ["2.83 GB", "3 GB", "3.2 GB", "275 kB", "800 MB"]);
}

#[test]
fn decimal_serialization_renders_exact_decimals_without_binary_float_artifacts() {
    let payload = serde_json::json!({
        "semantic_coverage_pct": rounded(16.63, 2), "cosine": rounded(0.8567, 3),
        "rrf": rounded(0.016393, 6), "elapsed_ms": rounded(42.10, 2),
    });
    let text = payload.to_string();
    assert!(text.contains("\"semantic_coverage_pct\":16.63") && !text.contains("16.629999"), "{text}");
    for part in ["\"cosine\":0.857", "\"rrf\":0.016393", "\"elapsed_ms\":42.1"] { assert!(text.contains(part), "{text}"); }
}

#[test]
fn special_cases() {
    for v in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] { assert_eq!(rounded(v, 2), 0.0); }
    assert_eq!(serde_json::json!(rounded(f64::NAN, 2)).to_string(), "0.0");
}
