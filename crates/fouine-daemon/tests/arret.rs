//! SIGTERM en pleine passe : le démon sort à temps, l'index reste sain, la passe reprend au relancement.
use fouine_core::{AgentPhase, DocState, Store};
use fouine_daemon::protocol::{Added, Client, Phase, Request};
use std::fs;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// Assez pour qu'un seul lecteur y passe plusieurs secondes.
const FILES: usize = 12_000;

fn start(root: &Path) -> Child {
    Command::new(env!("CARGO_BIN_EXE_fouined")).env("FOUINE_DB", root.join("base/fouine.db")).env("HOME", root.join("home"))
        .env("XDG_RUNTIME_DIR", root.join("run")).env("FOUINE_AGENT_JOBS", "1").stderr(Stdio::null()).spawn().unwrap()
}

fn client(db: &Path) -> Client {
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(c) = Client::connect(db) { return c }
        assert!(Instant::now() < end, "le démon ne répond pas");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Documents lus et documents à lire.
fn states(db: &Path) -> (usize, usize) {
    let c = rusqlite::Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let count = |s: DocState| c.query_row("SELECT count(*) FROM docs WHERE state = ?", [s.code()], |r| r.get::<_, i64>(0)).unwrap() as usize;
    (count(DocState::Extracted), count(DocState::Discovered))
}

#[test]
fn sigterm_en_pleine_passe_puis_reprise() {
    let dir = tempfile::tempdir_in("/tmp").unwrap();
    let root = dir.path().canonicalize().unwrap();
    for d in ["home/Gros", "run"] { fs::create_dir_all(root.join(d)).unwrap(); }
    // SAFETY: avant tout fil.
    unsafe { std::env::set_var("XDG_RUNTIME_DIR", root.join("run")); }
    for n in 0..FILES {
        let folder = root.join(format!("home/Gros/d{}", n / 1_000));
        if n % 1_000 == 0 { fs::create_dir(&folder).unwrap(); }
        fs::write(folder.join(format!("f{n}.txt")), format!("Fiche {n} : le mot mot{n}x se cherche, la pression monte dans la colonne.")).unwrap();
    }
    let db = root.join("base/fouine.db");
    let mut child = start(&root);
    let _: Added = client(&db).ask(&Request::AddRoot { path: root.join("home/Gros"), label: None }).unwrap();
    client(&db).follow(|s| (s.phase == Phase::Extract && s.done >= 100).then_some(())).unwrap();

    let asked = Instant::now();
    rustix::process::kill_process(rustix::process::Pid::from_child(&child), rustix::process::Signal::TERM).unwrap();
    assert!(child.wait().unwrap().success());
    // Bien avant les 15 s de grâce : la passe s'arrête entre deux documents.
    assert!(asked.elapsed() < Duration::from_secs(5), "{:?} pour s'arrêter", asked.elapsed());

    let check: String = rusqlite::Connection::open(&db).unwrap().query_row("PRAGMA quick_check", [], |r| r.get(0)).unwrap();
    assert_eq!(check, "ok");
    let store = Store::open_read_only(&db).unwrap();
    assert_eq!(store.agent_status().unwrap().unwrap().phase, AgentPhase::Stopped);
    let (read, waiting) = states(&db);
    assert!((100..FILES).contains(&read), "arrêté en pleine passe : {read} lus");
    assert_eq!(read + waiting, FILES, "chaque document est lu ou à lire, aucun en échec");
    drop(store);

    // Relancé, il finit ce qui reste.
    let mut child = start(&root);
    let end = Instant::now() + Duration::from_secs(120);
    while states(&db).0 < FILES {
        assert!(Instant::now() < end, "la passe n'a pas repris : {:?}", states(&db));
        std::thread::sleep(Duration::from_millis(200));
    }
    let found = |word: &str| client(&db).ask::<serde_json::Value>(&Request::Search { query: word.into(), limit: 1, offset: 0, names: 0 }).unwrap()["total_pages"].as_i64();
    assert_eq!((found("mot0x"), found(&format!("mot{}x", FILES - 1))), (Some(1), Some(1)));
    let _ = child.kill();
    let _ = child.wait();
}
