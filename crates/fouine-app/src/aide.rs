//! L'aide à la requête : ce qui cloche dans ce qui vient d'être tapé, ce qu'on propose quand rien
//! n'est trouvé, ce que disent les comptes d'un document.
use crate::textes::nombre;
use fouine_core::FuzzyMode;
use fouine_core::query::explain::Explanation;
use fouine_core::query::parser::{normalize_quotes, unknown_prefix};

/// Ce qu'il y a à dire sous le champ, ou `None`, le cas ordinaire. Rien dans le doute : une phrase
/// qui paraît à chaque frappe se lit comme un reproche. Porte sur le texte TAPÉ, avant que le moteur
/// ne le voie, et ne casse rien quand il est incomplet.
pub fn diagnostic(tape: &str) -> Option<String> {
    let texte = normalize_quotes(tape);
    let texte = texte.trim();
    if texte.is_empty() { return None }
    // Le moteur ignore en silence un guillemet seul : il rend des pages, mais pas celles demandées.
    if texte.matches('"').count() % 2 == 1 { return Some(t!("A quote is not closed.").into()) }
    let mots: Vec<&str> = texte.split_whitespace().collect();
    // La règle vient du moteur : deux grammaires finiraient par diverger.
    if let Some(p) = mots.iter().find_map(|m| unknown_prefix(m)) {
        return Some(t!("“{prefix}” is not a filter: the filters are folder:, ext:, near:, name:, body: and path:.", prefix = p));
    }
    let proximite = |m: &str| { let m = m.to_lowercase(); m.starts_with("pres:") || m.starts_with("near:") };
    if let Some(i) = mots.iter().position(|m| proximite(m)) {
        // Les mots nus qui suivent : c'est ce que le moteur prend, et il lui en faut deux.
        let membres = mots[i + 1..].iter().take_while(|m| !m.starts_with('-') && !proximite(m) && !m.contains(':')).count();
        if membres < 2 { return Some(t!("“near:” expects two words.").into()) }
    }
    let exclus = mots.iter().filter(|m| m.starts_with('-') && m.chars().count() > 1).count();
    if exclus > 0 && exclus == mots.len() { return Some(t!("A search that only excludes finds nothing.").into()) }
    None
}

/// Un geste de la liste vide.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Geste { Fautes, Filtres }
impl Geste {
    pub fn nom(self) -> &'static str { match self { Self::Fautes => t!("Tolerate typos"), Self::Filtres => t!("Remove the filters") } }
}
/// Ce que la liste vide propose, dans cet ordre : la faute de frappe est la cause la plus fréquente,
/// le filtre oublié la plus facile à défaire. Hors « jamais », le moteur a déjà toléré les fautes.
pub fn gestes(fautes: FuzzyMode, filtres: bool) -> Vec<Geste> {
    let mut v = vec![];
    if fautes == FuzzyMode::Off { v.push(Geste::Fautes); }
    if filtres { v.push(Geste::Filtres); }
    v
}
/// Elle vaut toujours, même sans geste à proposer.
pub const CONSEIL: &str = cle!("Try fewer words, or check the spelling.");

/// La ligne au-dessus des documents trouvés par leur nom.
pub fn noms_trouves(n: usize, requete: &str) -> String {
    tn!(n, "{n} document whose name contains “{query}”", "{n} documents whose name contains “{query}”", query = requete)
}

/// Le compte de pages d'un document de la liste. La liste montre d'abord les meilleures pages de
/// chaque document : quand il en a plus, le compte devient un geste qui les montre toutes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Comptes {
    /// Les pages touchées ne sont pas encore comptées.
    Chargees(i64),
    Toutes(i64),
    /// Déjà limité à ce document : le compte seul.
    Partie { chargees: i64, touchees: i64 },
    Geste { chargees: i64, touchees: i64 },
}
impl Comptes {
    pub fn decide(chargees: i64, touchees: Option<i64>, ce_document_seul: bool) -> Self {
        let Some(touchees) = touchees else { return Self::Chargees(chargees) };
        if touchees <= chargees { return Self::Toutes(chargees) }
        if ce_document_seul { Self::Partie { chargees, touchees } } else { Self::Geste { chargees, touchees } }
    }
    pub fn nom(self) -> String {
        match self {
            Self::Chargees(n) => tn!(n, "{n} p. loaded", "{n} p. loaded"),
            Self::Toutes(n) => format!("{} p.", nombre(n)),
            Self::Partie { chargees, touchees } => format!("{} / {} p.", nombre(chargees), nombre(touchees)),
            Self::Geste { chargees, touchees } => t!("{loaded} of {total} pages · See them all", loaded = nombre(chargees), total = nombre(touchees)),
        }
    }
    pub fn aide(self) -> String {
        match self {
            Self::Chargees(_) => t!("Pages loaded for this document. The number of pages found appears once the filters are loaded.").into(),
            Self::Toutes(_) => t!("Pages found in this document.").into(),
            Self::Partie { chargees, touchees } => t!("{loaded} loaded out of {total} found in this document.", loaded = nombre(chargees), total = nombre(touchees)),
            Self::Geste { .. } => t!("Fouine shows the best pages of each document first, so that one document does not fill the list. Click to see all the pages of this one.").into(),
        }
    }
    pub fn est_geste(self) -> bool { matches!(self, Self::Geste { .. }) }
}

/// « a », « b » et « c ».
fn liste(mots: &[String]) -> String {
    let v: Vec<String> = mots.iter().map(|m| t!("“{word}”", word = m)).collect();
    match v.split_last() { Some((d, [])) => d.clone(), Some((d, tete)) => t!("{list} and {last}", list = tete.join(", "), last = d), None => String::new() }
}

/// Pourquoi cette page est dans la liste, en une phrase.
pub fn pourquoi(e: &Explanation) -> String {
    let contient = |m: &[String]| t!("Found because this page contains {words}.", words = liste(m));
    match e {
        Explanation::Exact { terms } => contient(terms),
        Explanation::Partial { found, missing } if missing.is_empty() => contient(found),
        Explanation::Partial { found, missing } if missing.len() == 1 =>
            t!("Found because this page contains {found}; {missing} is not on it.", found = liste(found), missing = liste(missing)),
        Explanation::Partial { found, missing } =>
            t!("Found because this page contains {found}; {missing} are not on it.", found = liste(found), missing = liste(missing)),
        Explanation::Fuzzy { typed, found, .. } => t!("Found by a close spelling: “{typed}” → “{found}”.", typed = typed, found = found),
        Explanation::Translated { terms, .. } => t!("Found in the other language: “{typed}” → “{found}”.", typed = terms.iter().map(|t| t.typed.as_str()).collect::<Vec<_>>().join(", "), found = e.found_words()),
    }
}

/// Ce que lit un lecteur d'écran (le Swift : AccessibilityText). Un nombre dit à voix haute ne
/// porte pas de séparateur de milliers : la synthèse couperait « 1 203 » en deux nombres.
pub fn a_voix_haute(texte: &str) -> String {
    let c: Vec<char> = texte.chars().collect();
    c.iter().enumerate().filter(|(i, x)| !(matches!(x, '\u{202f}' | '\u{a0}') && *i > 0 && c[i - 1].is_ascii_digit() && c.get(i + 1).is_some_and(char::is_ascii_digit)))
        .map(|x| *x.1).collect()
}

/// Une ligne de résultat : ce que l'œil voit d'un coup, le « ≈ » et la mention « scannée » compris.
pub fn ligne_dite(titre: &str, lieu: &str, origine: Option<&str>, distance: u32) -> String {
    let mut v = vec![titre.to_owned(), lieu.to_owned()];
    v.extend(origine.map(str::to_owned));
    v.push(match distance {
        0 => t!("found by exact search").into(),
        n => tn!(n, "close result, similar spelling, {n} letter off", "close result, similar spelling, {n} letters off"),
    });
    a_voix_haute(&v.into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(", "))
}

/// L'extrait, sans ses retours à la ligne.
pub fn extrait_dit(extrait: &str) -> String {
    let t = extrait.split_whitespace().collect::<Vec<_>>().join(" ");
    if t.is_empty() { t!("empty excerpt").into() } else { t!("excerpt: {text}", text = t) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_voix_haute_les_nombres_sans_separateur() {
        assert_eq!(a_voix_haute("Résultats 1\u{202f}203"), "Résultats 1203");
        assert_eq!(a_voix_haute("Charger plus (120 / 1\u{202f}203)"), "Charger plus (120 / 1203)");
        // Une espace qui n'est pas entre deux chiffres reste : « Tri\u{202f}: ».
        assert_eq!(a_voix_haute("Tri\u{202f}: 3 pages"), "Tri\u{202f}: 3 pages");
        let exacte = t!("found by exact search");
        assert_eq!(ligne_dite("Clayden", "p. 247", Some("tapé"), 0), format!("Clayden, p. 247, tapé, {exacte}"));
        assert_eq!(ligne_dite("scan", "p. 12", Some("scanné"), 2), format!("scan, p. 12, scanné, {}", tn!(2, "close result, similar spelling, {n} letter off", "close result, similar spelling, {n} letters off")));
        // Le lieu vide ne laisse pas deux virgules.
        assert!(!ligne_dite("notes", "", None, 1).contains(", ,"));
        assert_eq!(extrait_dit("…la thermodynamique\ndes  gaz…"), t!("excerpt: {text}", text = "…la thermodynamique des gaz…"));
        assert_eq!(extrait_dit("   "), t!("empty excerpt"));
    }

    #[test]
    fn la_phrase_du_pourquoi() {
        let v = |m: &[&str]| m.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let q = |m: &str| t!("“{word}”", word = m);
        let deux = t!("{list} and {last}", list = q("azote"), last = q("urée"));
        assert_eq!(pourquoi(&Explanation::Exact { terms: v(&["azote", "urée"]) }), t!("Found because this page contains {words}.", words = deux));
        let trois = t!("{list} and {last}", list = format!("{}, {}", q("a"), q("b")), last = q("c"));
        assert_eq!(pourquoi(&Explanation::Partial { found: v(&["a", "b", "c"]), missing: v(&["d"]) }),
                   t!("Found because this page contains {found}; {missing} is not on it.", found = trois, missing = q("d")));
        assert!(pourquoi(&Explanation::Partial { found: v(&["a"]), missing: v(&["d", "e"]) }).contains(&t!("{list} and {last}", list = q("d"), last = q("e"))));
        assert_eq!(pourquoi(&Explanation::Partial { found: v(&["a"]), missing: vec![] }), t!("Found because this page contains {words}.", words = q("a")));
        assert_eq!(pourquoi(&Explanation::Fuzzy { typed: "azot".into(), found: "azote".into(), distance: 1 }), t!("Found by a close spelling: “{typed}” → “{found}”.", typed = "azot", found = "azote"));
    }

    #[test]
    fn guillemet_ouvert_prefixes_et_exclusions() {
        let ouvert = Some(t!("A quote is not closed.").to_owned());
        assert_eq!(diagnostic("\"energie"), ouvert);
        // Ceux qu'écrit un clavier français comptent pareil.
        assert_eq!(diagnostic("« energie"), ouvert);
        for rien in ["« energie libre »", "“energie libre”", "nom:rapport texte:azote", "\"energie libre\"", "a", "", "   ", "energie libre",
                     "pres:5 azote carbone", "pres: azote carbone", "energie -nucleaire"] {
            assert_eq!(diagnostic(rien), None, "{rien}");
        }
        for pres in ["pres:", "pres: azote", "near:"] { assert_eq!(diagnostic(pres).as_deref(), Some(t!("“near:” expects two words.")), "{pres}"); }
        for seul in ["-energie", "-energie -chaleur"] {
            assert_eq!(diagnostic(seul).as_deref(), Some(t!("A search that only excludes finds nothing.")));
        }
        assert_eq!(diagnostic("type:pdf azote"), Some(t!("“{prefix}” is not a filter: the filters are folder:, ext:, near:, name:, body: and path:.", prefix = "type:")));
    }

    #[test]
    fn les_gestes_de_la_liste_vide() {
        assert_eq!(gestes(FuzzyMode::Off, true), [Geste::Fautes, Geste::Filtres]);
        assert!(gestes(FuzzyMode::Auto, false).is_empty() && gestes(FuzzyMode::On, false).is_empty());
        assert_eq!(gestes(FuzzyMode::On, true), [Geste::Filtres]);
        assert!(!CONSEIL.is_empty());
    }

    #[test]
    fn le_compte_devient_un_geste_quand_il_manque_des_pages() {
        assert_eq!(Comptes::decide(3, None, false), Comptes::Chargees(3));
        assert_eq!(Comptes::decide(3, Some(3), false), Comptes::Toutes(3));
        assert_eq!(Comptes::decide(3, Some(2), false), Comptes::Toutes(3));
        assert!(Comptes::decide(3, Some(40), false).est_geste());
        assert_eq!(Comptes::decide(3, Some(40), true), Comptes::Partie { chargees: 3, touchees: 40 });
        assert_eq!(Comptes::decide(3, Some(1200), false).nom(), t!("{loaded} of {total} pages · See them all", loaded = 3, total = nombre(1200)));
        assert_eq!(Comptes::decide(1, None, false).nom(), tn!(1, "{n} p. loaded", "{n} p. loaded"));
        assert_eq!(noms_trouves(2, "plan"), tn!(2, "{n} document whose name contains “{query}”", "{n} documents whose name contains “{query}”", query = "plan"));
    }
}
