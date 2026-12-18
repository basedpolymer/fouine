use super::*;
use std::fs;

struct Bench { dir: tempfile::TempDir, store: Arc<Store>, root: RootRecord, batches: Receiver<Batch>, _watcher: Watcher }

fn bench() -> Bench {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(&dir.path().join("base.db")).unwrap());
    fs::create_dir_all(dir.path().join("D/sous")).unwrap();
    fs::create_dir_all(dir.path().join("D/node_modules/m")).unwrap();
    store.add_root(&dir.path().join("D"), None).unwrap();
    let root = store.roots().unwrap().remove(0);
    let (send, batches) = channel();
    let w = Watcher::start(store.clone(), BTreeSet::from(["txt"]), std::slice::from_ref(&root), &[], Duration::from_millis(40),
                           move |b| { let _ = send.send(b); }).unwrap();
    assert!(w.is_complete());
    assert_eq!(w.dirs(), 2, "les dépendances ne coûtent pas de surveillance");
    Bench { dir, store, root, batches, _watcher: w }
}

impl Bench {
    fn d(&self, rel: &str) -> PathBuf { self.dir.path().join("D").join(rel) }
    fn heard(&self) -> bool {
        let got = self.batches.recv_timeout(Duration::from_secs(10)).is_ok_and(|b| b.roots.contains(&self.root.id));
        while self.batches.recv_timeout(Duration::from_millis(300)).is_ok() {}
        got
    }
    /// Aucune racine à revoir ; des noms ont pu passer.
    fn silent(&self) -> bool {
        while let Ok(b) = self.batches.recv_timeout(Duration::from_millis(300)) { if !b.roots.is_empty() { return false } }
        true
    }
}

#[test]
fn ecriture_suppression_et_silence() {
    let b = bench();
    fs::write(b.d("sous/a.txt"), "x").unwrap();
    assert!(b.heard());
    fs::write(b.d("node_modules/m/a.txt"), "x").unwrap();
    fs::write(b.d("sous/.cache.txt"), "x").unwrap();
    fs::write(b.d("sous/film.mkv"), "x").unwrap();
    assert!(b.silent());
    fs::remove_file(b.d("sous/a.txt")).unwrap();
    assert!(b.heard());
}

#[test]
fn un_dossier_neuf_puis_renomme_reste_surveille() {
    let b = bench();
    fs::create_dir_all(b.d("neuf/profond")).unwrap();
    assert!(b.heard());
    fs::write(b.d("neuf/profond/a.txt"), "x").unwrap();
    assert!(b.heard());
    fs::rename(b.d("neuf"), b.d("vieux")).unwrap();
    assert!(b.heard());
    fs::write(b.d("vieux/profond/b.txt"), "x").unwrap();
    assert!(b.heard());
    // Le nom libéré resert : il doit être surveillé à nouveau.
    fs::create_dir(b.d("neuf")).unwrap();
    assert!(b.heard());
    fs::write(b.d("neuf/c.txt"), "x").unwrap();
    assert!(b.heard());
    // Sorti de la racine : sa surveillance ne doit plus rien dire.
    fs::rename(b.d("vieux"), b.dir.path().join("dehors")).unwrap();
    assert!(b.heard());
    fs::write(b.dir.path().join("dehors/profond/z.txt"), "x").unwrap();
    assert!(b.silent());
}

#[test]
fn une_regle_levee_rouvre_la_surveillance() {
    let b = bench();
    fs::write(b.d(".fouineignore"), "sante/\n").unwrap();
    assert!(b.heard());
    fs::create_dir(b.d("sante")).unwrap();
    fs::write(b.d("sante/a.txt"), "x").unwrap();
    assert!(b.silent());
    fs::write(b.d(".fouineignore"), "").unwrap();
    assert!(b.heard());
    fs::write(b.d("sante/b.txt"), "x").unwrap();
    assert!(b.heard());
    assert_eq!(b.store.roots().unwrap().len(), 1);
}

#[test]
fn hors_racine_seuls_les_noms_parlent() {
    let b = bench();
    let home = b.dir.path().canonicalize().unwrap();
    fs::create_dir_all(home.join("ailleurs/.ssh")).unwrap();
    let (send, batches) = channel();
    let _w = Watcher::start(b.store.clone(), BTreeSet::from(["txt"]), std::slice::from_ref(&b.root), std::slice::from_ref(&home),
                            Duration::from_millis(40), move |b| { let _ = send.send(b); }).unwrap();
    let next = || batches.recv_timeout(Duration::from_secs(10)).unwrap();
    for f in ["ailleurs/film.mkv", "ailleurs/.cache.txt", "ailleurs/.ssh/cle.txt"] { fs::write(home.join(f), "x").unwrap(); }
    assert_eq!(next(), Batch { paths: [home.join("ailleurs/film.mkv")].into(), ..Default::default() });
    fs::create_dir(home.join("ailleurs/neuf")).unwrap();
    assert_eq!(next().paths, [home.join("ailleurs/neuf")].into());
    fs::write(home.join("ailleurs/neuf/a.txt"), "x").unwrap();
    assert_eq!(next().paths, [home.join("ailleurs/neuf/a.txt")].into());
    fs::write(b.d("note.txt"), "x").unwrap();
    let got = next();
    assert!(got.roots.contains(&b.root.id) && got.paths == [home.join("D/note.txt")].into());
}
