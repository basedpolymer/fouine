//! Le protocole MCP sur stdio, sans rien savoir de Fouine : JSON-RPC 2.0 à une ligne par
//! message, deux révisions servies dans le même processus, la validation des arguments.
//!
//! Deux niveaux d'erreur, et la distinction est fonctionnelle. Une requête MALFORMÉE (outil
//! inconnu, `arguments` qui n'est pas un objet) est une erreur JSON-RPC. Un argument refusé
//! (type, borne, curseur d'une autre requête) ou un appel qui ne donne rien (page absente, index
//! illisible) est un résultat `isError: true` : c'est cette forme que le modèle lit et sait
//! corriger, et celle que demande MCP depuis la révision 2025-11-25.
use serde_json::{Map, Value, json};

pub const PARSE_ERROR: i64 = -32700;
pub const INVALID_REQUEST: i64 = -32600;
pub const METHOD_NOT_FOUND: i64 = -32601;
pub const INVALID_PARAMS: i64 = -32602;
pub const INTERNAL_ERROR: i64 = -32603;
/// `UNSUPPORTED_PROTOCOL_VERSION` de la révision 2026-07-28.
pub const UNSUPPORTED_VERSION: i64 = -32022;

/// Révision sans état : chaque requête porte sa version dans `params._meta`.
pub const MODERN: &str = "2026-07-28";
/// Révisions servies à `initialize` : celle du client si elle est là.
pub const LEGACY: [&str; 4] = ["2024-11-05", "2025-03-26", "2025-06-18", "2025-11-25"];
/// Le repli : celle que Claude Code et Claude Desktop parlent à coup sûr.
pub const PREFERRED_LEGACY: &str = "2025-06-18";
/// La liste d'outils ne change qu'avec le binaire.
pub const LIST_TTL_MS: u64 = 300_000;
pub const SERVER_INFO_KEY: &str = "io.modelcontextprotocol/serverInfo";
pub const VERSION_KEY: &str = "io.modelcontextprotocol/protocolVersion";

#[derive(Debug, Clone, PartialEq)]
pub struct RpcError { pub code: i64, pub message: String, pub data: Option<Value> }

impl RpcError {
    fn with_reason(code: i64, message: &str, reason: &str) -> Self {
        Self { code, message: message.into(), data: Some(json!({"reason": reason})) }
    }
    pub fn parse(reason: &str) -> Self { Self::with_reason(PARSE_ERROR, "Parse error", reason) }
    pub fn invalid_request(reason: &str) -> Self { Self::with_reason(INVALID_REQUEST, "Invalid Request", reason) }
    /// `data.method` porte le nom, que les clients corrèlent ; l'explication va dans `reason`.
    pub fn method_not_found(method: &str, reason: Option<&str>) -> Self {
        let mut data = json!({"method": method});
        if let Some(r) = reason { data["reason"] = r.into(); }
        Self { code: METHOD_NOT_FOUND, message: "Method not found".into(), data: Some(data) }
    }
    /// La raison est AUSSI dans `message` : beaucoup de clients ne rendent que lui au modèle.
    pub fn invalid_params(reason: &str) -> Self {
        Self { code: INVALID_PARAMS, message: format!("Invalid params: {reason}"), data: Some(json!({"reason": reason})) }
    }
    /// La phrase seule, sans le « Invalid params » du protocole.
    pub fn reason(&self) -> &str { self.data.as_ref().and_then(|d| d["reason"].as_str()).unwrap_or(&self.message) }
    pub fn internal(reason: &str) -> Self { Self::with_reason(INTERNAL_ERROR, "Internal error", reason) }
    /// `data.supported` : ce que le client doit relire pour renégocier.
    pub fn unsupported_version(asked: &str) -> Self {
        Self { code: UNSUPPORTED_VERSION, message: "Unsupported protocol version".into(),
               data: Some(json!({"requested": asked, "supported": [MODERN, PREFERRED_LEGACY]})) }
    }
    fn json(&self) -> Value {
        let mut out = json!({"code": self.code, "message": self.message});
        if let Some(d) = &self.data { out["data"] = d.clone(); }
        out
    }
}

/// Rendu tel qu'il est arrivé : `"7"` reste une chaîne.
#[derive(Debug, Clone, PartialEq)]
pub enum Id { Number(i64), Text(String), Null }

impl Id {
    fn read(v: &Value) -> Option<Self> {
        match v {
            Value::Null => Some(Self::Null),
            Value::String(s) => Some(Self::Text(s.clone())),
            Value::Number(_) => integer(v).map(Self::Number),
            _ => None,
        }
    }
    fn json(id: Option<&Self>) -> Value {
        match id { Some(Self::Number(n)) => (*n).into(), Some(Self::Text(s)) => s.as_str().into(), _ => Value::Null }
    }
}

/// Un entier JSON, `5.0` compris ; jamais un booléen.
pub fn integer(v: &Value) -> Option<i64> {
    v.as_i64().or_else(|| v.as_f64().filter(|f| f.fract() == 0.0 && f.abs() < 9.0e15).map(|f| f as i64))
}

/// Sans `id` : une notification, à laquelle rien ne répond, pas même une erreur.
#[derive(Debug, Clone)]
pub struct Request { pub id: Option<Id>, pub method: String, pub params: Map<String, Value> }

impl Request {
    /// La version qu'une requête de la révision 2026-07-28 porte dans `_meta`.
    pub fn meta_version(&self) -> Option<&str> { self.params.get("_meta")?.get(VERSION_KEY)?.as_str() }
    pub fn is_notification(&self) -> bool { self.id.is_none() }
}

pub enum Parsed { Request(Request), Malformed(Option<Id>, RpcError), Blank }

/// L'`id` est lu avant tout le reste, pour qu'une erreur reste corrélable.
pub fn parse(line: &[u8]) -> Parsed {
    if line.iter().all(|b| matches!(b, b' ' | b'\t' | b'\n' | b'\r')) { return Parsed::Blank }
    // Message fixe et anglais : celui de l'analyseur changerait d'une version à l'autre.
    let Ok(v) = serde_json::from_slice::<Value>(line) else { return Parsed::Malformed(None, RpcError::parse("line is not valid JSON")) };
    if v.is_array() {
        return Parsed::Malformed(None, RpcError::invalid_request("JSON-RPC batches are not supported — send one request per line"));
    }
    let Value::Object(mut m) = v else { return Parsed::Malformed(None, RpcError::invalid_request("a JSON-RPC message must be an object")) };
    let id = match m.get("id") {
        None => None,
        Some(raw) => match Id::read(raw) {
            Some(id) => Some(id),
            None => return Parsed::Malformed(None, RpcError::invalid_request("id must be a string, an integer or null")),
        },
    };
    if let Some(Value::String(v)) = m.get("jsonrpc") && v != "2.0" {
        return Parsed::Malformed(id, RpcError::invalid_request(&format!("jsonrpc must be \"2.0\", got \"{v}\"")));
    }
    let method = match m.get("method") {
        Some(Value::String(s)) if !s.is_empty() => s.clone(),
        _ => return Parsed::Malformed(id, RpcError::invalid_request("missing method")),
    };
    // Beaucoup de clients omettent l'objet vide sur `tools/list` et `ping`.
    let params = match m.remove("params") {
        None | Some(Value::Null) => Map::new(),
        Some(Value::Object(p)) => p,
        Some(_) => return Parsed::Malformed(id, RpcError::invalid_params("params must be an object")),
    };
    Parsed::Request(Request { id, method, params })
}

pub fn success(id: Option<&Id>, result: Value) -> Value { json!({"jsonrpc": "2.0", "id": Id::json(id), "result": result}) }
pub fn failure(id: Option<&Id>, e: &RpcError) -> Value { json!({"jsonrpc": "2.0", "id": Id::json(id), "error": e.json()}) }

/// Clés triées, sans espace : la même ligne d'une machine à l'autre.
pub fn encode(v: &Value) -> String { serde_json::to_string(&sorted(v)).expect("du JSON") }

fn sorted(v: &Value) -> Value {
    match v {
        Value::Object(m) => {
            let mut keys: Vec<_> = m.keys().collect();
            keys.sort();
            Value::Object(keys.into_iter().map(|k| (k.clone(), sorted(&m[k]))).collect())
        }
        Value::Array(a) => Value::Array(a.iter().map(sorted).collect()),
        v => v.clone(),
    }
}

/// Le régime de réponse : décidé à la première requête, sauf pour une requête qui porte un
/// `_meta` moderne (la révision moderne est sans état, sa version voyage avec elle).
#[derive(Debug, Clone, PartialEq)]
pub enum Era { Legacy(String), Modern }

pub struct ServerInfo { pub name: String, pub title: String, pub version: String }

impl ServerInfo {
    fn json(&self) -> Value { json!({"name": self.name, "title": self.title, "version": self.version}) }
    fn meta(&self) -> Value { json!({SERVER_INFO_KEY: self.json()}) }
}

/// Ce qu'un outil rend. Un échec métier n'a pas de `structuredContent` : il ne validerait pas
/// `outputSchema`.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolResult { pub structured: Value, pub is_error: bool, pub text: String, /// Une image à côté du texte.
    pub image: Option<Picture> }

/// Un contenu `image` : les octets en base64, et leur type.
#[derive(Debug, Clone, PartialEq)]
pub struct Picture { pub data: String, pub mime: &'static str }

impl ToolResult {
    pub fn ok(structured: Value, text: String) -> Self { Self { structured, is_error: false, text, image: None } }
    pub fn failure(message: impl Into<String>) -> Self { Self { structured: Value::Null, is_error: true, text: message.into(), image: None } }
}

pub fn call_tool(r: &ToolResult, era: &Era, info: &ServerInfo) -> Value {
    let mut out = json!({"content": [{"type": "text", "text": r.text}]});
    if let (Some(i), Some(content)) = (&r.image, out["content"].as_array_mut()) {
        content.push(json!({"type": "image", "data": i.data, "mimeType": i.mime}));
    }
    if r.is_error { out["isError"] = true.into(); } else { out["structuredContent"] = r.structured.clone(); }
    if *era == Era::Modern {
        out["resultType"] = "complete".into();
        out["_meta"] = info.meta();
    }
    out
}

/// `tools/list`, `resources/list`, `prompts/list` : en moderne, des résultats cachables, et
/// `private` parce qu'ils dérivent des documents de l'utilisateur.
pub fn list(key: &str, items: Vec<Value>, era: &Era, info: &ServerInfo) -> Value {
    let mut out = json!({key: items});
    if *era == Era::Modern {
        out["resultType"] = "complete".into();
        out["ttlMs"] = LIST_TTL_MS.into();
        out["cacheScope"] = "private".into();
        out["_meta"] = info.meta();
    }
    out
}

pub fn discover(info: &ServerInfo, instructions: &str) -> Value {
    json!({"supportedVersions": [MODERN], "capabilities": {"tools": {}}, "resultType": "complete", "ttlMs": LIST_TTL_MS,
           "cacheScope": "private", "_meta": info.meta(), "instructions": instructions})
}

pub fn initialize(version: &str, info: &ServerInfo, instructions: &str) -> Value {
    json!({"protocolVersion": version, "capabilities": {"tools": {}}, "serverInfo": info.json(), "instructions": instructions})
}

/// Les arguments, complétés par les défauts du schéma. Vérifie ce qui protège vraiment : type,
/// `required`, `additionalProperties: false`, `enum`, bornes, éléments d'un tableau. `oneOf`,
/// `$ref` ou `pattern` passeraient sans contrôle : aucun outil n'en a.
pub fn validate(args: &Map<String, Value>, schema: &Value, tool: &str) -> Result<Map<String, Value>, RpcError> {
    let empty = Map::new();
    let props = schema["properties"].as_object().unwrap_or(&empty);
    if schema["additionalProperties"] == false {
        let mut keys: Vec<_> = args.keys().filter(|k| !props.contains_key(*k)).collect();
        keys.sort();
        if let Some(k) = keys.first() {
            let mut accepted: Vec<_> = props.keys().map(String::as_str).collect();
            accepted.sort();
            let accepted = if accepted.is_empty() { "(none)".to_owned() } else { accepted.join(", ") };
            return Err(RpcError::invalid_params(&format!("{tool}: unknown argument \"{k}\" — accepted: {accepted}")));
        }
    }
    for k in schema["required"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        if args.get(k).is_none_or(Value::is_null) {
            return Err(RpcError::invalid_params(&format!("{tool}: missing required argument \"{k}\"")));
        }
    }
    let mut out = Map::new();
    for (k, spec) in props {
        match args.get(k).filter(|v| !v.is_null()) {
            Some(v) => { check(v, spec, &format!("{tool}.{k}"))?; out.insert(k.clone(), v.clone()); }
            None => if let Some(d) = spec.get("default") { out.insert(k.clone(), d.clone()); },
        }
    }
    Ok(out)
}

fn check(v: &Value, spec: &Value, path: &str) -> Result<(), RpcError> {
    let bad = |what: String| Err(RpcError::invalid_params(&what));
    if let Some(allowed) = spec["enum"].as_array() {
        let same = |a: &Value| match (a, v) {
            (Value::String(x), Value::String(y)) => x == y,
            (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
            _ => false,
        };
        if allowed.iter().any(same) { return Ok(()) }
        let list: Vec<_> = allowed.iter().map(|a| a.as_str().map_or_else(|| a.to_string(), str::to_owned)).collect();
        return bad(format!("{path} must be one of {}", list.join(", ")));
    }
    let bound = |key: &str| spec[key].as_f64();
    let bounds = |x: f64| -> Result<(), RpcError> {
        if let Some(min) = bound("minimum").filter(|m| x < *m) { return bad(format!("{path}: minimum is {}", trim(min))) }
        if let Some(max) = bound("maximum").filter(|m| x > *m) { return bad(format!("{path}: maximum is {}", trim(max))) }
        Ok(())
    };
    match spec["type"].as_str() {
        Some("string") => {
            let Some(s) = v.as_str() else { return bad(format!("{path}: expected a string")) };
            let n = fouine_core::text::char_count(s);
            if let Some(min) = spec["minLength"].as_u64().filter(|m| (n as u64) < *m) { return bad(format!("{path}: at least {min} character(s)")) }
            if let Some(max) = spec["maxLength"].as_u64().filter(|m| (n as u64) > *m) { return bad(format!("{path}: at most {max} character(s)")) }
            Ok(())
        }
        Some("integer") => match integer(v) { Some(n) => bounds(n as f64), None => bad(format!("{path}: expected an integer")) },
        Some("number") => match v.as_f64() { Some(x) => bounds(x), None => bad(format!("{path}: expected a number")) },
        Some("boolean") => if v.is_boolean() { Ok(()) } else { bad(format!("{path}: expected a boolean")) },
        Some("array") => {
            let Some(items) = v.as_array() else { return bad(format!("{path}: expected an array")) };
            if let Some(min) = spec["minItems"].as_u64().filter(|m| (items.len() as u64) < *m) { return bad(format!("{path}: at least {min} item(s)")) }
            if let Some(max) = spec["maxItems"].as_u64().filter(|m| (items.len() as u64) > *m) { return bad(format!("{path}: at most {max} item(s)")) }
            if spec["items"].is_object() {
                for (i, item) in items.iter().enumerate() { check(item, &spec["items"], &format!("{path}[{i}]"))?; }
            }
            Ok(())
        }
        Some("object") => if v.is_object() { Ok(()) } else { bad(format!("{path}: expected an object")) },
        _ => Ok(()),
    }
}

fn trim(x: f64) -> String { if x.fract() == 0.0 && x.abs() < 1e15 { (x as i64).to_string() } else { x.to_string() } }

#[cfg(test)]
mod tests {
    use super::*;

    fn malformed(line: &str) -> (Option<Id>, RpcError) {
        match parse(line.as_bytes()) { Parsed::Malformed(id, e) => (id, e), _ => panic!("{line}") }
    }

    #[test]
    fn lignes_refusees_sans_tomber() {
        assert!(matches!(parse(b" \r\n\t"), Parsed::Blank));
        assert_eq!(malformed("pas du JSON").1, RpcError::parse("line is not valid JSON"));
        assert_eq!(malformed("[{\"id\":1}]").1.code, INVALID_REQUEST);
        assert_eq!(malformed("\"seul\"").1.data.unwrap()["reason"], "a JSON-RPC message must be an object");
        assert_eq!(malformed(r#"{"jsonrpc":"2.0","id":7}"#), (Some(Id::Number(7)), RpcError::invalid_request("missing method")));
        assert_eq!(malformed(r#"{"jsonrpc":"2.0","id":true,"method":"ping"}"#).0, None);
        assert_eq!(malformed(r#"{"id":"x","method":"ping","params":42}"#), (Some(Id::Text("x".into())), RpcError::invalid_params("params must be an object")));
        assert_eq!(malformed(r#"{"jsonrpc":"1.0","id":8,"method":"ping"}"#).1.data.unwrap()["reason"], "jsonrpc must be \"2.0\", got \"1.0\"");
        assert!(matches!(parse(br#"{"id":2.0,"method":"ping"}"#), Parsed::Request(Request { id: Some(Id::Number(2)), .. })));
        assert!(matches!(parse(br#"{"method":"notifications/initialized"}"#), Parsed::Request(r) if r.is_notification()));
    }

    #[test]
    fn sortie_triee_et_lisible() {
        assert_eq!(encode(&json!({"b": 1, "a": {"d": "/x/«é»", "c": null}})), r#"{"a":{"c":null,"d":"/x/«é»"},"b":1}"#);
        assert_eq!(encode(&failure(None, &RpcError::invalid_params("x"))),
                   r#"{"error":{"code":-32602,"data":{"reason":"x"},"message":"Invalid params: x"},"id":null,"jsonrpc":"2.0"}"#);
    }

    #[test]
    fn arguments_verifies_et_completes() {
        let schema = json!({"type": "object", "additionalProperties": false, "required": ["q"], "properties": {
            "q": {"type": "string", "minLength": 1, "maxLength": 3},
            "n": {"type": "integer", "minimum": 1, "maximum": 50, "default": 10},
            "mode": {"type": "string", "enum": ["a", "b"], "default": "a"},
            "ids": {"type": "array", "items": {"type": "integer"}, "maxItems": 2},
            "on": {"type": "boolean"}}});
        let ok = |a: Value| validate(a.as_object().unwrap(), &schema, "t");
        let reason = |a: Value| ok(a).unwrap_err().data.unwrap()["reason"].as_str().unwrap().to_owned();
        assert_eq!(Value::Object(ok(json!({"q": "éa"})).unwrap()), json!({"q": "éa", "n": 10, "mode": "a"}));
        assert_eq!(Value::Object(ok(json!({"q": "x", "n": 5.0, "on": null})).unwrap())["n"], 5.0);
        assert_eq!(reason(json!({"q": "x", "zz": 1, "aa": 2})), "t: unknown argument \"aa\" — accepted: ids, mode, n, on, q");
        assert_eq!(reason(json!({"n": 1})), "t: missing required argument \"q\"");
        assert_eq!(reason(json!({"q": "abcd"})), "t.q: at most 3 character(s)");
        assert_eq!(reason(json!({"q": "a", "n": 0})), "t.n: minimum is 1");
        assert_eq!(reason(json!({"q": "a", "n": true})), "t.n: expected an integer");
        assert_eq!(reason(json!({"q": "a", "mode": "c"})), "t.mode must be one of a, b");
        assert_eq!(reason(json!({"q": "a", "ids": [1, "2"]})), "t.ids[1]: expected an integer");
        assert_eq!(reason(json!({"q": "a", "ids": [1, 2, 3]})), "t.ids: at most 2 item(s)");
        assert_eq!(reason(json!({"q": "a", "on": "oui"})), "t.on: expected a boolean");
    }
}
