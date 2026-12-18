//! Les résultats chargés, enregistrés pour un tableur (CSV), un programme (JSON) ou des notes
//! (Markdown). Les en-têtes du CSV et les clés du JSON restent en anglais : ce sont des données,
//! qu'un script relit quelle que soit la langue de la machine.
use jiff::{Timestamp, tz::TimeZone};
use serde_json::{Map, Value, json};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format { Csv, Json, Markdown }
impl Format {
    pub const TOUS: [Self; 3] = [Self::Csv, Self::Json, Self::Markdown];
    pub fn extension(self) -> &'static str { match self { Self::Csv => "csv", Self::Json => "json", Self::Markdown => "md" } }
    pub fn nom(self) -> &'static str { match self { Self::Csv => t!("CSV (spreadsheet)"), Self::Json => t!("JSON (script)"), Self::Markdown => t!("Markdown (notes)") } }
}

/// Une page trouvée.
#[derive(Debug, Clone, PartialEq)]
pub struct Ligne {
    /// Relatif au volume, comme dans l'index.
    pub chemin: String, pub page: u32, pub score: f64, pub extrait: String, pub racine: String,
    pub modifie: Option<f64>, pub lien: String,
}

pub const COLONNES: [&str; 7] = ["path", "page", "score", "snippet", "root", "modified", "link"];
/// Assez pour reconnaître le passage dans une liste de notes.
pub const EXTRAIT_MD: usize = 200;

pub fn donnees(lignes: &[Ligne], format: Format, requete: &str) -> Vec<u8> {
    match format {
        Format::Csv => csv(lignes),
        Format::Json => serde_json::to_vec_pretty(&json_de(lignes, requete, &iso(maintenant()))).unwrap_or_default(),
        Format::Markdown => markdown(lignes, requete).into_bytes(),
    }
}

fn maintenant() -> f64 { Timestamp::now().as_second() as f64 }

/// Date et heure du fuseau de la machine, avec son décalage : `2026-03-01T14:05:00+01:00`.
fn iso(t: f64) -> String {
    Timestamp::from_second(t.floor() as i64).map(|t| t.to_zoned(TimeZone::system()).strftime("%Y-%m-%dT%H:%M:%S%:z").to_string()).unwrap_or_default()
}

/// Le BOM fait lire l'UTF-8 aux tableurs qui supposent sinon un codage d'un autre âge ; les fins de
/// ligne sont celles de la norme (RFC 4180).
fn csv(lignes: &[Ligne]) -> Vec<u8> {
    let champ = |s: &str| format!("\"{}\"", s.replace('"', "\"\""));
    let mut s = COLONNES.join(",") + "\r\n";
    for l in lignes {
        let v = [champ(&l.chemin), l.page.to_string(), format!("{:.6}", l.score), champ(&l.extrait), champ(&l.racine),
                 champ(&l.modifie.map(iso).unwrap_or_default()), champ(&l.lien)];
        s += &(v.join(",") + "\r\n");
    }
    [&[0xEF, 0xBB, 0xBF][..], s.as_bytes()].concat()
}

fn json_de(lignes: &[Ligne], requete: &str, quand: &str) -> Value {
    let resultats: Vec<Value> = lignes.iter().map(|l| {
        // Clés rangées : un diff entre deux exports reste lisible.
        let mut m = Map::new();
        m.insert("link".into(), json!(l.lien));
        if let Some(t) = l.modifie { m.insert("modified".into(), json!(iso(t))); }
        m.insert("page".into(), json!(l.page));
        m.insert("path".into(), json!(l.chemin));
        m.insert("root".into(), json!(l.racine));
        m.insert("score".into(), json!(l.score));
        m.insert("snippet".into(), json!(l.extrait));
        Value::Object(m)
    }).collect();
    json!({ "count": lignes.len(), "exported_at": quand, "query": requete, "results": resultats })
}

fn markdown(lignes: &[Ligne], requete: &str) -> String {
    // Une note qu'on relira, pas une donnée : le titre suit la langue, comme le Swift.
    let mut s = t!("# Fouine — {query} ({count})", query = requete, count = tn!(lignes.len(), "{n} result", "{n} results")) + "\n\n";
    for l in lignes {
        let nom = l.chemin.rsplit('/').next().unwrap_or(&l.chemin);
        let reference = t!("{name}, page {page}", name = nom, page = l.page).replace('[', "\\[").replace(']', "\\]");
        s += &format!("- [{reference}]({})", lien_seul(&l.lien));
        if !l.extrait.is_empty() {
            let e: String = l.extrait.chars().take(EXTRAIT_MD).collect();
            s += " — ";
            s += &e;
            if l.extrait.chars().count() > EXTRAIT_MD { s.push('…'); }
        }
        s.push('\n');
    }
    s
}

/// Une parenthèse dans le chemin fermerait le lien Markdown trop tôt.
pub fn lien_seul(lien: &str) -> String { lien.replace('(', "%28").replace(')', "%29") }

/// `fouine-alpha-beta.md` : les six premiers mots de la requête.
pub fn nom_propose(requete: &str, format: Format) -> String {
    let mots: Vec<&str> = requete.split(|c: char| !c.is_alphanumeric()).filter(|m| !m.is_empty()).take(6).collect();
    // Le nom de repli suit la langue : un anglophone ne se voit pas proposer « resultats ».
    format!("fouine-{}.{}", if mots.is_empty() { t!("results").into() } else { mots.join("-") }, format.extension())
}

/// L'extrait du moteur sans ses marques ni ses retours à la ligne.
pub fn extrait_brut(s: &str, marques: (char, char)) -> String {
    s.chars().filter(|c| *c != marques.0 && *c != marques.1).map(|c| if matches!(c, '\n' | '\r' | '\t') { ' ' } else { c }).collect::<String>().trim().to_owned()
}

/// Ce que l'export a écrit, en une phrase.
pub fn resume(lignes: usize, trouvees: i64, chargees: usize, affichage: bool) -> String {
    let lignes = tn!(lignes, "{n} line exported", "{n} lines exported");
    match (trouvees > chargees as i64, affichage) {
        (false, false) => t!("{lines}: the loaded results.", lines = lignes),
        (true, false) => t!("{lines}: the loaded results, out of {total} pages found.", lines = lignes, total = crate::textes::nombre(trouvees)),
        (false, true) => t!("{lines}: the loaded results, with the display filters.", lines = lignes),
        (true, true) => t!("{lines}: the loaded results, out of {total} pages found, with the display filters.", lines = lignes, total = crate::textes::nombre(trouvees)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn ligne(chemin: &str, page: u32, extrait: &str, lien: &str) -> Ligne {
        Ligne { chemin: chemin.into(), page, score: -1., extrait: extrait.into(), racine: "Essai".into(), modifie: None, lien: lien.into() }
    }

    #[test]
    fn markdown_un_titre_puis_une_ligne_par_page() {
        let v = [ligne("home/essai/a.txt", 1, "premier extrait", "fouine://open?doc=1&page=1"),
                 ligne("home/essai/b.txt", 7, "deuxième extrait", "fouine://open?doc=2&page=7"),
                 ligne("home/essai/b.txt", 9, "", "fouine://open?doc=2&page=9")];
        let s = String::from_utf8(donnees(&v, Format::Markdown, "alpha")).unwrap();
        let l: Vec<&str> = s.split('\n').collect();
        let r = |n: &str, p: u32| t!("{name}, page {page}", name = n, page = p);
        assert_eq!(l[..5], [t!("# Fouine — {query} ({count})", query = "alpha", count = tn!(3, "{n} result", "{n} results")), String::new(),
                            format!("- [{}](fouine://open?doc=1&page=1) — premier extrait", r("a.txt", 1)),
                            format!("- [{}](fouine://open?doc=2&page=7) — deuxième extrait", r("b.txt", 7)), format!("- [{}](fouine://open?doc=2&page=9)", r("b.txt", 9))]);
        assert_eq!(l.last(), Some(&""));
        let long = "a".repeat(500);
        let s = String::from_utf8(donnees(&[ligne("a.txt", 1, &long, "x")], Format::Markdown, "a")).unwrap();
        let e = s.lines().nth(2).unwrap().rsplit(" — ").next().unwrap();
        assert_eq!((e.chars().count(), e.ends_with('…')), (EXTRAIT_MD + 1, true));
    }

    #[test]
    fn les_parentheses_du_lien_sont_echappees_pas_celles_du_nom() {
        let v = [ligne("home/essai/cristallographie (2003).pdf", 12, "extrait", "fouine://open?path=/home/essai/cristallographie (2003).pdf&page=12")];
        let s = String::from_utf8(donnees(&v, Format::Markdown, "cristal")).unwrap();
        let l = s.lines().nth(2).unwrap();
        assert!(l.starts_with(&format!("- [{}](", t!("{name}, page {page}", name = "cristallographie (2003).pdf", page = 12))) && l.contains("%282003%29"), "{l}");
        assert_eq!(nom_propose("alpha beta", Format::Markdown), "fouine-alpha-beta.md");
        assert_eq!(nom_propose("«»", Format::Csv), format!("fouine-{}.csv", t!("results")));
    }

    #[test]
    fn csv_et_json() {
        let mut l = ligne("a \"b\".txt", 2, "x, y", "fouine://open?doc=1&page=2");
        l.modifie = Some(0.);
        let csv = donnees(std::slice::from_ref(&l), Format::Csv, "q");
        assert_eq!(&csv[..3], &[0xEF, 0xBB, 0xBF]);
        let s = String::from_utf8(csv[3..].to_vec()).unwrap();
        let lignes: Vec<&str> = s.split("\r\n").collect();
        assert_eq!(lignes[0], "path,page,score,snippet,root,modified,link");
        assert!(lignes[1].starts_with("\"a \"\"b\"\".txt\",2,-1.000000,\"x, y\",\"Essai\",\"19"), "{}", lignes[1]);
        let j = json_de(&[l], "q", "maintenant");
        assert_eq!((j["count"].as_i64(), j["query"].as_str()), (Some(1), Some("q")));
        assert_eq!(j["results"][0]["path"], "a \"b\".txt");
        assert!(j["results"][0]["modified"].as_str().unwrap().starts_with("19"));
        assert_eq!(extrait_brut("un \u{1}mot\u{2}\nsuite ", ('\u{1}', '\u{2}')), "un mot suite");
    }
}
