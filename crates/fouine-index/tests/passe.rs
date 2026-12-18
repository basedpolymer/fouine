//! La passe de bout en bout : vrais fichiers, vraie base, vrais processus lecteurs.
use fouine_core::{DocRow, DocState, FouineError, LockRole, Store};
use fouine_extract::{ExtractOptions, WorkerPool, supported_extensions};
use fouine_index::{Event, Options, Pass, Summary};
use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

struct Bench { dir: tempfile::TempDir, store: Store, exts: BTreeSet<&'static str>, pool: WorkerPool }

fn bench() -> Bench {
    let exe = std::env::current_exe().unwrap();
    let reader = exe.ancestors().map(|d| d.join("examples/lecteur")).find(|p| p.is_file()).expect("exemple construit");
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("base.db")).unwrap();
    let options = ExtractOptions::default();
    fs::create_dir(dir.path().join("D")).unwrap();
    store.add_root(&dir.path().join("D"), None).unwrap();
    Bench { dir, store, exts: supported_extensions(&options), pool: WorkerPool::new(&reader, 4, options).unwrap() }
}

fn options() -> Options {
    Options { crawl: true, extract: true, only: None, jobs: 4, deadline: None, consolidate: true,
              pinned_roots: BTreeSet::new(), role: LockRole::Cli }
}

impl Bench {
    fn put(&self, rel: &str, text: &str) -> PathBuf {
        let p = self.dir.path().join("D").join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, text).unwrap();
        p
    }
    fn run(&self, o: &Options) -> Summary { self.run_with(o, &|| false, &mut |_| {}).unwrap() }
    fn run_with(&self, o: &Options, stop: &(dyn Fn() -> bool + Sync), see: &mut dyn FnMut(Event)) -> fouine_core::Result<Summary> {
        Pass { store: &self.store, extensions: &self.exts, readers: &self.pool, stop }.run(&self.store.roots().unwrap(), o, see)
    }
    fn docs(&self) -> Vec<DocRow> { self.store.docs_under_root(1).unwrap() }
    fn doc(&self, end: &str) -> DocRow { self.docs().into_iter().find(|d| d.record.rel_path.ends_with(end)).unwrap() }
}

const TEXT: &str = "La distillation de l'azote liquide demande une colonne et de la patience.";

#[test]
fn premiere_passe_puis_rien() {
    let b = bench();
    for n in 0..30 { b.put(&format!("a{n}.txt"), TEXT); }
    let mut consolidated = 0;
    let s = b.run_with(&options(), &|| false, &mut |e| consolidated += matches!(e, Event::Consolidating) as usize).unwrap();
    assert_eq!((s.crawl.added, s.counters.extracted, s.counters.pages, consolidated), (30, 30, 30, 1));
    assert!(b.docs().iter().all(|d| d.record.state == DocState::Extracted && d.record.n_pages == 1));
    let s = b.run_with(&options(), &|| false, &mut |e| consolidated += matches!(e, Event::Consolidating) as usize).unwrap();
    assert_eq!((s.counters.total, consolidated), (0, 1), "rien de neuf : rien à consolider");
}

#[test]
fn un_document_qui_echoue_n_arrete_rien() {
    let b = bench();
    b.put("a.txt", TEXT);
    let closed = b.put("b.txt", TEXT);
    b.put("c.pdf", "pas un pdf");
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o000)).unwrap();
    let s = b.run(&options());
    assert_eq!((s.counters.done, s.counters.extracted), (3, 1), "{:?}", b.docs());
    assert!(b.doc("b.txt").record.err.is_some_and(|e| e.starts_with("extraction: cannot read")));
    assert!(b.doc("c.pdf").record.err.is_some_and(|e| e.starts_with("extraction: ")), "la phrase du Swift");
    // Réparé, il se relit à la demande.
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o644)).unwrap();
    let only = Options { crawl: false, only: Some(b.doc("b.txt").id), ..options() };
    assert_eq!(b.run(&only).counters.extracted, 1);
    assert_eq!(b.run(&only).counters.total, 0);
}

#[test]
fn une_cle_privee_n_est_jamais_lue() {
    let b = bench();
    b.put("notes.txt", "-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjE\n-----END OPENSSH PRIVATE KEY-----\n");
    b.put("cours.txt", TEXT);
    let s = b.run(&options());
    assert_eq!((s.counters.extracted, s.counters.skipped), (1, 1));
    assert!(b.doc("notes.txt").record.err.unwrap().contains("never read"));
    // Un index d'ailleurs qui attendrait la lecture d'un secret.
    b.put(".ssh/config.txt", TEXT);
    let mut d = b.doc("cours.txt").record;
    (d.rel_path, d.state) = (d.rel_path.replace("cours.txt", ".ssh/config.txt"), DocState::Discovered);
    b.store.upsert_doc(&d).unwrap();
    // Un document remplacé par un lien depuis le parcours.
    let swapped = b.put("lien.txt", TEXT);
    b.run(&Options { extract: false, ..options() });
    fs::remove_file(&swapped).unwrap();
    symlink(b.dir.path().join("D/.ssh/config.txt"), &swapped).unwrap();
    b.store.upsert_doc(&d).unwrap();
    let s = b.run(&Options { crawl: false, ..options() });
    assert_eq!((s.counters.extracted, s.counters.skipped, s.counters.failed), (0, 1, 1));
}

#[test]
fn budget_epuise_puis_reprise() {
    let b = bench();
    for n in 0..5 { b.put(&format!("a{n}.txt"), TEXT); }
    let s = b.run(&Options { deadline: Some(Instant::now()), ..options() });
    assert_eq!((s.counters.left, s.counters.done), (5, 0));
    assert!(b.docs().iter().all(|d| d.record.state == DocState::Discovered));
    assert_eq!(b.run(&options()).counters.extracted, 5);
}

#[test]
fn arret_propre_en_cours_de_lecture() {
    let b = bench();
    for n in 0..40 { b.put(&format!("a{n}.txt"), TEXT); }
    let done = AtomicUsize::new(0);
    let s = b.run_with(&options(), &|| done.load(Ordering::Relaxed) >= 5, &mut |e| {
        if let Event::Document { counters, .. } = e { done.store(counters.done, Ordering::Relaxed); }
    }).unwrap();
    assert!(s.cancelled && s.counters.done < 40);
    let left = b.docs().iter().filter(|d| d.record.state == DocState::Discovered).count();
    assert_eq!(left, 40 - s.counters.done, "ni échec ni saut : ils restent à faire");
    let mut consolidated = false;
    let s = b.run_with(&options(), &|| false, &mut |e| consolidated |= matches!(e, Event::Consolidating)).unwrap();
    assert!(!s.cancelled && s.counters.extracted == left && consolidated);
}

#[test]
fn verrou_tenu_ailleurs() {
    let b = bench();
    b.put("a.txt", TEXT);
    let other = Store::open(b.store.path()).unwrap();
    let _held = other.write_lock(LockRole::App).unwrap();
    let mine = Store::open_with_timeout(b.store.path(), Duration::from_millis(50)).unwrap();
    let e = Pass { store: &mine, extensions: &b.exts, readers: &b.pool, stop: &|| false }
        .run(&mine.roots().unwrap(), &options(), &mut |_| {}).unwrap_err();
    assert!(fouine_core::is_busy(&e) && e.exit_code() == 3);
}

#[test]
fn volume_absent_les_autres_racines_passent() {
    let b = bench();
    b.put("a.txt", TEXT);
    b.store.register_volume("U-DEBRANCHE", "Disque").unwrap();
    let db = rusqlite::Connection::open(b.store.path()).unwrap();
    db.execute("INSERT INTO roots(vol_uuid, rel_path, label) VALUES ('U-DEBRANCHE', 'Livres', 'Livres')", []).unwrap();
    let s = b.run(&options());
    assert_eq!(s.counters.extracted, 1);
    assert!(matches!(&s.root_failures[..], [(l, FouineError::VolumeNotMounted { .. })] if l == "Livres"));
}

#[test]
fn la_langue_manquante_se_rattrape_en_fin_de_passe() {
    let b = bench();
    for n in 0..3 { b.put(&format!("a{n}.txt"), &TEXT.repeat(3)); }
    b.run(&options());
    let db = rusqlite::Connection::open(b.store.path()).unwrap();
    let forget = || db.execute("UPDATE docs SET lang = NULL", []).unwrap();
    forget();
    // Arrêtée ou à court de temps, la passe ne fait pas attendre pour un confort.
    b.put("neuf.txt", TEXT);
    let s = b.run(&Options { deadline: Some(Instant::now()), ..options() });
    assert_eq!((s.languages, s.counters.left), (0, 1));
    let mut notes = vec![];
    let s = b.run_with(&options(), &|| false, &mut |e| if let Event::Note(n) = e { notes.push(n.to_owned()) }).unwrap();
    assert_eq!((s.counters.extracted, s.languages), (1, 3));
    assert_eq!(notes, ["language detected for 3 document(s), 0 left"]);
    assert!(b.docs().iter().all(|d| d.record.lang.as_deref() == Some("fr")));
}

/// Une seconde passe de reconnaissance refuse tout de suite, sans toucher à la file ; une écriture
/// tenue ailleurs aussi, avant de charger quoi que ce soit.
#[test]
fn une_seule_passe_de_reconnaissance() {
    use fouine_index::{Recognition, RecognitionOptions};
    let b = bench();
    b.put("a.txt", TEXT);
    b.run(&options());
    let id = b.doc("a.txt").id;
    b.store.enqueue_ocr(id, &[1], 1).unwrap();
    let options = RecognitionOptions { only: None, first: None, jobs: 1, threads: 1, deadline: None, languages: vec![], transcribe: false, role: LockRole::Cli };
    let run = || Recognition { store: &b.store, readers: &b.pool, stop: &|| false }.run(&options, &mut |_| {});

    let held = fs::File::create(b.dir.path().join("base.ocr.lock")).unwrap();
    held.try_lock().unwrap();
    fs::write(b.dir.path().join("base.ocr.lock"), format!("fouine-lock 1 pid={} role=agent\n", std::process::id())).unwrap();
    let e = run().unwrap_err();
    assert!(fouine_core::is_busy(&e) && e.exit_code() == 3 && e.to_string().contains("the agent (pid"), "{e}");
    drop(held);

    let other = Store::open(b.store.path()).unwrap();
    let guard = other.write_lock(LockRole::App).unwrap();
    assert!(fouine_core::is_busy(&run().unwrap_err()));
    drop(guard);
    assert_eq!(b.store.ocr_queue_length().unwrap(), 1, "la file est intacte");
    assert!(b.store.ocr_queued(id, 1).unwrap() && !b.store.ocr_queued(id, 2).unwrap());
}
