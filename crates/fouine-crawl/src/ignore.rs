//! Les exclusions de l'utilisateur : un fichier `.fouineignore` en tête de racine, et des règles
//! gardées par Fouine (`roots.ignore_rules`). Les deux s'additionnent.
//!
//! Trois formes : `Dossier/Sous/` (depuis la racine), `*.ext` et `nom.ext` (partout). Pas de
//! négation : elle demanderait un ordre d'évaluation à expliquer. Casse et accents ignorés :
//! une règle qui rate sa cible pour un accent décomposé ne dirait rien.
use fouine_core::{DocRow, relpath, text::fold};
use std::path::Path;

pub const FILE_NAME: &str = ".fouineignore";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuleSource { File, Settings }
impl RuleSource {
    pub fn name(self) -> &'static str { match self { Self::File => "file", Self::Settings => "settings" } }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry { pub rule: String, pub source: RuleSource, compiled: Compiled }

#[derive(Debug, Clone, PartialEq, Eq)]
enum Compiled { Path { path: String, directory_only: bool }, Name(String) }

fn compile(line: &str) -> Option<Compiled> {
    if !line.contains('/') { return (!line.is_empty()).then(|| Compiled::Name(fold(line))) }
    let path = line.trim_end_matches('/');
    (!path.is_empty()).then(|| Compiled::Path { path: fold(path), directory_only: line.ends_with('/') })
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IgnoreRules { pub entries: Vec<Entry>, pub warnings: Vec<String> }

impl IgnoreRules {
    /// Le fichier de cette racine uni aux règles gardées. Relu à chaque passe.
    pub fn load(root: &Path, stored: &StoredRules) -> Self {
        let mut out = Self::load_file(root).unwrap_or_default();
        for rule in &stored.rules { out.push(rule, RuleSource::Settings); }
        out
    }

    /// `None` : pas de fichier.
    pub fn load_file(root: &Path) -> Option<Self> {
        let bytes = std::fs::read(root.join(FILE_NAME)).ok()?;
        Some(match String::from_utf8(bytes) {
            Ok(text) => Self::parse(text.trim_start_matches('\u{feff}')),
            Err(_) => Self { entries: vec![], warnings: vec![format!("{FILE_NAME}: not valid UTF-8 text — no rule applied")] },
        })
    }

    pub fn parse(text: &str) -> Self {
        let mut out = Self::default();
        for line in text.lines().map(str::trim) {
            if line.is_empty() || line.starts_with('#') { continue }
            if line.starts_with('!') {
                out.warnings.push(format!("{FILE_NAME}: “{line}” ignored — negation (!) is not supported; remove the \
                                           line or the rule it cancels"));
                continue;
            }
            out.push(line.trim_start_matches('/'), RuleSource::File);
        }
        out
    }

    fn push(&mut self, line: &str, source: RuleSource) {
        let Some(compiled) = compile(line) else { return };
        if !self.entries.iter().any(|e| e.compiled == compiled) {
            self.entries.push(Entry { rule: relpath::normalized(line), source, compiled });
        }
    }

    pub fn is_empty(&self) -> bool { self.entries.is_empty() }
    pub fn count(&self, source: RuleSource) -> usize { self.entries.iter().filter(|e| e.source == source).count() }

    /// Cette règle, sous une écriture ou une autre, vient-elle déjà de `source` ?
    pub fn contains(&self, rule: &str, source: RuleSource) -> bool {
        compile(rule.trim().trim_start_matches('/'))
            .is_some_and(|c| self.entries.iter().any(|e| e.source == source && e.compiled == c))
    }

    /// `sub` : relatif à LA RACINE. Le contenu d'un dossier exclu l'est aussi, sans compter sur
    /// l'appelant pour ne pas y descendre.
    pub fn matches(&self, sub: &str, is_dir: bool) -> Option<&Entry> {
        if self.entries.is_empty() { return None }
        let sub = fold(sub.trim_matches('/'));
        let name = sub.rsplit('/').next().filter(|n| !n.is_empty())?;
        self.entries.iter().find(|e| match &e.compiled {
            Compiled::Path { path, directory_only } => sub.strip_prefix(path.as_str())
                .is_some_and(|rest| rest.starts_with('/') || rest.is_empty() && (is_dir || !directory_only)),
            Compiled::Name(pattern) => glob(pattern, name),
        })
    }

    /// Combien de documents de l'index une passe retirerait.
    pub fn count_matching(&self, docs: &[DocRow], root_rel: &str) -> usize {
        docs.iter().filter(|d| {
            let path = d.record.rel_path.as_str();
            let sub = if root_rel.is_empty() { Some(path) } else {
                path.strip_prefix(root_rel).and_then(|r| r.strip_prefix('/'))
            };
            let package = crate::exclusions::is_document_package(&d.record.ext);
            sub.is_some_and(|s| self.matches(s, package).is_some())
        }).count()
    }
}

/// Motif de shell sur un nom : `*`, `?`, `[a-z]`, `[!…]`, `\` pour échapper.
fn glob(pattern: &str, name: &str) -> bool {
    let (p, n): (Vec<char>, Vec<char>) = (pattern.chars().collect(), name.chars().collect());
    let (mut i, mut j, mut star) = (0, 0, None);
    while j < n.len() {
        if p.get(i) == Some(&'*') { star = Some((i, j)); i += 1; continue }
        if let Some(next) = one(&p, i, n[j]) { i = next; j += 1; continue }
        // Échec : le dernier `*` avale un caractère de plus.
        let Some((si, sj)) = star else { return false };
        star = Some((si, sj + 1));
        (i, j) = (si + 1, sj + 1);
    }
    p[i..].iter().all(|c| *c == '*')
}

/// La position suivante du motif s'il accepte `c` ici.
fn one(p: &[char], i: usize, c: char) -> Option<usize> {
    match *p.get(i)? {
        '?' => Some(i + 1),
        '[' => {
            let negated = matches!(p.get(i + 1), Some('!' | '^'));
            let start = i + 1 + negated as usize;
            // Un `]` placé en tête est un caractère comme un autre ; sans fermeture, `[` l'est aussi.
            let Some(end) = (start + 1..p.len()).find(|k| p[*k] == ']') else { return (c == '[').then_some(i + 1) };
            let (set, mut k, mut hit) = (&p[start..end], 0, false);
            while k < set.len() {
                if k + 2 < set.len() && set[k + 1] == '-' { hit |= (set[k]..=set[k + 2]).contains(&c); k += 3 }
                else { hit |= set[k] == c; k += 1 }
            }
            (hit != negated).then_some(end + 1)
        }
        '\\' if i + 1 < p.len() => (p[i + 1] == c).then_some(i + 2),
        x => (x == c).then_some(i + 1),
    }
}

/// Les règles gardées d'une racine, sous leur forme canonique et sans doublon.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StoredRules { pub rules: Vec<String> }

impl StoredRules {
    /// La forme à garder, ou le refus, qui nomme la règle.
    pub fn canonical(raw: &str) -> Result<String, String> {
        let rule = raw.trim();
        if rule.chars().any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}')) {
            return Err(format!("“{}”: a rule is a single line", rule.replace('\n', "↵")));
        }
        if rule.starts_with('!') { return Err(format!("“{rule}”: negation (!) is not supported — a rule names what to skip")) }
        if rule.starts_with('#') {
            return Err(format!("“{rule}”: a rule cannot start with # (in a .fouineignore file, that line is a comment)"));
        }
        let body = rule.trim_start_matches('/');
        if body.is_empty() { return Err("an empty rule excludes nothing".into()) }
        let path = body.trim_end_matches('/');
        if path.split('/').any(|p| matches!(p, "" | "." | "..")) {
            return Err(format!("“{rule}”: a path starts at the top of the folder and cannot hold an empty, “.” or “..” part"));
        }
        Ok(relpath::normalized(path) + if body.ends_with('/') { "/" } else { "" })
    }

    pub fn stored(&self, raw: &str) -> Option<&str> {
        let wanted = fold(&Self::canonical(raw).ok()?);
        self.rules.iter().map(String::as_str).find(|r| fold(r) == wanted)
    }

    /// Faux : elle y était déjà.
    pub fn add(&mut self, raw: &str) -> Result<bool, String> {
        let rule = Self::canonical(raw)?;
        if self.stored(&rule).is_some() { return Ok(false) }
        self.rules.push(rule);
        Ok(true)
    }

    pub fn remove(&mut self, raw: &str) -> bool {
        let Some(found) = self.stored(raw).map(str::to_owned) else { return false };
        self.rules.retain(|r| *r != found);
        true
    }

    pub fn json(&self) -> Option<String> {
        (!self.rules.is_empty()).then(|| serde_json::to_string(&self.rules).expect("des chaînes"))
    }

    /// Tolérant : refuser tout le jeu pour une ligne réindexerait ce que les autres excluent.
    pub fn decode(json: Option<&str>) -> (Self, Vec<String>) {
        let (mut out, mut warnings) = (Self::default(), vec![]);
        let Some(json) = json.filter(|j| !j.is_empty()) else { return (out, warnings) };
        let Ok(list) = serde_json::from_str::<Vec<serde_json::Value>>(json) else {
            return (out, vec!["the ignore rules kept in the settings are not readable — no rule applied".into()]);
        };
        for item in list {
            let added = item.as_str().ok_or_else(|| "it is not text".to_owned()).and_then(|r| out.add(r));
            if let Err(why) = added { warnings.push(format!("ignore rule kept in the settings ignored: {why}")); }
        }
        (out, warnings)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hit(rules: &str, sub: &str, dir: bool) -> bool { IgnoreRules::parse(rules).matches(sub, dir).is_some() }

    #[test]
    fn les_trois_formes() {
        assert!(hit("Santé/", "Sante\u{301}", true) && hit("SANTE/", "Santé/2024/bilan.pdf", false));
        assert!(!hit("Santé/", "Santé", false) && !hit("Santé/", "Cours/Santé/a.pdf", false));
        assert!(!hit("Santé/", "Santé2/a.pdf", false));
        assert!(hit("/Cours/INDEX.md", "cours/index.md", false) && !hit("Cours/INDEX.md", "INDEX.md", false));
        assert!(hit("*.md", "a/b/LISEZMOI.MD", false) && !hit("*.md", "a.mdx", false));
        assert!(hit("INDEX.md\r\n", "x/index.md", false) && hit("*brouillon*", "Mon Brouillon 2.txt", false));
        assert!(hit("[ab]?.txt", "b1.txt", false) && !hit("[!ab]*.txt", "a1.txt", false) && hit("\\*.txt", "*.txt", false));
    }

    #[test]
    fn negation_refusee_et_dite() {
        let r = IgnoreRules::parse("# note\n!garde.md\n\n/\n*.md\n*.MD");
        assert_eq!((r.entries.len(), r.warnings.len()), (1, 1));
        assert!(StoredRules::canonical("!a").is_err() && StoredRules::canonical("../Autre/").is_err());
        assert!(StoredRules::canonical("a\nb").is_err() && StoredRules::canonical(" / ").is_err());
        assert_eq!(StoredRules::canonical(" /Sante\u{301}//").unwrap(), "Santé/");
    }

    #[test]
    fn regles_gardees() {
        let (mut s, w) = StoredRules::decode(Some(r##"["Santé/", "#x", 3, "*.md"]"##));
        assert_eq!((s.rules.len(), w.len()), (2, 2));
        assert_eq!((s.add("sante/"), s.add("a.txt")), (Ok(false), Ok(true)));
        assert!(s.remove("SANTÉ/") && !s.remove("absente"));
        assert_eq!(s.json().unwrap(), r#"["*.md","a.txt"]"#);
        assert_eq!(StoredRules::decode(Some("pas du json")).1.len(), 1);
    }

    #[test]
    fn union_sans_doublon() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join(FILE_NAME), "Santé/\n*.log\n").unwrap();
        let (stored, _) = StoredRules::decode(Some(r#"["sante/","*.md"]"#));
        let all = IgnoreRules::load(d.path(), &stored);
        assert_eq!((all.count(RuleSource::File), all.count(RuleSource::Settings)), (2, 1));
        assert!(all.contains("SANTE/", RuleSource::File) && !all.contains("*.md", RuleSource::File));
    }
}
