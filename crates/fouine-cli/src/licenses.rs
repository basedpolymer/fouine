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

/// Écrit par `Tools/rust-licences.py` depuis `Cargo.lock`.
const NOTICES: &str = include_str!("../../../Packaging/linux/THIRD_PARTY_LICENSES.md");

pub fn licenses(a: LicensesArgs) -> Result<()> {
    say!("Fouine {}\nCopyright (C) 2026 Mathis Demory\nLicence: Fouine Source-Available Licence 1.1 (LicenseRef-Fouine-Source-Available).\n\
          Source:  https://github.com/basedpolymer/fouine\n", env!("CARGO_PKG_VERSION"));
    say!("This program comes with ABSOLUTELY NO WARRANTY, to the extent permitted by law.\nThe source code is available: you may read, \
          compile and modify it for your\nown personal use, or to propose a contribution. You may not redistribute it.\n");
    say!("Redistributed third-party components:\n");
    for (name, licence, url) in COMPONENTS { say!("  {name} — {licence}\n    {url}"); }
    let crates = NOTICES.lines().filter(|l| l.starts_with("| ") && !l.starts_with("| Crate ")).count();
    say!("  {crates} Rust crates, linked — permissive licences only (MIT, Apache-2.0, BSD, ISC, Zlib, BSL, Unicode, CC0)\n");
    if !a.full {
        say!("Full licence texts: `fouine licenses --full`, or Packaging/linux/THIRD_PARTY_LICENSES.md in the sources.");
        return Ok(());
    }
    say!("─── LICENSE {}\n\n{}", "─".repeat(40), include_str!("../../../LICENSE"));
    say!("─── THIRD_PARTY_LICENSES.md {}\n\n{NOTICES}", "─".repeat(40));
    Ok(())
}
