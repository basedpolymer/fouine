//! Ce qui arrive à une passe de l'extérieur : tuée net, disque plein, deux à la fois, dossier qui
//! s'en va. Jamais un document perdu, jamais un index abîmé.
use fouine_core::{DocState, LockRole, Store};
use fouine_extract::{ExtractOptions, WorkerPool, supported_extensions};
use fouine_index::{Event, Options, Pass, Summary};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

fn example(name: &str) -> PathBuf {
    let exe = std::env::current_exe().unwrap();
    exe.ancestors().map(|d| d.join("examples").join(name)).find(|p| p.is_file()).expect("exemple construit")
}

fn options() -> Options {
    Options { crawl: true, extract: true, only: None, jobs: 2, deadline: None, consolidate: true,
              pinned_roots: BTreeSet::new(), role: LockRole::Cli }
}

/// Une passe ici même, sur la base donnée.
fn pass(db: &Path, see: &mut dyn FnMut(Event)) -> fouine_core::Result<Summary> {
    let store = Store::open(db).unwrap();
    let o = ExtractOptions::default();
    let pool = WorkerPool::new(&example("lecteur"), 2, o.clone()).unwrap();
    Pass { store: &store, extensions: &supported_extensions(&o), readers: &pool, stop: &|| false }.run(&store.roots().unwrap(), &options(), see)
}

/// Des notes, chacune avec son mot à elle.
fn notes(dir: &Path, n: usize) -> PathBuf {
    let root = dir.join("D");
    for i in 0..n {
        let sub = root.join(format!("s{}", i % 20));
        fs::create_dir_all(&sub).unwrap();
        fs::write(sub.join(format!("n{i}.txt")), format!("La note {i} parle de mot{i}x et de distillation.\n").repeat(40)).unwrap();
    }
    root
}

fn states(db: &Path) -> (i64, i64, i64) {
    let c = rusqlite::Connection::open(db).unwrap();
    c.query_row("SELECT count(*), coalesce(sum(state = 1), 0), coalesce(sum(state = 0), 0) FROM docs", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap()
}

/// L'index est sain, et chaque note s'y trouve par son mot, une fois.
fn sound_and_complete(db: &Path, n: usize) {
    let c = rusqlite::Connection::open(db).unwrap();
    let check: String = c.query_row("PRAGMA integrity_check", [], |r| r.get(0)).unwrap();
    assert_eq!(check, "ok");
    c.execute_batch("INSERT INTO page_fts(page_fts) VALUES('integrity-check'); INSERT INTO docs_fts(docs_fts) VALUES('integrity-check');").unwrap();
    let (all, read, _) = states(db);
    assert_eq!((all, read), (n as i64, n as i64));
    for i in [0, n / 3, n / 2, n - 1] {
        let hits: i64 = c.query_row("SELECT count(*) FROM page_fts WHERE page_fts MATCH ?", [format!("mot{i}x")], |r| r.get(0)).unwrap();
        assert_eq!(hits, 1, "mot{i}x");
    }
    let pages: i64 = c.query_row("SELECT count(*) FROM page_src", [], |r| r.get(0)).unwrap();
    assert_eq!(pages, n as i64);
}

/// `kill -9` en pleine écriture, trois fois de suite : la passe suivante reprend où elle en était,
/// sur un index intact.
#[test]
fn tuee_net_puis_reprise() {
    let dir = tempfile::tempdir().unwrap();
    let n = 1_500;
    let root = notes(dir.path(), n);
    let db = dir.path().join("base.db");
    let mut seen = vec![];
    for round in 0..3 {
        let mut child = Command::new(example("debit")).arg(&db).arg("2").arg(&root).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
        // Tuée dès que ce tour a rangé quelque chose de neuf.
        let start = Instant::now();
        let before = seen.last().copied().unwrap_or(0);
        loop {
            std::thread::sleep(Duration::from_millis(5));
            let read = db.exists().then(|| rusqlite::Connection::open(&db).ok()?.query_row("SELECT count(*) FROM docs WHERE state = 1", [], |r| r.get::<_, i64>(0)).ok()).flatten();
            if read.is_some_and(|r| r > before) || start.elapsed() > Duration::from_secs(60) { break }
        }
        child.kill().unwrap();
        assert!(child.wait().unwrap().code().is_none(), "tour {round} : tuée, pas finie");
        let (all, read, discovered) = states(&db);
        assert_eq!(all, n as i64, "le parcours est rangé d'un coup");
        assert_eq!(read + discovered, all, "ni échec ni saut");
        seen.push(read);
    }
    assert!(seen.windows(2).all(|w| w[0] < w[1]) && *seen.last().unwrap() < n as i64, "{seen:?}");
    let s = pass(&db, &mut |_| {}).unwrap();
    assert_eq!((s.counters.extracted as i64, s.counters.failed), (n as i64 - seen[2], 0));
    sound_and_complete(&db, n);
}

/// Le disque se remplit en pleine passe : elle s'arrête sur une erreur, l'index reste sain, et
/// une fois de la place faite, la passe suivante finit le travail.
#[test]
fn disque_plein_puis_place_faite() {
    let dir = tempfile::tempdir().unwrap();
    let n = 600;
    let root = notes(dir.path(), n);
    let db = dir.path().join("base.db");
    // Pas un fichier de plus de 600 Kio : la base, son journal et le verrou le sentent. Le signal
    // qui tuerait le programme est ignoré, comme quand c'est le disque qui est plein.
    let o = Command::new("sh").arg("-c").arg(r#"ulimit -f 1200; trap "" XFSZ; exec "$0" "$@""#)
        .arg(example("debit")).arg(&db).arg("2").arg(&root).output().unwrap();
    assert!(!o.status.success(), "{o:?}");
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains("Database") || err.contains("database") || err.contains("disk"), "{err}");
    let (all, read, discovered) = states(&db);
    assert!(read < all && read + discovered == all, "{all} {read} {discovered}");
    pass(&db, &mut |_| {}).unwrap();
    sound_and_complete(&db, n);
}

/// Le même avec un VRAI disque plein : un tmpfs de 8 Mio monté dans un espace de noms à soi
/// (`unshare`, sans être root), presque rempli d'un lest. La passe bute sur ENOSPC ; le lest
/// enlevé, la suivante finit. Sans espace de noms permis, l'essai le dit et passe.
#[test]
fn un_vrai_disque_plein() {
    let dir = tempfile::tempdir().unwrap();
    let n = 600;
    let root = notes(dir.path(), n);
    let (disk, full, after) = (dir.path().join("disque"), dir.path().join("plein"), dir.path().join("apres"));
    for d in [&disk, &full, &after] { fs::create_dir(d).unwrap(); }
    let script = r#"set -e
        mount -t tmpfs -o size=8m tmpfs "$1"
        dd if=/dev/zero of="$1/lest" bs=1k count=7200 2>/dev/null
        if "$4" "$1/base.db" 2 "$5" > /dev/null 2> "$2/erreur"; then exit 3; fi
        cp "$1"/base.db* "$2"
        rm "$1/lest"
        "$4" "$1/base.db" 2 "$5" > /dev/null
        cp "$1"/base.db* "$3""#;
    let o = Command::new("unshare").args(["-rm", "sh", "-c", script, "sh"]).args([&disk, &full, &after, &example("debit"), &root]).output();
    let Some(o) = o.ok().filter(|o| !String::from_utf8_lossy(&o.stderr).contains("unshare:")) else {
        eprintln!("pas d'espace de noms à soi ici : essai sauté");
        return;
    };
    assert!(o.status.success(), "{o:?}");
    let err = fs::read_to_string(full.join("erreur")).unwrap();
    assert!(err.contains("database or disk is full"), "{err}");
    let (all, read, discovered) = states(&full.join("base.db"));
    assert!(read < all && read + discovered == all, "{all} {read} {discovered}");
    let check: String = rusqlite::Connection::open(full.join("base.db")).unwrap().query_row("PRAGMA quick_check", [], |r| r.get(0)).unwrap();
    assert_eq!(check, "ok");
    sound_and_complete(&after.join("base.db"), n);
}

/// Deux passes à la fois sur le même index : l'une attend l'autre, rien n'est lu deux fois.
#[test]
fn deux_passes_a_la_fois() {
    let dir = tempfile::tempdir().unwrap();
    let n = 400;
    let root = notes(dir.path(), n);
    let db = dir.path().join("base.db");
    Store::open(&db).unwrap().add_root(&root, None).unwrap();
    let results = std::thread::scope(|s| {
        let a = s.spawn(|| pass(&db, &mut |_| {}));
        let b = s.spawn(|| pass(&db, &mut |_| {}));
        [a.join().unwrap(), b.join().unwrap()]
    });
    let mut extracted = 0;
    for r in &results {
        match r {
            Ok(s) => { extracted += s.counters.extracted; assert_eq!(s.counters.failed, 0); }
            Err(e) => assert!(fouine_core::is_busy(e), "{e}"),
        }
    }
    assert_eq!(extracted, n, "chacun une fois");
    sound_and_complete(&db, n);
}

/// Un dossier qui s'en va pendant la lecture (déplacé, disque débranché) : ses documents ne sont
/// pas en échec, la passe suivante les retrouve.
#[test]
fn un_dossier_qui_s_en_va_pendant_la_lecture() {
    let dir = tempfile::tempdir().unwrap();
    let n = 200;
    let root = notes(dir.path(), n);
    let db = dir.path().join("base.db");
    Store::open(&db).unwrap().add_root(&root, None).unwrap();
    let (mut moved, mut abandoned) = (false, 0);
    let s = pass(&db, &mut |e| match e {
        Event::ExtractionStarts { .. } if !moved => {
            moved = true;
            fs::rename(root.join("s3"), root.join("ailleurs")).unwrap();
        }
        Event::Abandoned { .. } => abandoned += 1,
        _ => {}
    }).unwrap();
    assert_eq!((s.counters.failed, abandoned, s.counters.extracted), (0, 10, n - 10));
    assert!(!s.cancelled);
    let (_, _, discovered) = states(&db);
    assert_eq!(discovered, 10);
    let s = pass(&db, &mut |_| {}).unwrap();
    assert_eq!((s.crawl.moved, s.counters.extracted), (10, 10));
    sound_and_complete(&db, n);
    assert_eq!(states(&db).1, n as i64);
    let c = rusqlite::Connection::open(&db).unwrap();
    let failed: i64 = c.query_row("SELECT count(*) FROM docs WHERE state <> ?", [DocState::Extracted.code()], |r| r.get(0)).unwrap();
    assert_eq!(failed, 0);
}
