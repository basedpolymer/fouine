//! L'aide à la requête : ce qui cloche dans ce qui vient d'être tapé, ce qu'on propose quand rien
//! n'est trouvé, ce que disent les comptes d'un document.
use crate::vue::milliers;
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
    if texte.matches('"').count() % 2 == 1 { return Some("Un guillemet n’est pas fermé.".into()) }
    let mots: Vec<&str> = texte.split_whitespace().collect();
    // La règle vient du moteur : deux grammaires finiraient par diverger.
    if let Some(p) = mots.iter().find_map(|m| unknown_prefix(m)) {
        return Some(format!("« {p} » n’est pas un filtre : les filtres sont dossier:, ext:, pres:, nom:, texte: et chemin:."));
    }
    let proximite = |m: &str| { let m = m.to_lowercase(); m.starts_with("pres:") || m.starts_with("near:") };
    if let Some(i) = mots.iter().position(|m| proximite(m)) {
        // Les mots nus qui suivent : c'est ce que le moteur prend, et il lui en faut deux.
        let membres = mots[i + 1..].iter().take_while(|m| !m.starts_with('-') && !proximite(m) && !m.contains(':')).count();
        if membres < 2 { return Some("« pres: » attend deux mots.".into()) }
    }
    let exclus = mots.iter().filter(|m| m.starts_with('-') && m.chars().count() > 1).count();
    if exclus > 0 && exclus == mots.len() { return Some("Une recherche qui ne fait qu’exclure ne trouve rien.".into()) }
    None
}

/// Un geste de la liste vide.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Geste { Fautes, Filtres }
impl Geste {
    pub fn nom(self) -> &'static str { match self { Self::Fautes => "Tolérer les fautes de frappe", Self::Filtres => "Retirer les filtres" } }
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
pub const CONSEIL: &str = "Essaie moins de mots, ou vérifie l’orthographe.";

/// La ligne au-dessus des documents trouvés par leur nom.
pub fn noms_trouves(n: usize, requete: &str) -> String {
    format!("{} dont le nom contient « {requete} »", if n > 1 { format!("{n} documents") } else { format!("{n} document") })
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
            Self::Chargees(n) => format!("{} p. chargée{}", milliers(n), if n > 1 { "s" } else { "" }),
            Self::Toutes(n) => format!("{} p.", milliers(n)),
            Self::Partie { chargees, touchees } => format!("{} / {} p.", milliers(chargees), milliers(touchees)),
            Self::Geste { chargees, touchees } => format!("{} sur {} pages · Toutes les voir", milliers(chargees), milliers(touchees)),
        }
    }
    pub fn aide(self) -> String {
        match self {
            Self::Chargees(_) => "Pages chargées pour ce document. Le nombre de pages trouvées paraît une fois les filtres chargés.".into(),
            Self::Toutes(_) => "Pages trouvées dans ce document.".into(),
            Self::Partie { chargees, touchees } => format!("{} chargées sur {} trouvées dans ce document.", milliers(chargees), milliers(touchees)),
            Self::Geste { .. } => "Fouine montre d’abord les meilleures pages de chaque document, pour qu’un seul ne remplisse pas la liste. Clique pour voir toutes celles de ce document.".into(),
        }
    }
    pub fn est_geste(self) -> bool { matches!(self, Self::Geste { .. }) }
}

/// « a », « b » et « c ».
fn liste(mots: &[String]) -> String {
    let v: Vec<String> = mots.iter().map(|m| format!("« {m} »")).collect();
    match v.split_last() { Some((d, [])) => d.clone(), Some((d, tete)) => format!("{} et {d}", tete.join(", ")), None => String::new() }
}

/// Pourquoi cette page est dans la liste, en une phrase.
pub fn pourquoi(e: &Explanation) -> String {
    let contient = |m: &[String]| format!("Trouvé parce que cette page contient {}.", liste(m));
    match e {
        Explanation::Exact { terms } => contient(terms),
        Explanation::Partial { found, missing } if missing.is_empty() => contient(found),
        Explanation::Partial { found, missing } =>
            format!("Trouvé parce que cette page contient {} ; {} n’y {}.", liste(found), liste(missing), if missing.len() == 1 { "figure pas" } else { "figurent pas" }),
        Explanation::Fuzzy { typed, found, .. } => format!("Trouvé par une orthographe proche : « {typed} » → « {found} »."),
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
        0 => "trouvé par recherche exacte".into(),
        1 => "résultat approchant, orthographe proche, 1 lettre d’écart".into(),
        n => format!("résultat approchant, orthographe proche, {n} lettres d’écart"),
    });
    a_voix_haute(&v.into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(", "))
}

/// L'extrait, sans ses retours à la ligne.
pub fn extrait_dit(extrait: &str) -> String {
    let t = extrait.split_whitespace().collect::<Vec<_>>().join(" ");
    if t.is_empty() { "extrait vide".into() } else { format!("extrait : {t}") }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_voix_haute_les_nombres_sans_separateur() {
        assert_eq!(super::a_voix_haute(&format!("Résultats {}", crate::vue::milliers(1203))), "Résultats 1203");
        assert_eq!(super::a_voix_haute("Charger plus (120 / 1\u{202f}203)"), "Charger plus (120 / 1203)");
        // Une espace qui n'est pas entre deux chiffres reste : « Tri\u{202f}: ».
        assert_eq!(super::a_voix_haute("Tri\u{202f}: 3 pages"), "Tri\u{202f}: 3 pages");
        assert_eq!(super::ligne_dite("Clayden", "p. 247", Some("texte tapé"), 0), "Clayden, p. 247, texte tapé, trouvé par recherche exacte");
        assert_eq!(super::ligne_dite("scan", "p. 12", Some("scanné, reconnu par Fouine"), 2),
            "scan, p. 12, scanné, reconnu par Fouine, résultat approchant, orthographe proche, 2 lettres d’écart");
        assert_eq!(super::ligne_dite("notes", "", None, 1), "notes, résultat approchant, orthographe proche, 1 lettre d’écart");
        assert_eq!(super::extrait_dit("…la thermodynamique\ndes  gaz…"), "extrait : …la thermodynamique des gaz…");
        assert_eq!(super::extrait_dit("   "), "extrait vide");
    }

    use super::*;

    #[test]
    fn la_phrase_du_pourquoi() {
        let v = |m: &[&str]| m.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(pourquoi(&Explanation::Exact { terms: v(&["azote", "urée"]) }), "Trouvé parce que cette page contient « azote » et « urée ».");
        assert_eq!(pourquoi(&Explanation::Partial { found: v(&["a", "b", "c"]), missing: v(&["d"]) }),
                   "Trouvé parce que cette page contient « a », « b » et « c » ; « d » n’y figure pas.");
        assert!(pourquoi(&Explanation::Partial { found: v(&["a"]), missing: v(&["d", "e"]) }).ends_with("« d » et « e » n’y figurent pas."));
        assert_eq!(pourquoi(&Explanation::Partial { found: v(&["a"]), missing: vec![] }), "Trouvé parce que cette page contient « a ».");
        assert_eq!(pourquoi(&Explanation::Fuzzy { typed: "azot".into(), found: "azote".into(), distance: 1 }), "Trouvé par une orthographe proche : « azot » → « azote ».");
    }

    #[test]
    fn guillemet_ouvert_prefixes_et_exclusions() {
        assert_eq!(diagnostic("\"energie").as_deref(), Some("Un guillemet n’est pas fermé."));
        // Ceux qu'écrit un clavier français comptent pareil.
        assert_eq!(diagnostic("« energie").as_deref(), Some("Un guillemet n’est pas fermé."));
        for rien in ["« energie libre »", "“energie libre”", "nom:rapport texte:azote", "\"energie libre\"", "a", "", "   ", "energie libre",
                     "pres:5 azote carbone", "pres: azote carbone", "energie -nucleaire"] {
            assert_eq!(diagnostic(rien), None, "{rien}");
        }
        for pres in ["pres:", "pres: azote", "near:"] { assert_eq!(diagnostic(pres).as_deref(), Some("« pres: » attend deux mots."), "{pres}"); }
        for seul in ["-energie", "-energie -chaleur"] {
            assert_eq!(diagnostic(seul).as_deref(), Some("Une recherche qui ne fait qu’exclure ne trouve rien."));
        }
        assert!(diagnostic("type:pdf azote").is_some_and(|d| d.starts_with("« type: » n’est pas un filtre")));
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
        assert_eq!(Comptes::decide(3, Some(1200), false).nom(), "3 sur 1\u{202f}200 pages · Toutes les voir");
        assert_eq!(Comptes::decide(1, None, false).nom(), "1 p. chargée");
        assert_eq!(noms_trouves(2, "plan"), "2 documents dont le nom contient « plan »");
    }
}
