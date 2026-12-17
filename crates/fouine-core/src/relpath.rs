//! Une seule forme Unicode pour les chemins en base : NFC. SQLite compare des octets,
//! et « é » s'écrit de deux façons.
//!
//! Sous Linux, un nom de fichier peut être stocké en NFD et le noyau, lui, ne normalise
//! RIEN : rouvrir le chemin NFC échouerait. Passer par [`resolve`] pour l'ouvrir.
use std::path::{Path, PathBuf};
use unicode_normalization::{UnicodeNormalization, is_nfc};

pub fn normalized(path: &str) -> String {
    if is_nfc(path) { path.to_owned() } else { path.nfc().collect() }
}

/// Le chemin réel d'un `rel_path` de la base : tel quel s'il existe, sinon on cherche,
/// segment par segment, l'entrée dont la forme NFC est la même.
pub fn resolve(mount: &Path, rel: &str) -> PathBuf {
    let direct = mount.join(rel);
    if rel.is_ascii() || direct.symlink_metadata().is_ok() { return direct; }
    let mut at = mount.to_path_buf();
    for seg in rel.split('/') {
        let next = at.join(seg);
        if next.symlink_metadata().is_ok() { at = next; continue; }
        let found = std::fs::read_dir(&at).ok().and_then(|d| {
            d.flatten().find(|e| e.file_name().to_str().is_some_and(|n| normalized(n) == seg))
        });
        match found { Some(e) => at = e.path(), None => return direct }
    }
    at
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn retrouve_un_nom_decompose() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir(d.path().join("e\u{301}te\u{301}")).unwrap();
        std::fs::write(d.path().join("e\u{301}te\u{301}/a.txt"), "x").unwrap();
        let p = resolve(d.path(), "\u{e9}t\u{e9}/a.txt");
        assert_eq!(std::fs::read_to_string(p).unwrap(), "x");
    }
}
