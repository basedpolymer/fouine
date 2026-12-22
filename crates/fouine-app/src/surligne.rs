//! Retrouver dans une page les mots que le moteur a touchés, et le terme tapé dont chacun vient.
use fouine_core::query::explain::{self, Evidence, Explanation, QueryWord, WordKind};
use fouine_core::{SearchQuery, text};
use std::ops::Range;
use std::sync::Arc;

fn mots(s: &str) -> Vec<(Range<usize>, String)> {
    let (mut out, mut debut) = (Vec::new(), None);
    for (i, c) in s.char_indices().chain([(s.len(), ' ')]) {
        match (c.is_alphanumeric() || ('₀'..='₉').contains(&c), debut) {
            (true, None) => debut = Some(i),
            (false, Some(d)) => { out.push((d..i, text::fold(&text::plain_letters(&s[d..i])))); debut = None; }
            _ => {}
        }
    }
    out
}

fn replies(s: &str) -> Vec<String> { mots(s).into_iter().map(|m| m.1).collect() }

/// Les termes tapés, dans leur ordre : chacun a sa couleur et son compte. Un clone ne coûte rien.
#[derive(Debug, Clone, Default)]
pub struct Termes(Arc<Vec<Terme>>);
#[derive(Debug)]
struct Terme { mot: QueryWord, nom: String,
    /// Ce qui se cherche pour lui : lui-même, ses déclinaisons, sa traduction. Chacune, une suite de mots repliés.
    formes: Vec<Vec<String>> }

impl Termes {
    /// `requete` : celle que rend la recherche, qui sait ce qui a aussi été cherché dans l'autre langue.
    pub fn new(tape: &str, requete: Option<&SearchQuery>) -> Self {
        let mut v: Vec<Terme> = vec![];
        for mot in explain::words_of(tape) {
            let mut formes: Vec<Vec<String>> = std::iter::once(&mot.text).chain(&mot.variants).map(|f| replies(f)).filter(|f| !f.is_empty()).collect();
            formes.dedup();
            let (Some(premiere), prefixe) = (formes.first(), mot.kind == WordKind::Prefix) else { continue };
            if v.iter().any(|t| t.formes[0] == *premiere && (t.mot.kind == WordKind::Prefix) == prefixe) { continue }
            v.push(Terme { nom: if prefixe { format!("{}*", mot.text) } else { mot.text.clone() }, mot, formes });
        }
        for u in requete.and_then(|q| q.also.as_deref()).into_iter().flat_map(|a| &a.units) {
            let formes: Vec<Vec<String>> = u.forms.iter().map(|f| replies(f)).filter(|f| !f.is_empty()).collect();
            // « transition vitreuse » se traduit d'un bloc : la traduction va au premier de ses mots.
            let vient = |t: &&mut Terme| match &u.translation { Some(x) => { let d = replies(&x.typed); contient(&d, &t.formes[0]) } None => formes.contains(&t.formes[0]) };
            if let Some(t) = v.iter_mut().find(vient) { for f in formes { if !t.formes.contains(&f) { t.formes.push(f); } } }
        }
        Self(Arc::new(v))
    }
    pub fn noms(&self) -> impl ExactSizeIterator<Item = &str> { self.0.iter().map(|t| t.nom.as_str()) }

    /// Le terme d'un fragment surligné, à son rang dans la requête ; le premier dans le doute.
    pub fn terme(&self, mot_trouve: &str) -> usize {
        if self.0.len() < 2 { return 0 }
        let m = replies(mot_trouve);
        if m.is_empty() { return 0 }
        let ou = |f: &dyn Fn(&Terme) -> bool| self.0.iter().position(f);
        ou(&|t| t.formes.contains(&m))
            .or_else(|| ou(&|t| t.mot.kind == WordKind::Prefix && commence(&m, &t.formes[0])))
            // Deux expressions qui se touchent sont marquées d'un bloc : la plus longue l'emporte.
            .or_else(|| self.0.iter().enumerate().filter_map(|(i, t)| t.formes.iter().filter(|f| contient(&m, f)).map(Vec::len).max().map(|n| (n, i))).max_by_key(|(n, i)| (*n, std::cmp::Reverse(*i))).map(|x| x.1))
            .or_else(|| ou(&|t| t.formes.iter().any(|f| contient(f, &m))))
            .or_else(|| self.proche(&m.join(" "))).unwrap_or(0)
    }
    /// Une faute tolérée : le terme dont le fragment est le plus proche.
    fn proche(&self, m: &str) -> Option<usize> {
        let mots: Vec<QueryWord> = self.0.iter().map(|t| t.mot.clone()).collect();
        let Some(Explanation::Fuzzy { typed, .. }) = explain::explain(&mots, m, 2, Evidence::WholePage) else { return None };
        mots.iter().position(|w| w.text == typed)
    }
}
fn contient(grand: &[String], petit: &[String]) -> bool { !petit.is_empty() && grand.windows(petit.len()).any(|w| w == petit) }
/// Le dernier mot d'un préfixe seul est incomplet.
fn commence(m: &[String], prefixe: &[String]) -> bool {
    let Some((dernier, debut)) = prefixe.split_last() else { return false };
    m.len() > debut.len() && m[..debut.len()] == *debut && m[debut.len()].starts_with(dernier.as_str())
}

/// Les formes préparées une fois : chacune est une suite de mots repliés, et le terme dont elle vient.
#[derive(Debug, Clone, Default)]
pub struct Formes { formes: Vec<(Vec<String>, usize)>, pub termes: Termes }

impl Formes {
    pub fn new<S: AsRef<str>>(formes: impl IntoIterator<Item = S>, termes: Termes) -> Self {
        let mut v: Vec<(Vec<String>, usize)> = Vec::new();
        for f in formes {
            let m = replies(f.as_ref());
            if !m.is_empty() && !v.iter().any(|x| x.0 == m) { v.push((m, termes.terme(f.as_ref()))); }
        }
        // La plus longue d'abord : « diffusion multiple » avant « diffusion ».
        v.sort_by_key(|m| std::cmp::Reverse(m.0.len()));
        Self { formes: v, termes }
    }

    /// Passages touchés, en octets, dans l'ordre et sans chevauchement.
    pub fn dans(&self, page: &str) -> Vec<Range<usize>> { self.marques(page).into_iter().map(|m| m.0).collect() }
    /// Les mêmes, chacun avec son terme.
    pub fn marques(&self, page: &str) -> Vec<Marque> {
        if self.formes.is_empty() { return vec![] }
        let m = mots(page);
        let (mut out, mut i) = (Vec::new(), 0);
        while i < m.len() {
            let f = self.formes.iter().find(|(f, _)| f.len() <= m.len() - i && f.iter().zip(&m[i..]).all(|(a, b)| *a == b.1));
            if let Some((f, terme)) = f { out.push((m[i].0.start..m[i + f.len() - 1].0.end, *terme)); }
            i += f.map_or(1, |x| x.0.len());
        }
        out
    }
}
/// Un passage surligné, en octets, et le rang de son terme.
pub type Marque = (Range<usize>, usize);

/// Un extrait du moteur, ses marques sorties du texte. Il commence près du premier mot trouvé.
pub fn extrait(brut: &str, ouvre: char, ferme: char) -> (String, Vec<Range<usize>>) {
    let (mut s, mut marques, mut debut) = (String::new(), Vec::new(), 0);
    let (mut blanc, mut reste) = (false, brut.chars());
    while let Some(c) = reste.next() {
        // La valeur que le format d'une cellule cache ne se montre que si c'est elle qu'on a trouvée.
        if c == fouine_extract::HIDDEN {
            let suite = reste.as_str();
            let fin = suite.find(')').map_or(suite.len(), |i| i + 1);
            if !suite[..fin].contains(ouvre) { reste = suite[fin..].chars(); continue }
        }
        if c == ouvre { debut = s.len(); }
        else if c == ferme { if s.len() > debut { marques.push(debut..s.len()); } }
        else if c.is_whitespace() { if !blanc { s.push(' '); } }
        else { s.push(c); }
        if c != ouvre && c != ferme { blanc = c.is_whitespace(); }
    }
    let premier = marques.first().map_or(0, |m| m.start);
    if premier <= 45 { return (s, marques) }
    let vise = (premier - 30..=premier).find(|i| s.is_char_boundary(*i)).unwrap_or(premier);
    let coupe = s[vise..premier].find(' ').map_or(premier, |i| vise + i + 1);
    let tete = "… ";
    (format!("{tete}{}", &s[coupe..]), marques.into_iter().map(|m| m.start - coupe + tete.len()..m.end - coupe + tete.len()).collect())
}

/// Sur une seule ligne, le premier mot trouvé doit se voir : l'extrait commence juste avant lui.
pub fn serre(extrait: &str, marques: &[Marque]) -> (String, Vec<Marque>) {
    let premier = marques.first().map_or(0, |m| m.0.start);
    if premier <= 14 { return (extrait.to_owned(), marques.to_vec()) }
    let vise = (premier - 12..=premier).find(|i| extrait.is_char_boundary(*i)).unwrap_or(premier);
    let coupe = extrait[vise..premier].find(' ').map_or(premier, |i| vise + i + 1);
    let tete = "…";
    (format!("{tete}{}", &extrait[coupe..]), marques.iter().map(|(m, terme)| (m.start - coupe + tete.len()..m.end - coupe + tete.len(), *terme)).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mots_replies_et_suites() {
        let f = Formes::new(["diffusion", "diffusion multiple", "h2so4"], Termes::default());
        let s = "La Diffusion\nmultiple, puis la diffusion ; H₂SO₄.";
        assert_eq!(f.dans(s).into_iter().map(|r| &s[r]).collect::<Vec<_>>(), ["Diffusion\nmultiple", "diffusion", "H₂SO₄"]);
        assert!(Formes::default().dans(s).is_empty());
    }

    fn termes(tape: &str) -> Termes { Termes::new(tape, Some(&fouine_core::query(tape).unwrap())) }

    /// Le Swift : HighlightTerm. Tout ce qui est trouvé pour un terme tapé a sa couleur.
    #[test]
    fn chaque_fragment_revient_au_terme_tape() {
        let t = termes("module élastique \"énergie libre\" spectro* -verre");
        assert_eq!(t.noms().collect::<Vec<_>>(), ["module", "élastique", "énergie libre", "spectro*"]);
        for (mot, n) in [("Module", 0), ("modules", 0), ("ELASTIQUES", 1), ("énergie\nlibre", 2), ("énergie", 2), ("Spectroscopie", 3), ("elastiqeu", 1), ("module élastique", 0),
                         // Dans le doute, le premier : un mot exclu, un mot sans rapport, rien.
                         ("verre", 0), ("table", 0), ("", 0)] { assert_eq!(t.terme(mot), n, "{mot}"); }
        // Les mots de liaison n'ont pas de couleur, un mot répété n'en a qu'une.
        assert_eq!(termes("le module de la rigidité du module").noms().collect::<Vec<_>>(), ["module", "rigidité"]);
        // « ion » n'est pas dans « diffusion » : des mots entiers.
        assert_eq!(termes("ion diffusion").terme("diffusion"), 1);
        assert_eq!(termes("polymere polymeres").terme("polymères"), 1);
    }

    #[test]
    fn la_traduction_a_la_couleur_de_ce_qu_elle_traduit() {
        let mut q = fouine_core::query("fluage transition vitreuse").unwrap();
        q.also = fouine_core::query::bilingual::translate(&q.terms, true).map(Box::new);
        assert!(q.also.is_some());
        let t = Termes::new("fluage transition vitreuse", Some(&q));
        assert_eq!((t.terme("creep"), t.terme("Glass transition"), t.terme("vitreuse")), (0, 1, 2));
    }

    #[test]
    fn les_marques_disent_leur_terme() {
        let f = Formes::new(["élastique", "module", "modules"], termes("module élastique"));
        let s = "Le module élastique, les modules.";
        assert_eq!(f.marques(s).into_iter().map(|(r, n)| (&s[r], n)).collect::<Vec<_>>(), [("module", 0), ("élastique", 1), ("modules", 0)]);
    }

    #[test]
    fn sur_une_ligne_le_mot_se_voit() {
        let brut = "la contrainte appliquée produit un «fluage» lent, puis le «fluage» s'arrête";
        let (e, m) = extrait(brut, '«', '»');
        let m: Vec<Marque> = m.into_iter().enumerate().map(|(i, r)| (r, i)).collect();
        let (s, m) = serre(&e, &m);
        assert_eq!((m[0].1, m[1].1), (0, 1), "chacun garde son terme");
        assert_eq!((s.as_str(), &s[m[0].0.clone()], &s[m[1].0.clone()]), ("…produit un fluage lent, puis le fluage s'arrête", "fluage", "fluage"));
        assert_eq!(serre("fluage lent", &[(0..6, 0)]), ("fluage lent".into(), vec![(0..6, 0)]));
        // Une coupe entre deux octets d'une même lettre ne casse rien.
        assert!(serre("éééééééééééé mot", &[(25..28, 0)]).0.ends_with("mot"));
    }
    #[test]
    fn extrait_pres_du_mot() {
        let (s, m) = extrait("un «mot» ici", '«', '»');
        assert_eq!((s.as_str(), &s[m[0].clone()]), ("un mot ici", "mot"));
        let (s, m) = extrait("Dès que le libre parcours moyen devient plus court que l’épaisseur,\n la «diffusion» et la «diffusion» domine", '«', '»');
        assert!(s.starts_with("… ") && m[0].start < 40);
        assert!(m.iter().all(|r| &s[r.clone()] == "diffusion"));
        // Une cellule de tableur : la valeur cachée ne se dit que trouvée, coupée ou non.
        assert_eq!(extrait("«taux»\t26%\u{205F}(0,2614)\t5,5\u{205F}(5,5", '«', '»').0, "taux 26% 5,5");
        assert_eq!(extrait("taux\t26%\u{205F}(«0,2614»)", '«', '»').0, "taux 26% (0,2614)");
    }
}
