//! Ce que la recherche retient d'un lancement à l'autre : les dernières requêtes, les recherches
//! enregistrées, celle qu'on reprend, l'ordre de la liste. Un fichier à côté de l'index
//! (`fouine.recherche.json`) : un index d'essai a le sien.
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Au-delà, les plus anciennes s'effacent.
pub const HISTORIQUE: usize = 40;
pub const ENREGISTREES: usize = 50;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Enregistree { pub nom: String, pub requete: String }

/// La dernière recherche validée, ses filtres et la page qui était sous les yeux. La portée n'en
/// est pas : une liste de documents d'une autre session, que l'index a pu vider, rendrait une
/// recherche vide sans que rien ne le dise.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Session { pub texte: String, #[serde(default)] pub filtres: Vec<(String, String)>, pub doc: Option<i64>, pub page: Option<u32> }

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Memoire {
    pub historique: Vec<String>,
    pub enregistrees: Vec<Enregistree>,
    pub session: Option<Session>,
    /// `Tri::cle()` ; absent : la pertinence.
    pub tri: Option<String>,
    /// `off`, `auto`, `on`.
    pub fautes: Option<String>,
}

/// Un fichier de l'application, à côté de l'index. Sous essai, un dossier qui n'existe pas : les essais
/// liraient la dernière recherche de la machine, et y écriraient les leurs.
pub fn a_cote(extension: &str) -> PathBuf {
    let base = if cfg!(test) { PathBuf::from("/nonexistent/fouine.db") } else { fouine_core::paths::database() };
    base.with_extension(extension)
}

impl Memoire {
    fn fichier() -> PathBuf { a_cote("recherche.json") }
    pub fn lue() -> Self { std::fs::read(Self::fichier()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default() }
    pub fn garde(&self) -> std::io::Result<()> {
        let f = Self::fichier();
        // Avant le premier dossier, l'index n'a pas encore de dossier où vivre.
        if f.parent().is_some_and(|p| !p.exists()) { return Ok(()) }
        std::fs::write(f, serde_json::to_vec_pretty(self).unwrap_or_default())
    }

    /// La plus récente en tête, sans doublon.
    pub fn retient(&mut self, requete: &str) {
        let r = requete.trim();
        if r.is_empty() { return }
        self.historique.retain(|x| x != r);
        self.historique.insert(0, r.to_owned());
        self.historique.truncate(HISTORIQUE);
    }

    /// La même requête garde sa place et prend le nouveau nom ; sinon elle s'ajoute au bout.
    pub fn enregistre(&mut self, nom: &str, requete: &str) {
        let requete = requete.trim();
        if requete.is_empty() { return }
        let nom = if nom.trim().is_empty() { requete } else { nom.trim() };
        let e = Enregistree { nom: nom.to_owned(), requete: requete.to_owned() };
        match self.enregistrees.iter_mut().find(|x| x.requete == requete) {
            Some(x) => *x = e,
            None => {
                self.enregistrees.push(e);
                let trop = self.enregistrees.len().saturating_sub(ENREGISTREES);
                self.enregistrees.drain(..trop);
            }
        }
    }
    pub fn renomme(&mut self, requete: &str, nom: &str) {
        if nom.trim().is_empty() { return }
        if let Some(x) = self.enregistrees.iter_mut().find(|x| x.requete == requete) { x.nom = nom.trim().to_owned(); }
    }
    pub fn oublie(&mut self, requete: &str) { self.enregistrees.retain(|x| x.requete != requete); }
    /// `vers` compte les places AVANT le retrait, comme un glisser-déposer.
    pub fn deplace(&mut self, de: usize, vers: usize) {
        if de >= self.enregistrees.len() || vers > self.enregistrees.len() || de == vers { return }
        let x = self.enregistrees.remove(de);
        self.enregistrees.insert(if vers > de { vers - 1 } else { vers }, x);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn noms(m: &Memoire) -> Vec<&str> { m.enregistrees.iter().map(|e| e.nom.as_str()).collect() }

    #[test]
    fn enregistrer_renommer_deplacer() {
        let mut m = Memoire::default();
        m.enregistre("Factures", "dossier:Factures 2025");
        m.enregistre("", "these");
        assert_eq!(noms(&m), ["Factures", "these"]);
        // La même requête change de nom sans bouger ni se doubler.
        m.enregistre("Factures, mieux dit", "dossier:Factures 2025");
        assert_eq!(noms(&m), ["Factures, mieux dit", "these"]);
        m.renomme("these", "Thèse");
        m.renomme("these", "  ");
        assert_eq!(noms(&m), ["Factures, mieux dit", "Thèse"]);
        m.enregistre("C", "c");
        m.deplace(2, 0);
        assert_eq!(noms(&m), ["C", "Factures, mieux dit", "Thèse"]);
        m.deplace(0, 3);
        assert_eq!(noms(&m), ["Factures, mieux dit", "Thèse", "C"]);
        m.deplace(9, 0);
        m.oublie("these");
        assert_eq!(noms(&m), ["Factures, mieux dit", "C"]);
    }

    #[test]
    fn plafonds_et_historique() {
        let mut m = Memoire::default();
        for i in 1..=ENREGISTREES + 3 { m.enregistre("", &format!("q{i}")); }
        assert_eq!(m.enregistrees.len(), ENREGISTREES);
        assert_eq!(m.enregistrees[0].requete, "q4");
        for i in 0..HISTORIQUE + 5 { m.retient(&format!("r{i}")); }
        m.retient("r44");
        m.retient("  ");
        assert_eq!(m.historique.len(), HISTORIQUE);
        assert_eq!(m.historique[0], "r44");
        assert_eq!(m.historique.iter().filter(|r| *r == "r44").count(), 1);
    }

    #[test]
    fn aller_retour_json() {
        let mut m = Memoire { tri: Some("nom".into()), ..Default::default() };
        m.enregistre("A", "alpha");
        m.session = Some(Session { texte: "alpha".into(), filtres: vec![("Type".into(), "pdf".into())], doc: Some(3), page: Some(12) });
        let lu: Memoire = serde_json::from_slice(&serde_json::to_vec(&m).unwrap()).unwrap();
        assert_eq!(lu, m);
        // Un fichier d'une version plus ancienne, sans certaines clés, se lit quand même.
        let vieux: Memoire = serde_json::from_str(r#"{"historique":["a"]}"#).unwrap();
        assert_eq!(vieux.historique, ["a"]);
    }
}
