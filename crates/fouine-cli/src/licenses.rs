//! `fouine licenses`. N'ouvre pas la base.
use crate::say;
use clap::Args;
use fouine_core::Result;

#[derive(Args)]
pub struct LicensesArgs { /// Print the full texts
    #[arg(long)] full: bool }

/// Ce que le binaire contient ou charge, et qui demande à être nommé.
const COMPONENTS: &[(&str, &str, &str)] = &[
    ("SQLite", "public domain", "https://sqlite.org"),
    ("PDFium (loaded at run time)", "BSD-3-Clause / Apache-2.0", "https://pdfium.googlesource.com/pdfium"),
    ("ONNX Runtime and Dawn (in fouine-ocr)", "MIT / BSD-3-Clause", "https://onnxruntime.ai"),
    ("oar-ocr (in fouine-ocr)", "Apache-2.0", "https://github.com/GreatV/oar-ocr"),
    ("transcribe.cpp and ggml (in fouine-speech)", "MIT", "https://github.com/handy-computer/transcribe.cpp"),
    ("PP-OCRv6 models (downloaded on request)", "Apache-2.0", "https://github.com/PaddlePaddle/PaddleOCR"),
    ("Cohere Transcribe 2 models (downloaded on request)", "Apache-2.0", "https://huggingface.co/CohereLabs/cohere-transcribe-2.0"),
    ("Rust standard library and crates", "MIT, Apache-2.0, BSD, Zlib or Unicode-3.0 — see Cargo.lock", "https://crates.io"),
];

pub fn licenses(a: LicensesArgs) -> Result<()> {
    say!("Fouine {}\nCopyright (C) 2026 Mathis Demory\nLicence: Fouine Source-Available Licence 1.0 (LicenseRef-Fouine-Source-Available).\n\
          Source:  https://github.com/basedpolymer/fouine\n", env!("CARGO_PKG_VERSION"));
    say!("This program comes with ABSOLUTELY NO WARRANTY, to the extent permitted by law.\nThe source code is available: you may read, \
          compile and modify it for your\nown personal use, or to propose a contribution. You may not redistribute it.\n");
    say!("Third-party components:\n");
    for (name, licence, url) in COMPONENTS { say!("  {name} — {licence}\n    {url}"); }
    if a.full { say!("\n{}", include_str!("../../../LICENSE")); } else { say!("\n(`fouine licenses --full` prints the licence of Fouine)"); }
    Ok(())
}
