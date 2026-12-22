//! Le plafond d'une réponse et les curseurs opaques : une réponse qui mange la fenêtre du
//! modèle et une page 2 tirée d'une autre recherche sont deux pannes muettes.
use crate::protocol::{RpcError, encode};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

/// Caractères d'une réponse d'outil, ≈ 20 000 jetons. Le plus gros appel légitime (une page de
/// 40 000 caractères et deux voisines) tient ; cinquante hits de huit cents caractères, non.
pub const RESPONSE_CHARACTERS: usize = 60_000;

/// Fois deux : une réponse porte le texte ET le JSON, et le texte n'est pas plus long.
pub fn fits(payload: &Value) -> bool { encode(payload).chars().count() * 2 <= RESPONSE_CHARACTERS }

/// Refait la réponse jusqu'à ce qu'elle tienne : les extraits d'abord (dix hits courts valent
/// mieux que trois longs), puis les éléments. Rend l'essai retenu et s'il a fallu raccourcir.
/// Un seul élément qui déborde encore part quand même : rien rendre serait pire.
pub fn fit<T>(chars: usize, count: usize, mut render: impl FnMut(Option<usize>, usize) -> (Value, T)) -> (T, bool) {
    let mut tries = vec![(None, count)];
    let mut c = chars;
    while c > 80 { c = (c / 2).max(80); tries.push((Some(c), count)); }
    let mut n = count;
    while n > 1 { n = (n / 2).max(1); tries.push((Some(c), n)); }
    let last = tries.len() - 1;
    for (i, (chars, n)) in tries.into_iter().enumerate() {
        let (payload, out) = render(chars, n);
        if fits(&payload) { return (out, i > 0) }
        if i == last { return (out, true) }
    }
    unreachable!()
}

/// Le base64 du protocole, avec son remplissage.
pub fn base64(bytes: &[u8]) -> String {
    let mut out = cursor::base64url(bytes).replace('-', "+").replace('_', "/");
    while !out.len().is_multiple_of(4) { out.push('='); }
    out
}

/// `{"f":<24 hexa>,"o":<décalage>,"v":1}` en base64url : l'empreinte est un SHA-256 tronqué des
/// arguments, curseur exclu. Il ne s'agit pas de résister à un adversaire mais d'attraper une
/// reprise accidentelle.
pub mod cursor {
    use super::*;

    const VERSION: i64 = 1;

    pub fn fingerprint(arguments: &Map<String, Value>) -> String {
        let mut stable = arguments.clone();
        stable.remove("cursor");
        let digest = Sha256::digest(encode(&Value::Object(stable)).as_bytes());
        digest[..12].iter().map(|b| format!("{b:02x}")).collect()
    }

    pub fn encode_offset(offset: usize, arguments: &Map<String, Value>) -> String {
        base64url(encode(&json!({"v": VERSION, "o": offset, "f": fingerprint(arguments)})).as_bytes())
    }

    /// Le décalage, ou rien sans curseur. Un curseur d'une autre requête est une `-32602`.
    pub fn offset(arguments: &Map<String, Value>) -> Result<usize, RpcError> {
        let Some(token) = arguments.get("cursor").and_then(Value::as_str).filter(|t| !t.is_empty()) else { return Ok(0) };
        let refuse = |why: &str| Err(RpcError::invalid_params(why));
        let payload: Option<Value> = unbase64url(token).and_then(|b| serde_json::from_slice(&b).ok());
        let (Some(o), Some(f)) = (payload.as_ref().and_then(|p| p["o"].as_i64()), payload.as_ref().and_then(|p| p["f"].as_str()))
            else { return refuse("cursor is not a cursor produced by this server") };
        let v = payload.as_ref().and_then(|p| p["v"].as_i64()).unwrap_or(0);
        if v != VERSION { return refuse(&format!("cursor was produced by another version of this server (v{v})")) }
        if o < 0 { return refuse("cursor is not a cursor produced by this server") }
        if f != fingerprint(arguments) { return refuse("cursor does not match these arguments") }
        Ok(o as usize)
    }

    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

    pub fn base64url(bytes: &[u8]) -> String {
        let mut out = String::new();
        for chunk in bytes.chunks(3) {
            let n = chunk.iter().enumerate().fold(0u32, |n, (i, b)| n | (*b as u32) << (16 - 8 * i));
            for i in 0..=chunk.len() { out.push(ALPHABET[(n >> (18 - 6 * i) & 63) as usize] as char); }
        }
        out
    }

    fn unbase64url(text: &str) -> Option<Vec<u8>> {
        let values: Vec<u32> = text.bytes().map(|c| ALPHABET.iter().position(|a| *a == c).map(|p| p as u32)).collect::<Option<_>>()?;
        if values.len() % 4 == 1 { return None }
        let mut out = Vec::new();
        for chunk in values.chunks(4) {
            let n = chunk.iter().enumerate().fold(0u32, |n, (i, v)| n | v << (18 - 6 * i));
            for i in 0..chunk.len() - 1 { out.push((n >> (16 - 8 * i)) as u8); }
        }
        Some(out)
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        fn args(v: Value) -> Map<String, Value> { v.as_object().unwrap().clone() }

        #[test]
        fn le_jeton_ne_depend_pas_de_l_ordre_des_arguments() {
            let a = args(json!({"limit": 1, "order": "path", "state": "indexed"}));
            let token = encode_offset(1, &a);
            assert_eq!(token, "eyJmIjoiZThiYzdjOGJmZWViOTc0NDFmM2M0MzFlIiwibyI6MSwidiI6MX0");
            let mut again = args(json!({"state": "indexed", "order": "path", "limit": 1}));
            again.insert("cursor".into(), token.into());
            assert_eq!(offset(&again), Ok(1));
        }

        #[test]
        fn refus() {
            let reason = |r: Result<usize, RpcError>| r.unwrap_err().data.unwrap()["reason"].as_str().unwrap().to_owned();
            let a = args(json!({"query": "azote"}));
            let mut b = args(json!({"query": "azote", "limit": 3}));
            b.insert("cursor".into(), encode_offset(10, &a).into());
            assert_eq!(reason(offset(&b)), "cursor does not match these arguments");
            for bad in ["pas-un-curseur", "", "e30", "eyJvIjotMSwiZiI6IngiLCJ2IjoxfQ"] {
                let mut c = a.clone();
                c.insert("cursor".into(), bad.into());
                let r = offset(&c);
                assert!(bad.is_empty() && r == Ok(0) || reason(r).starts_with("cursor is not"), "{bad}");
            }
            let mut c = a.clone();
            c.insert("cursor".into(), base64url(br#"{"f":"x","o":1,"v":2}"#).into());
            assert_eq!(reason(offset(&c)), "cursor was produced by another version of this server (v2)");
            for n in 0..40 { let s: String = "ab«é»".chars().cycle().take(n).collect(); assert_eq!(unbase64url(&base64url(s.as_bytes())).unwrap(), s.as_bytes()); }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn le_base64_du_protocole() {
        assert_eq!([&b""[..], b"f", b"fo", b"foo", b"\xfb\xff\xfe"].map(base64), ["", "Zg==", "Zm8=", "Zm9v", "+//+"]);
    }
    #[test]
    fn les_extraits_tombent_avant_les_elements() {
        let mut seen = vec![];
        let (kept, cut) = fit(800, 10, |c, n| { seen.push((c, n)); (json!("x".repeat(c.unwrap_or(800) * n * 50)), (c, n)) });
        assert_eq!(seen[..6], [(None, 10), (Some(400), 10), (Some(200), 10), (Some(100), 10), (Some(80), 10), (Some(80), 5)]);
        assert!(cut && kept == (Some(80), 5));
        assert_eq!(fit(800, 3, |_, n| (json!(n), n)), (3, false));
        assert_eq!(fit(80, 1, |_, n| (json!("x".repeat(99_999)), n)), (1, true));
    }
}
