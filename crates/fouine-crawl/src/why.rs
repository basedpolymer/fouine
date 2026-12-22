//! « Pourquoi ce fichier n'est-il pas dans l'index ? »
use crate::crawl::{Crawler, on_disk};
use crate::exclusions::{self, Markers, Rule};
use crate::walk::{Dir, join};
use fouine_core::{FouineError, Result, RootRecord, local::LocalOnly, volumes};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq)]
pub enum Verdict {
    /// Sous aucune racine active.
    NoRoot,
    /// Écarté à cet endroit. `detail` : la règle de l'utilisateur.
    Excluded { at: PathBuf, rule: Rule, detail: Option<String> },
    /// Une passe le retient ; `rel_path` est sa clé dans la table des documents.
    Kept { root: RootRecord, rel_path: String, is_dir: bool },
}

/// Rejoue sur ce seul chemin les décisions du parcours.
pub fn why(crawler: &Crawler, path: &Path) -> Result<Verdict> {
    let _local = LocalOnly::thread();
    // Le dernier segment n'est pas résolu : un lien symbolique doit être dit tel.
    let unreadable = |e: std::io::Error| FouineError::Usage(format!("{}: {e}", path.display()));
    let parent = match path.parent() { Some(p) if p.as_os_str().is_empty() => Path::new("."), Some(p) => p, None => path };
    let mut real = volumes::real(parent).map_err(unreadable)?;
    match path.file_name() { Some(n) => real.push(n), None => real = volumes::real(path).map_err(unreadable)? }
    let meta = real.symlink_metadata().map_err(unreadable)?;
    // Le Mac ouvre « COURS.PDF » pour « cours.pdf » : l'index garde le nom du disque.
    if cfg!(target_os = "macos") && !meta.is_symlink() { real = volumes::real(&real).map_err(unreadable)?; }

    let all = crawler.store.roots()?;
    let own = all.iter().filter(|r| r.enabled)
        .filter_map(|r| Some((volumes::absolute(&r.vol_uuid, &r.rel_path).ok().map(on_disk).filter(|p| real.starts_with(p))?, r)))
        .max_by_key(|(p, _)| p.as_os_str().len());
    let Some((_, root)) = own else {
        let secret = exclusions::is_secret_path(&real, meta.is_dir());
        return Ok(if secret { Verdict::Excluded { at: real, rule: Rule::Secret, detail: None } } else { Verdict::NoRoot });
    };
    let (place, _) = crawler.place(root, &all)?;
    let scan = place.scan(&crawler.home, crawler.extensions);
    let below: Vec<_> = real.strip_prefix(&place.path).unwrap_or(Path::new("")).components()
        .map(|c| c.as_os_str().to_owned()).collect();
    let (mut dir, mut sub) = (place.path.clone(), String::new());
    for (i, name) in below.iter().enumerate() {
        let markers = markers(&dir);
        if let Some(rule) = markers.verdict(i == 0) { return Ok(Verdict::Excluded { at: dir, rule, detail: None }) }
        let here = dir.join(name);
        let Some(name) = name.to_str() else { return Ok(Verdict::Excluded { at: here, rule: Rule::Name, detail: None }) };
        let kind = here.symlink_metadata().map_err(unreadable)?.file_type();
        let parent = dir.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
        let context = Dir { path: &dir, sub: &sub, lower: &parent, markers };
        let lower = name.to_lowercase();
        if let Some(rule) = scan.judge(&context, name, &lower, kind) {
            let detail = (rule == Rule::User).then(|| scan.ignore.matches(&join(&sub, name), kind.is_dir())
                .map(|e| format!("{} ({})", e.rule, e.source.name()))).flatten();
            return Ok(Verdict::Excluded { at: here, rule, detail });
        }
        sub = join(&sub, name);
        // Un paquet-document est un fichier pour l'index : rien à chercher dedans.
        if kind.is_dir() && i + 1 < below.len() && exclusions::is_package(exclusions::ext(&lower)) {
            return Ok(Verdict::Excluded { at: here, rule: Rule::Package, detail: None });
        }
        dir = here;
    }
    if meta.is_dir() && let Some(rule) = markers(&real).verdict(below.is_empty()) {
        return Ok(Verdict::Excluded { at: real, rule, detail: None });
    }
    Ok(Verdict::Kept { root: root.clone(), rel_path: if root.rel_path.is_empty() { sub } else if sub.is_empty() { root.rel_path.clone() } else { format!("{}/{sub}", root.rel_path) }, is_dir: meta.is_dir() })
}

fn markers(dir: &Path) -> Markers {
    let mut m = Markers::default();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() { m.see(&e.file_name().to_string_lossy().to_lowercase()); }
    m
}
