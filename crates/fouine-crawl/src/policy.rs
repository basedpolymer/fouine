//! Ce qu'un dossier a le droit d'être avant de devenir une racine.
//! Le dossier personnel entier est permis : caches et secrets sont écartés au parcours.
use crate::exclusions;
use fouine_core::{PRIVACY_GUIDANCE, paths, volumes};
use std::path::{Path, PathBuf};

/// Arbres du système : des centaines de milliers d'entrées, aucun document.
const SYSTEM: &[&str] = if cfg!(target_os = "macos") {
    &["/System", "/Library", "/Applications", "/usr", "/bin", "/sbin", "/dev", "/cores", "/private/etc", "/private/var"]
} else {
    &["/proc", "/sys", "/dev", "/boot", "/usr", "/etc", "/bin", "/sbin", "/lib", "/lib32", "/lib64", "/nix", "/snap",
      "/lost+found", "/var", "/run"]
};
/// Montages de disques et dossiers personnels rangés sous un arbre du système.
/// `/private/var/folders` : les dossiers temporaires d'une session du Mac.
const ALLOWED: &[&str] = if cfg!(target_os = "macos") { &["/private/var/folders"] } else { &["/run/media", "/var/home", "/var/mnt", "/var/media", "/var/srv"] };

/// Le chemin réel à inscrire, ou la raison du refus, en anglais.
pub fn check(path: &Path) -> Result<PathBuf, String> { check_in(path, &paths::home()) }

fn check_in(path: &Path, home: &Path) -> Result<PathBuf, String> {
    let shown = display_in(path, home);
    let real = volumes::real(path).map_err(|e| match e.kind() {
        std::io::ErrorKind::PermissionDenied => denied(&shown),
        _ => format!("“{shown}” cannot be found (folder moved, renamed or deleted)."),
    })?;
    if !real.is_dir() { return Err(format!("“{shown}” is a file, not a folder. Choose the folder that contains it.")) }
    if real == Path::new("/") {
        return Err("The whole disk cannot be a root: Fouine would index the system and the caches. Choose your home \
                    folder or a folder of documents.".into());
    }
    // Ce qu'il contient se choisit (`/private/tmp`), pas lui.
    if cfg!(target_os = "macos") && real == Path::new("/private") {
        return Err("“/private” is a system folder: it only holds the system's temporary files.".into());
    }
    if let Some(tree) = SYSTEM.iter().find(|t| real.starts_with(t)).filter(|_| !ALLOWED.iter().any(|a| real.starts_with(a) && real != Path::new(a))) {
        return Err(format!("“{}” is a system folder: it holds no documents to index.", tree.strip_prefix("/private").unwrap_or(tree)));
    }
    if let Some((name, id, noun)) = application(&real, home) {
        return Err(format!("“{shown}” is where {name} keeps its data: it cannot be added as a folder. Run `fouine sources enable {id}` \
                            to search your {noun} instead."));
    }
    if cfg!(target_os = "macos") && real.starts_with(volumes::real(home).as_deref().unwrap_or(home).join("Library")) {
        return Err("“~/Library” is a system folder: it holds no documents to index.".into());
    }
    if exclusions::is_secret_path(&real, true) {
        return Err(format!("“{shown}” holds keys, passwords or a browser profile: Fouine never reads those."));
    }
    match std::fs::read_dir(&real) {
        Ok(_) => Ok(real),
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied =>
            Err(denied(&shown)),
        Err(e) => Err(format!("“{shown}” is not readable: {e}")),
    }
}

fn denied(shown: &str) -> String {
    if cfg!(target_os = "macos") { format!("“{shown}” is not readable by Fouine. {PRIVACY_GUIDANCE}") }
    else { format!("“{shown}” is not readable by Fouine (file permissions).") }
}

/// Le dossier de données d'une application que `fouine sources` sait lire, ou un dossier dessous :
/// son nom, l'identifiant de sa source, ce qu'on y cherche.
fn application(path: &Path, home: &Path) -> Option<(&'static str, &'static str, &'static str)> {
    let mut stores: Vec<(PathBuf, (&str, &str, &str))> = if cfg!(target_os = "macos") {
        vec![(home.join("Library/Application Support/Anki2"), ("Anki", "anki", "cards")),
             (home.join("Library/Group Containers/group.com.apple.notes"), ("Apple Notes", "notes", "notes")),
             (home.join("Library/Group Containers/9K33E3U3T4.net.shinyfrog.bear"), ("Bear", "bear", "notes"))]
    } else {
        vec![(home.join(".local/share/Anki2"), ("Anki", "anki", "cards")), (home.join(".var/app/net.ankiweb.Anki"), ("Anki", "anki", "cards"))]
    };
    for var in ["XDG_DATA_HOME", "ANKI_BASE"] {
        let Some(v) = std::env::var_os(var).filter(|v| !v.is_empty()) else { continue };
        let dir = PathBuf::from(v);
        stores.push((if var == "ANKI_BASE" { dir } else { dir.join("Anki2") }, ("Anki", "anki", "cards")));
    }
    stores.into_iter().find(|(store, _)| path.starts_with(store.canonicalize().as_deref().unwrap_or(store))).map(|(_, a)| a)
}

/// Ce qu'il faut dire d'un dossier accepté. Téléchargements a sa propre autorisation sur le Mac, celle
/// qu'on oublie : sans elle, il paraît vide.
pub fn warning(path: &Path) -> Option<&'static str> {
    if !cfg!(target_os = "macos") { return None }
    let downloads = volumes::real(&paths::home().join("Downloads")).ok()?;
    volumes::real(path).ok()?.starts_with(downloads).then_some("The Downloads folder needs a specific macOS permission: if indexing turns up \
        nothing, grant it to Fouine in System Settings ▸ Privacy & Security ▸ Files and Folders.")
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
    const ANKI: &str = if cfg!(target_os = "macos") { "Library/Application Support/Anki2" } else { ".local/share/Anki2" };

    #[cfg(target_os = "macos")]
    #[test]
    fn les_dossiers_du_mac() {
        let d = tempfile::tempdir().unwrap();
        let home = d.path().canonicalize().unwrap();
        for s in ["Library/Mail", "Library/Group Containers/group.com.apple.notes", "Livres"] { std::fs::create_dir_all(home.join(s)).unwrap(); }
        let said = |p: &Path| check_in(p, &home).unwrap_err();
        for (path, tree) in [("/var/db", "“/var”"), ("/etc", "“/etc”"), ("/System/Library", "“/System”"), ("/Applications", "“/Applications”"),
                             ("/usr/local", "“/usr”"), ("/private", "“/private”"), ("/System/Volumes/Data/Library", "“/Library”")] {
            let why = said(Path::new(path));
            assert!(why.starts_with(tree) && why.contains("is a system folder"), "{path} : {why}");
        }
        assert!(check(Path::new("/private/tmp")).is_ok(), "ce que `/private` contient se choisit");
        assert!(check(Path::new("/System/Volumes/Data/Users/Shared")).is_ok_and(|p| p == Path::new("/Users/Shared")));
        assert!(said(&home.join("Library/Mail")).starts_with("“~/Library” is a system folder"));
        assert!(said(&home.join("Library/Group Containers/group.com.apple.notes")).contains("fouine sources enable notes"));
        // Le dossier personnel atteint par un lien (`/var` pour `/private/var`) reste le même.
        let through = d.path().join("lien");
        std::os::unix::fs::symlink(&home, &through).unwrap();
        assert!(check_in(&through.join("Library/Mail"), &through).unwrap_err().contains("system folder"));
        assert!(check_in(&home.join("Livres"), &home).is_ok());
    }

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
        std::fs::create_dir_all(home.join(ANKI).join("Profil 1")).unwrap();
        assert_eq!(ok(&format!("{ANKI}/Profil 1")).unwrap_err(), format!("“~/{ANKI}/Profil 1” is where Anki keeps its data: it cannot be \
            added as a folder. Run `fouine sources enable anki` to search your cards instead."));
        assert_eq!(application(home.join(ANKI).parent().unwrap(), &home), None, "le dossier parent n'est pas celui d'Anki");
        // Un lien vers un secret ne le contourne pas.
        std::os::unix::fs::symlink(home.join(".ssh"), home.join("lien")).unwrap();
        assert!(ok("lien").is_err());
    }

    /// Le dossier d'une application, et ce qu'il contient ; pas son parent, ni un nom qui commence pareil.
    #[test]
    fn le_dossier_d_une_application_et_pas_ses_voisins() {
        let d = tempfile::tempdir().unwrap();
        let home = d.path().canonicalize().unwrap();
        for s in [&format!("{ANKI}/Profil"), &format!("{ANKI}-sauvegarde"), ".var/app/net.ankiweb.Anki/data"] {
            std::fs::create_dir_all(home.join(s)).unwrap();
        }
        let refused = |s: &str| check_in(&home.join(s), &home).err();
        assert!(refused(ANKI).unwrap().contains("fouine sources enable anki"));
        assert!(cfg!(target_os = "macos") || refused(".var/app/net.ankiweb.Anki/data").unwrap().contains("where Anki keeps its data"));
        assert_eq!(application(&home.join(format!("{ANKI}-sauvegarde")), &home), None);
        assert_eq!(application(home.join(ANKI).parent().unwrap(), &home), None);
    }

    /// Les arbres du système, avec leur contenu ; un dossier illisible, avec la raison.
    #[test]
    fn systeme_et_dossier_ferme() {
        for p in ["/proc", "/usr/share/fonts", "/etc", "/var/lib"] {
            if Path::new(p).exists() { assert!(check(Path::new(p)).unwrap_err().contains("is a system folder"), "{p}"); }
        }
        let d = tempfile::tempdir().unwrap();
        if std::os::unix::fs::MetadataExt::uid(&d.path().metadata().unwrap()) == 0 { return }
        let closed = d.path().join("verrouille");
        std::fs::create_dir(&closed).unwrap();
        std::fs::set_permissions(&closed, std::os::unix::fs::PermissionsExt::from_mode(0o000)).unwrap();
        let why = check(&closed).unwrap_err();
        std::fs::set_permissions(&closed, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        assert!(why.contains(if cfg!(target_os = "macos") { "not readable by Fouine. System Settings" } else { "not readable by Fouine (file permissions)" }), "{why}");
        assert_eq!(check(d.path()).unwrap(), d.path().canonicalize().unwrap(), "un dossier temporaire ordinaire passe");
    }
}
