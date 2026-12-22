//! Ce que Fouine n'indexe jamais, sans réglage : secrets, système, caches, dépendances, paquets.
//!
//! Tout se décide sur des NOMS en minuscules, et sur la liste des voisins d'un dossier : un
//! profil de navigateur ou un environnement Python se reconnaît à ce qu'il contient, où qu'il
//! soit rangé. Les secrets passent en premier : ils valent même sous une racine désignée.
use std::fs::File;
use std::io::Read;
use std::path::{Component, Path};

/// Pourquoi une entrée est laissée de côté. L'ordre est celui de l'affichage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(usize)]
pub enum Rule {
    Secret, Hidden, System, Cache, Dependency, Build, Package, User, OtherRoot, Mount, Link, Name, Format,
}

impl Rule {
    pub const ALL: [Self; 13] = [Self::Secret, Self::Hidden, Self::System, Self::Cache, Self::Dependency, Self::Build,
        Self::Package, Self::User, Self::OtherRoot, Self::Mount, Self::Link, Self::Name, Self::Format];

    pub fn name(self) -> &'static str {
        match self {
            Self::Secret => "secret", Self::Hidden => "hidden", Self::System => "system", Self::Cache => "cache",
            Self::Dependency => "dependency", Self::Build => "build", Self::Package => "package", Self::User => "rule",
            Self::OtherRoot => "other-root", Self::Mount => "mount", Self::Link => "link", Self::Name => "name",
            Self::Format => "format",
        }
    }

    pub fn english(self) -> &'static str {
        match self {
            Self::Secret => "keys, passwords and browser profiles are never read",
            Self::Hidden => "hidden files and folders are skipped",
            Self::System => "system file or trash",
            Self::Cache => "cache folder",
            Self::Dependency => "dependencies of a software project",
            Self::Build => "build output of a software project",
            Self::Package => "application, game or library package",
            Self::User => "one of your exclusion rules",
            Self::OtherRoot => "belongs to another indexed folder",
            Self::Mount => "another volume is mounted here: add it as its own folder",
            Self::Link => "symbolic links are not followed",
            Self::Name => "the name is not valid UTF-8",
            Self::Format => "this file type is not indexed",
        }
    }

    /// Compté dans « skipped ». Un fichier caché, un lien ou un format inconnu est la vie normale
    /// d'un dossier, pas une exclusion à signaler.
    pub fn is_reported(self) -> bool { !matches!(self, Self::Hidden | Self::Link | Self::Format | Self::OtherRoot) }
}

/// Le verdict du seul nom (en minuscules) d'une entrée. `parent` : celui de son dossier.
pub fn by_name(lower: &str, is_dir: bool, parent: &str) -> Option<Rule> {
    if is_secret(lower, is_dir, parent) { return Some(Rule::Secret) }
    if matches!(lower, ".ds_store" | ".trashes" | ".trash" | ".temporaryitems" | ".fseventsd" | ".spotlight-v100"
        | ".documentrevisions-v100" | "$recycle.bin" | "system volume information" | "thumbs.db" | "desktop.ini"
        | "lost+found" | ".snapshots")
        || lower.starts_with("._") || lower.starts_with(".trash-") || lower.starts_with(".fuse_hidden")
        || lower.ends_with(".noindex") { return Some(Rule::System) }
    if is_dir && matches!(lower, "node_modules" | ".venv" | "venv" | "__pycache__" | "deriveddata"
        | ".build" | ".tox" | ".npm" | ".cargo" | ".rustup" | ".gradle" | ".m2" | ".git" | ".svn" | ".hg"
        | "jspm_packages") { return Some(Rule::Dependency) }
    if is_dir && matches!(lower, ".cache" | "cache" | "caches" | "code cache" | "gpucache" | "cachestorage" | "cache_data"
        | "cacheddata" | "shadercache" | "dawncache" | "service worker") { return Some(Rule::Cache) }
    // Une bibliothèque de jeux Steam, où qu'elle soit (un disque externe en a souvent une).
    if is_dir && lower == "steamapps" { return Some(Rule::Package) }
    // « ~$rapport.docx » : le témoin qu'Office pose à côté d'un document ouvert, qui en porte
    // l'extension sans en être un.
    if !is_dir && lower.starts_with("~$") { return Some(Rule::System) }
    lower.starts_with('.').then_some(Rule::Hidden)
}

const BROWSERS: &[&str] = &["google-chrome", "google-chrome-beta", "google-chrome-unstable", "chromium", "bravesoftware",
    "vivaldi", "opera", "opera-beta", "microsoft-edge", "microsoft-edge-dev", "thorium", "net.imput.helium", "firefox",
    "google", "arc", "bitwarden", "bitwarden cli", "1password", "keepassxc", "enpass", "gcloud", "gh", "rclone", "op", "signal", "signal-desktop",
    // Leurs dossiers sur le Mac, dans la sauvegarde d'un `~/Library` comme dans le vrai.
    "microsoft edge", "com.operasoftware.opera", "com.operasoftware.operagx", "zen", "librewolf", "thunderbird", "com.apple.tcc"];

fn is_secret(lower: &str, is_dir: bool, parent: &str) -> bool {
    if matches!(lower, ".ssh" | ".gnupg" | ".password-store" | "password-store" | ".pki" | ".aws" | ".azure" | ".kube"
        | ".docker" | ".gcloud" | ".mozilla" | ".librewolf" | ".waterfox" | ".zen" | ".floorp" | ".thunderbird"
        | ".tor-browser" | "tor-browser" | "keyrings" | "keychains" | "kwalletd" | ".bitcoin" | ".electrum" | ".monero"
        | ".age" | ".passage" | "private-keys-v1.d" | "openpgp-revocs.d") { return true }
    if is_dir {
        // Les jetons de session des applications web vivent dans ces bases (des `.log` LevelDB).
        if matches!(lower, "local storage" | "session storage" | "indexeddb" | "leveldb") { return true }
        // `common` : là où snap range la configuration.
        return matches!(parent, ".config" | "config" | "common" | "application support") && BROWSERS.contains(&lower)
            || matches!(ext(lower), "agilekeychain" | "opvault" | "keychain");
    }
    let ext = ext(lower);
    if matches!(ext, "pem" | "ppk" | "p12" | "pfx" | "pkcs12" | "p8" | "jks" | "keystore" | "kdbx" | "kdb" | "kwl"
        | "keychain" | "keychain-db" | "keyring" | "gpg" | "pgp" | "asc" | "agekey" | "ovpn" | "keytab" | "psafe3"
        | "nmconnection" | "tfvars" | "tfstate" | "1pux" | "1pif" | "env") { return true }
    if lower == ".env" || lower.starts_with(".env.") || lower.starts_with(".envrc") { return true }
    // `id_rsa`, `id_ed25519.pub`, `id_ecdsa_sk`, `id_rsa-old`
    if ["id_rsa", "id_dsa", "id_ecdsa", "id_ed25519", "id_xmss"].iter().any(|k| {
        lower.strip_prefix(k).is_some_and(|r| r.is_empty() || r.starts_with(['.', '_', '-']))
    }) { return true }
    if matches!(lower, "credentials" | ".netrc" | "_netrc" | ".pgpass" | "pgpass.conf" | ".git-credentials" | ".npmrc"
        | ".pypirc" | ".htpasswd" | "htpasswd" | "kubeconfig" | "wallet.dat" | "logins.json" | "key3.db" | "key4.db"
        | "login data" | "cookies" | "cookies.sqlite" | "cookies.binarycookies" | "cookies.txt" | "cookies.json" | "master.key" | "shadow"
        | "gshadow" | "authorized_keys" | "known_hosts" | "auth.json" | ".vault-token" | "terraform.tfstate.backup"
        | "application_default_credentials.json" | "rclone.conf" | ".my.cnf" | ".boto" | ".s3cfg") { return true }
    let data = matches!(ext, "json" | "yaml" | "yml" | "toml" | "ini" | "csv" | "xml" | "txt" | "conf" | "cfg" | "properties");
    data && (matches!(stem(lower), "credentials" | "credential" | "secrets" | "secret" | ".secrets")
        || ["client_secret", "client-secret", "service-account", "service_account", "bitwarden_export", "lastpass_export",
            "1password"].iter().any(|p| lower.starts_with(p))
        || ["recovery-codes", "recovery_codes", "recovery codes", "backup-codes", "backup codes"].iter().any(|p| lower.contains(p))
        // Les exports des navigateurs : « Chrome Passwords.csv », « Mots de passe Firefox.csv ».
        || ext == "csv" && (lower.contains("password") || lower.contains("mots de passe") || lower.contains("mot de passe")))
}

/// Un chemin dont un segment est un secret, quel que soit le parcours qui y mène.
pub fn is_secret_path(path: &Path, is_dir: bool) -> bool {
    let names: Vec<String> = path.components().filter_map(|c| match c {
        Component::Normal(n) => Some(n.to_string_lossy().to_lowercase()),
        _ => None,
    }).collect();
    names.iter().enumerate().any(|(i, n)| {
        let parent = if i > 0 { names[i - 1].as_str() } else { "" };
        is_secret(n, is_dir || i + 1 < names.len(), parent)
    })
}

/// `.key` désigne un diaporama Keynote (une archive zip) ou une clé privée : l'en-tête tranche.
/// Illisible, il est tenu pour une clé.
pub fn is_private_key_file(path: &Path) -> bool {
    let mut head = [0u8; 4];
    !File::open(path).and_then(|mut f| f.read_exact(&mut head)).is_ok_and(|()| &head == b"PK\x03\x04")
}

/// Une clé privée collée dans un fichier quelconque : son début le dit (après une BOM ou des blancs).
pub fn starts_like_private_key(head: &[u8]) -> bool {
    let text = String::from_utf8_lossy(head);
    let text = text.trim_start_matches('\u{feff}').trim_start();
    text.starts_with("PuTTY-User-Key-File") || text.starts_with("AGE-SECRET-KEY-")
        || text.strip_prefix("-----BEGIN ").and_then(|r| r.lines().next()).is_some_and(|l| l.contains("PRIVATE KEY"))
}

/// Ce qu'un dossier révèle par les noms qu'il contient.
///
/// Un profil demande DEUX indices de la même famille : un `cookies.sqlite` égaré dans
/// Téléchargements ne doit pas faire disparaître Téléchargements.
#[derive(Debug, Clone, Copy, Default)]
pub struct Markers { firefox: u8, chromium: u8, ssh: u8, gnupg: u8, wine: u8, environment: bool, cache: bool, game: bool, project: bool }

impl Markers {
    pub fn see(&mut self, lower: &str) {
        match lower {
            "key3.db" | "key4.db" | "logins.json" | "cookies.sqlite" | "places.sqlite" | "prefs.js" => self.firefox += 1,
            "login data" | "login data for account" | "local state" | "web data" | "top sites" => self.chromium += 1,
            "authorized_keys" | "known_hosts" | "id_rsa" | "id_ed25519" | "id_ecdsa" => self.ssh += 1,
            "pubring.kbx" | "pubring.gpg" | "secring.gpg" | "trustdb.gpg" | "private-keys-v1.d" => self.gnupg += 1,
            "pyvenv.cfg" | "conda-meta" => self.environment = true,
            "cachedir.tag" => self.cache = true,
            "drive_c" | "system.reg" | "user.reg" | "userdef.reg" => self.wine += 1,
            // Un jeu installé par Heroic ou Legendary (Epic), ou par un installeur GOG.
            ".egstore" => self.game = true,
            n if n.starts_with("goggame-") && n.ends_with(".info") => self.game = true,
            "package.json" | "cargo.toml" | "pom.xml" | "build.gradle" | "build.gradle.kts" | "pyproject.toml"
            | "setup.py" | "go.mod" | "package.swift" | "gemfile" | "composer.json" | ".git" | "cmakelists.txt"
            | "meson.build" | "podfile" | "cartfile" => self.project = true,
            _ => {}
        }
    }
    /// Le dossier entier est à laisser. Une racine désignée passe outre, sauf pour un profil ou un
    /// trousseau. Deux clés ssh égarées en tête d'une racine s'écartent une par une, par leur nom.
    pub fn verdict(self, is_root: bool) -> Option<Rule> {
        if self.firefox.max(self.chromium).max(self.gnupg) >= 2 || self.ssh >= 2 && !is_root { return Some(Rule::Secret) }
        if is_root { return None }
        if self.environment { return Some(Rule::Dependency) }
        // Un préfixe Wine (Lutris, Heroic, Bottles) : tout un Windows, sons et images de jeux compris.
        if self.wine >= 2 || self.game { return Some(Rule::Package) }
        self.cache.then_some(Rule::Cache)
    }
    /// `build` ou `target` sont des noms ordinaires, sauf à côté d'un `package.json`.
    pub fn is_build(self, lower: &str) -> bool {
        self.project && matches!(lower, "dist" | "build" | "out" | "target" | ".next" | ".nuxt" | "coverage" | "vendor" | "pods" | "carthage"
            | "bower_components" | ".pytest_cache" | ".mypy_cache" | ".ruff_cache" | ".dart_tool" | ".terraform"
            | "site-packages" | "__snapshots__")
    }
}

/// Chemins du dossier personnel que seul leur emplacement trahit.
pub fn is_home_dependency(sub_home: &str) -> bool {
    matches!(sub_home, "go/pkg" | "Android/Sdk") || cfg!(target_os = "macos") && sub_home == "Library"
}

/// Dossiers qui SONT un document (un format d'Apple en paquet).
pub fn is_document_package(ext: &str) -> bool { matches!(ext, "rtfd" | "pages" | "numbers" | "key" | "mbox") }

/// Dossiers qui se présentent comme un fichier : on n'y descend pas.
pub fn is_package(ext: &str) -> bool {
    is_document_package(ext) || matches!(ext, "app" | "appex" | "framework" | "bundle" | "plugin" | "kext" | "xpc"
        | "qlgenerator" | "mdimporter" | "prefpane" | "component" | "saver" | "photoslibrary" | "aplibrary"
        | "migratedaperturelibrary" | "musiclibrary" | "tvlibrary" | "imovielibrary" | "theater" | "fcpbundle" | "band"
        | "logicx" | "pkpass" | "xcodeproj" | "xcworkspace" | "xcarchive" | "dsym" | "playground" | "docset"
        | "sparsebundle" | "vmwarevm" | "pvm" | "utm" | "scptd" | "download" | "webhistory")
}

/// Après le dernier point, comme `pathExtension` : rien pour « .profile » ni « v1. ».
pub fn ext(name: &str) -> &str {
    let stem = fouine_core::schema::strip_extension(name);
    if stem.len() == name.len() { "" } else { &name[stem.len() + 1..] }
}
fn stem(name: &str) -> &str { fouine_core::schema::strip_extension(name) }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_par_le_nom() {
        for n in [".env", ".env.local", "prod.env", "id_rsa", "id_ed25519.pub", "id_ecdsa_sk", "id_rsa-old", "serveur.pem",
                  "coffre.kdbx", "credentials.json", "client_secret_123.json", "secrets.yaml", "chrome passwords.csv",
                  "mots de passe firefox.csv", "github-recovery-codes.txt", "cookies.sqlite", "wallet.dat", "bureau.ovpn"] {
            assert_eq!(by_name(n, false, "documents"), Some(Rule::Secret), "{n}");
        }
        for d in [".ssh", ".gnupg", "keyrings", ".password-store", ".mozilla", ".thunderbird", "kwalletd", ".aws"] {
            assert_eq!(by_name(d, true, "x"), Some(Rule::Secret), "{d}");
        }
        assert_eq!(by_name("google-chrome", true, ".config"), Some(Rule::Secret));
        assert_eq!(by_name("chromium", true, "cours"), None);
    }

    #[test]
    fn documents_ordinaires() {
        for n in ["cryptographie rsa.pdf", "id_rsable.txt", "environnement.md", "secrets d'histoire.pdf", "password.pdf",
                  "keys.txt", "présentation.key", "cookies maison.docx", "secretariat.csv", "1password.pdf"] {
            assert_eq!(by_name(n, false, "documents"), None, "{n}");
        }
        for d in ["build", "target", "out", "environment", "secrets de famille", "photos.old"] {
            assert_eq!(by_name(d, true, "documents"), None, "{d}");
        }
    }

    #[test]
    fn chemins_secrets() {
        for (p, dir) in [("/home/a/.ssh/config.txt", false), ("/home/a/.config/google-chrome/Default", true),
                         ("/home/a/.gnupg", true), ("/mnt/sauvegarde/.Mozilla/firefox", true)] {
            assert!(is_secret_path(Path::new(p), dir), "{p}");
        }
        assert!(!is_secret_path(Path::new("/home/a/Documents/Cours"), true));
    }

    /// Les noms du système et des corbeilles, sur tous les disques qu'un Mac ou Windows a touchés.
    #[test]
    fn systeme_corbeilles_et_dependances() {
        for n in [".ds_store", ".trashes", ".temporaryitems", ".fseventsd", ".spotlight-v100", "$recycle.bin", "system volume information",
                  "thumbs.db", "desktop.ini", "._resume.pdf", "._", "._.ds_store", ".noindex", "cache.noindex", "projets.noindex",
                  ".trash", ".trash-1000", ".documentrevisions-v100", "lost+found"] {
            assert_eq!(by_name(n, true, "d"), Some(Rule::System), "{n}");
        }
        for d in ["node_modules", ".venv", "venv", ".build", "deriveddata", ".tox", "__pycache__", ".npm", ".cargo", ".gradle", ".m2",
                  ".git", ".svn", ".hg"] {
            assert_eq!(by_name(d, true, "d"), Some(Rule::Dependency), "{d}");
        }
        assert_eq!(by_name(".cache", true, "d"), Some(Rule::Cache));
        // Le filtre porte sur le nom entier, jamais sur un début ; et un nom de dossier n'exclut pas un fichier.
        for n in ["arnaud - chimie organique.pdf", "notes.md", "td 3.docx", "_underscore.pdf", "desktop.ini.txt", "noindex.txt",
                  "mon-noindex-doc.pdf", "node_modules.md", "pods et casseroles.pdf", "cargo.txt", "venv-notes.md",
                  "carthage - histoire.epub", "node_modules"] {
            assert_eq!(by_name(n, false, "d"), None, "{n}");
        }
        assert_eq!((by_name("~$rapport.docx", false, "d"), by_name("~$archives", true, "d")), (Some(Rule::System), None));
        // Un dossier caché est laissé, sans être compté comme une exclusion.
        assert_eq!(by_name(".hidden-but-fine.txt", false, "d"), Some(Rule::Hidden));
        assert!(!Rule::Hidden.is_reported() && Rule::Dependency.is_reported());
    }

    /// `build`, `Pods` ou `Carthage` ne sont des sorties de construction qu'à côté d'un projet :
    /// un cours sur Carthage reste un cours (le Swift écartait `Pods` et `Carthage` partout).
    #[test]
    fn sorties_de_construction_sous_un_projet_seulement() {
        let mut project = Markers::default();
        assert!(!project.is_build("dist"));
        for marker in ["package.json", "Cargo.toml", "Package.swift", "Gemfile", "pyproject.toml", "go.mod", ".git", "build.gradle.kts"] {
            let mut m = Markers::default();
            m.see(&marker.to_lowercase());
            assert!(m.project, "{marker}");
        }
        project.see("notes.md");
        assert!(!project.project);
        project.see("package.json");
        for d in ["dist", "build", "out", "target", ".next", "coverage", "vendor", "site-packages", "__snapshots__", "pods", "carthage"] {
            assert!(project.is_build(d) && !Markers::default().is_build(d), "{d}");
        }
        assert!(!project.is_build("chimie"));
        assert_eq!(by_name("carthage", true, "histoire"), None);
    }

    #[test]
    fn paquets_et_documents_en_paquet() {
        for e in ["app", "photoslibrary", "musiclibrary", "fcpbundle", "framework", "xcodeproj", "bundle", "kext", "appex", "qlgenerator",
                  "xcarchive", "dsym", "imovielibrary", "band", "logicx", "sparsebundle", "vmwarevm", "pvm", "pages", "key", "numbers", "rtfd"] {
            assert!(is_package(e), "{e}");
        }
        for e in ["", "old", "pdf", "sauvegarde", "2024"] { assert!(!is_package(e), "{e}"); }
        assert!(is_document_package("pages") && !is_document_package("app"));
        assert_eq!((ext("Rapport.pages"), ext(".profile"), ext("v1."), ext("archive.tar.gz")), ("pages", "", "", "gz"));
    }

    /// Un profil se reconnaît à deux indices de la même famille ; un `cookies.sqlite` égaré non.
    #[test]
    fn un_dossier_se_juge_a_ce_qu_il_contient() {
        let seen = |names: &[&str], root: bool| { let mut m = Markers::default(); names.iter().for_each(|n| m.see(n)); m.verdict(root) };
        assert_eq!(seen(&["cookies.sqlite", "facture.pdf"], false), None);
        assert_eq!(seen(&["cookies.sqlite", "places.sqlite"], false), Some(Rule::Secret));
        assert_eq!(seen(&["login data", "web data"], true), Some(Rule::Secret), "même désigné exprès");
        assert_eq!(seen(&["known_hosts", "id_rsa"], false), Some(Rule::Secret));
        assert_eq!(seen(&["known_hosts", "id_rsa"], true), None, "en tête de racine, chaque clé s'écarte par son nom");
        assert_eq!(seen(&["pyvenv.cfg"], false), Some(Rule::Dependency));
        assert_eq!(seen(&["cachedir.tag"], false), Some(Rule::Cache));
        assert_eq!(seen(&["pyvenv.cfg", "cachedir.tag"], true), None);
        assert_eq!(seen(&["drive_c", "system.reg", "user.reg"], false), Some(Rule::Package), "un préfixe Wine");
        assert_eq!(seen(&["drive_c", "notes.md"], false), None, "un seul indice ne suffit pas");
        assert_eq!(seen(&[".egstore", "jeu.exe"], false), Some(Rule::Package));
        assert_eq!(seen(&["goggame-1207658924.info", "start.sh"], false), Some(Rule::Package));
        assert_eq!(seen(&["drive_c", "system.reg"], true), None, "désigné exprès");
        assert_eq!(by_name("steamapps", true, "steamlibrary"), Some(Rule::Package));
        assert_eq!(by_name("steamapps", false, "d"), None);
    }

    #[test]
    fn cle_collee_dans_un_texte() {
        assert!(starts_like_private_key(b"\xef\xbb\xbf\n-----BEGIN OPENSSH PRIVATE KEY-----\nb3Bl"));
        assert!(starts_like_private_key(b"-----BEGIN PGP PRIVATE KEY BLOCK-----\n"));
        assert!(!starts_like_private_key(b"-----BEGIN CERTIFICATE-----\n"));
        assert!(!starts_like_private_key(b"Un cours sur les -----BEGIN RSA PRIVATE KEY-----"));
    }
}
