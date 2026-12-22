//! Le vrai binaire, de la racine ajoutée au résultat lu. Base et dossier personnel jetables.
use serde_json::Value;
use std::collections::BTreeSet;
use std::fs;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

/// Sous `/tmp`, ici et dans les essais voisins : le dossier temporaire du Mac est trop long pour une prise.
struct Bench { dir: tempfile::TempDir }

impl Bench {
    fn new() -> Self {
        let b = Self { dir: tempfile::tempdir_in("/tmp").unwrap() };
        fs::create_dir(b.home()).unwrap();
        b
    }
    fn home(&self) -> PathBuf { self.dir.path().canonicalize().unwrap().join("home") }
    fn db(&self) -> PathBuf { self.dir.path().join("base/fouine.db") }
    fn put(&self, rel: &str, text: &str) {
        let p = self.home().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }
    fn command(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_fouine"));
        c.args(args).env("FOUINE_DB", self.db()).env("HOME", self.home()).current_dir(self.dir.path())
            .env("XDG_RUNTIME_DIR", self.dir.path()).env("XDG_CONFIG_HOME", self.dir.path().join("config"));
        c
    }
    fn run(&self, args: &[&str]) -> Output { self.command(args).output().unwrap() }
    fn ok(&self, args: &[&str]) -> String {
        let o = self.run(args);
        assert!(o.status.success(), "{args:?}: {o:?}");
        let text = String::from_utf8(o.stdout).unwrap();
        assert!(!text.contains('\x1b'), "ni couleur ni lien hors d'un terminal");
        text
    }
    fn json(&self, args: &[&str]) -> Value { serde_json::from_str(&self.ok(args)).unwrap() }
    /// Code de sortie, et ce que l'erreur dit.
    fn refused(&self, args: &[&str]) -> (i32, String) {
        let o = self.run(args);
        (o.status.code().unwrap(), String::from_utf8(o.stderr).unwrap())
    }
}

const TEXT: &str = "La distillation de l'azote liquide demande une colonne et de la patience.";

#[test]
fn une_lecture_ne_cree_rien() {
    let b = Bench::new();
    for args in [&["search", "azote"][..], &["status"], &["doctor"], &["doctor", "--deep"], &["list"], &["read", "1", "1"], &["root"],
                 &["config"], &["why", "."], &["volume"], &["backup", "copie.db"]] {
        let (code, why) = b.refused(args);
        assert!(code == 3 && why.contains("no Fouine index"), "{args:?}: {code} {why}");
    }
    assert_eq!(b.refused(&["root", "add", "/usr"]).0, 64);
    assert!(!b.db().parent().unwrap().exists());
}

#[test]
fn le_corpus_de_bout_en_bout() {
    let corpus = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Tests/Fixtures/corpus").canonicalize().unwrap();
    let manifest: Value = serde_json::from_slice(&fs::read(corpus.join("manifest.json")).unwrap()).unwrap();
    let b = Bench::new();
    // Le manifeste décrit une lecture sans les images seules.
    b.ok(&["config", "set", "extract.images", "false"]);
    b.ok(&["root", "add", corpus.to_str().unwrap(), "--label", "Corpus"]);
    b.ok(&["index"]);
    assert!(b.ok(&["index"]).contains("no document to extract"));
    let known = fouine_extract::supported_extensions(&fouine_extract::ExtractOptions { images: false, media: true, ..Default::default() });
    let pdf = fouine_extract::check_pdfium().is_ok();
    let docs = b.json(&["list", "--limit", "500", "--json"]);
    let (mut wrong, mut checked) = (vec![], 0);
    for f in manifest["files"].as_array().unwrap() {
        let (name, ext, state) = (f["name"].as_str().unwrap(), f["ext"].as_str().unwrap(), f["state"].as_str().unwrap());
        // Sans PDFium, ce qui passe par un PDF ne se juge pas ici.
        if !known.contains(ext) || !pdf && matches!(ext, "pdf" | "ai" | "pages" | "numbers" | "key") { continue }
        let path = corpus.join(name);
        let Some(d) = docs["documents"].as_array().unwrap().iter().find(|d| d["path"] == path.to_str().unwrap()) else {
            wrong.push(format!("{name}: absent"));
            continue;
        };
        checked += 1;
        let got = d["state"].as_str().unwrap_or("extracted");
        if got != state { wrong.push(format!("{name}: {got} ({}), attendu {state}", d["error"])); continue }
        let id = d["doc_id"].to_string();
        for w in f["witnesses"].as_array().into_iter().flatten().filter(|w| w["source"] == "native") {
            let query = w["query"].as_str().or(w["term"].as_str()).unwrap();
            // La note du témoin dit quand la requête est une faute de frappe voulue.
            let fuzzy = if w["note"].as_str().is_some_and(|n| n.contains("--fuzzy on")) { "on" } else { "off" };
            let found = b.json(&["search", "--in", &id, "--limit", "500", "--fuzzy", fuzzy, "--fuzzy-scope", "all", "--no-morphology", "--no-quorum",
                                 "--json", "--", query]);
            let pages: BTreeSet<u64> = found["hits"].as_array().unwrap().iter().map(|h| h["page"].as_u64().unwrap()).collect();
            let want: BTreeSet<u64> = w["pages"].as_array().unwrap().iter().map(|p| p.as_u64().unwrap()).collect();
            if pages != want { wrong.push(format!("{name}: « {query} » en {pages:?}, attendu {want:?}")); }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert!(checked >= 15, "{checked} documents jugés");
    assert_eq!(b.json(&["doctor", "--deep", "--json"])["database"]["doc_names"]["consistent"], true);
}

/// Le mot témoin ne doit se trouver nulle part dans les octets de l'index.
#[test]
fn les_secrets_n_entrent_pas_dans_l_index() {
    let b = Bench::new();
    let secret = "motdepassetemoin";
    for f in [".ssh/config.txt", ".gnupg/notes.txt", ".mozilla/firefox/p/prefs.json", ".config/google-chrome/Default/a.json",
              ".local/share/keyrings/login.txt", ".password-store/banque.txt", ".env", "Projet/.env", "Projet/.env.local", "Projet/secrets.yaml",
              "Projet/credentials.json", "Documents/Firefox Passwords.csv", "Documents/recovery-codes.txt", "Documents/vpn.ovpn",
              "Sauvegarde/.ssh/notes.txt", "Sauvegarde/keyrings/login.txt"] { b.put(f, secret); }
    b.put("Sauvegarde/profil/logins.json", secret);
    b.put("Sauvegarde/profil/places.sqlite", secret);
    b.put("Sauvegarde/profil/autre.txt", secret);
    b.put("Documents/cle.txt", &format!("-----BEGIN RSA PRIVATE KEY-----\n{secret}\n-----END RSA PRIVATE KEY-----\n"));
    b.put("Documents/cours.txt", TEXT);
    b.ok(&["root", "add", b.home().to_str().unwrap()]);
    // Des dossiers cachés désignés exprès : ce qu'ils ont de secret reste dehors.
    for hidden in [".config", ".local/share"] { b.ok(&["root", "add", b.home().join(hidden).to_str().unwrap()]); }
    for refused in [".ssh", ".gnupg", ".mozilla/firefox/p", ".local/share/keyrings", ".password-store", ".config/google-chrome"] {
        assert_eq!(b.refused(&["root", "add", b.home().join(refused).to_str().unwrap()]).0, 64, "{refused}");
    }
    b.ok(&["index"]);
    assert_eq!(b.json(&["search", "azote", "--json"])["total_docs"], 1);
    assert_eq!(b.json(&["list", "--state", "indexed", "--json"])["total"], 1);
    b.ok(&["maintain"]);
    for f in fs::read_dir(b.db().parent().unwrap()).unwrap().flatten() {
        let bytes = fs::read(f.path()).unwrap();
        assert!(!bytes.windows(secret.len()).any(|w| w.eq_ignore_ascii_case(secret.as_bytes())), "{:?}", f.file_name());
    }
    assert!(b.ok(&["why", b.home().join(".ssh/config.txt").to_str().unwrap()]).contains("never read"));
    assert!(b.ok(&["why", b.home().join("Documents/cle.txt").to_str().unwrap()]).contains("never read"));
}

#[test]
fn fautes_d_usage_et_codes() {
    let b = Bench::new();
    b.put("D/a.txt", TEXT);
    assert_eq!(b.refused(&["search"]).0, 64);
    assert_eq!(b.refused(&["root", "add", "absent"]).0, 64);
    b.ok(&["root", "add", "home/D"]);
    b.ok(&["index"]);
    for (args, say) in [
        (&["search", "type:pdf azote"][..], "not a filter"), (&["search", "azote OR eau"], "search operator"), (&["search", ""], "empty query"),
        (&["search", "folder:X azote"], "yours are: D"), (&["search", "azote", "--lang", "xx"], "unknown language"),
        (&["search", "azote", "--in", "99"], "unknown document"), (&["search", "azote", "--since", "hier"], "YYYY-MM-DD"),
        (&["search", "-type:pdf", "azote"], "fouine search -- '-type:pdf azote'"), (&["search", "azote", "--limit=-1"], "invalid value"),
        (&["list", "--folder", "X"], "folders in this index: D"), (&["list", "--limit", "501"], "500"), (&["read", "1", "9"], "it has 1 page"),
        (&["read", "99", "1"], "no document 99"), (&["read", "1", "1", "--context", "3"], "0..=2"), (&["config", "set", "x", "1"], "Valid keys"),
        (&["config", "set", "extract.images", "peut-être"], "not a boolean"), (&["config", "set", "roots.pinned", "9"], "nothing was written"),
        (&["config", "set", "ocr.languages", "fr-FR,zz-ZZ"], "unknown: zz-ZZ"),
        (&["root", "ignore", "add", "D", "!a"], "negation"), (&["root", "ignore", "remove", "D", "*.md"], "does not skip"),
        (&["extract", "--only", "absent.pdf"], "no indexed document"), (&["why", "absent"], "No such file"), (&["nimporte"], "unrecognized"),
    ] {
        let (code, why) = b.refused(args);
        assert!(code == 64 && why.contains(say), "{args:?}: {code} {why}");
    }
    assert_eq!(b.ok(&["config", "get", "ocr.languages"]), "fr-FR,en-US\n", "rien n'a été écrit");
    assert_eq!(b.ok(&["config", "set", "ocr.languages", "de-de, fr_fr"]), "ocr.languages = de-DE,fr-FR\n");
    assert_eq!(b.refused(&["root", "remove", "X"]).0, 5);
    assert_eq!(b.ok(&["--version"]), format!("{}\n", env!("CARGO_PKG_VERSION")));
    assert_eq!(b.ok(&["search", "--version"]), b.ok(&["--version"]));
    assert!(b.ok(&["completions", "zsh"]).contains("_fouine"));
}

#[test]
fn racines_regles_et_reglages() {
    let b = Bench::new();
    assert_eq!(b.refused(&["config", "set", "extract.images", "no"]).0, 0);
    assert_eq!(b.refused(&["index"]).0, 5, "aucune racine");
    b.put("D/a.txt", TEXT);
    b.put("D/b.md", TEXT);
    b.put("D/Privé/c.txt", TEXT);
    b.put("D/.fouineignore", "Privé/\n");
    assert!(b.ok(&["root", "add", "home/D", "--label", "Cours"]).contains(".fouineignore found: 1 rule "));
    assert!(b.ok(&["index"]).contains("[Cours] seen 2 · added 2 · updated 0 · removed 0 · skipped 1"));
    let r = b.json(&["root", "ignore", "add", "Cours", "*.md", "--json"]);
    assert_eq!((&r["changed"], &r["documents_matching"]), (&true.into(), &1.into()));
    assert_eq!(b.json(&["root", "ignore", "add", "Cours", "prive/", "--json"])["changed"], false, "déjà dans le fichier");
    assert_eq!(b.json(&["root", "list", "--json"])[0]["ignore_rules"], 2);
    assert!(b.ok(&["crawl"]).contains("removed 1"));
    b.ok(&["root", "ignore", "remove", "Cours", "*.MD"]);
    b.ok(&["index"]);
    fs::rename(b.home().join("D/a.txt"), b.home().join("D/z.txt")).unwrap();
    assert!(b.ok(&["index"]).contains("· moved 1\nno document to extract"));
    assert_eq!(b.json(&["search", "azote", "--json"])["total_docs"], 2);
    let status = b.json(&["status", "--json"]);
    assert_eq!((&status["docs_extracted"], &status["write_lock"]["status"]), (&2.into(), &"free".into()));
    b.ok(&["root", "remove", "Cours", "--purge"]);
    assert_eq!(b.json(&["status", "--json"])["docs_total"], 0);
    // Le disque est intact.
    assert!(b.home().join("D/b.md").exists());
}

#[test]
fn budget_verrou_et_echec_de_racine() {
    let b = Bench::new();
    b.put("D/a.txt", TEXT);
    b.put("E/b.txt", TEXT);
    b.ok(&["root", "add", "home/D"]);
    b.ok(&["root", "add", "home/E"]);
    let (code, why) = b.refused(&["index", "--budget-minutes", "0"]);
    assert!(code == 4 && why.contains("budget exhausted, 2 item(s) left in the queue"), "{why}");
    // Une racine disparue n'empêche pas l'autre, et le code le dit.
    fs::rename(b.home().join("D"), b.home().join("D2")).unwrap();
    let (code, why) = b.refused(&["index"]);
    assert!(code == 5 && why.contains("[D] left as it was"), "{why}");
    assert_eq!(b.json(&["search", "azote", "--json"])["total_docs"], 1);
    assert_eq!(b.refused(&["doctor"]).0, 5);
    // Un autre programme écrit : refus nommé, et la lecture passe.
    let store = fouine_core::Store::open(&b.db()).unwrap();
    let _held = store.write_lock(fouine_core::LockRole::App).unwrap();
    let (code, why) = b.refused(&["index"]);
    assert!(code == 3 && why.contains("fouine: database locked by another process — the database is being written by the app (pid"), "{why}");
    assert_eq!(b.json(&["search", "azote", "--json"])["total_docs"], 1);
    assert_eq!(b.json(&["status", "--json"])["write_lock"]["role"], "app");
}

#[test]
fn ctrl_c_laisse_une_file_coherente() {
    let b = Bench::new();
    for n in 0..4_000 { b.put(&format!("D/{n}.txt"), &TEXT.repeat(50)); }
    b.ok(&["root", "add", "home/D"]);
    let child = b.command(&["index", "--jobs", "1"]).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    // Assez pour être au milieu : les premières pages sont en base.
    let reader = loop {
        std::thread::sleep(std::time::Duration::from_millis(20));
        if let Ok(s) = fouine_core::Store::open_read_only(&b.db()) && s.stats().is_ok_and(|s| s.docs_extracted > 0) { break s }
    };
    Command::new("kill").args(["-INT", &child.id().to_string()]).status().unwrap();
    let o = child.wait_with_output().unwrap();
    let s = reader.stats().unwrap();
    assert!(o.status.code() == Some(130) && o.status.signal().is_none(), "{o:?}");
    assert!(s.docs_failed + s.docs_skipped == 0 && s.docs_extracted < 4_000 && s.docs_extracted + s.docs_discovered == 4_000, "{s:?}");
    assert!(b.ok(&["index"]).contains(&format!("extracted {}", s.docs_discovered)));
}

/// Deux images blanches assez lourdes pour compter, et leur index.
fn scans() -> Bench {
    let b = Bench::new();
    fs::create_dir(b.home().join("scans")).unwrap();
    for name in ["a", "b"] {
        // Un BMP se fabrique à la main : entête, puis 400 × 400 pixels blancs.
        let (side, size) = (400u32, 400 * 400 * 3u32);
        let mut bmp = b"BM".to_vec();
        for n in [54 + size, 0, 54, 40, side, side, 1 | 24 << 16, 0, size, 2835, 2835, 0, 0] { bmp.extend(n.to_le_bytes()); }
        bmp.resize(54 + size as usize, 255);
        fs::write(b.home().join(format!("scans/{name}.bmp")), bmp).unwrap();
    }
    b.ok(&["root", "add", b.home().join("scans").to_str().unwrap()]);
    assert!(b.ok(&["index"]).contains("queued for OCR 2"));
    b
}

#[test]
fn la_file_attend_son_modele_et_s_echange() {
    let b = scans();
    let ocr = |args: &[&str]| {
        let o = b.command(&[&["ocr"], args].concat()).env("FOUINE_MODELS", b.dir.path().join("aucun"))
            .env("FOUINE_ENGINES", b.dir.path().join("aucun")).output().unwrap();
        (o.status.code().unwrap(), String::from_utf8(o.stderr).unwrap())
    };
    // macOS lit les scans sans modèle : il ne lui manque que le programme.
    let lacking = if cfg!(target_os = "macos") { "the fouine-ocr program is missing" } else { "fouine models install ocr" };
    let (code, why) = ocr(&[]);
    assert!(code == 1 && why.contains(lacking) && why.lines().count() == 1, "{code} {why}");
    assert_eq!(b.json(&["status", "--json"])["ocr_queue_len"], 2, "rien n'a compté comme un échec");
    assert_eq!(ocr(&["--only", "rien.bmp"]).0, 64);

    let (jsonl, png) = (b.dir.path().join("file.jsonl"), b.dir.path().join("png"));
    let (jsonl, png) = (jsonl.to_str().unwrap(), png.to_str().unwrap());
    assert!(b.ok(&["ocr", "export", "--pending", "--out", jsonl, "--render-png", png]).contains("2 PNG"));
    let mut lines: Vec<Value> = fs::read_to_string(jsonl).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(lines[0].as_object().unwrap().keys().collect::<Vec<_>>(), ["doc_id", "page", "prio", "rel_path", "vol_uuid"], "l'ordre du Swift");
    for (n, l) in lines.iter_mut().enumerate() {
        let line = |t: &str, c: f64| serde_json::json!({"t": t, "x": 0.1, "y": 0.8, "w": 0.5, "h": 0.1, "c": c});
        l["lines"] = serde_json::json!([line("la sublimation de l'iode violet", if n == 0 { 0.9 } else { 0.5 }), line("illisible", 0.1), {"t": "sans place"}]);
    }
    let mut back: String = lines.iter().map(|l| format!("{l}\n")).collect();
    back += "pas du json\n{\"rel_path\":\"x\",\"vol_uuid\":\"y\",\"page\":100000}\n{\"rel_path\":\"x\",\"vol_uuid\":\"y\",\"page\":1}\n";
    fs::write(jsonl, back).unwrap();
    let o = b.run(&["ocr", "import", jsonl]);
    let told = String::from_utf8(o.stderr).unwrap();
    assert!(String::from_utf8(o.stdout).unwrap().starts_with("2 page(s) imported") && told.contains("1 line(s) ignored") && told.contains("4 invalid"), "{told}");
    assert_eq!(b.json(&["search", "sublimation", "--json"])["total_docs"], 2);
    assert_eq!(b.json(&["search", "illisible", "--json"])["total_docs"], 0);
    assert_eq!(ocr(&[]), (0, String::new()), "une file vide ne demande pas de modèle");

    assert_eq!(b.json(&["ocr", "requeue", "--json"])["requeued"], 1);
    assert!(b.ok(&["ocr", "requeue", "--no-lines"]).starts_with("0 page(s)"));
}

/// Avec la carte, les modèles (`FOUINE_MODELS`) et les deux programmes à côté de `fouine`. Le scan est
/// celui du corpus ; le silence vient de ffmpeg.
#[test]
#[ignore = "demande les modèles"]
fn lire_et_ecouter_pour_de_vrai() {
    for gpu in ["1", "0"] {
        let b = Bench::new();
        b.put("docs/x.txt", "bonjour");
        fs::copy(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Tests/Fixtures/corpus/notes-scannees.pdf"), b.home().join("docs/scan.pdf")).unwrap();
        assert!(Command::new("ffmpeg").args(["-v", "error", "-f", "lavfi", "-i", "anullsrc=r=16000:cl=mono", "-t", "5"]).arg(b.home().join("docs/muet.wav")).status().unwrap().success());
        b.ok(&["root", "add", b.home().join("docs").to_str().unwrap()]);
        let o = b.command(&["index", "--with-ocr"]).env("FOUINE_GPU", gpu).output().unwrap();
        let told = String::from_utf8(o.stdout).unwrap();
        let on = if cfg!(target_os = "macos") { "text reader of macOS" } else if gpu == "1" { "graphics card" } else { "processor" };
        assert!(o.status.success() && told.contains(on), "{told} {}", String::from_utf8_lossy(&o.stderr));
        let found = b.json(&["search", "rendement recristallisation", "--json"]);
        assert_eq!(found["total_docs"], 1, "{found}");
        let s = b.json(&["status", "--json"]);
        assert_eq!((&s["ocr_queue_len"], &s["docs_skipped"]), (&0.into(), &1.into()), "un silence n'a rien à chercher");
    }
}

/// `fouined`, construit à côté de `fouine` : Cargo ne bâtit pas le programme d'une autre caisse.
fn fouined() -> PathBuf {
    let built = Command::new(env!("CARGO")).args(["build", "-q", "-p", "fouine-daemon"]).current_dir(env!("CARGO_MANIFEST_DIR"))
        .stdout(Stdio::null()).stderr(Stdio::null()).status().unwrap();
    assert!(built.success());
    let p = Path::new(env!("CARGO_BIN_EXE_fouine")).with_file_name("fouined");
    assert!(p.is_file(), "{p:?}");
    p.canonicalize().unwrap()
}

struct Running(std::process::Child);
impl Drop for Running { fn drop(&mut self) { let _ = self.0.kill(); let _ = self.0.wait(); } }

#[test]
fn le_demon_fait_le_travail_des_commandes() {
    let b = Bench::new();
    b.put("Cours/gaz.txt", TEXT);
    b.put("Cours/notes.log", TEXT);
    let c = b.command(&[]);
    let daemon = Command::new(fouined()).envs(c.get_envs().filter_map(|(k, v)| Some((k, v?)))).stderr(Stdio::null()).spawn().unwrap();
    let _daemon = Running(daemon);
    let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while b.json(&["daemon", "status", "--json"])["running"] != true {
        assert!(std::time::Instant::now() < end);
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(b.ok(&["root", "add", b.home().join("Cours").to_str().unwrap()]).contains("fouined is indexing it"));
    assert!(b.ok(&["index"]).contains("[Cours] seen 2"));
    assert_eq!(b.json(&["search", "azote", "--json"])["total_docs"], 2);
    b.ok(&["root", "ignore", "add", "Cours", "*.log"]);
    b.ok(&["index"]);
    assert_eq!(b.json(&["search", "azote", "--json"])["total_docs"], 1);
    assert_eq!(b.json(&["status", "--json"])["agent"]["stale"], false);
    assert_eq!(b.refused(&["names", "--update"]).0, 64);
    b.ok(&["root", "remove", "Cours", "--purge"]);
    assert_eq!(b.json(&["list", "--json"])["total"], 0);
    // Un démon figé : les sondes rendent la main en une demi-seconde, l'état écrit en base fait foi.
    let pid = _daemon.0.id().to_string();
    assert!(Command::new("kill").args(["-STOP", &pid]).status().unwrap().success());
    let start = std::time::Instant::now();
    let d = b.json(&["daemon", "status", "--json"]);
    assert_eq!((&d["running"], &d["answering"]), (&true.into(), &false.into()), "{d}");
    assert!(b.ok(&["daemon", "status"]).contains("does not answer"));
    assert!(b.json(&["status", "--json"])["agent"].is_object());
    assert!(b.json(&["doctor", "--json"])["background_agent"].is_object());
    let took = start.elapsed();
    assert!(Command::new("kill").args(["-CONT", &pid]).status().unwrap().success());
    assert!(took < std::time::Duration::from_secs(6), "{took:?}");
}

/// Un faux launchctl, qui note et se souvient de ce qui est chargé : le vrai garderait un agent d'essai.
#[cfg(target_os = "macos")]
#[test]
fn l_agent_s_installe_et_s_enleve() {
    let b = Bench::new();
    let bin = b.dir.path().canonicalize().unwrap().join("outils & co");
    fs::create_dir(&bin).unwrap();
    fs::copy(env!("CARGO_BIN_EXE_fouine"), bin.join("fouine")).unwrap();
    fs::copy(fouined(), bin.join("fouined")).unwrap();
    fs::write(bin.join("launchctl"), "#!/bin/sh\necho \"$@\" >> \"$0.log\"\ncase $1 in\n\
        print) [ -f \"$0.loaded\" ];;\n bootstrap) [ -f \"$0.enabled\" ] || exit 5; touch \"$0.loaded\";;\n\
        enable) touch \"$0.enabled\";;\n bootout) rm \"$0.loaded\";;\nesac\n").unwrap();
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(bin.join("launchctl"), fs::Permissions::from_mode(0o755)).unwrap();
    let ask = |args: &[&str]| {
        let like = b.command(args);
        Command::new(bin.join("fouine")).args(args).envs(like.get_envs().filter_map(|(k, v)| Some((k, v?))))
            .env("PATH", format!("{}:/usr/bin:/bin", bin.display())).output().unwrap()
    };
    let run = |args: &[&str]| { let o = ask(args); assert!(o.status.success(), "{o:?}"); String::from_utf8(o.stdout).unwrap() };
    let took = || { let l = fs::read_to_string(bin.join("launchctl.log")).unwrap_or_default(); let _ = fs::remove_file(bin.join("launchctl.log")); l };
    let agent = b.home().join("Library/LaunchAgents/io.github.basedpolymer.fouined.plist");
    assert!(run(&["daemon", "install", "--print"]).starts_with("<?xml") && !agent.exists() && took().is_empty());
    assert_eq!(ask(&["daemon", "uninstall"]).status.code(), Some(64));

    // Désactivé un jour à la main : launchd refuse, on le réactive.
    run(&["daemon", "install"]);
    let read = |key: &str| {
        let o = Command::new("/usr/bin/plutil").args(["-extract", key, "raw", "-o", "-"]).arg(&agent).output().unwrap();
        assert!(o.status.success(), "{key}: {o:?}");
        String::from_utf8(o.stdout).unwrap().trim_end().to_owned()
    };
    assert_eq!(read("ProgramArguments.0"), bin.join("fouined").to_str().unwrap(), "le voisin de fouine, esperluette comprise");
    assert_eq!(read("EnvironmentVariables.FOUINE_DB"), b.db().to_str().unwrap());
    assert_eq!((read("RunAtLoad"), read("KeepAlive.SuccessfulExit"), read("ThrottleInterval")), ("true".into(), "false".into(), "60".into()));
    assert_eq!(read("AssociatedBundleIdentifiers.0"), "io.github.basedpolymer.fouine");
    let words = |log: String| log.lines().map(|l| l.split(' ').next().unwrap().to_owned()).collect::<Vec<_>>();
    assert_eq!(words(took()), ["print", "bootstrap", "enable", "bootstrap"]);
    assert!(run(&["daemon", "status"]).contains("launchctl kickstart gui/"));
    // Une mise à jour : l'ancien part avant que le nouveau vienne.
    run(&["daemon", "install"]);
    assert_eq!(words(took()), ["print", "bootout", "print", "bootstrap"]);
    run(&["daemon", "uninstall"]);
    assert_eq!(words(took()), ["print", "bootout", "print"]);
    assert!(!agent.exists());
}

#[cfg(target_os = "linux")]
#[test]
fn l_unite_s_installe_et_s_enleve() {
    let b = Bench::new();
    let bin = b.dir.path().join("outils");
    fs::create_dir(&bin).unwrap();
    // `fouine` cherche `fouined` à côté de lui : une copie des deux, et un faux systemctl qui note.
    fs::copy(env!("CARGO_BIN_EXE_fouine"), bin.join("fouine")).unwrap();
    fs::copy(fouined(), bin.join("fouined")).unwrap();
    fs::write(bin.join("systemctl"), "#!/bin/sh\necho \"$@\" >> \"$0.log\"\n").unwrap();
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(bin.join("systemctl"), fs::Permissions::from_mode(0o755)).unwrap();
    let run = |args: &[&str]| {
        let like = b.command(args);
        let o = Command::new(bin.join("fouine")).args(args).envs(like.get_envs().filter_map(|(k, v)| Some((k, v?))))
            .env("PATH", format!("{}:/usr/bin:/bin", bin.display())).output().unwrap();
        assert!(o.status.success(), "{o:?}");
        String::from_utf8(o.stdout).unwrap()
    };
    let unit = b.dir.path().join("config/systemd/user/fouined.service");
    assert!(run(&["daemon", "install", "--print"]).contains("ExecStart=\"") && !unit.exists() && !bin.join("systemctl.log").exists());
    run(&["daemon", "install"]);
    let text = fs::read_to_string(&unit).unwrap();
    assert!(text.contains("/outils/fouined\"\n") && text.contains("Environment=\"FOUINE_DB=/"), "{text}");
    run(&["daemon", "uninstall"]);
    assert!(!unit.exists());
    let asked = fs::read_to_string(bin.join("systemctl.log")).unwrap();
    assert!(asked.lines().all(|l| l.starts_with("--user ")) && asked.contains("enable fouined.service") && asked.contains("disable --now"), "{asked}");

    // L'unité du paquet, pour ce même programme : on l'active sans en écrire de copie.
    let shared = b.dir.path().join("partage");
    fs::create_dir_all(shared.join("systemd/user")).unwrap();
    let program = bin.canonicalize().unwrap().join("fouined");
    fs::write(shared.join("systemd/user/fouined.service"), format!("[Service]\nExecStart={}\n", program.display())).unwrap();
    let packaged = |args: &[&str]| {
        let like = b.command(args);
        let o = Command::new(bin.join("fouine")).args(args).envs(like.get_envs().filter_map(|(k, v)| Some((k, v?))))
            .env_remove("FOUINE_DB").env_remove("FOUINE_PDFIUM").env("HOME", b.home()).env("XDG_DATA_HOME", b.dir.path().join("donnees")).env("XDG_DATA_DIRS", &shared).env("PATH", format!("{}:/usr/bin:/bin", bin.display())).output().unwrap();
        assert!(o.status.success(), "{o:?}");
        String::from_utf8(o.stdout).unwrap()
    };
    assert!(packaged(&["daemon", "install", "--print"]).contains("(installed with Fouine)"));
    fs::remove_file(bin.join("systemctl.log")).unwrap();
    packaged(&["daemon", "install"]);
    assert!(!unit.exists(), "aucune copie dans ~/.config");
    assert!(fs::read_to_string(bin.join("systemctl.log")).unwrap().contains("enable fouined.service"));
    packaged(&["daemon", "uninstall"]);
    assert!(shared.join("systemd/user/fouined.service").exists(), "celle du paquet reste");
}

/// Un programme qu'on vient d'écrire se lance une fois qu'aucun processus ne le tient plus ouvert en
/// écriture : un essai voisin qui lance un enfant à ce moment lui prête le descripteur jusqu'à son
/// exec (« Text file busy », vu sous charge). Lancé sans argument, chacun ici ne fait rien de mal.
#[cfg(target_os = "linux")]
fn pret(programme: &Path) {
    for _ in 0..200 {
        match Command::new(programme).stdout(Stdio::null()).stderr(Stdio::null()).status() {
            Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy => std::thread::sleep(std::time::Duration::from_millis(10)),
            _ => return,
        }
    }
    panic!("{} reste occupé", programme.display());
}

/// Sur le Mac, `open` choisit l'application ; aucune ne reçoit la page.
#[cfg(target_os = "macos")]
#[test]
fn ouvrir_dans_son_application() {
    let b = Bench::new();
    b.put("Cours/a b.pdf", "x");
    let open = |args: &[&str]| b.ok(&[&["open"], args, &["--print"]].concat()).lines().map(str::to_owned).collect::<Vec<_>>();
    let path = b.home().join("Cours/a b.pdf").to_str().unwrap().to_owned();
    let p = path.as_str();
    assert_eq!(open(&[p]), ["open", p]);
    assert_eq!(open(&[p, "--folder"]), ["open", "-R", p]);
    assert_eq!(open(&[&format!("fouine://open?path={}&page=4", p.replace(' ', "%20"))]).last().unwrap(), p);
    assert_eq!(b.refused(&["open", "/nulle/part"]).0, 64);
    assert_eq!(b.refused(&["open", "https://exemple.org"]).0, 64);
    // Une recherche va au paquet qui contient la commande.
    let bundle = b.dir.path().canonicalize().unwrap().join("Essai.app");
    fs::create_dir_all(bundle.join("Contents/Helpers")).unwrap();
    fs::copy(env!("CARGO_BIN_EXE_fouine"), bundle.join("Contents/Helpers/fouine")).unwrap();
    let o = Command::new(bundle.join("Contents/Helpers/fouine")).args(["open", "fouine://search?q=azote", "--print"]).output().unwrap();
    assert_eq!(String::from_utf8(o.stdout).unwrap(), format!("open\n-a\n{}\nfouine://search?q=azote\n", bundle.display()));
}

#[cfg(target_os = "linux")]
#[test]
fn ouvrir_a_la_bonne_page() {
    let b = Bench::new();
    b.put("Cours/a b.pdf", "x");
    b.put("Cours/cours.mp3", "x");
    let bin = b.dir.path().join("outils");
    let apps = b.dir.path().join("partage/applications");
    fs::create_dir_all(&bin).unwrap();
    fs::create_dir_all(apps.join("org/kde")).unwrap();
    use std::os::unix::fs::PermissionsExt;
    let tool = |name: &str, script: &str| {
        fs::write(bin.join(name), format!("#!/bin/sh\n{script}\n")).unwrap();
        fs::set_permissions(bin.join(name), fs::Permissions::from_mode(0o755)).unwrap();
        pret(&bin.join(name));
    };
    // Des lecteurs installés pour de faux, comme leurs paquets les décrivent.
    for (file, exec) in [("okularApplication_pdf.desktop", "okular %U"), ("org/kde/papers.desktop", "papers %U"),
                         ("org.gnome.Evince.desktop", "/usr/bin/flatpak run --branch=stable --command=evince --file-forwarding org.gnome.Evince @@u %U @@"),
                         ("com.google.Chrome.desktop", "/usr/bin/google-chrome-stable %U"), ("mpv.desktop", "mpv --player-operation-mode=pseudo-gui -- %U")] {
        fs::write(apps.join(file), format!("[Desktop Entry]\nType=Application\nName=X\nExec={exec}\n[Desktop Action New]\nExec=autre\n")).unwrap();
    }
    tool("busctl", "case \"$*\" in *NameHasOwner*) echo 'b false';; *ListActivatableNames*) echo 'as 1 \"org.freedesktop.FileManager1\"';; *) exit 1;; esac");
    let open = |desktop: &str, args: &[&str]| {
        tool("xdg-mime", &format!("[ $2 = filetype ] && echo application/pdf || echo {desktop}"));
        let o = b.command(&["open"]).args(args).arg("--print").env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
            .env("XDG_DATA_DIRS", b.dir.path().join("partage")).env("XDG_DATA_HOME", b.dir.path().join("rien")).output().unwrap();
        String::from_utf8(o.stdout).unwrap().lines().map(str::to_owned).collect::<Vec<_>>()
    };
    let path = b.home().join("Cours/a b.pdf").to_str().unwrap().to_owned();
    let p = path.as_str();
    assert_eq!(open("okularApplication_pdf.desktop", &[p, "--page", "12"]), ["okular", "--page", "12", p]);
    assert_eq!(open("org.kde.papers.desktop", &[p, "--page", "12"]), ["papers", "--page-index=12", p]);
    let flatpak = open("org.gnome.Evince.desktop", &[p, "--page", "3"]);
    assert_eq!(flatpak[flatpak.len() - 5..], ["org.gnome.Evince", "--page-index=3", "@@u", p, "@@"]);
    let chrome = open("com.google.Chrome.desktop", &[p, "--page", "12"]);
    assert!(chrome[0] == "/usr/bin/google-chrome-stable" && chrome[1].starts_with("file:///") && chrome[1].ends_with("/a%20b.pdf#page=12"), "{chrome:?}");
    let sound = b.home().join("Cours/cours.mp3").to_str().unwrap().to_owned();
    assert_eq!(open("mpv.desktop", &[&sound, "--time", "90"]), ["mpv", "--player-operation-mode=pseudo-gui", "--start=90", "--", &sound]);
    assert_eq!(open("inconnu.desktop", &[p, "--page", "12"]), ["xdg-open", p]);
    assert_eq!(open("okularApplication_pdf.desktop", &[p]), ["xdg-open", p]);
    // Un lien : la page qu'il porte, celle de la commande d'abord.
    let link = format!("fouine://open?path={}&page=4&q=gaz", p.replace(' ', "%20"));
    assert_eq!(open("okularApplication_pdf.desktop", &[&link]), ["okular", "--page", "4", p]);
    assert_eq!(open("okularApplication_pdf.desktop", &[&link, "--page", "5"])[2], "5");
    let shown = open("x", &[p, "--folder"]);
    assert_eq!(shown[..7], ["busctl", "--user", "call", "org.freedesktop.FileManager1", "/org/freedesktop/FileManager1", "org.freedesktop.FileManager1", "ShowItems"]);
    assert!(shown[9].ends_with("/Cours/a%20b.pdf") && shown[10].is_empty(), "{shown:?}");
    tool("busctl", "exit 1");
    assert_eq!(open("x", &[p, "--folder"])[1], b.home().join("Cours").to_str().unwrap());
    assert_eq!(b.refused(&["open", "/nulle/part"]).0, 64);
    assert_eq!(b.refused(&["open", "https://exemple.org"]).0, 64);
    // Une recherche s'ouvre dans l'application installée à côté de la commande.
    fs::copy(env!("CARGO_BIN_EXE_fouine"), bin.join("fouine")).unwrap();
    pret(&bin.join("fouine"));
    tool("fouine-app", "exit 0");
    let like = b.command(&[]);
    let o = Command::new(bin.join("fouine")).args(["open", "fouine://search?q=azote%20liquide", "--print"])
        .envs(like.get_envs().filter_map(|(k, v)| Some((k, v?)))).output().unwrap();
    assert_eq!(String::from_utf8(o.stdout).unwrap(), format!("{}\nazote liquide\n", bin.join("fouine-app").canonicalize().unwrap().display()));
}

#[test]
fn les_notes_d_autres_applications() {
    let b = Bench::new();
    b.put("docs/a.txt", TEXT);
    b.ok(&["root", "add", b.home().join("docs").to_str().unwrap()]);
    let list = b.json(&["sources", "list", "--json"]);
    let ids: Vec<_> = list["sources"].as_array().unwrap().iter().map(|s| s["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["notes", "bear", "anki"]);
    let mac = cfg!(target_os = "macos");
    assert_eq!((&list["sources"][0]["available"], &list["sources"][2]["present"]), (&mac.into(), &false.into()));
    assert_eq!(b.ok(&["sources"]).contains("not available on this system"), !mac);
    let (anki, notes) = if mac { ("Anki: not installed on this Mac", "Apple Notes: not installed on this Mac") }
        else { ("Anki: not installed on this computer", "Apple Notes: not available on this system") };
    for (name, says) in [("anki", anki), ("notes", notes)] {
        let (code, why) = b.refused(&["sources", "enable", name]);
        assert!(code == 1 && why.contains(says) && why.contains("Setting left unchanged."), "{name}: {code} {why}");
    }
    assert_eq!(b.json(&["config", "get", "sources.anki", "--json"])["value"], "false");
    assert_eq!(b.refused(&["sources", "enable", "evernote"]).0, 64);
    assert!(b.ok(&["sources", "sync"]).starts_with("no application source enabled"));
    assert_eq!(b.ok(&["sources", "disable", "anki"]), "Anki: disabled, 0 copied note(s) deleted\n");
}
