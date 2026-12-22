//! `fouine licenses`. N'ouvre pas la base.
use crate::say;
use clap::Args;
use fouine_core::Result;

#[derive(Args)]
pub struct LicensesArgs { /// Print the full texts: the licence of Fouine, then every notice of the components
    #[arg(long)] full: bool }

/// Ce qui est livré à côté des programmes ou téléchargé sur demande : les caisses liées, elles,
/// sont dans le fichier des notices.
const COMPONENTS: &[(&str, &str, &str)] = &[
    ("SQLite (bundled)", "public domain", "https://sqlite.org"),
    ("PDFium (loaded at run time)", "BSD-3-Clause / Apache-2.0", "https://pdfium.googlesource.com/pdfium"),
    ("ONNX Runtime and Dawn (in fouine-ocr)", "MIT / BSD-3-Clause", "https://onnxruntime.ai"),
    ("transcribe.cpp and ggml (in fouine-speech)", "MIT", "https://github.com/handy-computer/transcribe.cpp"),
    ("Inter and IBM Plex Mono fonts (in fouine-app)", "OFL-1.1", "https://github.com/anomalyco/rune"),
    ("New Computer Modern fonts, reduced and renamed (in fouine-app)", "GUST Font License (LPPL 1.3c)", "https://ctan.org/pkg/newcomputermodern"),
    ("French-English term list from Wikidata", "CC0-1.0", "https://www.wikidata.org"),
    ("PP-OCRv6 models (downloaded on request)", "Apache-2.0", "https://github.com/PaddlePaddle/PaddleOCR"),
    ("Cohere Transcribe 2 models (downloaded on request)", "Apache-2.0", "https://huggingface.co/CohereLabs/cohere-transcribe-2.0"),
];

/// Les licences sous lesquelles chaque caisse liée peut se prendre ; un essai le vérifie.
const FAMILIES: &[&str] = &["MIT", "Apache-2.0", "BSD", "ISC", "Zlib", "BSL", "Unicode", "CC0", "Unlicense", "CDLA-Permissive", "OFL"];

/// Écrit par `Tools/rust-licences.py` depuis `Cargo.lock`.
const NOTICES: &str = include_str!("../../../Packaging/linux/THIRD_PARTY_LICENSES.md");

pub fn licenses(a: LicensesArgs) -> Result<()> {
    say!("Fouine {}\nCopyright (C) 2026 basedpolymer\nLicence: Fouine Source-Available Licence 1.1 (LicenseRef-Fouine-Source-Available).\n\
          Source:  https://github.com/basedpolymer/fouine\n", env!("CARGO_PKG_VERSION"));
    say!("This program comes with ABSOLUTELY NO WARRANTY, to the extent permitted by law.\nThe source code is available: you may read, \
          compile and modify it for your\nown personal use, or to propose a contribution. You may not redistribute it.\n");
    say!("Redistributed third-party components:\n");
    for (name, licence, url) in COMPONENTS { say!("  {name} — {licence}\n    {url}"); }
    let crates = NOTICES.lines().filter(|l| l.starts_with("| ") && !l.starts_with("| Crate ")).count();
    say!("  {crates} Rust crates, linked — permissive licences only ({})\n", FAMILIES.join(", "));
    if !a.full {
        say!("Full licence texts: `fouine licenses --full`, or Packaging/linux/THIRD_PARTY_LICENSES.md in the sources.");
        return Ok(());
    }
    say!("─── LICENSE {}\n\n{}", "─".repeat(40), include_str!("../../../LICENSE"));
    say!("─── THIRD_PARTY_LICENSES.md {}\n\n{NOTICES}", "─".repeat(40));
    Ok(())
}

#[cfg(test)]
mod tests {
    #[cfg(target_os = "linux")]
    use serde_json::Value;
    #[cfg(target_os = "linux")]
    use std::collections::{BTreeSet, HashMap, HashSet};

    /// Les lignes d'un tableau des notices, en cellules, d'après sa ligne de titres.
    #[cfg(target_os = "linux")]
    fn table(title: &str) -> Vec<Vec<&'static str>> {
        super::NOTICES.lines().skip_while(|l| !l.starts_with(title)).skip(2).take_while(|l| l.starts_with("| "))
            .map(|l| l.split('|').map(str::trim).collect()).collect()
    }

    /// Décision 4 : les notices couvrent tout ce que pose `Packaging/linux/install.sh` — les
    /// caisses que ses programmes lient d'après `Cargo.lock` (celles prises d'un chemin aussi), le
    /// code natif qu'elles compilent ou lient, les bibliothèques posées à côté. En échec :
    /// `python3 Tools/rust-licences.py`, puis commiter le fichier.
    /// Le paquet de Linux seulement : les caisses propres au Mac n'y sont pas encore nommées.
    #[cfg(target_os = "linux")]
    #[test]
    fn les_notices_couvrent_ce_qui_est_livre() {
        let packaging = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Packaging/linux");
        let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
        let out = std::process::Command::new(cargo)
            .args(["metadata", "--format-version", "1", "--locked", "--offline", "--filter-platform", "x86_64-unknown-linux-gnu"])
            .current_dir(env!("CARGO_MANIFEST_DIR")).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let meta: Value = serde_json::from_slice(&out.stdout).unwrap();
        let ours: HashSet<&str> = meta["workspace_members"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
        let packages: HashMap<&str, &Value> = meta["packages"].as_array().unwrap().iter().map(|p| (p["id"].as_str().unwrap(), p)).collect();
        let deps: HashMap<&str, &Value> = meta["resolve"]["nodes"].as_array().unwrap().iter().map(|n| (n["id"].as_str().unwrap(), &n["deps"])).collect();

        // Ce que pose install.sh dans bin/ et lib/fouine/ : nos programmes, ou du code d'ailleurs.
        let install = std::fs::read_to_string(packaging.join("install.sh")).unwrap();
        let shipped: BTreeSet<&str> = ["$root/bin/", "$root/lib/fouine/"].iter().flat_map(|at| install.split(at).skip(1))
            .map(|rest| rest.split(|c: char| !(c.is_alphanumeric() || "._+-".contains(c))).next().unwrap()).collect();
        let bins: HashMap<&str, &str> = ours.iter().flat_map(|id| packages[id]["targets"].as_array().unwrap().iter()
            .filter(|t| t["kind"].as_array().unwrap().iter().any(|k| k == "bin")).map(move |t| (t["name"].as_str().unwrap(), *id))).collect();
        let programs: Vec<&str> = shipped.iter().copied().filter(|f| bins.contains_key(f)).collect();
        assert!(programs.contains(&"fouine") && programs.contains(&"fouine-app"), "{shipped:?}");
        let header: String = super::NOTICES.lines().take(8).collect();
        let unnamed: Vec<_> = programs.iter().filter(|p| !header.contains(&format!("`{p}`"))).collect();
        assert!(unnamed.is_empty(), "programmes livrés que les notices ne nomment pas : {unnamed:?}");

        // Comme le script : les dépendances normales des programmes, ni outils de compilation ni essais.
        let mut todo: Vec<&str> = programs.iter().map(|p| bins[p]).collect();
        let mut seen = BTreeSet::new();
        while let Some(id) = todo.pop() {
            if !seen.insert(id) { continue }
            for d in deps[id].as_array().unwrap() {
                if d["dep_kinds"].as_array().unwrap().iter().any(|k| k["kind"].is_null()) { todo.push(d["pkg"].as_str().unwrap()); }
            }
        }
        let linked: Vec<&Value> = seen.iter().filter(|id| !ours.contains(*id)).map(|id| packages[id]).collect();
        let named: BTreeSet<(String, String)> = linked.iter()
            .map(|p| (p["name"].as_str().unwrap().to_owned(), p["version"].as_str().unwrap().to_owned())).collect();
        let crates = table("| Crate ");
        let listed: BTreeSet<(String, String)> = crates.iter().map(|c| (c[1].to_owned(), c[2].to_owned())).collect();
        let unlisted: Vec<_> = crates.iter().filter(|c| !usable(c[3])).map(|c| format!("{} ({})", c[1], c[3])).collect();
        assert!(unlisted.is_empty(), "caisses qu'aucune licence de FAMILIES ne couvre : {unlisted:?}");
        let (missing, stale): (Vec<_>, Vec<_>) = (named.difference(&listed).collect(), listed.difference(&named).collect());
        assert!(missing.is_empty() && stale.is_empty(),
                "Packaging/linux/THIRD_PARTY_LICENSES.md ne suit plus Cargo.lock (python3 Tools/rust-licences.py) — \
                 absentes : {missing:?} ; en trop : {stale:?}");

        // Le code natif : chaque clé `links`, chaque bibliothèque livrée a sa ligne, et ses textes.
        let native = table("| Native code ");
        let needed: BTreeSet<&str> = linked.iter().filter_map(|p| p["links"].as_str())
            .chain(shipped.iter().copied().filter(|f| !bins.contains_key(f))).collect();
        let rows: BTreeSet<&str> = native.iter().map(|c| c[1]).collect();
        assert_eq!(needed, rows, "code natif sans notice, ou ligne en trop (NATIVE dans Tools/rust-licences.py)");
        for c in &native {
            let Some(file) = c[4].strip_prefix("`licenses/").and_then(|t| t.split('`').next()) else { continue };
            assert!(packaging.join("licenses").join(file).exists(), "{}: Packaging/linux/licenses/{file} manque", c[1]);
            assert!(super::NOTICES.contains(&format!("### {}: licenses/{file}", c[1])), "{}: textes absents des notices", c[1]);
        }
        // Les textes de PDFium sont ceux de la version que prend le PKGBUILD.
        let pkgbuild = std::fs::read_to_string(packaging.join("PKGBUILD")).unwrap();
        let pdfium = pkgbuild.lines().find_map(|l| l.strip_prefix("_pdfium=")).unwrap();
        assert!(native.iter().any(|c| c[1] == "libpdfium.so" && c[2].contains(&format!("PDFium {pdfium} "))),
                "le PKGBUILD prend PDFium {pdfium} : ses textes sont à reprendre dans Packaging/linux/licenses/pdfium");
    }

    /// Une expression SPDX (`/` vaut OR) est satisfaite si une alternative ne demande que des
    /// licences de la liste imprimée.
    fn usable(expression: &str) -> bool {
        let spaced = expression.replace('/', " OR ").replace('(', " ( ").replace(')', " ) ");
        let tokens: Vec<&str> = spaced.split_whitespace().collect();
        fn any(t: &[&str], i: &mut usize) -> bool {
            let mut ok = all(t, i);
            while t.get(*i) == Some(&"OR") { *i += 1; ok |= all(t, i); }
            ok
        }
        fn all(t: &[&str], i: &mut usize) -> bool {
            let mut ok = one(t, i);
            while t.get(*i) == Some(&"AND") { *i += 1; ok &= one(t, i); }
            ok
        }
        fn one(t: &[&str], i: &mut usize) -> bool {
            let id = t.get(*i).copied().unwrap_or("");
            *i += 1;
            if id == "(" { let ok = any(t, i); *i += 1; return ok }
            if t.get(*i) == Some(&"WITH") { *i += 2; }
            super::FAMILIES.iter().any(|f| id.starts_with(f))
        }
        let mut i = 0;
        any(&tokens, &mut i) && i == tokens.len()
    }

    #[test]
    fn une_expression_spdx_se_lit() {
        assert!(usable("MIT") && usable("Unlicense/MIT") && usable("(MIT OR Apache-2.0) AND Unicode-3.0"));
        assert!(usable("Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT") && usable("0BSD OR MIT") && usable("MIT AND OFL-1.1"));
        assert!(!usable("GPL-3.0") && !usable("MIT AND GPL-2.0") && !usable("see its files") && !usable("MPL-2.0"));
    }
}
