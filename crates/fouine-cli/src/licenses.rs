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
    ("PP-OCRv6 models (downloaded on request)", "Apache-2.0", "https://github.com/PaddlePaddle/PaddleOCR"),
    ("Cohere Transcribe 2 models (downloaded on request)", "Apache-2.0", "https://huggingface.co/CohereLabs/cohere-transcribe-2.0"),
];

/// Les licences sous lesquelles chaque caisse liée peut se prendre ; un essai le vérifie.
const FAMILIES: &[&str] = &["MIT", "Apache-2.0", "BSD", "ISC", "Zlib", "BSL", "Unicode", "CC0", "Unlicense", "CDLA-Permissive"];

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
    use serde_json::Value;
    use std::collections::{BTreeSet, HashMap};

    /// Décision 4 : les notices nomment exactement les caisses que les programmes livrés lient,
    /// d'après `Cargo.lock`. En échec : `python3 Tools/rust-licences.py`, puis commiter le fichier.
    #[test]
    fn les_notices_suivent_cargo_lock() {
        let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
        let out = std::process::Command::new(cargo)
            .args(["metadata", "--format-version", "1", "--locked", "--offline", "--filter-platform", "x86_64-unknown-linux-gnu"])
            .current_dir(env!("CARGO_MANIFEST_DIR")).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let meta: Value = serde_json::from_slice(&out.stdout).unwrap();
        let packages: HashMap<&str, &Value> = meta["packages"].as_array().unwrap().iter().map(|p| (p["id"].as_str().unwrap(), p)).collect();
        let deps: HashMap<&str, &Value> = meta["resolve"]["nodes"].as_array().unwrap().iter().map(|n| (n["id"].as_str().unwrap(), &n["deps"])).collect();
        // Comme le script : les dépendances normales des quatre programmes, ni outils de compilation ni essais.
        let mut todo: Vec<&str> = packages.values().filter(|p| p["source"].is_null()
            && ["fouine-cli", "fouine-daemon", "fouine-ocr", "fouine-speech"].contains(&p["name"].as_str().unwrap()))
            .map(|p| p["id"].as_str().unwrap()).collect();
        let mut seen = BTreeSet::new();
        while let Some(id) = todo.pop() {
            if !seen.insert(id) { continue }
            for d in deps[id].as_array().unwrap() {
                if d["dep_kinds"].as_array().unwrap().iter().any(|k| k["kind"].is_null()) { todo.push(d["pkg"].as_str().unwrap()); }
            }
        }
        let linked: BTreeSet<(String, String)> = seen.iter().map(|id| packages[id]).filter(|p| !p["source"].is_null())
            .map(|p| (p["name"].as_str().unwrap().to_owned(), p["version"].as_str().unwrap().to_owned())).collect();
        let listed: BTreeSet<(String, String)> = super::NOTICES.lines().skip_while(|l| !l.starts_with("| Crate "))
            .skip(2).take_while(|l| l.starts_with("| ")).map(|l| {
                let cells: Vec<&str> = l.split('|').map(str::trim).collect();
                (cells[1].to_owned(), cells[2].to_owned())
            }).collect();
        let missing: Vec<_> = linked.difference(&listed).collect();
        let unlisted: Vec<_> = super::NOTICES.lines().skip_while(|l| !l.starts_with("| Crate ")).skip(2).take_while(|l| l.starts_with("| "))
            .map(|l| l.split('|').map(str::trim).collect::<Vec<_>>()).filter(|c| !usable(c[3])).map(|c| format!("{} ({})", c[1], c[3])).collect();
        assert!(unlisted.is_empty(), "caisses qu'aucune licence de FAMILIES ne couvre : {unlisted:?}");
        let stale: Vec<_> = listed.difference(&linked).collect();
        assert!(missing.is_empty() && stale.is_empty(),
                "Packaging/linux/THIRD_PARTY_LICENSES.md ne suit plus Cargo.lock (python3 Tools/rust-licences.py) — \
                 absentes : {missing:?} ; en trop : {stale:?}");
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
        assert!(usable("Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT") && usable("0BSD OR MIT"));
        assert!(!usable("GPL-3.0") && !usable("MIT AND GPL-2.0") && !usable("see its files") && !usable("MPL-2.0"));
    }
}
