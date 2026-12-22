//! Les repères d'une page transcrite (le Swift : TranscriptMarkers). Une page de son ou de vidéo
//! est une fenêtre de dix minutes de parole, en paragraphes qui s'ouvrent chacun sur leur moment,
//! « [00:41] la réticulation… ». Les moments comptent depuis le début de l'enregistrement : un clic
//! sur l'un ouvre le lecteur à cet instant.

use std::ops::Range;

/// Une page de média vaut une fenêtre de dix minutes (la fenêtre de l'extracteur).
pub const FENETRE: u32 = 600;
/// « [999:59:59] » fait neuf caractères : au-delà, ce n'est pas un repère.
const CORPS: usize = 12;

/// Les repères d'un texte : leur moment, et la place du repère lui-même, crochets compris.
pub fn reperes(texte: &str) -> Vec<(u32, std::ops::Range<usize>)> {
    let mut v = vec![];
    let mut i = 0;
    while let Some(o) = texte[i..].find('[').map(|o| i + o) {
        let corps = &texte[o + 1..];
        let fin = corps.char_indices().take(CORPS).find(|c| c.1 == ']').map(|c| c.0);
        match fin.and_then(|f| secondes(&corps[..f]).map(|s| (s, f))) {
            Some((s, f)) => { v.push((s, o..o + f + 2)); i = o + f + 2; }
            None => i = o + 1,
        }
    }
    v
}

/// `MM:SS` ou `H:MM:SS` : les secondes, et les minutes d'une forme à trois nombres, sur deux
/// chiffres et sous soixante ; sans quoi « [3:1] » ou « [12:99] » passeraient pour des moments.
fn secondes(corps: &str) -> Option<u32> {
    let p: Vec<&str> = corps.split(':').collect();
    if !(2..=3).contains(&p.len()) || p.iter().any(|x| x.is_empty() || !x.bytes().all(|b| b.is_ascii_digit())) { return None }
    let (s, m) = (p[p.len() - 1], p[p.len() - 2]);
    let (sv, mv): (u32, u32) = (s.parse().ok()?, m.parse().ok()?);
    if s.len() != 2 || sv >= 60 || mv >= 60 { return None }
    if p.len() == 2 { return (m.len() <= 2).then_some(mv * 60 + sv) }
    (p[0].len() <= 3 && m.len() == 2).then(|| p[0].parse::<u32>().ok().map(|h| h * 3600 + mv * 60 + sv)).flatten()
}

/// Les paragraphes d'une page, chacun avec son moment ; ce qui précède le premier repère (les
/// balises d'un enregistrement) n'en a pas.
pub fn blocs(texte: &str) -> Vec<(Option<u32>, String)> {
    let r = reperes(texte);
    let Some(premier) = r.first() else {
        let t = texte.trim();
        return if t.is_empty() { vec![] } else { vec![(None, t.into())] }
    };
    let mut v = vec![];
    let tete = texte[..premier.1.start].trim();
    if !tete.is_empty() { v.push((None, tete.into())); }
    for (k, (s, place)) in r.iter().enumerate() {
        let fin = r.get(k + 1).map_or(texte.len(), |x| x.1.start);
        v.push((Some(*s), texte[place.end..fin].trim().into()));
    }
    v
}

/// Le paragraphe où tombe la seconde `t` : le dernier commencé, tant que la page (`fin`) n'est pas finie.
pub fn en_cours(blocs: &[(Option<u32>, String)], t: f64, fin: u32) -> Option<usize> {
    if t >= f64::from(fin) { return None }
    blocs.iter().rposition(|b| b.0.is_some_and(|s| f64::from(s) <= t))
}

/// Où commence une page, quand la première fenêtre transcrite est `premiere` (la page des balises,
/// s'il y en a une, la précède).
pub fn debut(page: u32, premiere: u32) -> u32 { page.saturating_sub(premiere) * FENETRE }

/// Où poser la tête de lecture : au repère qui ouvre le paragraphe du premier mot trouvé ; sans
/// mot, au premier repère ; sans repère, au début de la page.
pub fn tete(texte: &str, premier_mot: Option<usize>, debut: u32) -> u32 {
    let r = reperes(texte);
    let Some(premier) = r.first() else { return debut };
    premier_mot.and_then(|m| r.iter().rfind(|x| x.1.start <= m)).map_or(premier.0, |x| x.0)
}

/// L'extrait d'une page transcrite sans ses repères : la ligne de résultat dit déjà le moment.
/// Les marques des mots trouvés suivent le texte qui se resserre.
pub fn sans_reperes(texte: &str, marques: &[Range<usize>]) -> (String, Vec<Range<usize>>) {
    let mut otes: Vec<Range<usize>> = reperes(texte).into_iter().map(|(_, r)| r).collect();
    // Le blanc qui suit un repère part avec lui.
    for r in &mut otes { if texte[r.end..].starts_with(' ') { r.end += 1; } }
    let avant = |i: usize| otes.iter().map(|r| if r.end <= i { r.len() } else { i.saturating_sub(r.start) }).sum::<usize>();
    let mut sortie = String::with_capacity(texte.len());
    let mut i = 0;
    for r in &otes { sortie.push_str(&texte[i..r.start]); i = r.end; }
    sortie.push_str(&texte[i..]);
    let marques = marques.iter().map(|m| m.start - avant(m.start)..m.end - avant(m.end)).filter(|m| !m.is_empty()).collect();
    (sortie, marques)
}

/// Ce moment tombe-t-il dans cette page ? Un moment venu d'ailleurs (un lien) n'y vaut que s'il
/// est entre son premier repère et la fin de sa fenêtre.
pub fn couvre(texte: &str, secondes: u32) -> bool {
    reperes(texte).first().is_some_and(|(debut, _)| secondes >= *debut && secondes < debut + FENETRE)
}

/// Un son ou une vidéo : ce qui précède sa parole n'a pas de moment.
pub fn enregistrement(ext: &str) -> bool { fouine_extract::MEDIA_EXTENSIONS.iter().any(|e| ext.eq_ignore_ascii_case(e)) }

/// Le moment écrit comme dans la transcription : « 00:41 », « 1:02:40 ».
pub fn moment(s: u32) -> String {
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s % 3600 / 60, s % 60) } else { format!("{:02}:{:02}", s / 60, s % 60) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn les_deux_formes_et_leur_place() {
        let t = "[00:41] la suite [1:02:05] et [12:40]";
        let r = reperes(t);
        assert_eq!(r.iter().map(|x| x.0).collect::<Vec<_>>(), [41, 3725, 760]);
        assert_eq!(&t[r[1].1.clone()], "[1:02:05]");
        for pas_un in ["[3:1]", "[12:99]", "[ab:cd]", "[123:00]", "[1:2:03]", "[00:00:00:00]", "[note]", "[]"] {
            assert!(reperes(pas_un).is_empty(), "{pas_un}");
        }
        assert_eq!(reperes("au milieu [05:00] d'une phrase")[0].0, 300);
    }

    #[test]
    fn des_paragraphes_avec_leur_moment() {
        let b = blocs("Title: Cours\n\n[00:00] bonjour à tous\n\n[00:41] la réticulation");
        assert_eq!(b, [(None, "Title: Cours".into()), (Some(0), "bonjour à tous".into()), (Some(41), "la réticulation".into())]);
        assert_eq!(blocs("Title: Cours de chimie\nDuration: 01:12:00"), [(None, "Title: Cours de chimie\nDuration: 01:12:00".into())]);
        assert!(blocs("  ").is_empty());
    }

    #[test]
    fn le_paragraphe_en_cours_suit_la_seconde() {
        let b = blocs("Title: Cours\n\n[10:00] bonjour\n\n[10:41] la suite");
        assert_eq!([599., 600., 640.9, 641., 1199.9, 1200.].map(|t| en_cours(&b, t, 1200)), [None, Some(1), Some(1), Some(2), Some(2), None]);
        assert_eq!(en_cours(&blocs("sans repère"), 3., 600), None);
    }

    #[test]
    fn le_debut_des_pages_et_la_tete_de_lecture() {
        assert_eq!((debut(1, 1), debut(3, 1), debut(3, 2), debut(1, 2)), (0, 1200, 600, 0));
        let t = "[00:00] bonjour à tous\n\n[00:41] la réticulation se mesure\n\n[01:22] et la réticulation encore";
        assert_eq!(tete(t, t.find("réticulation"), 0), 41);
        assert_eq!(tete("[05:00] bonjour", None, 0), 300);
        assert_eq!(tete("Title: Cours", None, 42), 42);
        assert_eq!((moment(0), moment(760), moment(3760)), ("00:00".into(), "12:40".into(), "1:02:40".into()));
    }

    #[test]
    fn un_moment_ne_vaut_que_dans_sa_page() {
        let page = "[10:00] bonjour\n\n[10:41] la suite";
        assert!(couvre(page, 600) && couvre(page, 1_100));
        assert!(!couvre(page, 1_200) && !couvre(page, 0));
        assert!(!couvre("sans repère", 0));
    }

    #[test]
    fn l_extrait_perd_ses_reperes_et_garde_ses_marques() {
        let t = "[00:00] Le polymère cristallise";
        let (e, m) = sans_reperes(t, &[8..10, 11..20]);
        assert_eq!(e, "Le polymère cristallise");
        assert_eq!(m.iter().map(|r| &e[r.clone()]).collect::<Vec<_>>(), ["Le", "polymère"]);
        let t = "…lentement. [12:40] la réticulation…";
        let r = t.find("réticulation").unwrap();
        let mot = r..r + "réticulation".len();
        let (e, m) = sans_reperes(t, std::slice::from_ref(&mot));
        assert_eq!(e, "…lentement. la réticulation…");
        assert_eq!(&e[m[0].clone()], "réticulation");
        let debut = 0..4;
        assert_eq!(sans_reperes("sans repère", std::slice::from_ref(&debut)), ("sans repère".into(), vec![debut]));
    }
}
