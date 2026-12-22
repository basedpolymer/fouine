//! Du disque à la table des documents : nouveaux, modifiés, déplacés, disparus.
//!
//! Toutes les racines sont parcourues AVANT d'écrire : un document passé d'une racine à l'autre
//! est un déplacement, pas une suppression suivie d'un ajout qui perdrait son OCR.
use crate::exclusions::is_secret_path;
use crate::ignore::{IgnoreRules, StoredRules};
use crate::walk::{Counts, Found, Scan, Walked, mounts_below};
use fouine_core::{CrawlSummary, DocRecord, DocRelocation, DocRow, DocState, FouineError, OcrState, Result, RootRecord,
    Store, local::LocalOnly, paths, relpath, tool, volumes};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Documents par transaction : la recherche reste fluide pendant une première indexation.
const BATCH: usize = 1_000;

pub struct Crawler<'a> {
    pub store: &'a Store,
    pub extensions: &'a BTreeSet<&'static str>,
    pub home: PathBuf,
}

#[derive(Debug)]
pub struct RootCrawl { pub root: RootRecord, pub result: Result<CrawlSummary>, pub counts: Counts, pub warnings: Vec<String> }

/// Une racine prête à être parcourue.
pub(crate) struct Place { pub root: RootRecord, pub path: PathBuf, pub stable_inodes: bool, pub ignore: IgnoreRules,
                          pub others: HashSet<PathBuf>,
                          /// Le seul dossier parcouru, relatif à la racine.
                          pub below: Option<String>,
                          /// Un nuage monté à la demande : lire un fichier le téléchargerait. Le nom du service.
                          pub online: Option<String> }

/// Le motif d'un fichier dont le contenu n'est pas sur le disque. Jamais ouvert : l'ouvrir le
/// ferait télécharger (Swift : `FileResidency`).
pub const NOT_DOWNLOADED: &str = "not downloaded (no data on the disk yet) — it will be indexed once present";

/// Le motif d'un fichier que le Mac laisse voir sans le laisser lire : un réglage, pas un défaut du
/// document. Il se relit dès que le réglage change, ce que ni sa taille ni sa date ne disent.
pub const NOT_ALLOWED: &str = "macOS does not let Fouine read this file (privacy settings or file permissions) — it will be indexed once allowed";

fn online_only(service: &str) -> String {
    format!("online only ({service}): Fouine does not download files — keep a local copy to index it")
}

fn is_offline_reason(why: &str) -> bool { why == NOT_DOWNLOADED || why.starts_with("online only (") }

/// Le chemin tel que le disque l'écrit. Le Mac ouvre « Études » écrit autrement (casse, accents en deux
/// signes), mais FSEvents et le parcours disent le vrai nom : comparés à un autre, rien ne se ressemblerait.
pub(crate) fn on_disk(path: PathBuf) -> PathBuf {
    if cfg!(target_os = "macos") { volumes::real(&path).unwrap_or(path) } else { path }
}

/// Le service d'un montage qui télécharge à la lecture : rclone, onedriver, Google Drive de GNOME…
/// Un partage de réseau local (NFS, SMB, SSH) se lit, comme un disque réseau sur le Mac.
pub fn cloud_mount(fstype: &str, mount: &Path) -> Option<String> {
    // Sur le Mac, un montage ne dit pas quel programme le tient, son nom seulement. Les services d'aujourd'hui
    // passent par le système, qui marque chaque fichier absent (`local::is_dataless`).
    if matches!(fstype, "macfuse" | "osxfuse" | "fuse-t" | "pcloudfs") {
        let name = mount.file_name()?.to_string_lossy().to_lowercase();
        return ["google drive", "googledrive", "gdrive", "pcloud", "onedrive", "dropbox", "mega", "rclone"].into_iter()
            .find(|s| name.starts_with(s)).map(str::to_owned);
    }
    let service = fstype.strip_prefix("fuse.")?;
    let known = ["rclone", "onedriver", "seadrive", "pcloud", "pcloudfs", "gcsfuse", "s3fs", "goofys", "google-drive-ocamlfuse",
                 "megafuse", "mega-fuse", "dropbox", "insync", "geesefs"];
    if known.contains(&service) { return Some(service.into()) }
    // GNOME et KDE montent tout au même endroit : le nom du dossier dit le service.
    if matches!(service, "gvfsd-fuse" | "kio-fuse") {
        let name = mount.file_name()?.to_string_lossy().to_lowercase();
        return ["google-drive", "onedrive", "gdrive"].into_iter().find(|s| name.starts_with(s)).map(str::to_owned);
    }
    None
}

impl Place {
    pub fn scan<'a>(&'a self, home: &'a Path, extensions: &'a BTreeSet<&'static str>) -> Scan<'a> {
        Scan { root: &self.path, home, ignore: &self.ignore, extensions, other_roots: self.others.clone(),
               mounts: mounts_below(&self.path) }
    }
}

/// La racine ACTIVE la plus profonde qui contient ce chemin : c'est à elle qu'est le document.
pub fn owner<'a>(roots: &'a [RootRecord], vol_uuid: &str, rel_path: &str) -> Option<&'a RootRecord> {
    roots.iter().filter(|r| r.enabled && r.vol_uuid == vol_uuid && under(&r.rel_path, rel_path))
        .max_by_key(|r| r.rel_path.len())
}

fn under(root_rel: &str, rel: &str) -> bool {
    root_rel.is_empty() || rel.strip_prefix(root_rel).is_some_and(|r| r.starts_with('/'))
}

type Identity = (i64, i64, u64);
fn identity(inode: i64, size: i64, mtime: f64) -> Identity { (inode, size, mtime.to_bits()) }

impl<'a> Crawler<'a> {
    pub fn new(store: &'a Store, extensions: &'a BTreeSet<&'static str>) -> Self {
        let home = paths::home();
        Self { store, extensions, home: volumes::real(&home).unwrap_or(home) }
    }

    pub(crate) fn place(&self, root: &RootRecord, all: &[RootRecord]) -> Result<(Place, Vec<String>)> {
        let volume = volumes::mounted().into_iter().filter(|v| v.uuid == root.vol_uuid)
            .min_by_key(|v| v.mount.as_os_str().len())
            .ok_or_else(|| FouineError::VolumeNotMounted { uuid: root.vol_uuid.clone() })?;
        let path = on_disk(volumes::absolute(&root.vol_uuid, &root.rel_path)?);
        if is_secret_path(&path, true) {
            return Err(FouineError::RootUnreadable { path: path.display().to_string(),
                reason: "this folder holds keys, passwords or a browser profile: Fouine never reads those".into() });
        }
        let (stored, warnings) = StoredRules::decode(self.store.ignore_rules_json(root.id)?.as_deref());
        let mut warnings: Vec<_> = warnings.into_iter().map(|w| format!("root “{}”: {w}", root.label)).collect();
        let ignore = IgnoreRules::load(&path, &stored);
        warnings.extend(ignore.warnings.iter().cloned());
        let others = all.iter().filter(|o| o.enabled && o.id != root.id)
            .filter_map(|o| volumes::absolute(&o.vol_uuid, &o.rel_path).ok()).map(on_disk)
            .filter(|p| *p != path && p.starts_with(&path)).collect();
        // Sous GNOME, chaque service est un dossier de `gvfs` : c'est le chemin de la racine qui le nomme.
        let online = cloud_mount(&volume.fstype, &volume.mount)
            .or_else(|| path.strip_prefix(&volume.mount).ok()?.components().next().and_then(|c| cloud_mount(&volume.fstype, c.as_os_str().as_ref())));
        Ok((Place { root: root.clone(), path, stable_inodes: volumes::stable_inodes(&volume.fstype), ignore, others, below: None, online }, warnings))
    }

    /// Cette racine se lit-elle vraiment ?
    pub fn probe(&self, root: &RootRecord) -> Result<()> {
        let _local = LocalOnly::thread();
        let place = self.place(root, &self.store.roots()?)?.0;
        place.scan(&self.home, self.extensions).probe(place.online.is_none())
    }

    /// Parcourt `roots` et met la table à jour. Une racine en échec garde ses documents et
    /// n'empêche pas les autres. `Err` : la base, ou l'arrêt demandé (rien n'est alors écrit).
    pub fn crawl(&self, roots: &[RootRecord], stop: &(dyn Fn() -> bool + Sync)) -> Result<Vec<RootCrawl>> {
        self.crawl_telling(roots, stop, &mut |_| {})
    }

    /// Le même, en disant quelle racine commence : un parcours peut durer, l'application la nomme.
    pub fn crawl_telling(&self, roots: &[RootRecord], stop: &(dyn Fn() -> bool + Sync), starting: &mut dyn FnMut(&RootRecord))
        -> Result<Vec<RootCrawl>> {
        self.crawl_from(roots, None, stop, starting)
    }

    /// Le dossier `dir` de `root` et ce qu'il contient, seulement : un fichier enregistré n'attend
    /// pas le parcours de toute la racine. Un document venu d'un autre dossier y paraît neuf ; la
    /// surveillance réserve donc ce parcours aux changements d'un seul dossier.
    pub fn crawl_below(&self, root: &RootRecord, dir: &Path, stop: &(dyn Fn() -> bool + Sync)) -> Result<RootCrawl> {
        Ok(self.crawl_from(std::slice::from_ref(root), Some(dir), stop, &mut |_| {})?.remove(0))
    }

    fn crawl_from(&self, roots: &[RootRecord], below: Option<&Path>, stop: &(dyn Fn() -> bool + Sync), starting: &mut dyn FnMut(&RootRecord))
        -> Result<Vec<RootCrawl>> {
        let _local = LocalOnly::thread();
        let all = self.store.roots()?;
        let mut out = vec![];
        let mut walked: Vec<(usize, Place, Walked)> = vec![];
        for root in roots {
            starting(root);
            let (mut result, mut counts, mut warnings) = (Ok(CrawlSummary::default()), Counts::default(), vec![]);
            let placed = self.place(root, &all).and_then(|(p, w)| { warnings = w; p.scan(&self.home, self.extensions).probe(p.online.is_none())?; Ok(p) });
            match placed {
                Err(e @ FouineError::Database(_)) => return Err(e),
                Err(e) => result = Err(e),
                Ok(place) => {
                    let scan = place.scan(&self.home, self.extensions);
                    // Hors de la racine, ou la racine elle-même : toute la racine.
                    let sub = below.and_then(|d| d.strip_prefix(&place.path).ok()).and_then(Path::to_str).filter(|s| !s.is_empty());
                    let w = match sub {
                        Some(sub) => scan.walk_from(place.path.join(sub), relpath::normalized(sub), &|_| {}, stop),
                        None => scan.walk(stop),
                    };
                    let place = Place { below: sub.map(relpath::normalized), ..place };
                    if w.stopped { return Err(FouineError::Cancelled) }
                    counts = w.counts;
                    // Débranché pendant le parcours : la liste est fausse, n'en rien conclure.
                    if volumes::mount_point(&root.vol_uuid).is_none() {
                        result = Err(FouineError::VolumeNotMounted { uuid: root.vol_uuid.clone() });
                    } else if w.unreadable.iter().any(String::is_empty) {
                        result = Err(FouineError::RootUnreadable { path: place.path.display().to_string(),
                                                                   reason: "cannot list this folder".into() });
                    } else {
                        walked.push((out.len(), place, w));
                    }
                }
            }
            out.push(RootCrawl { root: root.clone(), result, counts, warnings });
        }
        self.reconcile(&all, walked, &mut out)?;
        Ok(out)
    }

    fn reconcile(&self, all: &[RootRecord], walked: Vec<(usize, Place, Walked)>, out: &mut [RootCrawl]) -> Result<()> {
        let key = |vol: &str, rel: &str| format!("{vol}\0{rel}");
        let mut known: HashMap<String, DocRow> = HashMap::new();
        let mut by_identity: HashMap<(String, Identity), Vec<i64>> = HashMap::new();
        for (_, place, _) in &walked {
            let below = place.below.as_ref().map(|sub| if place.root.rel_path.is_empty() { sub.clone() } else { format!("{}/{sub}", place.root.rel_path) });
            for d in self.store.docs_under_root(place.root.id)? {
                let r = &d.record;
                if below.as_ref().is_some_and(|b| !under(b, &r.rel_path)) { continue }
                // Les documents d'une racine plus profonde, ceux d'une racine désactivée : pas à nous.
                if owner(all, &r.vol_uuid, &r.rel_path).is_some_and(|o| o.id != place.root.id) { continue }
                if r.inode != 0 {
                    by_identity.entry((r.vol_uuid.clone(), identity(r.inode, r.size, r.mtime))).or_default().push(d.id);
                }
                known.insert(key(&r.vol_uuid, &r.rel_path), d);
            }
        }
        let paths_by_id: HashMap<i64, String> = known.iter().map(|(k, d)| (d.id, k.clone())).collect();
        let mut present: HashSet<String> = HashSet::new();
        let (mut upserts, mut moves, mut requeue, mut candidates) = (vec![], vec![], vec![], vec![]);

        let mut offline = vec![];
        for (n, place, w) in &walked {
            let sum = out[*n].result.as_mut().expect("parcours réussi");
            sum.skipped = w.counts.reported();
            for f in &w.files {
                let mut new = record(place, f);
                let k = key(&new.vol_uuid, &new.rel_path);
                // Jamais ouvert, jamais retiré ; un texte déjà indexé reste juste, il reste.
                if let Some(why) = place.online.as_deref().map(online_only).or_else(|| f.hollow.then(|| NOT_DOWNLOADED.to_owned())) {
                    sum.skipped += 1;
                    present.insert(k.clone());
                    match known.get(&k) {
                        Some(old) if old.record.state == DocState::Discovered => offline.push((old.id, why)),
                        Some(_) => {}
                        None => { (new.state, new.err) = (DocState::Skipped, Some(why)); upserts.push(new); }
                    }
                    continue;
                }
                sum.seen += 1;
                match known.get(&k) {
                    Some(old) if old.record.size != new.size || old.record.mtime != new.mtime => {
                        sum.updated += 1;
                        upserts.push(new);
                    }
                    Some(old) => {
                        if old.record.inode != new.inode || old.record.top_folder != new.top_folder {
                            moves.push(relocation(old.id, &new));
                        }
                        if self.worth_retrying(&old.record, || std::fs::File::open(relpath::resolve(&place.path, &f.sub)).is_ok()) { requeue.push(old.id); sum.updated += 1; }
                    }
                    None if new.inode != 0 && by_identity
                        .contains_key(&(new.vol_uuid.clone(), identity(new.inode, new.size, new.mtime))) => candidates.push((*n, new)),
                    None => { sum.added += 1; upserts.push(new); }
                }
                present.insert(k);
            }
        }

        // Un déplacement n'en est un que si l'ancien chemin a VRAIMENT disparu : sinon, c'est un lien
        // dur ou une copie, donc un document neuf.
        let mut claimed = HashSet::new();
        for (n, new) in candidates {
            let sum = out[n].result.as_mut().expect("parcours réussi");
            let source = by_identity.get(&(new.vol_uuid.clone(), identity(new.inode, new.size, new.mtime))).into_iter().flatten()
                .filter(|id| !claimed.contains(*id) && !present.contains(&paths_by_id[*id])).min().copied();
            match source {
                Some(id) => { claimed.insert(id); sum.moved += 1; moves.push(relocation(id, &new)); }
                None => { sum.added += 1; upserts.push(new); }
            }
        }

        let mut gone = vec![];
        for (n, place, w) in &walked {
            let sum = out[*n].result.as_mut().expect("parcours réussi");
            for (k, d) in &known {
                let r = &d.record;
                if r.vol_uuid != place.root.vol_uuid || !under(&place.root.rel_path, &r.rel_path)
                    || owner(all, &r.vol_uuid, &r.rel_path).is_some_and(|o| o.id != place.root.id)
                    || present.contains(k) || claimed.contains(&d.id) { continue }
                let sub = if place.root.rel_path.is_empty() { r.rel_path.as_str() } else { &r.rel_path[place.root.rel_path.len() + 1..] };
                // « Éteint » n'est pas « disparu » : sans `extract.images`, les images déjà lues restent,
                // avec leur OCR. Un secret, lui, sort toujours.
                let keep = !self.extensions.contains(r.ext.as_str())
                    || w.unreadable.iter().any(|u| under(u, sub))
                    || all.iter().any(|o| !o.enabled && o.id != place.root.id && o.vol_uuid == r.vol_uuid
                        && under(&place.root.rel_path, &o.rel_path) && under(&o.rel_path, &r.rel_path));
                if keep && !is_secret_path(Path::new(sub), false) { continue }
                sum.removed += 1;
                gone.push(d.id);
            }
        }

        // Les déplacements d'abord : ils libèrent des chemins que des nouveaux venus peuvent prendre.
        self.store.relocate_docs(&moves)?;
        for ids in gone.chunks(BATCH) { self.store.remove_docs(ids)?; }
        for docs in upserts.chunks(BATCH) { self.store.upsert_docs(docs)?; }
        for id in requeue { self.store.set_doc_state(id, DocState::Discovered, None)?; }
        for (id, why) in offline { self.store.set_doc_state(id, DocState::Skipped, Some(&why))?; }
        Ok(())
    }

    /// Sauté pour une cause EXTÉRIEURE au fichier, qui a pu disparaître sans qu'il bouge : un
    /// format que cette version a appris, un outil installé depuis. Lu à moitié faute d'un outil
    /// (les pages sans texte d'un DjVu sans `ddjvu`) : relu aussi quand il arrive.
    fn worth_retrying(&self, old: &DocRecord, opens: impl Fn() -> bool) -> bool {
        if !self.extensions.contains(old.ext.as_str()) { return false }
        let Some(why) = old.err.as_deref() else { return false };
        if old.state == DocState::Extracted { return tool::missing_in(why).is_some_and(tool::is_installed) }
        if old.state != DocState::Skipped { return false }
        if why == NOT_ALLOWED { return opens() }
        // Redevenu présent : le contenu est arrivé sans que la taille ni la date bougent.
        if why.to_lowercase().starts_with("unsupported") || is_offline_reason(why) { return true }
        // Là où la lecture le cherchera : un outil du seul `PATH` ferait relire en boucle.
        tool::missing_in(why).is_some_and(tool::is_installed)
    }
}

fn record(place: &Place, f: &Found) -> DocRecord {
    let rel = &place.root.rel_path;
    DocRecord {
        vol_uuid: place.root.vol_uuid.clone(),
        rel_path: if rel.is_empty() { f.sub.clone() } else { format!("{rel}/{}", f.sub) },
        ext: f.ext.clone(), top_folder: place.root.label.clone(), size: f.size, mtime: f.mtime, n_pages: 0,
        state: DocState::Discovered, ocr_state: OcrState::NotNeeded, lang: None, err: None,
        inode: if place.stable_inodes { f.inode } else { 0 }, doc_date: None,
    }
}

fn relocation(id: i64, to: &DocRecord) -> DocRelocation {
    DocRelocation { id, rel_path: to.rel_path.clone(), top_folder: to.top_folder.clone(), ext: to.ext.clone(), inode: to.inode }
}

#[cfg(test)]
mod tests;
