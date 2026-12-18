use super::*;
use crate::{Rule, Verdict, why};
use fouine_core::PageText;
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};

const EXTS: &[&str] = &["txt", "md", "pdf", "json", "yaml", "csv", "log", "conf", "ini", "toml", "xml", "html", "key", "pages"];

struct Bench { dir: tempfile::TempDir, store: Store, exts: BTreeSet<&'static str> }

impl Bench {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("home")).unwrap();
        let store = Store::open(&dir.path().join("base.db")).unwrap();
        Self { dir, store, exts: EXTS.iter().copied().collect() }
    }
    fn home(&self) -> PathBuf { self.dir.path().canonicalize().unwrap().join("home") }
    fn put(&self, rel: &str) -> PathBuf {
        let p = self.home().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, format!("contenu de {rel}")).unwrap();
        p
    }
    fn root(&self, rel: &str) -> i64 {
        fs::create_dir_all(self.home().join(rel)).unwrap();
        self.store.add_root(&self.home().join(rel), None).unwrap()
    }
    fn crawler(&self) -> Crawler<'_> { Crawler { store: &self.store, extensions: &self.exts, home: self.home() } }
    fn crawl_all(&self) -> Vec<RootCrawl> {
        let roots: Vec<_> = self.store.roots().unwrap().into_iter().filter(|r| r.enabled).collect();
        self.crawler().crawl(&roots, &|| false).unwrap()
    }
    fn crawl(&self) -> CrawlSummary { self.crawl_all().remove(0).result.unwrap() }
    fn docs(&self, root: i64) -> Vec<DocRow> { self.store.docs_under_root(root).unwrap() }
    /// Chemins relatifs au dossier personnel, triés.
    fn names(&self, root: i64) -> Vec<String> {
        let home = volumes::resolve(&self.home()).unwrap().rel_path;
        let mut v: Vec<_> = self.docs(root).iter().map(|d| d.record.rel_path[home.len() + 1..].to_owned()).collect();
        v.sort();
        v
    }
    fn why(&self, rel: &str) -> Verdict { why(&self.crawler(), &self.home().join(rel)).unwrap() }
}

#[test]
fn le_dossier_personnel_sans_ses_secrets_ni_son_bruit() {
    let b = Bench::new();
    for f in [
        // Cachés.
        ".bashrc.txt", ".notes/a.md", ".ssh/config.txt", ".gnupg/note.txt", ".mozilla/firefox/x.default/prefs.json",
        ".config/google-chrome/Default/Preferences.json", ".local/share/keyrings/login.txt",
        // Secrets VISIBLES, sous des extensions que Fouine lit.
        "Documents/credentials.json", "Documents/client_secret_42.json", "Documents/secrets.yaml",
        "Documents/Chrome Passwords.csv", "Documents/github-recovery-codes.txt", "Documents/prod.env", "Documents/.env",
        "Documents/id_ed25519.txt", "Documents/id_rsa", "Documents/serveur.pem", "Documents/cookies.txt",
        "Documents/privee.key",
        // Une sauvegarde sous un autre nom : reconnue à son contenu.
        "Sauvegarde/profil/logins.json", "Sauvegarde/profil/key4.db", "Sauvegarde/profil/handlers.json",
        "Sauvegarde/Chrome/Default/Login Data", "Sauvegarde/Chrome/Default/Web Data", "Sauvegarde/Chrome/Default/note.txt",
        "Sauvegarde/gpg/pubring.kbx", "Sauvegarde/gpg/trustdb.gpg", "Sauvegarde/gpg/note.txt",
        "Sauvegarde/cles/id_rsa", "Sauvegarde/cles/known_hosts", "Sauvegarde/cles/note.txt",
        "Sauvegarde/.ssh/note.txt", "Sauvegarde/keyrings/note.txt",
        "snap/chromium/common/chromium/Default/x.json", "appli/Local Storage/leveldb/000003.log",
        // Bruit.
        "projet/package.json", "projet/node_modules/m/README.md", "projet/dist/a.html", "Caches/a.txt", "py/pyvenv.cfg",
        "py/lib/LICENSE.txt", "gros/CACHEDIR.TAG", "gros/a.txt", "Photos.photoslibrary/a.json", "go/pkg/mod/README.md",
    ] { b.put(f); }
    for f in ["Documents/cours.md", "Documents/build/plan.txt", "Histoire/Carthage/guerres.txt", "Sauvegarde/lettre.txt",
              "Téléchargements/cookies.sqlite", "Téléchargements/notice.pdf"] { b.put(f); }
    fs::write(b.home().join("Documents/expose.key"), b"PK\x03\x04diapos").unwrap();

    let root = b.root("");
    let one = b.crawl_all().remove(0);
    assert_eq!(b.names(root), ["Documents/build/plan.txt", "Documents/cours.md", "Documents/expose.key",
        "Histoire/Carthage/guerres.txt", "Sauvegarde/lettre.txt", "Téléchargements/notice.pdf", "projet/package.json"]);
    assert_eq!(one.result.unwrap().added, 7);
    assert!(one.counts.get(Rule::Secret) >= 20 && one.counts.get(Rule::Build) == 1 && one.counts.get(Rule::Package) == 1);
}

#[test]
fn un_secret_reste_exclu_sous_une_racine_designee() {
    let b = Bench::new();
    for f in [".config/google-chrome/Default/a.json", ".config/BraveSoftware/a.json", ".config/gh/hosts.yaml",
              ".config/op/config.json", ".config/Signal/config.json", ".config/appli/reglages.toml",
              ".config/appli/credentials.json", "boite/.ssh/a.txt", "boite/.gnupg/a.txt", "boite/ok.txt"] { b.put(f); }
    // Une racine cachée désignée exprès se lit ; ce qu'elle a de secret, non.
    let (config, boite) = (b.root(".config"), b.root("boite"));
    b.crawl_all();
    assert_eq!(b.names(config), [".config/appli/reglages.toml"]);
    assert_eq!(b.names(boite), ["boite/ok.txt"]);

    // Un index qui porterait déjà un secret pour racine : rien n'est lu.
    for (secret, file) in [(".ssh", ".ssh/a.txt"), (".mozilla/firefox/p", ".mozilla/firefox/p/a.json"),
                           (".local/share/keyrings", ".local/share/keyrings/a.txt")] {
        b.put(file);
        let id = b.root(secret);
        let refused = b.crawl_all().pop().unwrap();
        assert!(matches!(refused.result, Err(FouineError::RootUnreadable { .. })), "{secret}");
        assert!(b.docs(id).is_empty(), "{secret}");
        assert!(crate::policy::check(&b.home().join(secret)).is_err(), "{secret}");
        b.store.set_root_enabled(id, false).unwrap();
    }
    // Un profil dont le nom ne dit rien, désigné lui-même.
    for f in ["copie/logins.json", "copie/cookies.sqlite", "copie/autre.json"] { b.put(f); }
    let copie = b.root("copie");
    b.crawl_all();
    assert!(b.docs(copie).is_empty());
}

#[test]
fn un_secret_deja_indexe_sort_de_l_index() {
    let b = Bench::new();
    b.put("Documents/cours.txt");
    let root = b.root("Documents");
    b.crawl();
    let mut d = b.docs(root)[0].record.clone();
    let at = d.rel_path.replace("cours.txt", "credentials.json");
    b.put("Documents/credentials.json");
    (d.rel_path, d.ext) = (at, "json".into());
    b.store.upsert_doc(&d).unwrap();
    assert_eq!((b.crawl().removed, b.docs(root).len()), (1, 1));
}

#[test]
fn delta_modification_suppression() {
    let b = Bench::new();
    let (a, _) = (b.put("D/a.txt"), b.put("D/b.txt"));
    let root = b.root("D");
    assert_eq!(b.crawl(), CrawlSummary { seen: 2, added: 2, ..Default::default() });
    assert_eq!(b.crawl(), CrawlSummary { seen: 2, ..Default::default() });
    fs::write(&a, "un contenu plus long qu'avant").unwrap();
    fs::remove_file(b.home().join("D/b.txt")).unwrap();
    assert_eq!(b.crawl(), CrawlSummary { seen: 1, updated: 1, removed: 1, ..Default::default() });
    assert_eq!(b.names(root), ["D/a.txt"]);
}

#[test]
fn un_deplacement_garde_le_document() {
    let b = Bench::new();
    b.put("A/livre.txt");
    b.put("A/autre.txt");
    let (ra, rb) = (b.root("A"), b.root("B"));
    b.crawl_all();
    let id = b.docs(ra).iter().find(|d| d.record.rel_path.ends_with("livre.txt")).unwrap().id;
    let page = PageText { page: 1, text: "azote".into(), source: fouine_core::PageSource::Native };
    b.store.replace_pages(id, &[page]).unwrap();
    // D'une racine à l'autre, en changeant de nom.
    fs::rename(b.home().join("A/livre.txt"), b.home().join("B/ouvrage.txt")).unwrap();
    // Une copie et un lien dur ne sont pas des déplacements.
    fs::copy(b.home().join("A/autre.txt"), b.home().join("B/copie.txt")).unwrap();
    fs::hard_link(b.home().join("A/autre.txt"), b.home().join("B/lien.txt")).unwrap();
    let all = b.crawl_all();
    let (sa, sb) = (all[0].result.clone().unwrap(), all[1].result.clone().unwrap());
    assert_eq!((sa.removed, sa.moved, sb.moved, sb.added), (0, 0, 1, 2));
    let moved = b.docs(rb).into_iter().find(|d| d.id == id).unwrap().record;
    assert!(moved.rel_path.ends_with("B/ouvrage.txt") && moved.top_folder == "B");
}

#[test]
fn eteint_n_est_pas_disparu() {
    let mut b = Bench::new();
    b.put("D/a.txt");
    b.put("D/b.md");
    let root = b.root("D");
    b.crawl();
    b.exts.remove("md");
    assert_eq!((b.crawl().removed, b.docs(root).len()), (0, 2));
}

#[test]
fn racine_dans_une_racine() {
    let b = Bench::new();
    b.put("D/a.txt");
    b.put("D/Cours/b.txt");
    let d = b.root("D");
    assert_eq!(b.crawl().added, 2);
    // Inscrite après coup : ses documents changent de mains sans être relus.
    let cours = b.root("D/Cours");
    let all = b.crawl_all();
    assert!(all.iter().all(|r| { let s = r.result.as_ref().unwrap(); s.added + s.removed == 0 }));
    assert_eq!(b.docs(cours)[0].record.top_folder, "Cours");
    assert_eq!(b.docs(d).len(), 2);
}

#[test]
fn regles_de_l_utilisateur() {
    let b = Bench::new();
    for f in ["D/Sante\u{301}/bilan.txt", "D/a.md", "D/b.txt"] { b.put(f); }
    let root = b.root("D");
    assert_eq!(b.crawl().added, 3);
    fs::write(b.home().join("D/.fouineignore"), "Santé/\n!rien\n").unwrap();
    b.store.set_ignore_rules_json(root, Some(r#"["*.md"]"#)).unwrap();
    let one = b.crawl_all().remove(0);
    let s = one.result.unwrap();
    assert_eq!((s.removed, s.skipped, one.warnings.len()), (2, 2, 1));
    assert_eq!(b.names(root), ["D/b.txt"]);
}

#[test]
fn un_nom_decompose_devient_nfc() {
    let b = Bench::new();
    b.put("D/e\u{301}te\u{301}.txt");
    let root = b.root("D");
    b.crawl();
    assert_eq!(b.names(root), ["D/été.txt"]);
    assert_eq!(b.crawl(), CrawlSummary { seen: 1, ..Default::default() });
}

#[test]
fn illisible_n_est_pas_disparu() {
    if rustix_is_root() { return }
    let b = Bench::new();
    b.put("D/ferme/a.txt");
    b.put("D/b.txt");
    let root = b.root("D");
    b.crawl();
    let mode = |p: &str, m| fs::set_permissions(b.home().join(p), fs::Permissions::from_mode(m)).unwrap();
    mode("D/ferme", 0o000);
    assert_eq!((b.crawl().removed, b.docs(root).len()), (0, 2));
    mode("D/ferme", 0o755);
    mode("D/ferme/a.txt", 0o000);
    mode("D/b.txt", 0o000);
    // Plus un fichier ne s'ouvre : c'est la racine qui ne se lit pas, et rien ne sort de l'index.
    assert!(matches!(b.crawl_all().remove(0).result, Err(FouineError::RootUnreadable { .. })));
    fs::remove_file(b.home().join("D/ferme/a.txt")).unwrap();
    fs::rename(b.home().join("D"), b.home().join("E")).unwrap();
    assert!(matches!(b.crawl_all().remove(0).result, Err(FouineError::RootUnreadable { reason, .. }) if reason.contains("not found")));
    assert_eq!(b.docs(root).len(), 2);
}
fn rustix_is_root() -> bool { fs::metadata("/proc/self").is_ok_and(|m| m.uid() == 0) }

#[test]
fn les_liens_ne_se_suivent_pas() {
    let b = Bench::new();
    b.put("ailleurs/a.txt");
    b.put("D/b.txt");
    symlink(b.home().join("ailleurs"), b.home().join("D/lien")).unwrap();
    symlink(b.home().join("D"), b.home().join("D/boucle")).unwrap();
    b.root("D");
    assert_eq!(b.crawl().seen, 1);
}

#[test]
fn un_format_appris_est_relu() {
    let b = Bench::new();
    for f in ["D/a.txt", "D/b.txt", "D/c.txt", "D/d.txt"] { b.put(f); }
    let root = b.root("D");
    b.crawl();
    let ids: Vec<_> = b.docs(root).iter().map(|d| d.id).collect();
    b.store.set_doc_state(ids[0], DocState::Skipped, Some("unsupported format: txt")).unwrap();
    b.store.set_doc_state(ids[1], DocState::Skipped, Some("PDF is encrypted")).unwrap();
    // Un outil installé depuis : relu ; toujours absent : laissé.
    b.store.set_doc_state(ids[2], DocState::Skipped, Some(&fouine_core::tool::missing("sh"))).unwrap();
    b.store.set_doc_state(ids[3], DocState::Skipped, Some(&fouine_core::tool::missing("aucun-outil"))).unwrap();
    assert_eq!(b.crawl().updated, 2);
    assert_eq!(b.docs(root).iter().map(|d| d.record.state).collect::<Vec<_>>(),
               [DocState::Discovered, DocState::Skipped, DocState::Discovered, DocState::Skipped]);
}

#[test]
fn arret_demande_rien_ecrit() {
    let b = Bench::new();
    b.put("D/a.txt");
    let root = b.root("D");
    let roots = b.store.roots().unwrap();
    assert!(matches!(b.crawler().crawl(&roots, &|| true), Err(FouineError::Cancelled)));
    assert!(b.docs(root).is_empty());
}

#[test]
fn pourquoi() {
    let b = Bench::new();
    for f in ["D/a.txt", "D/.cache.txt", "D/Privé/x.txt", "D/credentials.json", "D/film.mkv", "ailleurs/b.txt",
              "p/package.json", "p/dist/a.html"] { b.put(f); }
    symlink(b.home().join("D/a.txt"), b.home().join("D/lien.txt")).unwrap();
    let root = b.root("D");
    b.root("p");
    b.store.set_ignore_rules_json(root, Some(r#"["Privé/"]"#)).unwrap();
    assert!(matches!(b.why("D/a.txt"), Verdict::Kept { rel_path, is_dir: false, .. } if rel_path.ends_with("home/D/a.txt")));
    assert!(matches!(b.why("D"), Verdict::Kept { is_dir: true, .. }));
    assert_eq!(b.why("ailleurs/b.txt"), Verdict::NoRoot);
    let excluded = |rel: &str| match b.why(rel) { Verdict::Excluded { rule, detail, .. } => (rule, detail), v => panic!("{v:?}") };
    assert_eq!(excluded("D/Privé/x.txt"), (Rule::User, Some("Privé/ (settings)".into())));
    for (rel, rule) in [("D/.cache.txt", Rule::Hidden), ("D/credentials.json", Rule::Secret), ("D/film.mkv", Rule::Format),
                        ("D/lien.txt", Rule::Link), ("p/dist/a.html", Rule::Build)] {
        assert_eq!(excluded(rel).0, rule, "{rel}");
    }
}

#[test]
fn un_fichier_sans_donnees_n_est_jamais_ouvert() {
    let b = Bench::new();
    let root = b.root("D");
    b.put("D/present.txt");
    // Un fichier creux : la taille d'un document, aucun bloc sur le disque.
    let hollow = b.home().join("D/en-ligne.pdf");
    fs::File::create(&hollow).unwrap().set_len(1 << 20).unwrap();
    assert_eq!(fs::metadata(&hollow).unwrap().blocks(), 0, "le système de fichiers de l'essai sait faire des trous");
    let s = b.crawl();
    assert_eq!((s.seen, s.added, s.skipped), (1, 1, 1), "ni vu ni ajouté : sauté");
    let doc = b.docs(root).into_iter().find(|d| d.record.rel_path.ends_with("en-ligne.pdf")).unwrap();
    assert_eq!((doc.record.state, doc.record.err.as_deref()), (DocState::Skipped, Some(NOT_DOWNLOADED)));
    // Toujours là au parcours suivant, rien de changé.
    assert_eq!(b.crawl().removed, 0);
    // Le contenu arrive sans que la taille ni la date bougent : il se relit.
    let mtime = fs::metadata(&hollow).unwrap().modified().unwrap();
    let f = fs::File::options().write(true).open(&hollow).unwrap();
    std::os::unix::fs::FileExt::write_all_at(&f, &vec![b'x'; 1 << 20], 0).unwrap();
    f.set_modified(mtime).unwrap();
    drop(f);
    assert_eq!(b.crawl().updated, 1);
    let doc = b.docs(root).into_iter().find(|d| d.record.rel_path.ends_with("en-ligne.pdf")).unwrap();
    assert_eq!((doc.record.state, doc.record.err), (DocState::Discovered, None));
}

#[test]
fn les_nuages_montes_se_reconnaissent() {
    let at = |p: &str| PathBuf::from(p);
    assert_eq!(cloud_mount("fuse.rclone", &at("/home/a/Drive")).as_deref(), Some("rclone"));
    assert_eq!(cloud_mount("fuse.onedriver", &at("/home/a/OneDrive")).as_deref(), Some("onedriver"));
    assert_eq!(cloud_mount("fuse.gvfsd-fuse", &at("google-drive:host=gmail.com,user=a")).as_deref(), Some("google-drive"));
    for (fstype, mount) in [("fuse.gvfsd-fuse", "smb-share:server=nas,share=docs"), ("fuse.sshfs", "/mnt/serveur"), ("nfs4", "/mnt/nas"),
                            ("cifs", "/mnt/nas"), ("btrfs", "/home"), ("fuseblk", "/run/media/a/USB")] {
        assert_eq!(cloud_mount(fstype, &at(mount)), None, "{fstype}");
    }
}
