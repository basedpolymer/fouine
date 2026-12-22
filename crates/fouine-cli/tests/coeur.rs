//! Le cœur vu de la commande : chercher, parcourir, lire, l'état, le diagnostic, l'entretien, les
//! réglages. Le vrai binaire, sur une base et un dossier personnel jetables.
use serde_json::Value;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Command, Output};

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
    fn run_with(&self, args: &[&str], env: &[(&str, &str)]) -> Output {
        let mut c = Command::new(env!("CARGO_BIN_EXE_fouine"));
        c.args(args).env("FOUINE_DB", self.db()).env("HOME", self.home()).current_dir(self.dir.path())
            .env("XDG_RUNTIME_DIR", self.dir.path()).env("XDG_CONFIG_HOME", self.dir.path().join("config"))
            .env_remove("FOUINE_OCR_JOBS").env_remove("FOUINE_PINNED_ROOTS");
        for (k, v) in env { c.env(k, v); }
        c.output().unwrap()
    }
    fn run(&self, args: &[&str]) -> Output { self.run_with(args, &[]) }
    fn ok(&self, args: &[&str]) -> String {
        let o = self.run(args);
        assert!(o.status.success(), "{args:?}: {o:?}");
        String::from_utf8(o.stdout).unwrap()
    }
    fn json(&self, args: &[&str]) -> Value { serde_json::from_str(&self.ok(args)).unwrap() }
    /// Code de sortie, et ce que l'erreur dit.
    fn refused(&self, args: &[&str]) -> (i32, String) {
        let o = self.run(args);
        (o.status.code().unwrap(), String::from_utf8(o.stderr).unwrap())
    }
    /// Un petit fonds de textes, indexé.
    fn indexed() -> Self {
        let b = Self::new();
        b.put("Cours/chimie.txt", "La distillation de l'azote liquide demande une colonne et de la patience, en commun.");
        b.put("Cours/physique.md", "# Thermodynamique\n\nL'enthalpie libre et l'entropie du gaz parfait, en commun.\n");
        b.put("Cours/rapport-azote.txt", "Rapport sur les engrais, en commun.");
        b.put("Cours/casse.doc", "ni OLE, ni RTF, ni OOXML");
        b.put("Cours/photo.png", "trop petite pour être lue");
        b.ok(&["root", "add", b.home().join("Cours").to_str().unwrap()]);
        b.ok(&["index"]);
        b
    }
}

#[test]
fn etat_et_documents_non_lus() {
    let b = Bench::indexed();
    let text = b.ok(&["status"]);
    assert!(text.contains("enabled=true mounted=true readable=true"), "{text}");
    assert!(text.contains("agent       no report published yet — run `fouine doctor`"), "{text}");
    let v = b.json(&["status", "--json"]);
    for k in ["docs_total", "pages_indexed", "db_bytes", "bytes_per_page", "db_path", "docs_without_language", "ocr_queue_len"] {
        assert!(v[k].is_number() || v[k].is_string(), "{k}");
    }
    assert_eq!((v["write_lock"]["status"].as_str(), v["agent"]["known"].as_bool()), (Some("free"), Some(false)));
    assert!(v["disk_space"]["level"].is_string() && v["settings"].as_array().unwrap().len() >= 15);
    assert!(v.get("unreadable").is_none(), "seulement avec --unreadable");
    let v = b.json(&["status", "--json", "--unreadable"]);
    let list = v["unreadable"].as_array().unwrap();
    assert_eq!(v["unreadable_total"], list.len());
    assert_eq!(list.len(), 2);
    let png = list.iter().find(|d| d["ext"] == "png").expect("l'image trop petite est dite");
    assert!(png["path"].as_str().unwrap().ends_with("Cours/photo.png") && png["status"] == "skipped" && png["doc_id"].is_number());
    assert!(list.iter().any(|d| d["ext"] == "doc" && d["status"] == "failed" && d["reason"].as_str().unwrap().contains("format")));
    let text = b.ok(&["status", "--unreadable"]);
    assert!(text.contains("documents not read (2):") && text.contains("photo.png · png · image file below"), "{text}");
}

#[test]
fn diagnostic_et_controle_complet() {
    let b = Bench::indexed();
    let text = b.ok(&["doctor"]);
    for line in ["context tested : CLI", "write lock     : free", "background agent : not installed", "effective read of a file: OK"] {
        assert!(text.contains(line), "{line}: {text}");
    }
    let v = b.json(&["doctor", "--json"]);
    assert_eq!((v["ok"].as_bool(), v["background_agent"]["status"].as_str()), (Some(true), Some("not_registered")));
    assert!(v["background_agent"]["log_last_line"].is_null() && v["external_tools"].is_object() && v["context"].is_string());
    let v = b.json(&["doctor", "--deep", "--json"]);
    let steps: Vec<_> = v["database"]["steps"].as_array().unwrap().iter().map(|s| s["name"].as_str().unwrap().to_owned()).collect();
    assert_eq!(steps, ["quick_check", "docs_fts", "fts5_integrity"]);
    assert!(v["database"]["elapsed_ms"].is_u64() && v["database"]["doc_names"]["consistent"] == true);
    let text = b.ok(&["doctor", "--deep"]);
    assert!(text.starts_with("deep check: reading ") && text.contains(" MB, this can take ~3 s (") && text.contains("step fts5_integrity:"), "{text}");

    // Un dossier disparu : 5, sans parler de permissions ; désactivé, ce n'est plus une panne.
    fs::rename(b.home().join("Cours"), b.home().join("Ailleurs")).unwrap();
    let (code, why) = b.refused(&["doctor"]);
    assert_eq!(code, 5, "{why}");
    assert!(why.contains("folder not found") && !b.ok_lossy(&["doctor"]).contains("what to do"), "{why}");
    b.ok(&["root", "remove", "1"]);
    b.ok(&["doctor"]);
}

impl Bench {
    fn ok_lossy(&self, args: &[&str]) -> String { String::from_utf8(self.run(args).stdout).unwrap() }
}

#[test]
fn sauvegarde_et_entretien() {
    let b = Bench::indexed();
    let copy = b.dir.path().join("ailleurs/copie.db");
    let v = b.json(&["backup", copy.to_str().unwrap(), "--json"]);
    for k in ["destination", "bytes", "elapsed_ms", "quick_check", "fts_integrity"] { assert!(!v[k].is_null(), "{k}"); }
    assert!(v["elapsed_ms"].is_u64() && v["quick_check"] == "ok");
    assert_eq!(fs::metadata(&copy).unwrap().permissions().mode() & 0o777, 0o600);
    // Les refus de la sauvegarde sont des échecs ordinaires (1), pas des pannes de l'index (3).
    let (code, why) = b.refused(&["backup", copy.to_str().unwrap()]);
    assert!(code == 1 && why.contains("already exists") && why.contains("--force"), "{code} {why}");
    let inside = b.db().with_file_name("dedans.db");
    assert_eq!(b.refused(&["backup", inside.to_str().unwrap()]).0, 1);
    let text = b.ok(&["backup", copy.to_str().unwrap(), "--force"]);
    assert!(text.contains("duration      : ") && text.contains(" ms\n"), "{text}");
    // La copie se cherche comme l'original.
    let o = Command::new(env!("CARGO_BIN_EXE_fouine")).args(["search", "distillation", "--json"]).env("FOUINE_DB", &copy)
        .env("HOME", b.home()).env("XDG_RUNTIME_DIR", b.dir.path()).output().unwrap();
    assert_eq!(serde_json::from_slice::<Value>(&o.stdout).unwrap()["total_pages"], 1);

    let v = b.json(&["maintain", "--json"]);
    let steps: Vec<_> = v["steps"].as_array().unwrap().iter().map(|s| s["name"].as_str().unwrap().to_owned()).collect();
    assert_eq!(steps, ["page_fts optimize", "vocab_tri optimize", "PRAGMA optimize", "wal_checkpoint(TRUNCATE)"]);
    assert!(v["total_elapsed_ms"].is_u64() && v.get("ocr_failures_cleared").is_none(), "{v}");
    let text = b.ok(&["maintain", "--vacuum"]);
    assert!(text.contains("VACUUM skipped (use --force to run anyway)"), "{text}");
    let text = b.ok(&["maintain", "--vacuum", "--force"]);
    assert!(text.contains("running VACUUM: estimated gain ") && text.contains("this can take ~1 s...") && text.contains("reclaimed"), "{text}");
    b.ok(&["maintain", "--force"]);
    let v = b.json(&["maintain", "--repair", "--detect-languages", "--json"]);
    assert_eq!(v["ocr_failures_cleared"], 0);
    for k in ["scanned", "determined", "remaining", "languages", "elapsed_ms"] { assert!(!v["language_backfill"][k].is_null(), "{k}"); }
    let text = b.ok(&["maintain", "--redetect-languages"]);
    assert!(text.lines().next().unwrap().contains(" undetermined, "), "{text}");
}

#[test]
fn reglages() {
    let b = Bench::indexed();
    assert_eq!(b.ok(&["config", "set", "ocr.jobs", "99"]), "ocr.jobs = 4 (99 is outside 1–4)\n");
    assert_eq!(b.ok(&["config", "get", "ocr.jobs"]), "4\n");
    let o = b.run_with(&["config", "set", "ocr.jobs", "2"], &[("FOUINE_OCR_JOBS", "1")]);
    assert!(String::from_utf8_lossy(&o.stderr).contains("unset it to see the effect"), "{o:?}");
    let o = b.run_with(&["config", "get", "ocr.jobs"], &[("FOUINE_OCR_JOBS", "1")]);
    assert_eq!((String::from_utf8_lossy(&o.stdout).as_ref(), String::from_utf8_lossy(&o.stderr).trim()), ("1\n", "(environment)"));
    let list = b.json(&["config", "list", "--json"]);
    let jobs = list["settings"].as_array().unwrap().iter().find(|s| s["key"] == "ocr.jobs").unwrap().clone();
    assert_eq!((jobs["source"].as_str(), jobs["value"].as_str(), jobs["min"].as_i64()), (Some("database"), Some("2"), Some(1)));
    assert!(b.ok(&["config", "reset", "ocr.jobs"]).starts_with("ocr.jobs erased — effective value: 4 [default]"));
    let (code, why) = b.refused(&["config", "set", "roots.pinned", "1,99"]);
    assert!(code == 64 && why.contains("no root with id 99") && why.contains("nothing was written"), "{why}");
    assert_eq!(b.ok(&["config", "get", "roots.pinned"]), "\n");
    assert_eq!(b.refused(&["config", "get", "nimporte.quoi"]).0, 64);
    assert_eq!(b.refused(&["config", "set", "agent.requireAC", "peut-être"]).0, 64);
    assert_eq!(b.ok(&["config", "set", "agent.requireAC", "no"]), "agent.requireAC = false\n");
    let (code, why) = b.refused(&["config", "set", "ocr.languages", "fr-FR,zz-ZZ"]);
    assert!(code == 64 && why.contains("unknown: zz-ZZ") && why.contains("nothing was written"), "{why}");
    let (code, why) = b.refused(&["config", "set", "ocr.languages", "fr-FR,hu-HU"]);
    assert!(code == 64 && why.contains("unknown to the speech model") && why.contains(": hu-HU — choose among ar, "), "{why}");
    assert_eq!(b.ok(&["config", "set", "ocr.languages", "fr-fr, en_us"]), "ocr.languages = fr-FR,en-US\n");
    // `JobsCapTests.swift` : hors des bornes, ramené et dit ; dedans, rien n'est dit. Le plafond
    // est à 8 depuis la décision 1 (le Swift : 4).
    assert!(b.ok(&["index", "--jobs", "16"]).contains("--jobs 16 is outside 1–8: 8 used"));
    assert!(b.ok(&["index", "--jobs", "0"]).contains("--jobs 0 is outside 1–8: 1 used"));
    assert!(!b.ok(&["index", "--jobs", "3"]).contains("--jobs"));
}

#[test]
fn lire_une_page() {
    let b = Bench::indexed();
    let found = b.json(&["search", "distillation", "--json"]);
    let id = found["hits"][0]["doc_id"].as_i64().unwrap().to_string();
    let (code, why) = b.refused(&["read", "999", "1"]);
    assert!(code == 64 && why.contains("no document 999 in this index — `fouine list` shows what is indexed"), "{why}");
    let (code, why) = b.refused(&["read", &id, "9"]);
    assert!(code == 64 && why.contains("(it has 1 pages)"), "{why}");
    assert_eq!(b.refused(&["read", &id, "1", "--max-chars", "100"]).0, 64);
    let text = b.ok(&["read", &id, "1", "--max-chars", "200"]);
    assert!(text.starts_with(&format!("[{id}] chimie.txt · p.1/1\nLa distillation")), "{text}");
    let v = b.json(&["read", &id, "1", "--offset", "10", "--json"]);
    assert_eq!((v["doc_id"].as_i64(), v["page"].as_i64(), v["page_count"].as_i64()), (id.parse().ok(), Some(1), Some(1)));
    assert!(v["text"].as_str().unwrap().starts_with("ation de") && v.get("next_offset").is_none() && v.get("source").is_none(), "{v}");
}

#[test]
fn parcourir() {
    let b = Bench::indexed();
    let v = b.json(&["list", "--json"]);
    assert_eq!(v["total"], 5);
    let skipped = b.json(&["list", "--state", "skipped", "--json"]);
    assert_eq!(skipped["documents"][0]["state"], "skipped");
    let text = b.ok(&["list", "--limit", "1", "--order", "path"]);
    assert!(text.contains("casse.doc") && text.ends_with("1 of 5 documents — more: --offset 1\n"), "{text}");
    // `%` et `_` ne sont pas des jokers.
    assert_eq!(b.json(&["list", "--path-contains", "%", "--json"])["total"], 0);
    assert_eq!(b.json(&["list", "--path-contains", "rapport-", "--json"])["total"], 1);
    assert_eq!(b.refused(&["list", "--limit", "501"]).0, 64);
    let (code, why) = b.refused(&["list", "--folder", "Cour"]);
    assert!(code == 64 && why.contains("unknown folder “Cour” — folders in this index: Cours"), "{why}");
}

#[test]
fn chercher_et_ses_options() {
    let b = Bench::indexed();
    let v = b.json(&["search", "azote", "--json"]);
    assert_eq!((v["total_pages"].as_i64(), v["total_docs"].as_i64()), (Some(1), Some(1)));
    let id = v["hits"][0]["doc_id"].to_string();
    assert!(v["documents"][&id]["path"].as_str().unwrap().ends_with("Cours/chimie.txt") && v["documents"][&id]["pages"] == 1);
    assert!(v["elapsed_ms"].is_number() && v.get("next_offset").is_none());
    // L'autre langue : dite, et débrayable.
    assert_eq!(v["also_searched"][0]["also"][0], "nitrogen", "{v}");
    let english = b.json(&["search", "nitrogen", "--json"]);
    assert_eq!((english["total_pages"].as_i64(), &english["hits"][0]["why"]), (Some(1), &serde_json::json!({"kind": "translated", "typed": "nitrogen", "found": "azote"})));
    assert!(b.ok(&["search", "nitrogen"]).contains("also searched: azote"));
    let one = b.json(&["search", "nitrogen", "--no-bilingual", "--fuzzy", "off", "--json"]);
    assert!(one["total_pages"] == 0 && one.get("also_searched").is_none(), "{one}");
    // Le nom du fichier répond aussi, sur sa propre ligne.
    assert_eq!(v["name_matches"].as_array().map(Vec::len), Some(1), "{v}");
    let text = b.ok(&["search", "azote"]);
    assert!(text.starts_with("1 page in 1 document (") && text.contains("file names that match:\n") && text.contains("\npages:\n"), "{text}");
    assert!(b.json(&["search", "texte:azote", "--json"]).get("name_matches").is_none(), "texte: éteint les noms");
    // Les marques et la longueur de l'extrait.
    let v = b.json(&["search", "distillation", "--mark", "brackets", "--snippet-words", "8", "--json"]);
    let snippet = v["hits"][0]["snippet"].as_str().unwrap();
    assert!(snippet.contains("[distillation]") && snippet.split_whitespace().count() <= 9, "{snippet}");
    assert!(!b.json(&["search", "distillation", "--mark", "none", "--json"])["hits"][0]["snippet"].as_str().unwrap().contains('«'));
    // Tranches, facettes, filtres.
    let v = b.json(&["search", "commun", "--limit", "1", "--json"]);
    assert_eq!(v["next_offset"], 1);
    let v = b.json(&["search", "commun", "--facet", "ext", "--json"]);
    assert!(v["facets"]["ext"]["txt"].is_number(), "{v}");
    assert!(b.ok(&["search", "commun", "--facet", "modified_year"]).contains("facet modified_year:"));
    assert_eq!(b.json(&["search", "commun", "--in", &id, "--json"])["total_docs"], 1);
    assert_eq!(b.json(&["search", "commun", "--source", "ocr", "--json"])["total_pages"], 0);
    assert_eq!(b.json(&["search", "commun", "--since", "2999-01-01", "--json"])["total_pages"], 0);
    assert_eq!(b.json(&["search", "commun", "--lang", "und", "--json"])["total_pages"].as_i64().map(|n| n >= 0), Some(true));
    // `nom:` et `chemin:` seuls : les documents eux-mêmes.
    let v = b.json(&["search", "nom:rapport", "--json"]);
    assert_eq!(v["total_docs"], 1, "{v}");
    assert_eq!(b.json(&["search", "chemin:cours -ext:md", "--json"])["total_docs"], 4);
    // Repli sur les orthographes proches, dit.
    let v = b.json(&["search", "distilation", "--json"]);
    assert!(v["fuzzy_fallback"] == true && v["note"].as_str().unwrap().contains("close spellings"), "{v}");
    assert_eq!(b.json(&["search", "distilation", "--fuzzy", "off", "--json"])["total_pages"], 0);
}

#[test]
fn ce_que_la_recherche_refuse() {
    let b = Bench::indexed();
    for (args, needle) in [(&["search", "type:pdf azote"][..], "is not a filter"), (&["search", "azote OR gaz"], "search operator"),
                           (&["search", "abc*"], "prefix too short"), (&["search", "--", "-azote"], "exclusion alone"),
                           (&["search", "folder:Cour azote"], "unknown folder “Cour” — yours are: Cours"),
                           (&["search", "azote", "--lang", "xx"], "unknown language “xx”"),
                           (&["search", "azote", "--in", "4242"], "unknown document id 4242"),
                           (&["search", "azote", "--since", "2026-13-01"], "YYYY-MM-DD"),
                           (&["search", "azote", "--snippet-words", "4"], "4"), (&["search", "azote", "--facet", "rien"], "rien")] {
        let (code, why) = b.refused(args);
        assert!(code == 64 && why.contains(needle), "{args:?}: {code} {why}");
    }
    let (code, why) = b.refused(&["search", "-type:pdf", "réacteur"]);
    assert!(code == 64 && why.contains("fouine search -- '-type:pdf réacteur'"), "{why}");
    // FTS5 brut : sa syntaxe est l'affaire de SQLite.
    assert_eq!(b.refused(&["search", "\"azote", "--raw-fts"]).0, 3);
}

#[test]
fn les_licences_sans_index() {
    let b = Bench::new();
    let text = b.ok(&["licenses"]);
    assert!(text.contains("Fouine Source-Available Licence 1.1") && text.contains("Rust crates, linked"), "{text}");
    assert!(text.contains("\nCopyright (C) 2026 basedpolymer\n"), "décision 33 : le pseudonyme");
    let full = b.ok(&["licenses", "--full"]);
    assert!(full.contains("FOUINE SOURCE-AVAILABLE LICENCE") && full.contains("| serde_json |") && full.contains("Permission is hereby granted"));
    assert!(!b.db().exists());
}

/// Trois pages sans texte, dont deux préliminaires en chiffres romains (`PageLabelTests.swift`).
fn labelled_pdf() -> String {
    let objects = ["<< /Type /Catalog /Pages 2 0 R /PageLabels << /Nums [ 0 << /S /r >> 2 << /S /D /St 1 >> ] >> >>",
                   "<< /Type /Pages /Kids [ 3 0 R 4 0 R 5 0 R ] /Count 3 >>", "<< /Type /Page /Parent 2 0 R /MediaBox [ 0 0 200 200 ] >>",
                   "<< /Type /Page /Parent 2 0 R /MediaBox [ 0 0 200 200 ] >>", "<< /Type /Page /Parent 2 0 R /MediaBox [ 0 0 200 200 ] >>"];
    let (mut out, mut offsets) = (String::from("%PDF-1.4\n"), Vec::new());
    for (i, o) in objects.iter().enumerate() { offsets.push(out.len()); out.push_str(&format!("{} 0 obj\n{o}\nendobj\n", i + 1)); }
    let start = out.len();
    out.push_str(&format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1));
    for o in offsets { out.push_str(&format!("{o:010} 00000 n \n")); }
    out + &format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{start}\n%%EOF\n", objects.len() + 1)
}

/// Le numéro imprimé vient de l'index, rangé à la lecture : le fichier n'est pas rouvert.
#[test]
fn numero_imprime() {
    let b = Bench::new();
    b.put("Livres/livre.pdf", &labelled_pdf());
    b.ok(&["root", "add", b.home().join("Livres").to_str().unwrap()]);
    b.ok(&["index"]);
    let id = b.json(&["list", "--json"])["documents"][0]["doc_id"].as_i64().unwrap();
    fs::remove_file(b.home().join("Livres/livre.pdf")).unwrap();
    let label = |page: &str| b.json(&["read", &id.to_string(), page, "--json"])["page_label"].clone();
    assert_eq!((label("1"), label("3")), ("i".into(), "1".into()));
    let v = b.json(&["read", &id.to_string(), "2", "--context", "1", "--json"]);
    assert_eq!((&v["page_label"], &v["context"][0]["page_label"], &v["context"][1]["page_label"]), (&"ii".into(), &"i".into(), &"1".into()));
    let text = b.ok(&["read", &id.to_string(), "2"]);
    assert!(text.starts_with(&format!("[{id}] livre.pdf · p.2/3 · printed \"ii\"")), "{text}");
}

/// Sous le verrou d'un autre programme : les lectures passent, l'entretien attend son tour
/// (`BrowseRecetteTests`, `MaintenanceRecetteTests`).
#[test]
fn sous_le_verrou_d_un_autre() {
    let b = Bench::indexed();
    let store = fouine_core::Store::open(&b.db()).unwrap();
    let _held = store.write_lock(fouine_core::LockRole::App).unwrap();
    for args in [&["list", "--json"][..], &["search", "azote", "--json"], &["status", "--json"], &["read", "1", "1"]] {
        assert_eq!(b.run(args).status.code(), Some(0), "{args:?}");
    }
    let (code, why) = b.refused(&["maintain"]);
    assert!(code == 3 && why.contains("database locked by another process"), "{code} {why}");
    assert_eq!(b.run(&["ocr"]).status.code(), Some(0), "file vide : rien à écrire, pas d'attente");
}

/// Chaque commande et chaque option de `--help` est dans `docs/cli.md`
/// (`testDocsCliMatchesHelpSubcommandsAndOptions`).
#[test]
fn l_aide_et_la_documentation_s_accordent() {
    let b = Bench::new();
    let doc = fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/cli.md")).unwrap();
    let help = b.ok(&["--help"]);
    let commands: Vec<String> = help.lines().skip_while(|l| !l.starts_with("Commands:")).skip(1).take_while(|l| l.starts_with("  "))
        .filter_map(|l| l.split_whitespace().next()).filter(|c| *c != "help").map(str::to_owned).collect();
    assert!(commands.len() >= 15, "{help}");
    let mut missing = Vec::new();
    for c in &commands {
        if !doc.contains(&format!("fouine {c}")) { missing.push(format!("fouine {c}")); }
        for word in b.ok(&[c, "--help"]).split(|ch: char| !ch.is_alphanumeric() && ch != '-') {
            if word.starts_with("--") && word.len() > 2 && !["--help", "--version"].contains(&word) && !doc.contains(word) {
                missing.push(format!("fouine {c} {word}"));
            }
        }
    }
    assert!(missing.is_empty(), "absent de docs/cli.md : {missing:?}");
}

/// Le signe, le cartouche et les couleurs : dans un terminal seulement (`script` en prête un),
/// jamais dans une sortie redirigée, en JSON ou sous `NO_COLOR`.
#[test]
fn l_identite_ne_parait_que_dans_un_terminal() {
    if !std::path::Path::new("/usr/bin/script").exists() { return }
    let b = Bench::indexed();
    let terminal = |args: &str, env: &[(&str, &str)]| {
        let mut c = Command::new("/usr/bin/script");
        let typed = format!("{} {args}", env!("CARGO_BIN_EXE_fouine"));
        // Celui de BSD prend la commande après le fichier, sans interpréteur.
        if cfg!(target_os = "macos") { c.args(["-q", "/dev/null", "/bin/sh", "-c", &typed]) } else { c.args(["-qec", &typed, "/dev/null"]) };
        c.env("FOUINE_DB", b.db()).env("HOME", b.home())
            .env("XDG_RUNTIME_DIR", b.dir.path()).env("TERM", "xterm-256color").env("COLORTERM", "truecolor").env("COLORFGBG", "15;0")
            .env_remove("NO_COLOR").stdin(std::process::Stdio::null());
        for (k, v) in env { c.env(k, v); }
        // L'entrée fermée, `script` de BSD l'affiche : « ^D », puis de quoi l'effacer.
        String::from_utf8(c.output().unwrap().stdout).unwrap().replace("^D\u{8}\u{8}", "")
    };
    let bare = |s: &str| {
        let (mut out, mut chars) = (String::new(), s.chars());
        while let Some(c) = chars.next() {
            if c != '\x1b' { out.push(c); continue }
            match chars.next() { Some(']') => { for d in chars.by_ref() { if d == '\\' { break } } } _ => { for d in chars.by_ref() { if d.is_ascii_alphabetic() { break } } } }
        }
        out
    };
    let found = terminal("search enthalpie", &[]);
    assert!(found.contains("\x1b[22;38;2;207;174;122m°"), "{found:?}");
    assert!(bare(&found).starts_with("~~(__°>___  1 page, 1 document, "), "{found:?}");
    assert!(bare(&terminal("search zzzzqq", &[])).starts_with("~~(__°>?  no page found, "));
    assert!(bare(&terminal("search 'chr*'", &[])).starts_with("~~(__x>  prefix too short"));
    assert!(bare(&terminal("index", &[])).contains("~~(__-> z z  no document to extract"));
    let version = bare(&terminal("--version", &[]));
    assert!(version.contains("F O U I N E      ~~(__°>") && version.contains(concat!("Martes foina, version ", env!("CARGO_PKG_VERSION"))), "{version}");
    assert_eq!(terminal("-V", &[]).trim(), env!("CARGO_PKG_VERSION"));
    // Fond clair : l'autre or.
    assert!(terminal("search enthalpie", &[("COLORFGBG", "0;15")]).contains("38;2;146;108;51m°"));
    // Rien de tout cela pour un script.
    for (args, env) in [("search enthalpie", &[("NO_COLOR", "1")][..]), ("search enthalpie --json", &[]), ("--version", &[("NO_COLOR", "1")])] {
        let out = terminal(args, env);
        assert!(!out.contains('\x1b') && !out.contains("~~("), "{args}: {out:?}");
    }
    for args in [&["search", "enthalpie"][..], &["--version"], &["list"], &["index"]] {
        let out = b.ok(args);
        assert!(!out.contains('\x1b') && !out.contains("~~("), "{args:?}: {out:?}");
    }
    assert_eq!(b.ok(&["--version"]).trim(), env!("CARGO_PKG_VERSION"));
    let (code, said) = b.refused(&["search", "chr*"]);
    assert!(code == 64 && said.starts_with("error: prefix too short") && !said.contains('\x1b'), "{said}");
}
