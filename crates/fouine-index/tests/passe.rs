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

/// Un fichier enregistré : son dossier seul est reparcouru, puis lu. Un changement ailleurs dans la
/// racine attend la passe suivante.
#[test]
fn un_dossier_seul_puis_toute_la_racine() {
    let b = bench();
    for n in 0..20 { b.put(&format!("A/a{n}.txt"), TEXT); b.put(&format!("B/b{n}.txt"), TEXT); }
    b.run(&options());
    b.put("A/neuf.txt", "Le mot cryogénie apparaît.");
    b.put("B/ailleurs.txt", TEXT);
    let root = b.store.roots().unwrap().remove(0);
    let dir = b.dir.path().join("D/A").canonicalize().unwrap();
    let s = Pass { store: &b.store, extensions: &b.exts, readers: &b.pool, stop: &|| false }
        .run_below(&root, &dir, &Options { consolidate: false, ..options() }, &mut |_| {}).unwrap();
    assert_eq!((s.crawl.seen, s.crawl.added, s.counters.extracted), (21, 1, 1));
    assert_eq!(b.doc("A/neuf.txt").record.state, DocState::Extracted);
    assert!(!b.docs().iter().any(|d| d.record.rel_path.ends_with("B/ailleurs.txt")));
    let s = b.run(&options());
    assert_eq!((s.crawl.added, s.counters.extracted), (1, 1));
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
    // Sur le Mac, un réglage le retient : sauté, il se relira de lui-même une fois permis.
    let refused = if cfg!(target_os = "macos") { "macOS does not let Fouine read this file" } else { "extraction: cannot read" };
    assert!(b.doc("b.txt").record.err.is_some_and(|e| e.starts_with(refused)));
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
    // Les lectures se rangent par lots : l'arrêt se donne au cinquième document commencé.
    let begun = AtomicUsize::new(0);
    let s = b.run_with(&options(), &|| begun.load(Ordering::Relaxed) >= 5, &mut |e| {
        if let Event::Reading { .. } = e { begun.fetch_add(1, Ordering::Relaxed); }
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

/// Le verrou nomme la passe pendant qu'elle écrit, et il est libre après.
#[test]
fn le_verrou_nomme_la_passe_puis_se_libere() {
    let b = bench();
    for n in 0..3 { b.put(&format!("a{n}.txt"), TEXT); }
    let mut seen = vec![];
    b.run_with(&options(), &|| false, &mut |e| if let Event::Document { .. } = e { seen.push(b.store.lock_status()) }).unwrap();
    assert_eq!(seen.len(), 3);
    assert!(seen.iter().all(|s| matches!(s, fouine_core::LockStatus::Held(h) if h.pid == std::process::id() as i32 && h.role == LockRole::Cli)), "{seen:?}");
    assert_eq!(b.store.lock_status(), fouine_core::LockStatus::Free);
}

/// Le nom d'un mort dans le verrou ne bloque rien ; la reprise se dit au journal.
#[test]
fn un_verrou_abandonne_est_repris_et_dit() {
    let b = bench();
    b.put("a.txt", TEXT);
    let lock = fouine_core::paths::lock(b.store.path());
    fs::write(&lock, "fouine-lock 1 pid=999999999 role=agent since=2026-01-01T00:00:00Z\n").unwrap();
    let said = std::sync::Arc::new(std::sync::Mutex::new(vec![]));
    let into = said.clone();
    b.store.on_lock_log(move |m| into.lock().unwrap().push(m.to_owned()));
    assert_eq!(b.run(&options()).counters.extracted, 1);
    let said = said.lock().unwrap();
    assert!(said.iter().any(|m| m.contains("took over the stale lock of the agent (pid 999999999)")), "{said:?}");
}

/// La base qui casse en pleine passe l'arrête : le lot en cours est annulé et reste à faire, le
/// verrou est rendu.
#[test]
fn une_base_qui_casse_arrete_la_passe_et_rend_le_verrou() {
    let b = bench();
    for n in 0..20 { b.put(&format!("a{n}.txt"), TEXT); }
    let db = rusqlite::Connection::open(b.store.path()).unwrap();
    db.busy_timeout(Duration::from_secs(5)).unwrap();
    let mut broke = false;
    let e = b.run_with(&Options { jobs: 1, ..options() }, &|| false, &mut |e| if let Event::Reading { .. } = e && !broke {
        broke = true;
        db.execute_batch("DROP TABLE page_src").unwrap();
    }).unwrap_err();
    assert!(matches!(e, FouineError::Database(_)) && e.exit_code() == 3, "{e}");
    assert_eq!(b.store.lock_status(), fouine_core::LockStatus::Free);
    let states: Vec<i64> = db.prepare("SELECT state FROM docs ORDER BY id").unwrap().query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
    assert!(states.iter().all(|s| *s == DocState::Discovered.code()), "ni lu à moitié, ni échec, ni saut : {states:?}");
    let pages: i64 = db.query_row("SELECT count(*) FROM page_fts", [], |r| r.get(0)).unwrap();
    assert_eq!(pages, 0);
}

/// Trois cents documents au plus par passe ; la suivante reprend et s'arrête quand tout est fait ;
/// un texte sans langue devient `und` et n'est plus relu ; une passe arrêtée ne rattrape rien.
#[test]
fn la_langue_se_rattrape_par_tranches() {
    let b = bench();
    let rel = |n: usize| format!("{}/D/x{n}.txt", fouine_core::volumes::resolve(b.dir.path()).unwrap().rel_path);
    let vol = fouine_core::volumes::resolve(b.dir.path()).unwrap().volume.uuid;
    for n in 0..305 {
        let record = fouine_core::DocRecord { vol_uuid: vol.clone(), rel_path: rel(n), ext: "txt".into(), top_folder: "D".into(), size: 1,
            mtime: 1.0, n_pages: 1, state: DocState::Discovered, ocr_state: fouine_core::OcrState::NotNeeded, lang: None, err: None,
            inode: 0, doc_date: None };
        let id = b.store.upsert_doc(&record).unwrap();
        let text = if n == 0 { "1234 5678 9012".to_owned() } else { TEXT.repeat(3) };
        let e = fouine_core::Extraction { pages: vec![fouine_core::PageText { page: 1, text, source: fouine_core::PageSource::Native }],
                                          page_count: 1, ..Default::default() };
        b.store.store_extraction(id, &e, 1).unwrap();
    }
    let db = rusqlite::Connection::open(b.store.path()).unwrap();
    db.execute("UPDATE docs SET lang = NULL", []).unwrap();
    let pass = |stop: bool| {
        let mut notes = vec![];
        let s = b.run_with(&Options { crawl: false, ..options() }, &|| stop, &mut |e| if let Event::Note(n) = e { notes.push(n.to_owned()) }).unwrap();
        (s.languages, notes)
    };
    assert_eq!(pass(true), (0, vec![]), "arrêtée : rien");
    assert_eq!(pass(false), (300, vec!["language detected for 300 document(s), 5 left".to_owned()]));
    assert_eq!(pass(false), (5, vec!["language detected for 5 document(s), 0 left".to_owned()]));
    assert_eq!(pass(false), (0, vec![]), "plus rien à faire, plus rien à dire");
    let first: String = db.query_row("SELECT lang FROM docs ORDER BY id LIMIT 1", [], |r| r.get(0)).unwrap();
    assert_eq!(first, "und");
    let french: i64 = db.query_row("SELECT count(*) FROM docs WHERE lang = 'fr'", [], |r| r.get(0)).unwrap();
    assert_eq!(french, 304, "la langue du texte");
}

/// La date inscrite DANS le document (ici l'en-tête d'un courriel) est rangée par la passe.
#[test]
fn la_date_que_porte_le_document() {
    let b = bench();
    b.put("lettre.eml", "From: a@exemple.org\r\nTo: b@exemple.org\r\nSubject: Colonne\r\nDate: Tue, 1 Mar 2022 10:00:00 +0100\r\n\r\nLa colonne de distillation est livrée.\r\n");
    b.run(&options());
    assert_eq!(b.doc("lettre.eml").record.doc_date, Some(1_646_136_000.0), "le jour civil, à midi UTC");
}

/// Les pages à reconnaître d'une racine épinglée passent devant toutes les autres.
#[test]
fn une_racine_epinglee_passe_devant() {
    let b = bench();
    let pinned = b.dir.path().join("E");
    fs::create_dir(&pinned).unwrap();
    let id = b.store.add_root(&pinned, None).unwrap();
    let scan = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Tests/Fixtures/corpus/notes-scannees.pdf");
    fs::copy(&scan, b.dir.path().join("D/a.pdf")).unwrap();
    fs::copy(&scan, pinned.join("b.pdf")).unwrap();
    b.store.set_setting("roots.pinned", &id.to_string()).unwrap();
    let reading = fouine_index::Reading::load(&b.store, &fouine_core::settings::EXTRACT_JOBS);
    assert_eq!(reading.pinned, BTreeSet::from([id]));
    let s = Pass { store: &b.store, extensions: &b.exts, readers: &b.pool, stop: &|| false }
        .run(&b.store.roots().unwrap(), &Options { pinned_roots: reading.pinned, ..options() }, &mut |_| {}).unwrap();
    assert!(s.counters.queued >= 2, "{:?}", s.counters);
    let first = b.store.pending_ocr_pages(&Default::default(), 1).unwrap().remove(0);
    assert!(first.rel_path.ends_with("E/b.pdf"), "{}", first.rel_path);
}

/// La transcription suit son réglage : éteinte, les enregistrements en attente sortent de la file
/// et rien n'est relu ; rallumée, ceux qui avaient été lus sans elle se relisent, une fois.
#[test]
fn la_transcription_suit_son_reglage() {
    let b = bench();
    let vol = fouine_core::volumes::resolve(b.dir.path()).unwrap();
    let record = |name: &str| fouine_core::DocRecord { vol_uuid: vol.volume.uuid.clone(), rel_path: format!("{}/D/{name}", vol.rel_path),
        ext: "mp3".into(), top_folder: "D".into(), size: 1, mtime: 1.0, n_pages: 2, state: DocState::Discovered,
        ocr_state: fouine_core::OcrState::NotNeeded, lang: None, err: None, inode: 0, doc_date: None };
    let tags = |text: &str| fouine_core::Extraction { pages: vec![fouine_core::PageText { page: 1, text: text.into(), source: fouine_core::PageSource::Native }],
                                                    page_count: 2, ocr_candidates: vec![2], ..Default::default() };
    let waiting = b.store.upsert_doc(&record("cours.mp3")).unwrap();
    b.store.store_extraction(waiting, &tags("Title: Cours"), 4).unwrap();
    let unheard = b.store.upsert_doc(&record("conference.mp3")).unwrap();
    b.store.store_extraction(unheard, &fouine_core::Extraction { ocr_candidates: vec![], page_count: 1, ..tags("Title: Conférence") }, 4).unwrap();
    let pass = |minutes: u32| {
        let pool = WorkerPool::new(&std::env::current_exe().unwrap(), 1, ExtractOptions { transcribe_minutes: minutes, ..Default::default() }).unwrap();
        Pass { store: &b.store, extensions: &b.exts, readers: &pool, stop: &|| false }
            .run(&b.store.roots().unwrap(), &Options { crawl: false, extract: true, deadline: Some(Instant::now()), ..options() }, &mut |_| {}).unwrap()
    };
    let state = |id| b.store.doc_row(id).unwrap().unwrap().record.state;
    pass(0);
    assert_eq!(b.store.ocr_queue_length().unwrap(), 0, "éteinte : la file se vide");
    assert_eq!((state(waiting), state(unheard)), (DocState::Extracted, DocState::Extracted), "et rien n'est à relire");
    let s = pass(120);
    assert_eq!(s.counters.left, 2, "rallumée : les deux sont à relire");
    assert_eq!((state(waiting), state(unheard)), (DocState::Discovered, DocState::Discovered));
}

/// Un document annoncé se trouve déjà : son lot est validé avant qu'on le dise.
#[test]
fn un_document_annonce_se_trouve_deja() {
    let b = bench();
    for n in 0..300 { b.put(&format!("a{n}.txt"), &format!("{TEXT} mot{n}x")); }
    let db = rusqlite::Connection::open(b.store.path()).unwrap();
    let mut said = 0;
    b.run_with(&options(), &|| false, &mut |e| if let Event::Document { id, rel_path, .. } = e {
        said += 1;
        let state: i64 = db.query_row("SELECT state FROM docs WHERE id = ?", [id], |r| r.get(0)).unwrap();
        assert_eq!(state, DocState::Extracted.code());
        let word = format!("mot{}x", rel_path.rsplit_once("/a").unwrap().1.trim_end_matches(".txt"));
        let hits: i64 = db.query_row("SELECT count(*) FROM page_fts WHERE page_fts MATCH ?", [word], |r| r.get(0)).unwrap();
        assert_eq!(hits, 1);
    }).unwrap();
    assert_eq!(said, 300);
}

/// Quelques documents ne font pas réécrire tout l'index ; une passe qui ne fait que fusionner, si.
#[test]
fn la_fusion_attend_quelques_centaines_de_documents() {
    let b = bench();
    for n in 0..3 { b.put(&format!("a{n}.txt"), TEXT); }
    let pending = || b.store.settings_rows().unwrap().get("index.consolidation_pending").cloned();
    assert_eq!(b.run(&options()).counters.extracted, 3);
    assert_eq!(pending().as_deref(), Some("3"));
    b.put("b.txt", TEXT);
    b.run(&options());
    assert_eq!(pending().as_deref(), Some("4"));
    b.run(&Options { crawl: false, extract: false, ..options() });
    assert_eq!(pending(), None);
}
