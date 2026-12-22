//! Les noms, tels que le reste de Fouine les demande.
use crate::index::Index;
use crate::search::{Found, Query};
use crate::walk::{Plan, Report, is_key};
use fouine_core::{FouineError, Result, Store, parse, query::dates};
use fouine_crawl::exclusions;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct NameHit {
    /// Un nom qui n'est pas en UTF-8 n'est pas rendu : aucun programme ne saurait l'ouvrir depuis du JSON.
    pub path: PathBuf,
    pub is_dir: bool,
    pub size: u64,
    /// Secondes epoch.
    pub modified: i64,
    /// Trouvé à une faute de frappe près.
    pub approximate: bool,
}

/// Le fichier des noms, à côté de l'index : `fouine.db` → `fouine.names`.
pub fn path_for(database: &Path) -> PathBuf { database.with_extension("names") }

fn now() -> u64 { SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()) }

/// Au-delà, autant reparcourir : le petit index se refait en entier à chaque ajout.
const MAX_RECENT: usize = 20_000;
/// Candidats regardés au plus, quand beaucoup ont disparu du disque.
const MAX_CANDIDATES: usize = 5_000;

pub struct Names { index: Index, recent: Option<Index>, fresh: BTreeSet<PathBuf>, plan: Plan }

impl Names {
    /// Ce qui a été enregistré. `None` : il faut parcourir.
    pub fn open(path: &Path) -> Option<Self> { Some(Self { index: Index::open(path)?, recent: None, fresh: BTreeSet::new(), plan: Plan::now() }) }

    /// Parcourt la machine. `threads` : 1 en tâche de fond.
    pub fn walk(threads: usize, stop: &(dyn Fn() -> bool + Sync)) -> Result<(Self, Report)> { Self::walk_plan(Plan::now(), threads, stop) }

    pub fn walk_plan(plan: Plan, threads: usize, stop: &(dyn Fn() -> bool + Sync)) -> Result<(Self, Report)> {
        let (index, report) = plan.walk(threads, stop).ok_or(FouineError::Cancelled)?;
        Ok((Self { index, recent: None, fresh: BTreeSet::new(), plan }, report))
    }

    pub fn save(&self, path: &Path) -> Result<()> { self.index.save(path) }
    pub fn len(&self) -> usize { self.index.len() }
    pub fn is_empty(&self) -> bool { self.index.is_empty() }
    pub fn bytes(&self) -> usize { self.index.bytes() }
    /// Secondes depuis le parcours.
    pub fn age(&self) -> u64 { now().saturating_sub(self.index.built_at) }
    /// Quand le parcours a commencé, secondes epoch.
    pub fn built_at(&self) -> u64 { self.index.built_at }
    /// Entrées apparues depuis le parcours.
    pub fn recent(&self) -> usize { self.recent.as_ref().map_or(0, Index::len) }
    /// Là où vivent les fichiers de l'utilisateur : son dossier, et les disques branchés.
    pub fn places_to_watch() -> Vec<PathBuf> { Plan::now().user_places() }
    /// Les disques ne sont plus ceux du parcours.
    pub fn is_outdated(&self) -> bool { self.plan != Plan::now() }

    /// Des chemins apparus ou renommés depuis le parcours ; un dossier vaut pour tout ce qu'il contient.
    /// Ce qui a disparu n'a pas à être dit : une réponse est vérifiée sur le disque avant d'être
    /// rendue. Rend vrai quand il vaut mieux reparcourir.
    pub fn note(&mut self, paths: impl IntoIterator<Item = PathBuf>) -> bool {
        let before = self.fresh.len();
        self.fresh.extend(paths.into_iter().filter(|p| !self.plan.is_closed(p)));
        if self.fresh.len() > before {
            // Les fichiers de passage (téléchargements, sauvegardes d'éditeur) ne s'accumulent pas.
            self.fresh.retain(|p| p.symlink_metadata().is_ok());
            self.recent = Some(self.plan.patch(&self.fresh));
        }
        self.recent() > MAX_RECENT
    }

    /// Les noms qui répondent, le meilleur d'abord. Chacun existe au moment de la réponse.
    pub fn search(&self, text: &str, limit: usize) -> Vec<NameHit> { self.search_where(text, limit, |_| true) }

    fn search_where(&self, text: &str, limit: usize, keep: impl Fn(&Path) -> bool) -> Vec<NameHit> {
        let Some(q) = Query::new(text, now()) else { return vec![] };
        let mut wide = limit * 3 + 20;
        loop {
            let mut found: Vec<_> = q.run(&self.index, wide).into_iter().map(|f| (&self.index, f)).collect();
            let full = found.len() == wide;
            if let Some(r) = &self.recent { found.extend(q.run(r, wide).into_iter().map(|f| (r, f))); }
            found.sort_by(|a, b| a.1.approximate.cmp(&b.1.approximate).then(b.1.score.total_cmp(&a.1.score)));
            let out = self.existing(found, limit, &keep);
            // Un dossier effacé a pu occuper toutes les premières places.
            if out.len() == limit || !full || wide >= MAX_CANDIDATES { return out }
            wide = (wide * 8).min(MAX_CANDIDATES);
        }
    }

    fn existing(&self, found: Vec<(&Index, Found)>, limit: usize, keep: &impl Fn(&Path) -> bool) -> Vec<NameHit> {
        let mut out: Vec<NameHit> = vec![];
        for (index, f) in found {
            if out.len() == limit { break }
            let path = index.view().path(f.entry as usize);
            if path.to_str().is_none() || out.iter().any(|h| h.path == path) { continue }
            let Ok(m) = path.symlink_metadata() else { continue };
            // Un fichier renommé en secret depuis le parcours, ou un index d'avant une règle.
            let lower = path.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
            if exclusions::is_secret_path(&path, m.is_dir()) || is_key(&path, &lower, m.is_dir()) || !keep(&path) { continue }
            out.push(NameHit { is_dir: m.is_dir(), size: m.len(), modified: m.mtime(), approximate: f.approximate, path });
        }
        out
    }

    /// « Trouvés par leur nom ailleurs » : ce qu'une recherche dans les pages ne peut pas rendre,
    /// parce que Fouine n'en lit pas le contenu. `query` est la requête telle que tapée ; ses filtres
    /// ne portent que sur l'index des pages, une requête qui n'a qu'eux ne cherche aucun nom.
    pub fn elsewhere(&self, store: &Store, query: &str, limit: usize) -> Vec<NameHit> {
        let Ok(q) = parse(query).map(|p| p.into_query()) else { return vec![] };
        if q.terms.is_empty() || q.filters_documents() { return vec![] }
        self.search_where(&q.terms.join(" "), limit, |p| !matches!(store.doc_id_for_path(p), Ok(Some(_))))
    }
}

/// La réponse JSON, la même dans la commande et dans le démon.
pub fn answer(names: &Names, found: &[NameHit], took: Duration) -> Value {
    let files: Vec<_> = found.iter().map(|h| {
        let text = |p: Option<&std::ffi::OsStr>| p.unwrap_or_default().to_string_lossy().into_owned();
        let mut out = json!({"path": h.path.to_string_lossy(), "name": text(h.path.file_name()), "folder": text(h.path.parent().map(Path::as_os_str)),
                             "is_dir": h.is_dir, "size": h.size, "modified": dates::day(h.modified as f64)});
        if h.approximate { out["approximate"] = true.into(); }
        out
    }).collect();
    json!({"files": files, "entries": names.len(), "age_seconds": names.age(), "elapsed_ms": (took.as_secs_f64() * 100_000.0).round() / 100.0})
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn machine(files: &[&str]) -> (tempfile::TempDir, Names) {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().canonicalize().unwrap();
        for f in files {
            let p = root.join(f);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, "x").unwrap();
        }
        let plan = Plan { starts: vec![root.clone()], closed: [root.join("ferme")].into(), home: root, ..Default::default() };
        let names = Names::walk_plan(plan, 4, &|| false).unwrap().0;
        (d, names)
    }
    fn found(n: &Names, q: &str) -> Vec<String> {
        n.search(q, 10).into_iter().map(|h| h.path.file_name().unwrap().to_str().unwrap().to_owned()).collect()
    }

    #[test]
    fn accents_ordre_dossiers_et_fautes() {
        let (_d, n) = machine(&["Études/Thermodynamique générale.pdf", "Études/notes.txt", "Admin/Facture_EDF 2025.pdf", "Œuvres/vie.odt",
                                "code/node_modules/facture/index.js", "manufacture.txt"]);
        assert_eq!(found(&n, "generale thermo"), ["Thermodynamique générale.pdf"]);
        assert_eq!(found(&n, "GÉNÉRALE etudes"), ["Thermodynamique générale.pdf"]);
        assert_eq!(found(&n, "2025 facture edf"), ["Facture_EDF 2025.pdf"]);
        assert_eq!(found(&n, "notes études"), ["notes.txt"]);
        assert_eq!(found(&n, "oeuvres"), ["Œuvres"]);
        assert_eq!(found(&n, "facture")[0], "Facture_EDF 2025.pdf", "avant le milieu d'un mot et les dépendances");
        let near = n.search("termodynamique", 5);
        assert!(near[0].approximate && near[0].path.ends_with("Thermodynamique générale.pdf"));
        assert!(found(&n, "").is_empty() && found(&n, "!?").is_empty() && found(&n, "introuvable").is_empty());
    }

    #[test]
    fn le_nom_exact_d_abord() {
        let (_d, n) = machine(&["a/rapport final.pdf", "b/rapport.pdf", "c/mon rapport.pdf", "d/rapports.pdf"]);
        assert_eq!(found(&n, "rapport")[0], "rapport.pdf");
        assert_eq!(found(&n, "rapport final")[0], "rapport final.pdf");
    }

    #[test]
    fn jamais_un_secret_ni_un_dossier_ferme() {
        let (d, mut n) = machine(&["zone/.ssh/zeta.txt", "zone/zeta.kdbx", "zone/.env", "profil/key4.db", "profil/logins.json", "profil/zeta.js",
                                   "ferme/zeta.txt", "zone/zeta.txt", "depot/.snapshots/1/zeta.txt", "zone/zeta.key"]);
        assert_eq!(found(&n, "zeta"), ["zeta.txt"]);
        assert!(found(&n, "ssh").is_empty() && found(&n, "logins").is_empty() && found(&n, "env").is_empty());
        let root = d.path().canonicalize().unwrap();
        fs::write(root.join("zone/zeta.pem"), "x").unwrap();
        fs::write(root.join("zone/zeta neuf.txt"), "x").unwrap();
        n.note([root.join("zone/zeta.pem"), root.join("zone/.ssh/zeta.txt"), root.join("zone/zeta neuf.txt")]);
        assert_eq!(found(&n, "zeta").len(), 2);
        // Un fichier apparu dans un dossier fermé : ni nommé, ni son dossier lu.
        fs::write(root.join("ferme/zeta clos.txt"), "x").unwrap();
        assert!(!n.note([root.join("ferme/zeta clos.txt")]) && found(&n, "zeta clos").is_empty());
        fs::remove_file(root.join("zone/zeta.txt")).unwrap();
        assert_eq!(found(&n, "zeta"), ["zeta neuf.txt"]);
        // Un profil neuf, que seul son contenu trahit.
        for f in ["autre/key4.db", "autre/logins.json", "autre/zeta profil.js"] {
            fs::create_dir_all(root.join("autre")).unwrap();
            fs::write(root.join(f), "x").unwrap();
        }
        n.note([root.join("autre/zeta profil.js")]);
        assert_eq!(found(&n, "zeta"), ["zeta neuf.txt"]);
        n.note([root.join("autre")]);
        assert_eq!(found(&n, "zeta"), ["zeta neuf.txt"]);
    }

    #[test]
    fn une_cle_mais_pas_une_presentation() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().canonicalize().unwrap();
        fs::write(root.join("serveur.key"), "-----BEGIN PRIVATE KEY-----\n").unwrap();
        fs::write(root.join("vide.key"), "").unwrap();
        fs::write(root.join("Exposé serveur.key"), b"PK\x03\x04 Keynote").unwrap();
        let plan = Plan { starts: vec![root.clone()], home: root.clone(), ..Default::default() };
        let mut walked = Names::walk_plan(plan, 1, &|| false).unwrap().0;
        assert_eq!(found(&walked, "serveur"), ["Exposé serveur.key"]);
        // Écrite depuis le parcours, ou devenue une clé : la réponse la tait aussi.
        fs::write(root.join("neuve.key"), [0x30, 0x82, 1, 2]).unwrap();
        walked.note([root.join("neuve.key")]);
        fs::write(root.join("Exposé serveur.key"), "-----BEGIN EC PRIVATE KEY-----\n").unwrap();
        assert!(found(&walked, "key").is_empty() && found(&walked, "neuve").is_empty());
    }

    #[test]
    fn un_dossier_neuf_vient_avec_son_contenu() {
        let (d, mut n) = machine(&["a/un.txt"]);
        let root = d.path().canonicalize().unwrap();
        fs::create_dir_all(root.join("neuf/foo/bar")).unwrap();
        fs::write(root.join("neuf/foo/bar/foo_bar_gamma.txt"), "x").unwrap();
        assert!(!n.note([root.join("neuf/foo"), root.join("neuf"), root.join("parti.txt")]));
        assert_eq!(found(&n, "foo bar gamma"), ["foo_bar_gamma.txt"]);
        assert_eq!(n.recent(), root.components().count() + 4);
        fs::rename(root.join("a"), root.join("b")).unwrap();
        n.note([root.join("b")]);
        assert_eq!(n.search("un txt", 5).iter().map(|h| h.path.clone()).collect::<Vec<_>>(), [root.join("b/un.txt")]);
    }

    #[test]
    fn des_suppressions_en_masse_ne_cachent_pas_le_reste() {
        let mut files: Vec<String> = (0..300).map(|i| format!("rapport/rapport{i}.txt")).collect();
        files.push("z/vieux-dossier/sous-dossier/annexe du rapport.txt".into());
        let (d, n) = machine(&files.iter().map(String::as_str).collect::<Vec<_>>());
        fs::remove_dir_all(d.path().join("rapport")).unwrap();
        assert_eq!(found(&n, "rapport"), ["annexe du rapport.txt"]);
    }

    #[test]
    fn enregistre_relu_et_refuse_s_il_est_abime() {
        let (d, n) = machine(&["a/été.txt", "b/hiver.txt"]);
        let file = d.path().join("base.names");
        n.save(&file).unwrap();
        assert_eq!(fs::metadata(&file).unwrap().mode() & 0o777, 0o600);
        assert_eq!(found(&Names::open(&file).unwrap(), "ete"), ["été.txt"]);
        let whole = fs::read(&file).unwrap();
        fs::write(&file, &whole[..whole.len() - 4]).unwrap();
        assert!(Names::open(&file).is_none());
        let mut bad = whole.clone();
        bad[32..36].copy_from_slice(&[9, 9, 9, 0]);
        fs::write(&file, bad).unwrap();
        assert!(Names::open(&file).is_none());
    }
}
