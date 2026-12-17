//! Les liens `fouine://open?path=…&page=…` et `fouine://search?q=…`.
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target { Path(String), Doc(i64) }

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeepLink {
    Open { target: Target, page: Option<u32>, query: Option<String>, /// Secondes, pour un enregistrement.
        time: Option<u32> },
    Search { query: String },
}

impl DeepLink {
    /// Le chemin si on le connaît : il survit à une réindexation, l'identifiant non.
    pub fn open(absolute: Option<&Path>, doc_id: i64, page: Option<u32>) -> Self {
        let target = absolute.and_then(Path::to_str).filter(|p| p.starts_with('/'))
            .map_or(Target::Doc(doc_id), |p| Target::Path(p.into()));
        Self::Open { target, page, query: None, time: None }
    }

    /// `None` pour tout ce qui n'est pas un lien bien formé : il vient d'un autre programme.
    pub fn parse(url: &str) -> Option<Self> {
        let (scheme, rest) = url.split_once("://")?;
        if !scheme.eq_ignore_ascii_case("fouine") { return None }
        let rest = rest.split('#').next()?;
        let (host, raw) = rest.split_once('?').unwrap_or((rest, ""));
        let mut values: Vec<(&str, String)> = Vec::new();
        for (k, v) in raw.split('&').filter_map(|p| p.split_once('=')) {
            if !values.iter().any(|x| x.0 == k) { values.push((k, decode(v)?)); }
        }
        let get = |k: &str| values.iter().find(|x| x.0 == k).map(|x| x.1.as_str());
        let query = get("q").map(str::trim).filter(|q| !q.is_empty()).map(str::to_owned);
        match host.trim_end_matches('/').to_ascii_lowercase().as_str() {
            "search" => Some(Self::Search { query: query? }),
            "open" => {
                let page = match get("page") { None => None, Some(p) => Some(p.parse().ok().filter(|p| *p >= 1)?) };
                let target = match (get("path"), get("doc")) {
                    (Some(p), _) => Target::Path(Some(p).filter(|p| p.starts_with('/'))?.into()),
                    (None, Some(d)) => Target::Doc(d.parse().ok().filter(|d| *d >= 1)?),
                    _ => return None,
                };
                Some(Self::Open { target, page, query, time: get("t").and_then(|t| t.parse().ok()) })
            }
            _ => None,
        }
    }
}

impl std::fmt::Display for DeepLink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Search { query } => write!(f, "fouine://search?q={}", encode(query)),
            Self::Open { target, page, query, time } => {
                match target {
                    Target::Path(p) => write!(f, "fouine://open?path={}", encode(p))?,
                    Target::Doc(d) => write!(f, "fouine://open?doc={d}")?,
                }
                if let Some(p) = page { write!(f, "&page={p}")?; }
                if let Some(q) = query.as_ref().filter(|q| !q.is_empty()) { write!(f, "&q={}", encode(q))?; }
                if let Some(t) = time { write!(f, "&t={t}")?; }
                Ok(())
            }
        }
    }
}

fn encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"!$'()*,-./:;@_~".contains(&b) { out.push(b as char); } else { out += &format!("%{b:02X}"); }
    }
    out
}

fn decode(s: &str) -> Option<String> {
    let (b, mut out, mut i) = (s.as_bytes(), Vec::new(), 0);
    while i < b.len() {
        if b[i] == b'%' {
            out.push(u8::from_str_radix(s.get(i + 1..i + 3).filter(|h| h.bytes().all(|c| c.is_ascii_hexdigit()))?, 16).ok()?);
            i += 3;
        } else { out.push(b[i]); i += 1; }
    }
    String::from_utf8(out).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn aller_retour() {
        for l in [DeepLink::open(Some(Path::new("/a b/é&=?#%+.pdf")), 3, Some(12)), DeepLink::open(None, 3, None),
                  DeepLink::Open { target: Target::Doc(1), page: None, query: Some("gaz parfait".into()), time: Some(70) },
                  DeepLink::Search { query: "\"énergie libre\" ext:pdf".into() }] {
            assert_eq!(DeepLink::parse(&l.to_string()), Some(l));
        }
        assert_eq!(DeepLink::open(Some(Path::new("/a b/c.pdf")), 3, Some(2)).to_string(), "fouine://open?path=/a%20b/c.pdf&page=2");
    }
    #[test]
    fn refuses() {
        for s in ["http://open?doc=1", "fouine://open", "fouine://open?path=a", "fouine://open?doc=0", "fouine://open?doc=1&page=0",
                  "fouine://open?path=/%zz", "fouine://open?path=/%+1", "fouine://search?q=%20", "fouine://autre?q=a", "rien"] {
            assert_eq!(DeepLink::parse(s), None, "{s}");
        }
    }
}
