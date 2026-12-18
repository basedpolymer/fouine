//! Ce que les essais des processus lecteurs partagent.
#![allow(dead_code)] // chaque fichier d'essais n'en prend qu'une part
use std::path::{Path, PathBuf};

pub mod pdf;

/// L'exemple `lire`, que `cargo test` construit avec les tests, sait être un lecteur.
pub fn reader() -> PathBuf {
    let exe = std::env::current_exe().unwrap();
    exe.ancestors().map(|d| d.join("examples/lire")).find(|p| p.is_file()).expect("exemple `lire` construit")
}

/// Un faux lecteur en shell.
pub fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join(name);
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}
