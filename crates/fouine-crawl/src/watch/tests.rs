use super::*;
use std::fs;

struct Bench { dir: tempfile::TempDir, store: Arc<Store>, root: RootRecord, batches: Receiver<Batch>, _watcher: Watcher }

fn bench() -> Bench { bench_waiting(Duration::from_millis(40)) }

/// La racine `D`, et `N` dont seuls les noms sont surveillés.
fn bench_waiting(latency: Duration) -> Bench {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(&dir.path().join("base.db")).unwrap());
    fs::create_dir_all(dir.path().join("D/sous")).unwrap();
    fs::create_dir_all(dir.path().join("D/node_modules/m")).unwrap();
    fs::create_dir_all(dir.path().join("N")).unwrap();
    store.add_root(&dir.path().join("D"), None).unwrap();
    let root = store.roots().unwrap().remove(0);
    let (send, batches) = channel();
    let names = [dir.path().join("N").canonicalize().unwrap()];
    let w = Watcher::start(store.clone(), BTreeSet::from(["txt"]), std::slice::from_ref(&root), &names, latency,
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

/// Assez pour distinguer un départ immédiat (`QUICK`) d'un départ après le calme, machine chargée comprise.
const CALME: Duration = Duration::from_millis(800);
impl Bench {
    fn next(&self) -> (Batch, Duration) { let t = Instant::now(); (self.batches.recv_timeout(Duration::from_secs(10)).unwrap(), t.elapsed()) }
}

/// Un fichier seul, écrit puis fermé, part sans attendre le calme, avec son dossier. Juste après,
/// ou dans une rafale, on attend le calme.
#[test]
fn un_fichier_seul_part_vite() {
    let b = bench_waiting(CALME);
    let sous = b.d("sous").canonicalize().unwrap();
    fs::write(b.d("sous/a.txt"), "x").unwrap();
    let (batch, took) = b.next();
    assert!(took < CALME, "{took:?}");
    assert_eq!(batch.quick, Some((b.root.id, sous)));
    fs::write(b.d("sous/b.txt"), "x").unwrap();
    let (batch, took) = b.next();
    assert!(took >= CALME && batch.quick.is_none(), "deux de suite : {took:?}");
    std::thread::sleep(CALME);
    for n in 0..3 { fs::write(b.d(&format!("sous/r{n}.txt")), "x").unwrap(); }
    fs::write(b.d("d.txt"), "x").unwrap();
    let (batch, took) = b.next();
    assert!(took >= CALME && batch.quick.is_none() && batch.roots.contains(&b.root.id), "une rafale : {took:?}");
}

/// Un enregistrement atomique (écrit à côté, puis renommé par-dessus) part vite aussi, et le reste de la
/// machine, qui ne se tait jamais, ne retient pas un fichier seul.
#[test]
fn un_enregistrement_part_vite_meme_dans_le_bruit() {
    let b = bench_waiting(CALME);
    let sous = b.d("sous").canonicalize().unwrap();
    fs::write(b.d("sous/.a.txt.tmp"), "y").unwrap();
    fs::rename(b.d("sous/.a.txt.tmp"), b.d("sous/a.txt")).unwrap();
    let (batch, took) = b.next();
    assert!(took < CALME, "{took:?}");
    assert_eq!(batch.quick, Some((b.root.id, sous.clone())));
    std::thread::sleep(CALME);
    let quiet = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let noise = { let (n, q) = (b.dir.path().join("N/bruit.log"), quiet.clone());
                  std::thread::spawn(move || while !q.load(Ordering::Relaxed) { fs::write(&n, "x").unwrap(); std::thread::sleep(Duration::from_millis(20)) }) };
    std::thread::sleep(Duration::from_millis(100));
    fs::write(b.d("sous/c.txt"), "x").unwrap();
    let got = b.batches.recv_timeout(CALME * 2);
    quiet.store(true, Ordering::Relaxed);
    noise.join().unwrap();
    assert_eq!(got.expect("le lot rapide attend le silence de toute la machine").quick, Some((b.root.id, sous)));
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
    let w = Watcher::start(b.store.clone(), BTreeSet::from(["txt"]), std::slice::from_ref(&b.root), std::slice::from_ref(&home),
                           Duration::from_millis(40), move |b| { let _ = send.send(b); }).unwrap();
    // La racine est surveillée au retour ; le reste du dossier personnel, peu après.
    assert!(w.dirs() >= 2);
    let end = std::time::Instant::now() + Duration::from_secs(10);
    // `D` et `D/sous`, puis le dossier personnel, `N` et `ailleurs` : un dossier pas encore surveillé n'entend rien.
    while w.dirs() < 5 { assert!(std::time::Instant::now() < end); std::thread::sleep(Duration::from_millis(5)); }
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

/// Le noyau a perdu des événements : toutes les racines sont à revoir, et la surveillance se repose
/// (des dossiers ont pu naître sans qu'on le sache).
#[test]
fn des_evenements_perdus_font_tout_revoir() {
    let b = bench();
    b.store.add_root(&b.dir.path().join("D/sous"), Some("Sous")).unwrap();
    let roots = b.store.roots().unwrap();
    let (send, batches) = channel();
    let w = Watcher::start(b.store.clone(), BTreeSet::from(["txt"]), &roots, &[], Duration::from_millis(40),
                           move |b| { let _ = send.send(b); }).unwrap();
    fs::create_dir(b.d("ne-pendant-la-perte")).unwrap();
    while batches.recv_timeout(Duration::from_millis(300)).is_ok() {}
    w.send.send(Message::Event(Err(notify::Error::generic("queue overflow")))).unwrap();
    let got = batches.recv_timeout(Duration::from_secs(10)).unwrap();
    assert!(got.overflow && got.roots == roots.iter().map(|r| r.id).collect(), "{got:?}");
    fs::write(b.d("ne-pendant-la-perte/a.txt"), "x").unwrap();
    assert!(batches.recv_timeout(Duration::from_secs(10)).unwrap().roots.contains(&roots[0].id));
}

/// Cinquante départs et arrêts, des événements en route : rien ne fuit, rien ne se bloque.
#[test]
fn cinquante_departs_et_arrets() {
    let b = bench();
    let started = Instant::now();
    for n in 0..50 {
        let w = Watcher::start(b.store.clone(), BTreeSet::from(["txt"]), std::slice::from_ref(&b.root), &[], Duration::from_millis(5), |_| {}).unwrap();
        fs::write(b.d(&format!("sous/{n}.txt")), "x").unwrap();
        drop(w);
    }
    assert!(started.elapsed() < Duration::from_secs(20), "{:?}", started.elapsed());
    let fds = fs::read_dir("/proc/self/fd").unwrap().count();
    assert!(fds < 200, "{fds} descripteurs ouverts");
}

/// Sans aucune racine ni dossier de noms, la surveillance démarre et ne dit rien.
#[test]
fn sans_racine_rien_a_dire() {
    let b = bench();
    let (send, batches) = channel();
    let w = Watcher::start(b.store.clone(), BTreeSet::from(["txt"]), &[], &[], Duration::from_millis(20), move |b| { let _ = send.send(b); }).unwrap();
    assert_eq!(w.dirs(), 0);
    fs::write(b.d("sous/a.txt"), "x").unwrap();
    assert!(batches.recv_timeout(Duration::from_millis(500)).is_err());
}
