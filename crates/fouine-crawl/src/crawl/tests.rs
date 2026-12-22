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
        // Jeux installés : une bibliothèque Steam, un préfixe Wine, Heroic (Epic), GOG.
        "Disque/SteamLibrary/steamapps/common/Jeu/lisezmoi.txt", "Games/Prefixes/Jeu/drive_c/notes.txt",
        "Games/Prefixes/Jeu/system.reg", "Games/Prefixes/Jeu/user.reg", "Games/Epic/.egstore/a.manifest", "Games/Epic/manuel.txt",
        "Games/Gog/goggame-1207658924.info", "Games/Gog/manuel.txt",
    ] { b.put(f); }
    for f in ["Documents/cours.md", "Documents/build/plan.txt", "Histoire/Carthage/guerres.txt", "Sauvegarde/lettre.txt",
              "Téléchargements/cookies.sqlite", "Téléchargements/notice.pdf"] { b.put(f); }
    fs::write(b.home().join("Documents/expose.key"), b"PK\x03\x04diapos").unwrap();

    let root = b.root("");
    let one = b.crawl_all().remove(0);
    assert_eq!(b.names(root), ["Documents/build/plan.txt", "Documents/cours.md", "Documents/expose.key",
        "Histoire/Carthage/guerres.txt", "Sauvegarde/lettre.txt", "Téléchargements/notice.pdf", "projet/package.json"]);
    assert_eq!(one.result.unwrap().added, 7);
    assert!(one.counts.get(Rule::Secret) >= 20 && one.counts.get(Rule::Build) == 1 && one.counts.get(Rule::Package) == 5);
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

/// Un seul dossier reparcouru : ce qui a changé dessous est vu, le reste de la racine attend.
#[test]
fn un_dossier_seul() {
    let b = Bench::new();
    let (a1, _) = (b.put("D/A/a1.txt"), b.put("D/A/a2.txt"));
    b.put("D/B/b1.txt");
    let root = b.root("D");
    b.crawl();
    fs::write(&a1, "un contenu plus long qu'avant").unwrap();
    fs::remove_file(b.home().join("D/A/a2.txt")).unwrap();
    for f in ["D/A/a3.txt", "D/A/sous/a4.txt", "D/B/b2.txt", "D/A/.cache.txt"] { b.put(f); }
    fs::remove_file(b.home().join("D/B/b1.txt")).unwrap();
    let record = b.store.roots().unwrap().into_iter().find(|r| r.id == root).unwrap();
    let below = b.crawler().crawl_below(&record, &b.home().join("D/A"), &|| false).unwrap();
    assert_eq!(below.result.unwrap(), CrawlSummary { seen: 3, added: 2, updated: 1, removed: 1, ..Default::default() });
    assert_eq!(b.names(root), ["D/A/a1.txt", "D/A/a3.txt", "D/A/sous/a4.txt", "D/B/b1.txt"]);
    // La racine elle-même, ou un dossier hors d'elle : toute la racine.
    let whole = b.crawler().crawl_below(&record, &b.home().join("ailleurs"), &|| false).unwrap();
    let whole = whole.result.unwrap();
    assert_eq!((whole.added, whole.removed), (1, 1));
    assert_eq!(b.names(root), ["D/A/a1.txt", "D/A/a3.txt", "D/A/sous/a4.txt", "D/B/b2.txt"]);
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
    let b = Bench::new();
    if b.dir.path().metadata().unwrap().uid() == 0 { return }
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

/// Un fichier que macOS laisse voir sans le laisser lire : sauté, jamais retiré, relu dès qu'il s'ouvre.
#[cfg(target_os = "macos")]
#[test]
fn un_refus_de_macos_se_leve() {
    let b = Bench::new();
    b.put("D/a.txt");
    let shut = b.put("D/b.txt");
    let root = b.root("D");
    b.crawl();
    let id = b.docs(root).iter().find(|d| d.record.rel_path.ends_with("b.txt")).unwrap().id;
    b.store.set_doc_state(id, DocState::Skipped, Some(NOT_ALLOWED)).unwrap();
    fs::set_permissions(&shut, fs::Permissions::from_mode(0o000)).unwrap();
    assert_eq!(b.crawl(), CrawlSummary { seen: 2, ..Default::default() }, "toujours refusé : rien ne se relit");
    fs::set_permissions(&shut, fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(b.crawl().updated, 1);
    assert_eq!(b.store.doc_row(id).unwrap().unwrap().record.state, DocState::Discovered);
}

/// La racine s'écrit autrement en base que sur le disque (accents en deux signes, casse changée depuis) : le
/// parcours, les racines emboîtées et « pourquoi » s'y retrouvent.
#[cfg(target_os = "macos")]
#[test]
fn une_racine_ecrite_autrement() {
    let b = Bench::new();
    b.put("E\u{301}tudes/Cours/a.txt");
    b.put("E\u{301}tudes/b.txt");
    let (outer, inner) = (b.root("études"), b.root("Études/cours"));
    assert_eq!(b.store.roots().unwrap().iter().map(|r| r.label.as_str()).collect::<Vec<_>>(), ["Études", "Cours"]);
    let all = b.crawl_all();
    assert_eq!(all.iter().map(|r| r.result.as_ref().unwrap().added).collect::<Vec<_>>(), [1, 1]);
    assert_eq!((b.names(outer).len(), b.names(inner)), (2, vec!["Études/Cours/a.txt".to_owned()]));
    fs::rename(b.home().join("Études"), b.home().join("ETUDES")).unwrap();
    fs::rename(b.home().join("ETUDES"), b.home().join("éTUDES")).unwrap();
    assert!(b.crawl_all().iter().all(|r| { let s = r.result.as_ref().unwrap(); s.added + s.removed + s.moved == 0 }));
    match crate::why(&b.crawler(), &b.home().join("ÉTUDES/COURS/A.TXT")).unwrap() {
        crate::Verdict::Kept { rel_path, .. } => assert!(rel_path.ends_with("Études/Cours/a.txt"), "{rel_path}"),
        other => panic!("{other:?}"),
    }
}

/// Renommé en ne changeant que la casse : le même document, sous son nouveau nom.
#[test]
fn une_casse_changee_est_un_renommage() {
    let b = Bench::new();
    let a = b.put("D/Cours.txt");
    let root = b.root("D");
    b.crawl();
    fs::rename(a, b.home().join("D/COURS.txt")).unwrap();
    assert_eq!(b.crawl(), CrawlSummary { seen: 1, moved: 1, ..Default::default() });
    assert_eq!(b.names(root), ["D/COURS.txt"]);
}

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
    for f in ["D/a.txt", "D/b.txt", "D/c.txt", "D/d.txt", "D/e.txt", "D/f.txt"] { b.put(f); }
    let root = b.root("D");
    b.crawl();
    let ids: Vec<_> = b.docs(root).iter().map(|d| d.id).collect();
    b.store.set_doc_state(ids[0], DocState::Skipped, Some("unsupported format: txt")).unwrap();
    b.store.set_doc_state(ids[1], DocState::Skipped, Some("PDF is encrypted")).unwrap();
    // Un outil installé depuis : relu ; toujours absent : laissé.
    b.store.set_doc_state(ids[2], DocState::Skipped, Some(&format!("djvu: no text layer, and {}", fouine_core::tool::missing("sh")))).unwrap();
    b.store.set_doc_state(ids[3], DocState::Skipped, Some(&fouine_core::tool::missing("aucun-outil"))).unwrap();
    // Lu à moitié : les pages sans texte attendaient l'outil.
    b.store.set_doc_state(ids[4], DocState::Extracted, Some(&format!("2 page(s) without text not read: {}", fouine_core::tool::missing("sh")))).unwrap();
    b.store.set_doc_state(ids[5], DocState::Extracted, Some(&format!("2 page(s) without text not read: {}", fouine_core::tool::missing("aucun-outil")))).unwrap();
    assert_eq!(b.crawl().updated, 3);
    assert_eq!(b.docs(root).iter().map(|d| d.record.state).collect::<Vec<_>>(),
               [DocState::Discovered, DocState::Skipped, DocState::Discovered, DocState::Skipped, DocState::Discovered, DocState::Extracted]);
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
    assert_eq!(cloud_mount("macfuse", &at("/Volumes/Google Drive")).as_deref(), Some("google drive"));
    for (fstype, mount) in [("macfuse", "/Volumes/serveur"), ("smbfs", "/Volumes/Dropbox"), ("fuse.gvfsd-fuse", "smb-share:server=nas,share=docs"), ("fuse.sshfs", "/mnt/serveur"), ("nfs4", "/mnt/nas"),
                            ("cifs", "/mnt/nas"), ("btrfs", "/home"), ("fuseblk", "/run/media/a/USB")] {
        assert_eq!(cloud_mount(fstype, &at(mount)), None, "{fstype}");
    }
}

/// Ce que la base voit d'un autre programme : un numéro qui change à chaque écriture validée.
fn data_version(b: &Bench) -> i64 {
    rusqlite::Connection::open(b.store.path()).unwrap().query_row("PRAGMA data_version", [], |r| r.get(0)).unwrap()
}
/// `PRAGMA data_version` ne bouge que pour les écritures d'une AUTRE connexion : on la garde ouverte.
struct Watch(rusqlite::Connection);
impl Watch {
    fn new(b: &Bench) -> Self { Self(rusqlite::Connection::open(b.store.path()).unwrap()) }
    fn version(&self) -> i64 { self.0.query_row("PRAGMA data_version", [], |r| r.get(0)).unwrap() }
}

fn by_name(b: &Bench, root: i64, end: &str) -> DocRow {
    b.docs(root).into_iter().find(|d| d.record.rel_path.ends_with(end)).unwrap_or_else(|| panic!("{end} absent"))
}

#[test]
fn l_enregistrement_suit_le_schema() {
    let b = Bench::new();
    let f = b.put("D/Chimie/Arnaud.PDF");
    let when = std::time::UNIX_EPOCH + std::time::Duration::new(1_700_000_000, 123_456_789);
    fs::File::options().write(true).open(&f).unwrap().set_modified(when).unwrap();
    fs::create_dir_all(b.home().join("D")).unwrap();
    let root = b.store.add_root(&b.home().join("D"), Some("Cours")).unwrap();
    b.crawl();
    let d = b.docs(root).remove(0).record;
    let home = volumes::resolve(&b.home()).unwrap().rel_path;
    // Le libellé de la racine, jamais le premier segment du chemin ; le chemin, relatif au VOLUME.
    assert_eq!((d.top_folder.as_str(), d.rel_path.clone()), ("Cours", format!("{home}/D/Chimie/Arnaud.PDF")));
    assert!(!d.rel_path.starts_with('/'));
    assert_eq!((d.ext.as_str(), d.size, d.state), ("pdf", fs::metadata(&f).unwrap().len() as i64, DocState::Discovered));
    assert_eq!(d.mtime, 1_700_000_000.0 + 123_456_789.0 / 1e9, "la fraction de seconde survit");
    assert_eq!(d.inode, fs::metadata(&f).unwrap().ino() as i64);
}

/// Une seconde passe ne fait rien, et ne l'écrit pas : un `upsert` sans effet coûterait quand même
/// une transaction, en concurrence avec la reconnaissance.
#[test]
fn une_seconde_passe_n_ecrit_rien() {
    let b = Bench::new();
    b.put("D/a.pdf");
    b.put("D/b/c.txt");
    let stable = b.put("D/stable.txt");
    let touched = b.put("D/bouge.txt");
    let root = b.root("D");
    assert_eq!(b.crawl().added, 4);
    let watch = Watch::new(&b);
    let before = watch.version();
    assert_eq!(b.crawl(), CrawlSummary { seen: 4, ..Default::default() });
    assert_eq!(watch.version(), before, "aucune écriture");
    let stable_mtime = by_name(&b, root, "stable.txt").record.mtime;
    fs::write(&touched, "après, plus long qu'avant").unwrap();
    assert_eq!(b.crawl(), CrawlSummary { seen: 4, updated: 1, ..Default::default() });
    assert_eq!(by_name(&b, root, "bouge.txt").record.size, fs::metadata(&touched).unwrap().len() as i64);
    assert_eq!(by_name(&b, root, "stable.txt").record.mtime, stable_mtime);
    assert_eq!(fs::metadata(&stable).unwrap().len() as i64, by_name(&b, root, "stable.txt").record.size);
    assert!(data_version(&b) >= 1);
}

/// Un dossier renommé : n documents déplacés, chacun garde son identifiant (ses pages, son OCR).
#[test]
fn un_dossier_renomme_garde_ses_documents() {
    let b = Bench::new();
    for n in ["a.pdf", "b.txt", "c.md"] { b.put(&format!("D/M2SU/{n}")); }
    let root = b.root("D");
    b.crawl();
    let ids: HashMap<String, i64> = b.docs(root).into_iter().map(|d| (d.record.rel_path.rsplit('/').next().unwrap().to_owned(), d.id)).collect();
    fs::rename(b.home().join("D/M2SU"), b.home().join("D/M2 Sorbonne 2026")).unwrap();
    assert_eq!(b.crawl(), CrawlSummary { seen: 3, moved: 3, ..Default::default() });
    for d in b.docs(root) {
        assert!(d.record.rel_path.contains("/M2 Sorbonne 2026/"), "{}", d.record.rel_path);
        assert_eq!(ids[d.record.rel_path.rsplit('/').next().unwrap()], d.id);
    }
    // Un fichier renommé seul, dans la même racine.
    fs::rename(b.home().join("D/M2 Sorbonne 2026/a.pdf"), b.home().join("D/M2 Sorbonne 2026/après.pdf")).unwrap();
    assert_eq!(b.crawl(), CrawlSummary { seen: 3, moved: 1, ..Default::default() });
    assert_eq!(by_name(&b, root, "après.pdf").id, ids["a.pdf"]);
}

/// Renommé ET modifié : l'identité ne correspond plus, on ne devine pas.
#[test]
fn renomme_et_modifie_est_relu() {
    let b = Bench::new();
    let f = b.put("D/brouillon.md");
    let root = b.root("D");
    b.crawl();
    fs::rename(&f, b.home().join("D/final.md")).unwrap();
    fs::write(b.home().join("D/final.md"), "beaucoup plus long qu'avant").unwrap();
    assert_eq!(b.crawl(), CrawlSummary { seen: 1, added: 1, removed: 1, ..Default::default() });
    assert_eq!(b.names(root), ["D/final.md"]);
}

/// Un AUTRE fichier sous le même nom porte un autre inode et un autre contenu : relu, même ligne.
#[test]
fn remplace_sous_le_meme_nom_est_relu() {
    let b = Bench::new();
    let f = b.put("D/cours.pdf");
    let root = b.root("D");
    b.crawl();
    let before = b.docs(root).remove(0);
    let tmp = b.home().join("D/.remplacant.tmp");
    fs::write(&tmp, "seconde version, plus longue").unwrap();
    fs::rename(&tmp, &f).unwrap();
    assert_eq!(b.crawl(), CrawlSummary { seen: 1, updated: 1, ..Default::default() });
    let after = b.docs(root).remove(0);
    assert_eq!(after.id, before.id);
    assert_ne!(after.record.inode, before.record.inode);
}

/// Une ligne sans inode (un index d'ailleurs) le reçoit sans être relue, une seule fois ; et un
/// fichier qui bouge avant qu'elle l'ait reçu redevient un document neuf : on ne rapproche que ce
/// qu'on peut prouver.
#[test]
fn une_ligne_sans_inode() {
    let b = Bench::new();
    let f = b.put("D/ancien.pdf");
    b.put("D/autre.pdf");
    let root = b.root("D");
    b.crawl();
    let db = rusqlite::Connection::open(b.store.path()).unwrap();
    db.execute("UPDATE docs SET inode = 0", []).unwrap();
    let id = by_name(&b, root, "ancien.pdf").id;
    b.store.set_doc_state(id, DocState::Extracted, None).unwrap();
    fs::rename(b.home().join("D/autre.pdf"), b.home().join("D/ailleurs.pdf")).unwrap();
    assert_eq!(b.crawl(), CrawlSummary { seen: 2, added: 1, removed: 1, ..Default::default() });
    let d = by_name(&b, root, "ancien.pdf");
    assert_eq!((d.id, d.record.state, d.record.inode), (id, DocState::Extracted, fs::metadata(&f).unwrap().ino() as i64));
    let watch = Watch::new(&b);
    let before = watch.version();
    b.crawl();
    assert_eq!(watch.version(), before, "renseigné une fois pour toutes");
}

/// Un dossier qui porte le nom d'un document se parcourt ; un document en paquet (`.pages`) est un
/// document ; une application, rien.
#[test]
fn dossiers_et_paquets() {
    let b = Bench::new();
    b.put("D/rapport.pdf/annexe.pdf");
    b.put("D/Exposé.pages/Index/Document.iwa");
    b.put("D/Outil.app/Contents/Info.txt");
    b.put("D/.cache/a.txt");
    let root = b.root("D");
    let one = b.crawl_all().remove(0);
    assert_eq!(b.names(root), ["D/Exposé.pages", "D/rapport.pdf/annexe.pdf"]);
    assert_eq!(one.counts.get(Rule::Package), 1);
    assert_eq!(by_name(&b, root, "Exposé.pages").record.ext, "pages");
}

/// Un document déjà lu dont le contenu quitte le disque garde son texte et son état : il reste juste.
#[test]
fn un_document_lu_puis_evince_reste_lu() {
    let b = Bench::new();
    let f = b.home().join("D/livre.pdf");
    fs::create_dir_all(f.parent().unwrap()).unwrap();
    fs::write(&f, vec![b'x'; 1 << 20]).unwrap();
    let root = b.root("D");
    b.crawl();
    let id = b.docs(root)[0].id;
    b.store.set_doc_state(id, DocState::Extracted, None).unwrap();
    let mtime = fs::metadata(&f).unwrap().modified().unwrap();
    fs::remove_file(&f).unwrap();
    let hollow = fs::File::create(&f).unwrap();
    hollow.set_len(1 << 20).unwrap();
    hollow.set_modified(mtime).unwrap();
    drop(hollow);
    let s = b.crawl();
    assert_eq!((s.removed, s.updated, s.skipped), (0, 0, 1));
    let d = b.docs(root).remove(0);
    assert_eq!((d.id, d.record.state, d.record.err), (id, DocState::Extracted, None));
}

/// La sonde LIT un octet : elle n'ouvre donc pas un fichier creux, qui se téléchargerait.
#[test]
fn la_sonde_n_ouvre_pas_un_fichier_creux() {
    let b = Bench::new();
    if b.dir.path().metadata().unwrap().uid() == 0 { return }
    let root = b.root("D");
    let hollow = b.home().join("D/nuage.pdf");
    fs::File::create(&hollow).unwrap().set_len(1 << 20).unwrap();
    fs::set_permissions(&hollow, fs::Permissions::from_mode(0o000)).unwrap();
    let r = b.store.roots().unwrap().remove(0);
    assert!(b.crawler().probe(&r).is_ok(), "un fichier creux illisible ne fait pas échouer la sonde");
    let closed = b.put("D/ferme.pdf");
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o000)).unwrap();
    assert!(matches!(b.crawler().probe(&r), Err(FouineError::RootUnreadable { reason, .. }) if reason.contains("read denied")));
    assert!(b.docs(root).is_empty());
}

/// Éteindre un format laisse ses documents ; un fichier vraiment disparu sort, quel que soit le réglage.
#[test]
fn eteint_ou_disparu() {
    let mut b = Bench::new();
    for f in ["D/parti.txt", "D/note.md", "D/reste.txt"] { b.put(f); }
    let root = b.root("D");
    b.crawl();
    fs::remove_file(b.home().join("D/parti.txt")).unwrap();
    b.exts.remove("md");
    assert_eq!(b.crawl().removed, 1);
    assert_eq!(b.names(root), ["D/note.md", "D/reste.txt"]);
    b.exts.insert("md");
    fs::remove_file(b.home().join("D/note.md")).unwrap();
    assert_eq!(b.crawl().removed, 1);
    assert_eq!(b.names(root), ["D/reste.txt"]);
}

/// Le parcours ne laisse rien sous la racine : ni fichier, ni date changée.
#[test]
fn le_parcours_n_ecrit_rien_sous_la_racine() {
    let b = Bench::new();
    for f in ["D/a.txt", "D/sous/b.md", "D/.fouineignore"] { b.put(f); }
    b.root("D");
    let snapshot = || {
        let mut v = vec![];
        let mut stack = vec![b.home().join("D")];
        while let Some(dir) = stack.pop() {
            for e in fs::read_dir(&dir).unwrap().flatten() {
                let m = e.metadata().unwrap();
                v.push((e.path(), m.len(), m.modified().unwrap()));
                if m.is_dir() { stack.push(e.path()); }
            }
        }
        v.sort();
        v
    };
    let before = (snapshot(), fs::metadata(b.home().join("D")).unwrap().modified().unwrap());
    b.crawl();
    b.crawl();
    assert_eq!((snapshot(), fs::metadata(b.home().join("D")).unwrap().modified().unwrap()), before);
}

/// Une règle levée rend ses documents ; une racine entièrement exclue est vide, pas illisible ; le
/// fichier de règles lui-même n'est jamais un document.
#[test]
fn une_regle_levee_rend_les_documents() {
    let b = Bench::new();
    for f in ["D/Santé/bilan.txt", "D/a.txt"] { b.put(f); }
    let root = b.root("D");
    b.crawl();
    fs::write(b.home().join("D/.fouineignore"), "Santé/\n").unwrap();
    assert_eq!(b.crawl().removed, 1);
    let ignore = IgnoreRules::load_file(&b.home().join("D")).unwrap();
    assert_eq!(ignore.count_matching(&b.docs(root), &volumes::resolve(&b.home().join("D")).unwrap().rel_path), 0);
    fs::remove_file(b.home().join("D/.fouineignore")).unwrap();
    assert_eq!(b.crawl().added, 1);
    assert_eq!(b.names(root), ["D/Santé/bilan.txt", "D/a.txt"]);
    // Ce qu'une règle retirerait, compté avant de l'écrire.
    let rel = volumes::resolve(&b.home().join("D")).unwrap().rel_path;
    assert_eq!(IgnoreRules::parse("santé/").count_matching(&b.docs(root), &rel), 1);
    assert_eq!(IgnoreRules::parse("*.TXT").count_matching(&b.docs(root), &rel), 2);
    // Tout exclu : la sonde passe, le parcours vide la racine sans échouer.
    b.store.set_ignore_rules_json(root, Some(r#"["*.txt"]"#)).unwrap();
    let one = b.crawl_all().remove(0);
    assert_eq!(one.result.unwrap().removed, 2);
    assert!(b.docs(root).is_empty());
}

/// Compter ce qu'une règle retirerait sur deux mille documents ne coûte rien (le Swift le bornait
/// à 50 ms ; l'application le fait à chaque frappe).
#[test]
fn compter_deux_mille_documents_est_immediat() {
    let rows: Vec<DocRow> = (0..2_000).map(|n| DocRow { id: n, record: DocRecord { vol_uuid: "V".into(),
        rel_path: format!("home/a/D/{}/doc{n}.{}", if n % 3 == 0 { "Santé" } else { "Cours" }, if n % 2 == 0 { "pdf" } else { "md" }),
        ext: if n % 2 == 0 { "pdf" } else { "md" }.into(), top_folder: "D".into(), size: 1, mtime: 1.0, n_pages: 0,
        state: DocState::Extracted, ocr_state: OcrState::NotNeeded, lang: None, err: None, inode: 0, doc_date: None } }).collect();
    let rules = IgnoreRules::parse("Sante/\n*.md\n");
    // Le meilleur de cinq : une machine chargée par d'autres ne dit rien du calcul.
    let fastest = (0..5).map(|_| {
        let started = std::time::Instant::now();
        rules.count_matching(&rows, "home/a/D");
        started.elapsed()
    }).min().unwrap();
    assert!(fastest < std::time::Duration::from_millis(50), "{fastest:?}");
    let n = rules.count_matching(&rows, "home/a/D");
    assert_eq!(n, 667 + 1_000 - 333, "Santé, plus les .md, sans compter deux fois les .md de Santé");
}
