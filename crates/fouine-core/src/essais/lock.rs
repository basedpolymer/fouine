//! `LockPathTests`, `LockProbeTests`, `LockWaitTests` (et la part du cœur de `LockHolderTests`,
//! rangé côté FouineIndex) : le nom du verrou, la sonde sans attente, l'annonce avant d'attendre,
//! la ligne du détenteur et la phrase d'un verrou occupé.
//! Le message d'occupation Rust est déjà la phrase : il n'a pas de jeton `fouine-lock-busy` à
//! relire, et le détenteur se lit par la sonde (`inspect_lock`), pas dans l'erreur.
use super::*;
use crate::store::{LockHolder, LockStatus, inspect_lock, is_busy};
use jiff::Timestamp;
use rustix::fs::{FlockOperation, flock};
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn me() -> i32 { std::process::id() as i32 }
fn holder(pid: i32, role: LockRole) -> LockHolder { LockHolder { pid, role, since: Timestamp::now() } }
fn scratch() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("fouine.lock");
    (dir, path)
}
/// Un descripteur à nous qui tient le `flock` et y écrit `line`.
fn hold(path: &Path, line: &str) -> File {
    let mut f = OpenOptions::new().create(true).read(true).write(true).truncate(true).open(path).unwrap();
    flock(&f, FlockOperation::NonBlockingLockExclusive).unwrap();
    f.write_all(line.as_bytes()).unwrap();
    f
}
fn read_holder(path: &Path) -> Option<LockHolder> { LockHolder::parse(&std::fs::read_to_string(path).unwrap_or_default()) }
fn dead_pid() -> i32 {
    let mut child = std::process::Command::new("true").spawn().unwrap();
    let pid = child.id() as i32;
    child.wait().unwrap();
    assert!(!holder(pid, LockRole::Cli).is_alive());
    pid
}

// LockPathTests

#[test]
fn the_write_lock_carries_the_database_name() {
    let base = Path::new("/tmp/fouine-verrou");
    for (db, lock) in [("fouine.db", "fouine.lock"), ("c2.db", "c2.lock"), ("ix1.db", "ix1.lock")] {
        assert_eq!(paths::lock(&base.join(db)).file_name().unwrap(), lock);
    }
}

#[test]
fn the_lock_sits_next_to_the_database() {
    let db = Path::new("/tmp/fouine-verrou/c2.db");
    assert_eq!(paths::lock(db).parent(), db.parent());
}

// LockProbeTests

#[test]
fn absent_or_empty_lock_file_is_free() {
    let (_dir, path) = scratch();
    assert_eq!(inspect_lock(&path), LockStatus::Free);
    assert!(!path.exists(), "la sonde ne crée pas le fichier");
    std::fs::write(&path, "").unwrap();
    assert_eq!(inspect_lock(&path), LockStatus::Free);
}

#[test]
fn a_stale_name_without_flock_is_free_and_the_file_is_cleaned() {
    let (_dir, path) = scratch();
    std::fs::write(&path, holder(me(), LockRole::Daemon).line()).unwrap();
    assert!(read_holder(&path).is_some());
    assert_eq!(inspect_lock(&path), LockStatus::Free);
    assert!(read_holder(&path).is_none(), "le nom périmé est effacé");
    assert!(path.exists(), "le fichier reste, seul son contenu part");
}

#[test]
fn living_holder_that_actually_holds_the_flock_is_held() {
    let (_dir, path) = scratch();
    let _fd = hold(&path, &holder(me(), LockRole::Daemon).line());
    let LockStatus::Held(h) = inspect_lock(&path) else { panic!("attendu Held") };
    assert_eq!((h.pid, h.role), (me(), LockRole::Daemon));
    assert!(read_holder(&path).is_some(), "le nom d'un verrou vraiment tenu ne se tronque pas");
}

#[test]
fn the_store_lock_is_seen_held_then_free() {
    let db = db();
    let path = paths::lock(db.path());
    let doc = add(&db, "sonde.pdf");
    let guard = db.write_lock(LockRole::Cli).unwrap();
    assert!(matches!(inspect_lock(&path), LockStatus::Held(_)));
    drop(guard);
    assert_eq!(inspect_lock(&path), LockStatus::Free);
    assert!(doc > 0);
}

#[test]
fn the_own_lock_names_the_current_process() {
    let (_dir, path) = scratch();
    for role in [LockRole::App, LockRole::Cli] {
        let fd = hold(&path, &holder(me(), role).line());
        let LockStatus::Held(h) = inspect_lock(&path) else { panic!("attendu Held pour {}", role.name()) };
        assert_eq!((h.pid, h.role), (me(), role));
        drop(fd);
    }
}

#[test]
fn a_dead_pid_never_looks_like_a_write_in_progress() {
    let (_dir, path) = scratch();
    std::fs::write(&path, holder(dead_pid(), LockRole::Cli).line()).unwrap();
    assert_eq!(inspect_lock(&path), LockStatus::Free);
    assert!(read_holder(&path).is_none());
}

#[test]
fn dead_process_is_stale() {
    let (_dir, path) = scratch();
    let pid = dead_pid();
    let _fd = hold(&path, &holder(pid, LockRole::Cli).line());
    let LockStatus::Stale(h) = inspect_lock(&path) else { panic!("attendu Stale") };
    assert_eq!((h.pid, h.role), (pid, LockRole::Cli));
}

// LockWaitTests

type Heard = Arc<Mutex<Option<(LockHolder, Duration)>>>;
fn listening(store: &Store) -> Heard {
    let heard: Heard = Arc::default();
    let (sink, start) = (heard.clone(), Instant::now());
    store.on_lock_wait(move |h, _| { *sink.lock().unwrap() = Some((h.clone(), start.elapsed())); });
    heard
}

#[test]
fn lock_wait_handler_is_called_immediately_when_lock_is_held() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.db");
    let store = Store::open(&path).unwrap();
    let rival = Store::open(&path).unwrap();
    let _held = rival.write_lock(LockRole::Daemon).unwrap();
    let heard = listening(&store);
    let start = Instant::now();
    let e = store.write_lock_timeout(LockRole::Cli, Duration::from_millis(300)).err().unwrap();
    let elapsed = start.elapsed();
    assert!(matches!(e, FouineError::Database(_)) && is_busy(&e), "{e}");
    let (h, at) = heard.lock().unwrap().clone().expect("l'attente est annoncée");
    assert!(at < Duration::from_millis(150), "annoncée après {at:?}");
    assert_eq!((h.pid, h.role), (me(), LockRole::Daemon));
    assert!(elapsed >= Duration::from_millis(250));
}

#[test]
fn lock_acquisition_succeeds_if_released_during_wait() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.db");
    let store = Store::open(&path).unwrap();
    let rival = Store::open(&path).unwrap();
    let held = rival.write_lock(LockRole::Daemon).unwrap();
    let heard = listening(&store);
    std::thread::scope(|s| {
        s.spawn(move || { std::thread::sleep(Duration::from_millis(100)); drop(held); });
        drop(store.write_lock_timeout(LockRole::Cli, Duration::from_secs(2)).unwrap());
    });
    assert!(heard.lock().unwrap().is_some(), "l'attente a été annoncée au début");
}

// LockHolderTests (FouineIndexTests), part du cœur

#[test]
fn line_round_trip() {
    let since = Timestamp::from_second(1_756_800_000).unwrap();
    let line = LockHolder { pid: 4242, role: LockRole::Daemon, since }.line();
    assert!(line.starts_with("fouine-lock 1 ") && line.contains("pid=4242") && line.contains("role=agent") && line.ends_with('\n'), "{line}");
    let parsed = LockHolder::parse(&line).unwrap();
    assert_eq!((parsed.pid, parsed.role, parsed.since), (4242, LockRole::Daemon, since));
}

#[test]
fn unreadable_lines_name_nobody() {
    for text in ["", "\n", "verrouille", "fouine-lock 1", "pid=12", "fouine-lock 1 pid=zero role=cli",
                 "fouine-lock 1 pid=0 role=cli", "fouine-lock 1 pid=-3 role=cli"] {
        assert_eq!(LockHolder::parse(text), None, "« {text} » ne doit rien nommer");
    }
}

#[test]
fn unknown_fields_are_ignored_and_role_defaults() {
    let parsed = LockHolder::parse("fouine-lock 2 pid=7 host=ailleurs role=hublot\n").unwrap();
    assert_eq!((parsed.pid, parsed.role), (7, LockRole::Cli));
}

#[test]
fn liveness_uses_esrch_only() {
    assert!(holder(me(), LockRole::Cli).is_alive());
    assert!(holder(1, LockRole::Daemon).is_alive(), "init est vivant même s'il ne nous appartient pas");
}

#[test]
fn busy_phrase_names_the_holder_and_is_not_prefixed() {
    let db = db();
    let rival = Store::open(db.path()).unwrap();
    let _held = rival.write_lock(LockRole::Daemon).unwrap();
    let e = db.write_lock_timeout(LockRole::Cli, Duration::from_millis(100)).err().unwrap();
    let phrase = e.to_string();
    assert!(is_busy(&e) && e.exit_code() == 3);
    assert!(phrase.starts_with("database locked by another process — the database is being written by the agent"), "{phrase}");
    assert!(phrase.contains(&format!("pid {}", me())) && phrase.ends_with("; try again when that write is finished"), "{phrase}");
    assert!(!phrase.starts_with("database:"));
    assert_eq!(FouineError::Database("disque plein".into()).to_string(), "database: disque plein");
    assert!(!is_busy(&FouineError::Database("disque plein".into())) && !is_busy(&FouineError::Ocr("Vision".into())));
}

#[test]
fn busy_message_without_holder_says_so() {
    let db = db();
    let path = paths::lock(db.path());
    let _fd = hold(&path, "");
    let e = db.write_lock_timeout(LockRole::Cli, Duration::from_millis(100)).err().unwrap();
    assert!(is_busy(&e));
    assert!(e.to_string().contains(&format!("holder not named in {}", path.display())), "{e}");
}
