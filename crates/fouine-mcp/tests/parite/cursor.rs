//! CursorTests.swift : le curseur opaque et son empreinte. Les quatre essais de `Budget.take`
//! n'ont pas d'objet : la version Swift ne s'en sert nulle part, et le Rust ne l'a pas.
use fouine_mcp::budget::cursor::{base64url, encode_offset, fingerprint, offset};
use serde_json::{Map, Value, json};

fn arguments() -> Map<String, Value> { json!({"query": "electrolyse", "limit": 10, "folder": "Livres"}).as_object().unwrap().clone() }

/// `Cursor.decode(token, arguments:)` : le décalage lu dans les arguments qui portent le jeton.
fn decode(token: &str, arguments: &Map<String, Value>) -> Result<usize, fouine_mcp::protocol::RpcError> {
    let mut a = arguments.clone();
    a.insert("cursor".into(), token.into());
    offset(&a)
}

#[test]
fn a_round_trip_keeps_the_offset() {
    for n in [0, 1, 42, 1_000_000] {
        assert_eq!(decode(&encode_offset(n, &arguments()), &arguments()), Ok(n));
    }
}

#[test]
fn the_token_is_url_safe_and_carries_nothing_readable() {
    let token = encode_offset(7, &arguments());
    assert!(!token.contains(['+', '/', '=']), "{token}");
    assert!(!token.contains("electrolyse"), "un curseur ne doit pas porter la requête en clair");
}

#[test]
fn a_cursor_from_another_request_is_refused() {
    let token = encode_offset(10, &arguments());
    let mut other = arguments();
    other.insert("query".into(), "enthalpie".into());
    let e = decode(&token, &other).unwrap_err();
    assert_eq!(e.data.unwrap()["reason"], "cursor does not match these arguments");
    assert_eq!(e.code, -32602);
}

#[test]
fn every_argument_enters_the_fingerprint() {
    let token = encode_offset(3, &arguments());
    for (key, replacement) in [("limit", json!(20)), ("folder", json!("Cours"))] {
        let mut other = arguments();
        other.insert(key.into(), replacement);
        assert!(decode(&token, &other).is_err(), "changer {key} doit invalider le curseur");
    }
}

#[test]
fn the_cursor_argument_is_excluded_from_its_own_fingerprint() {
    let mut first = arguments();
    first.insert("cursor".into(), "un-curseur-précédent".into());
    let token = encode_offset(20, &first);
    assert_eq!(decode(&token, &arguments()), Ok(20));
}

#[test]
fn the_fingerprint_does_not_depend_on_key_order() {
    // `preserve_order` garde l'ordre d'insertion : les deux objets diffèrent vraiment.
    let a = json!({"query": "x", "limit": 5});
    let b = json!({"limit": 5, "query": "x"});
    assert_ne!(a.to_string(), b.to_string());
    assert_eq!(fingerprint(a.as_object().unwrap()), fingerprint(b.as_object().unwrap()));
}

#[test]
fn malformed_tokens_are_refused_without_crashing() {
    for token in ["pas-du-base64!!", "eyJvIjoxfQ", "////", &base64url(br#"{"v":99,"o":1,"f":"abc"}"#)] {
        assert!(decode(token, &arguments()).is_err(), "jeton accepté à tort : {token}");
    }
    // Le jeton vide : la version Swift l'écarte avant de le décoder (`ToolSupport`), comme absent.
    assert_eq!(decode("", &arguments()), Ok(0));
}

#[test]
fn a_negative_offset_is_refused() {
    let payload = format!(r#"{{"v":1,"o":-5,"f":"{}"}}"#, fingerprint(&arguments()));
    assert!(decode(&base64url(payload.as_bytes()), &arguments()).is_err());
}
