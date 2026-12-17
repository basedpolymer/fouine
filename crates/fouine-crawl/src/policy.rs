//! Ce qu'un dossier a le droit d'être avant de devenir une racine.
//! Le dossier personnel entier est permis : caches et secrets sont écartés au parcours.
use crate::exclusions;
use fouine_core::paths;
use std::path::{Path, PathBuf};

/// Arbres du système : des centaines de milliers d'entrées, aucun document.
const SYSTEM: &[&str] = if cfg!(target_os = "macos") { &["/System", "/Library", "/Applications"] } else {
    &["/proc", "/sys", "/dev", "/boot", "/usr", "/etc", "/bin", "/sbin", "/lib", "/lib32", "/lib64", "/nix", "/snap",
      "/lost+found", "/var", "/run"]
};
/// Montages de disques et dossiers personnels rangés sous un arbre du système.
const ALLOWED: &[&str] = &["/run/media", "/var/home", "/var/mnt", "/var/media", "/var/srv"];

/// Le chemin réel à inscrire, ou la raison du refus, en anglais.
pub fn check(path: &Path) -> Result<PathBuf, String> { check_in(path, &paths::home()) }

fn check_in(path: &Path, home: &Path) -> Result<PathBuf, String> {
    let shown = display_in(path, home);
    let real = path.canonicalize().map_err(|e| match e.kind() {
        std::io::ErrorKind::PermissionDenied => format!("“{shown}” is not readable by Fouine (file permissions)."),
        _ => format!("“{shown}” cannot be found (folder moved, renamed or deleted)."),
    })?;
    if !real.is_dir() { return Err(format!("“{shown}” is a file, not a folder. Choose the folder that contains it.")) }
    if real == Path::new("/") {
        return Err("The whole disk cannot be a root: Fouine would index the system and the caches. Choose your home \
                    folder or a folder of documents.".into());
    }
    let inside = |trees: &[&str]| trees.iter().find(|t| real.starts_with(t)).copied();
    if let Some(tree) = inside(SYSTEM).filter(|_| !ALLOWED.iter().any(|a| real.starts_with(a) && real != Path::new(a))) {
        return Err(format!("“{tree}” is a system folder: it holds no documents to index."));
    }
    if cfg!(target_os = "macos") && real.starts_with(home.join("Library")) {
        return Err("“~/Library” is a system folder: it holds no documents to index.".into());
    }
    if exclusions::is_secret_path(&real, true) {
        return Err(format!("“{shown}” holds keys, passwords or a browser profile: Fouine never reads those."));
    }
    match std::fs::read_dir(&real) {
        Ok(_) => Ok(real),
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied =>
            Err(format!("“{shown}” is not readable by Fouine (file permissions).")),
        Err(e) => Err(format!("“{shown}” is not readable: {e}")),
    }
}

/// `~/Cours` plutôt que `/home/moi/Cours`.
pub fn display(path: &Path) -> String { display_in(path, &paths::home()) }

fn display_in(path: &Path, home: &Path) -> String {
    match path.strip_prefix(home) {
        Ok(r) if r.as_os_str().is_empty() => "~".into(),
        Ok(r) => format!("~/{}", r.display()),
        Err(_) => path.display().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn racines_permises_et_refusees() {
        let d = tempfile::tempdir().unwrap();
        let home = d.path().canonicalize().unwrap();
        for s in ["Cours", ".ssh", ".config/google-chrome/Default", ".notes"] { std::fs::create_dir_all(home.join(s)).unwrap(); }
        std::fs::write(home.join("a.txt"), "x").unwrap();
        let ok = |s: &str| check_in(&home.join(s), &home);
        assert!(check_in(&home, &home).is_ok() && ok("Cours").is_ok() && ok(".notes").is_ok());
        for (s, why) in [(".ssh", "never reads"), (".config/google-chrome/Default", "never reads"), ("a.txt", "is a file"),
                         ("absent", "cannot be found")] {
            assert!(ok(s).unwrap_err().contains(why), "{s}");
        }
        assert!(check(Path::new("/")).is_err() && check(Path::new("/usr/share")).unwrap_err().contains("“/usr”"));
        // Un lien vers un secret ne le contourne pas.
        std::os::unix::fs::symlink(home.join(".ssh"), home.join("lien")).unwrap();
        assert!(ok("lien").is_err());
    }
}
