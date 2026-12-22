//! Retrouver dans une page les mots que le moteur a touchés.
use fouine_core::text;
use std::ops::Range;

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

/// Les formes préparées une fois : chacune est une suite de mots repliés.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Formes(Vec<Vec<String>>);

impl Formes {
    pub fn new<S: AsRef<str>>(formes: impl IntoIterator<Item = S>) -> Self {
        let mut v: Vec<Vec<String>> = Vec::new();
        for f in formes {
            let m: Vec<String> = mots(f.as_ref()).into_iter().map(|m| m.1).collect();
            if !m.is_empty() && !v.contains(&m) { v.push(m); }
        }
        // La plus longue d'abord : « diffusion multiple » avant « diffusion ».
        v.sort_by_key(|m| std::cmp::Reverse(m.len()));
        Self(v)
    }

    /// Passages touchés, en octets, dans l'ordre et sans chevauchement.
    pub fn dans(&self, page: &str) -> Vec<Range<usize>> {
        if self.0.is_empty() { return vec![] }
        let m = mots(page);
        let (mut out, mut i) = (Vec::new(), 0);
        while i < m.len() {
            let n = self.0.iter().find(|f| f.len() <= m.len() - i && f.iter().zip(&m[i..]).all(|(a, b)| *a == b.1)).map_or(0, Vec::len);
            if n > 0 { out.push(m[i].0.start..m[i + n - 1].0.end); }
            i += n.max(1);
        }
        out
    }
}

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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mots_replies_et_suites() {
        let f = Formes::new(["diffusion", "diffusion multiple", "h2so4"]);
        let s = "La Diffusion\nmultiple, puis la diffusion ; H₂SO₄.";
        assert_eq!(f.dans(s).into_iter().map(|r| &s[r]).collect::<Vec<_>>(), ["Diffusion\nmultiple", "diffusion", "H₂SO₄"]);
        assert!(Formes::default().dans(s).is_empty());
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
