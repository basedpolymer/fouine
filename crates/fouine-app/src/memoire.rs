//! Ce que la recherche retient d'un lancement à l'autre : les dernières requêtes, les recherches
//! enregistrées, celle qu'on reprend, l'ordre de la liste. Un fichier à côté de l'index
//! (`fouine.recherche.json`) : un index d'essai a le sien.
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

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

/// La dernière page lue de chaque document, le plus récent en tête (`fouine.pages.json`). Par son
/// chemin : une réindexation renumérote les documents.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Pages(Vec<(String, u32)>);
/// Au-delà, les documents les moins récemment lus s'oublient.
pub const LUS: usize = 500;

impl Pages {
    fn fichier() -> PathBuf { a_cote("pages.json") }
    pub fn lues() -> Self { std::fs::read(Self::fichier()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default() }
    /// Ne pas pouvoir retenir n'empêche pas de lire.
    pub fn garde(&self) {
        let f = Self::fichier();
        if f.parent().is_some_and(|p| p.exists()) { let _ = ecrit(&f, &serde_json::to_vec(self).unwrap_or_default()); }
    }
    pub fn de(&self, cle: &str) -> Option<u32> { self.0.iter().find(|x| x.0 == cle).map(|x| x.1) }
    /// Vrai si quelque chose est à écrire. La première page ne se retient pas : c'est là qu'on ouvre.
    pub fn note(&mut self, cle: &str, page: u32) -> bool {
        if self.de(cle).unwrap_or(1) == page { return false }
        self.0.retain(|x| x.0 != cle);
        if page > 1 { self.0.insert(0, (cle.to_owned(), page)); }
        self.0.truncate(LUS);
        true
    }
}

/// Un fichier de l'application, à côté de l'index. Sous essai, un dossier qui n'existe pas : les essais
/// liraient la dernière recherche de la machine, et y écriraient les leurs.
pub fn a_cote(extension: &str) -> PathBuf {
    let base = if cfg!(test) { PathBuf::from("/nonexistent/fouine.db") } else { fouine_core::paths::database() };
    base.with_extension(extension)
}

/// À côté puis d'un coup : une écriture interrompue laisserait un fichier illisible, et tout serait oublié.
fn ecrit(f: &Path, octets: &[u8]) -> std::io::Result<()> {
    let partiel = f.with_extension(format!("{}.part", std::process::id()));
    std::fs::write(&partiel, octets).and_then(|()| std::fs::rename(&partiel, f)).inspect_err(|_| { let _ = std::fs::remove_file(&partiel); })
}

impl Memoire {
    fn fichier() -> PathBuf { a_cote("recherche.json") }
    pub fn lue() -> Self { std::fs::read(Self::fichier()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default() }
    pub fn garde(&self) -> std::io::Result<()> {
        let f = Self::fichier();
        // Avant le premier dossier, l'index n'a pas encore de dossier où vivre.
        if f.parent().is_some_and(|p| !p.exists()) { return Ok(()) }
        ecrit(&f, &serde_json::to_vec_pretty(self).unwrap_or_default())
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
    fn la_derniere_page_de_chaque_document_est_bornee() {
        let mut p = Pages::default();
        assert!(!p.note("a", 1), "la première page est déjà celle qu'on ouvre");
        assert!(p.note("a", 12) && !p.note("a", 12) && p.note("a", 13));
        assert_eq!(p.de("a"), Some(13));
        for i in 0..LUS { p.note(&format!("d{i}"), 2); }
        assert_eq!((p.0.len(), p.de("a"), p.de("d0")), (LUS, None, Some(2)));
        assert!(p.note("d0", 1));
        assert_eq!(p.de("d0"), None);
        assert_eq!(serde_json::from_slice::<Pages>(&serde_json::to_vec(&p).unwrap()).unwrap(), p);
    }

    /// Une écriture coupée en chemin laisse le fichier d'avant.
    #[test]
    fn un_fichier_se_remplace_d_un_coup() {
        let d = tempfile::tempdir().unwrap();
        let (f, lien) = (d.path().join("fouine.pages.json"), d.path().join("avant"));
        ecrit(&f, b"avant").unwrap();
        // Un second nom du même fichier : une écriture sur place le changerait aussi.
        std::fs::hard_link(&f, &lien).unwrap();
        ecrit(&f, b"apres").unwrap();
        assert_eq!((std::fs::read(&f).unwrap(), std::fs::read(&lien).unwrap()), (b"apres".to_vec(), b"avant".to_vec()));
        assert_eq!(std::fs::read_dir(d.path()).unwrap().count(), 2);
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
