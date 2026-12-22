//! Le garde-fou de la traduction, à l'image de `L10nTests` : chaque clé du code est traduite,
//! les comptes s'accordent, la typographie française est tenue.
use super::*;
use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};

const PO: &str = include_str!("../textes/fr.po");

/// Ce qui s'affiche tel quel dans toutes les langues.
const SANS_LANGUE: &[&str] = &["Fouine", "fouine-app --quick", crate::apropos::COPYRIGHT];

fn sources() -> Vec<(PathBuf, String)> {
    fn parcourt(d: &Path, out: &mut Vec<(PathBuf, String)>) {
        let mut v: Vec<_> = std::fs::read_dir(d).unwrap().flatten().map(|e| e.path()).collect();
        v.sort();
        for p in v {
            if p.is_dir() { parcourt(&p, out) } else if p.extension().is_some_and(|e| e == "rs") { out.push((p.clone(), std::fs::read_to_string(&p).unwrap())) }
        }
    }
    let mut out = vec![];
    parcourt(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut out);
    // Les essais du mécanisme parlent de clés qui n'en sont pas.
    out.retain(|(p, _)| !p.ends_with("textes_tests.rs"));
    out
}

/// Le littéral Rust qui commence à `s` (après d'éventuels blancs), et ce qui le suit.
fn litteral(s: &str) -> Option<(String, &str)> {
    let s = s.trim_start().strip_prefix('"')?;
    let mut out = String::new();
    let mut it = s.char_indices();
    while let Some((i, c)) = it.next() {
        match c {
            '"' => return Some((out, &s[i + 1..])),
            '\\' => match it.next()?.1 {
                'n' => out.push('\n'), 't' => out.push('\t'), '0' => out.push('\0'),
                'u' => {
                    let r = &s[it.next()?.0 + 1..];
                    let fin = r.find('}')?;
                    out.push(char::from_u32(u32::from_str_radix(&r[..fin], 16).ok()?)?);
                    for _ in 0..=fin { it.next(); }
                }
                // Fin de ligne échappée : les blancs du début de la suivante ne comptent pas.
                '\n' => { while it.clone().next().is_some_and(|(_, c)| c.is_whitespace()) { it.next(); } }
                c => out.push(c),
            },
            c => out.push(c),
        }
    }
    None
}

/// Les clés que le code demande : simples (`t!`, `cle!`) et comptées (`tn!`, singulier et pluriel).
fn cles_du_code() -> (BTreeSet<String>, Vec<(String, String, String)>) {
    let (mut simples, mut comptes) = (BTreeSet::new(), vec![]);
    for (p, src) in sources() {
        let nom = p.file_name().unwrap().to_string_lossy().into_owned();
        let code: String = src.lines().filter(|l| !l.trim_start().starts_with("//")).collect::<Vec<_>>().join("\n");
        for m in ["t!(", "cle!("] {
            for (i, _) in code.match_indices(m) {
                // `tn!(` contient `n!(`, pas `t!(` ; mais `dit!(` contiendrait `t!(`.
                if code[..i].ends_with(|c: char| c.is_alphanumeric() || c == '_') { continue }
                if let Some((k, _)) = litteral(&code[i + m.len()..]) { simples.insert(k); }
            }
        }
        for (i, _) in code.match_indices("tn!(") {
            if code[..i].ends_with(|c: char| c.is_alphanumeric() || c == '_') { continue }
            let reste = &code[i + 4..];
            let Some(j) = reste.find('"') else { continue };
            let (un, suite) = litteral(&reste[j..]).unwrap_or_else(|| panic!("{nom} : tn! illisible"));
            let (plusieurs, _) = litteral(suite.trim_start().strip_prefix(',').unwrap_or(suite)).unwrap_or_else(|| panic!("{nom} : tn! sans pluriel"));
            comptes.push((un, plusieurs, nom.clone()));
        }
    }
    (simples, comptes)
}

fn trous(s: &str) -> BTreeSet<&str> {
    s.match_indices('{').filter_map(|(i, _)| { let r = &s[i + 1..]; r.find('}').map(|j| &r[..j]) }).filter(|n| !n.is_empty() && n.chars().all(|c| c.is_alphanumeric() || c == '_')).collect()
}

#[test]
fn chaque_cle_du_code_est_traduite() {
    let fr = lit_po(PO);
    let mut manque = vec![];
    let (simples, comptes) = cles_du_code();
    for k in &simples {
        match fr.iter().find(|e| e.cle == *k) {
            Some(e) if !e.floue && e.formes.first().is_some_and(|f| !f.is_empty()) => assert!(e.pluriel.is_none(), "« {k} » est un compte : tn!"),
            _ => manque.push(k.clone()),
        }
    }
    for (un, plusieurs, f) in &comptes {
        match fr.iter().find(|e| e.cle == *un) {
            Some(e) if !e.floue && e.formes.len() == 2 && e.formes.iter().all(|f| !f.is_empty()) =>
                assert_eq!(e.pluriel.as_deref(), Some(plusieurs.as_str()), "{f} : le pluriel de « {un} » diffère du catalogue"),
            _ => manque.push(format!("{un} | {plusieurs}")),
        }
    }
    assert!(manque.is_empty(), "à traduire dans textes/fr.po :\n{}", manque.join("\n"));
    // Rien de mort : une clé que plus rien ne demande s'en va.
    let vivantes: HashSet<&str> = simples.iter().map(String::as_str).chain(comptes.iter().map(|c| c.0.as_str())).collect();
    let mortes: Vec<&str> = fr.iter().map(|e| e.cle.as_str()).filter(|k| !vivantes.contains(k)).collect();
    assert!(mortes.is_empty(), "clés que le code ne demande plus :\n{}", mortes.join("\n"));
}

#[test]
fn les_textes_visibles_passent_par_le_catalogue() {
    // Là où un texte arrive à l'écran : un littéral nu y serait affiché sans traduction.
    let puits = ["mot(\"", ".label(\"", ".placeholder(\"", "dire(\"", ".help_when_truncated(\"", "message(t, \""];
    let mut nus = vec![];
    for (p, src) in sources() {
        let nom = p.file_name().unwrap().to_string_lossy().into_owned();
        for (n, l) in src.lines().enumerate() {
            if l.trim_start().starts_with("//") { continue }
            for m in puits {
                for (i, _) in l.match_indices(m) {
                    let Some((s, _)) = litteral(&l[i + m.len() - 1..]) else { continue };
                    // Un symbole (« × », « ✓ »), un nom de fichier (« .fouineignore »), un nom propre ou une
                    // commande n'ont pas de langue.
                    if SANS_LANGUE.contains(&s.as_str()) { continue }
                    if s.chars().any(char::is_alphabetic) && !(s.starts_with('.') && !s.contains(' ')) { nus.push(format!("{nom}:{} « {s} »", n + 1)); }
                }
            }
        }
    }
    assert!(nus.is_empty(), "textes affichés sans t!() :\n{}", nus.join("\n"));
}

/// Les littéraux du code hors des modules d'essai et des commentaires, chacun avec sa ligne et ce
/// qui le précède : de quoi savoir s'il est une clé du catalogue.
fn litteraux(src: &str) -> Vec<(usize, String, String)> {
    let code = src.find("#[cfg(test)]\nmod").map_or(src, |i| &src[..i]);
    let (mut out, mut i, b) = (vec![], 0, code.as_bytes());
    while i < b.len() {
        if code[i..].starts_with("//") { i = code[i..].find('\n').map_or(b.len(), |j| i + j); continue }
        // Un caractère entre apostrophes : '"' n'ouvre pas de chaîne.
        if b[i] == b'\'' && let Some(j) = code[i + 1..].char_indices().take(12).find(|(_, c)| *c == '\'').map(|x| x.0)
            && (j == 1 || code[i + 1..].starts_with('\\') || code[i + 1..i + 1 + j].chars().count() == 1) { i += j + 2; continue }
        if b[i] == b'"' {
            let Some((s, reste)) = litteral(&code[i..]) else { break };
            let avant = code[..i].trim_end().to_owned();
            out.push((code[..i].matches('\n').count() + 1, s, avant));
            i = code.len() - reste.len();
            continue
        }
        i += code[i..].chars().next().map_or(1, char::len_utf8);
    }
    out
}

#[test]
fn aucun_texte_francais_hors_du_catalogue() {
    // Le code écrit l'anglais : une lettre accentuée, des guillemets français ou typographiques hors d'une
    // clé, c'est un texte qui s'afficherait sans traduction.
    let marques = |s: &str| s.chars().any(|c| "éèêëàâçôîïûùœÉÈÀÇ«»’“”".contains(c));
    let mut fautes = vec![];
    // Les fichiers d'essais (`*_tests.rs`) parlent la langue qu'ils veulent ; `touches.rs` récrit les touches des deux langues.
    for (p, src) in sources().into_iter().filter(|(p, _)| !p.ends_with("touches.rs") && !p.to_string_lossy().ends_with("_tests.rs")) {
        let nom = p.file_name().unwrap().to_string_lossy().into_owned();
        let mut pluriel = false;
        for (n, s, avant) in litteraux(&src) {
            // Le singulier d'un tn! suit son compte, son pluriel le suit.
            let singulier = avant.rsplit_once("tn!(").is_some_and(|(_, r)| !r.contains(['"', ';']));
            let cle = avant.ends_with("t!(") || avant.ends_with("cle!(") || singulier || (pluriel && avant.ends_with(','));
            pluriel = singulier;
            if !cle && marques(&s) && !SANS_LANGUE.contains(&s.as_str()) { fautes.push(format!("{nom}:{n} « {s} »")); }
        }
    }
    assert!(fautes.is_empty(), "textes hors du catalogue :\n{}", fautes.join("\n"));
}

/// Les filtres de la requête, qui portent leur deux-points collé.
const FILTRES: [&str; 11] = ["dossier", "folder", "ext", "pres", "near", "nom", "name", "texte", "body", "chemin", "path"];

#[test]
fn typographie_francaise() {
    let mut fautes = vec![];
    for e in lit_po(PO) {
        for f in &e.formes {
            let faute = |m: &str| format!("ligne {} « {f} » : {m}", e.ligne);
            if f.contains('\'') { fautes.push(faute("apostrophe droite, il faut ’")); }
            for x in ["(s)", "(e)", "(es)"] { if f.contains(x) { fautes.push(faute("accord entre parenthèses")); } }
            let v: Vec<char> = f.chars().collect();
            for (i, c) in v.iter().enumerate() {
                if !":;?!".contains(*c) || i == 0 { continue }
                let (avant, apres) = (v[i - 1], v.get(i + 1).copied());
                if apres == Some('/') { continue }
                // Un filtre de la requête s'écrit collé : « texte: et chemin: ».
                let mot: String = v[..i].iter().rev().take_while(|c| c.is_alphabetic()).collect::<Vec<_>>().into_iter().rev().collect();
                if *c == ':' && FILTRES.contains(&mot.as_str()) { continue }
                if avant == ' ' || avant == '\u{a0}' { fautes.push(faute("espace ordinaire avant une ponctuation double, il faut U+202F")); }
                else if avant != '\u{202f}' && apres.is_none_or(char::is_whitespace) { fautes.push(faute("ponctuation double collée, il faut U+202F")); }
            }
            for (i, c) in v.iter().enumerate() {
                if *c == '«' && v.get(i + 1).is_some_and(|c| *c != '\u{202f}' && *c != '\u{a0}') { fautes.push(faute("« sans espace insécable")); }
                if *c == '»' && i > 0 && v[i - 1] != '\u{202f}' && v[i - 1] != '\u{a0}' { fautes.push(faute("» sans espace insécable")); }
            }
        }
    }
    assert!(fautes.is_empty(), "{}", fautes.join("\n"));
}

#[test]
fn memes_trous_dans_les_deux_langues() {
    for e in lit_po(PO) {
        let cles = [Some(e.cle.as_str()), e.pluriel.as_deref()];
        for (i, f) in e.formes.iter().enumerate() {
            let k = cles.get(i).copied().flatten().unwrap_or(&e.cle);
            assert_eq!(trous(k), trous(f), "ligne {} : « {f} » n'a pas les valeurs de « {k} »", e.ligne);
        }
        assert!(e.pluriel.is_none() || e.formes.len() == 2, "ligne {} : un compte a deux formes", e.ligne);
    }
}

#[test]
fn aucun_mot_de_la_machinerie() {
    // Les mots de l'implémentation n'ont rien à faire sous les yeux du lecteur.
    let interdits = ["lexical", "rowid", "vector", "vecteur", "semantic", "sémantique", "write lock", "verrou", "ocr queue", "sqlite", "inotify", "socket", "prise"];
    for e in lit_po(PO) {
        for s in std::iter::once(&e.cle).chain(e.pluriel.iter()).chain(e.formes.iter()) {
            for w in interdits { assert!(!s.to_lowercase().contains(w), "« {w} » visible dans « {s} »"); }
        }
    }
}

#[test]
fn msgfmt_l_accepte() {
    // Le format reste celui de gettext : les outils des traducteurs le lisent.
    let Ok(o) = std::process::Command::new("msgfmt").args(["--check", "-o", "/dev/null"]).arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("textes/fr.po")).output() else { return };
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
}

#[test]
fn langue_du_systeme() {
    let env = |v: &'static [(&'static str, &'static str)]| move |k: &str| v.iter().find(|x| x.0 == k).map(|x| x.1.to_owned());
    assert_eq!(choisit(&env(&[("LANG", "fr_FR.UTF-8")])), Langue::Francais);
    assert_eq!(choisit(&env(&[("LANG", "en_US.UTF-8"), ("LC_NUMERIC", "fr_FR.UTF-8")])), Langue::Anglais);
    assert_eq!(choisit(&env(&[("LANG", "en_US.UTF-8"), ("LC_MESSAGES", "fr_CA.UTF-8")])), Langue::Francais);
    assert_eq!(choisit(&env(&[("LANG", "fr_FR.UTF-8"), ("LC_ALL", "en_GB.UTF-8")])), Langue::Anglais);
    // LANGUAGE passe d'abord, une langue inconnue laisse la place à la suivante…
    assert_eq!(choisit(&env(&[("LANG", "en_US.UTF-8"), ("LANGUAGE", "de:fr")])), Langue::Francais);
    assert_eq!(choisit(&env(&[("LANG", "de_DE.UTF-8")])), Langue::Anglais);
    // … sauf en locale C, où gettext l'ignore.
    assert_eq!(choisit(&env(&[("LANG", "C.UTF-8"), ("LANGUAGE", "fr")])), Langue::Anglais);
    assert_eq!(choisit(&env(&[])), Langue::Anglais);
}

#[cfg(target_os = "macos")]
#[test]
fn langue_d_un_mac() {
    let mac = |v: &'static [&'static str]| move || v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert_eq!(choisit_mac(None, mac(&["fr-FR", "en-US"])), Langue::Francais);
    assert_eq!(choisit_mac(None, mac(&["en-US", "fr-FR"])), Langue::Anglais);
    // Une langue que Fouine ne parle pas laisse la place à la suivante.
    assert_eq!(choisit_mac(None, mac(&["de-DE", "fr-CA"])), Langue::Francais);
    assert_eq!(choisit_mac(None, mac(&["ja-JP"])), Langue::Anglais);
    assert_eq!(choisit_mac(Some("fr".into()), mac(&["en-US"])), Langue::Francais);
    // La virgule et les milliers viennent du système.
    assert_eq!(de_separateurs('\u{202f}', ',').avant_pour_cent, "\u{202f}");
    assert_eq!(de_separateurs(',', '.').avant_pour_cent, "");
}

#[test]
fn les_comptes_s_accordent_selon_la_langue() {
    let po = lit_po(PO);
    let e = po.iter().find(|e| e.pluriel.is_some()).expect("au moins un compte au catalogue");
    let (un, plus): (&'static str, &'static str) = (Box::leak(e.cle.clone().into_boxed_str()), Box::leak(e.pluriel.clone().unwrap().into_boxed_str()));
    // Le français met 0 et 1 au singulier, l'anglais 1 seulement.
    assert_eq!(Langue::Francais.compte(0, un, plus), e.formes[0]);
    assert_eq!(Langue::Francais.compte(1, un, plus), e.formes[0]);
    assert_eq!(Langue::Francais.compte(2, un, plus), e.formes[1]);
    assert_eq!(Langue::Anglais.compte(0, un, plus), plus);
    assert_eq!(Langue::Anglais.compte(1, un, plus), un);
    // Absent du catalogue : l'anglais, accordé quand même.
    assert_eq!(Langue::Francais.compte(1, "{n} wombat", "{n} wombats"), "{n} wombat");
    assert_eq!(Langue::Francais.texte("Not in the catalogue"), "Not in the catalogue");
}

#[test]
fn valeurs_remplies_une_fois() {
    assert_eq!(remplit("Remove {name} from {place}?", &[("name", &"{place}"), ("place", &"Fouine")]), "Remove {place} from Fouine?");
    assert_eq!(remplit("{a} {inconnu} {", &[("a", &1)]), "1 {inconnu} {");
}

#[test]
fn nombres_groupes_des_quatre_chiffres() {
    let (fr, en) = (region("fr_FR.UTF-8"), region("en_US.UTF-8"));
    // Quatre et six chiffres se groupent de la même façon : « 1527 documents · 408 951 pages » se lisait comme une coquille.
    assert_eq!(groupe(1527, fr), "1\u{202f}527");
    assert_eq!(groupe(408_951, fr), "408\u{202f}951");
    assert_eq!(groupe(1527, en), "1,527");
    assert_eq!(groupe(1_234_567, en), "1,234,567");
    assert_eq!((groupe(999, fr), groupe(0, en), groupe(-1527, en)), ("999".into(), "0".into(), "-1,527".into()));
    assert_eq!(region("de_DE.UTF-8").milliers, '.');
    assert_eq!((fr.avant_pour_cent, en.avant_pour_cent), ("\u{202f}", ""));
}
