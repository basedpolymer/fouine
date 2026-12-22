//! Le vrai démon, sa vraie prise, une base et un dossier personnel jetables.
use fouine_core::DocState;
use fouine_daemon::protocol::{Added, Client, Phase, Queued, Report, Request, Status};
use serde_json::Value;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

struct Bench { dir: tempfile::TempDir, child: Child }

/// Tout est sous `/tmp`, ici et dans les essais voisins : le dossier temporaire du Mac est trop long pour une prise.
/// `XDG_RUNTIME_DIR` et `HOME` valent pour tout le processus : un seul banc, donc un seul essai.
fn start(dir: &tempfile::TempDir) -> Child {
    let root = dir.path().canonicalize().unwrap();
    Command::new(env!("CARGO_BIN_EXE_fouined")).env("FOUINE_DB", root.join("base/fouine.db")).env("HOME", root.join("home"))
        .env("XDG_RUNTIME_DIR", root.join("run")).stderr(Stdio::null()).spawn().unwrap()
}

impl Bench {
    fn new() -> Self {
        let dir = tempfile::tempdir_in("/tmp").unwrap();
        for d in ["home/Cours", "home/Vrac", "run"] { fs::create_dir_all(dir.path().join(d)).unwrap(); }
        // SAFETY: avant tout fil.
        unsafe { std::env::set_var("XDG_RUNTIME_DIR", dir.path().canonicalize().unwrap().join("run")); }
        Self { child: start(&dir), dir }
    }
    fn home(&self) -> PathBuf { self.dir.path().canonicalize().unwrap().join("home") }
    fn db(&self) -> PathBuf { self.dir.path().canonicalize().unwrap().join("base/fouine.db") }
    fn client(&self) -> Client {
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            if let Some(c) = Client::connect(&self.db()) { return c }
            assert!(Instant::now() < end, "le démon ne répond pas");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    fn ask(&self, r: Request) -> Value { self.client().ask(&r).unwrap() }
    fn finished(&self, pass: u64) -> Report {
        self.client().follow(|s| s.reports.into_iter().find(|r| r.pass == pass)).unwrap()
    }
    /// La surveillance attend trois secondes de calme, et une passe automatique en suit une autre de loin.
    fn eventually(&self, what: &str, mut ok: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(40);
        while !ok() {
            assert!(Instant::now() < end, "{what}");
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    /// Centièmes de seconde de processeur pris par un fil.
    #[cfg(target_os = "macos")]
    fn ticks(&self, thread: &str) -> u64 {
        const LIST_THREADS: libc::c_int = 6;
        let (pid, mut ids) = (self.child.id() as libc::c_int, [0u64; 256]);
        // SAFETY: un tampon à remplir, de la taille annoncée.
        let ask = |kind, which, out: *mut libc::c_void, size| unsafe { libc::proc_pidinfo(pid, kind, which, out, size as libc::c_int) };
        let filled = ask(LIST_THREADS, 0, ids.as_mut_ptr().cast(), size_of_val(&ids)) as usize / size_of::<u64>();
        assert!(filled > 0, "aucun fil lisible");
        ids[..filled].iter().filter_map(|id| {
            // SAFETY: que des nombres et des caractères.
            let mut info: libc::proc_threadinfo = unsafe { std::mem::zeroed() };
            let size = size_of_val(&info);
            if ask(libc::PROC_PIDTHREADINFO, *id, (&raw mut info).cast(), size) as usize != size { return None }
            let name: Vec<u8> = info.pth_name.iter().take_while(|c| **c != 0).map(|c| *c as u8).collect();
            (name == thread.as_bytes()).then_some((info.pth_user_time + info.pth_system_time) / 10_000_000)
        }).sum()
    }
    /// Centièmes de seconde de processeur pris par un fil.
    #[cfg(target_os = "linux")]
    fn ticks(&self, thread: &str) -> u64 {
        fs::read_dir(format!("/proc/{}/task", self.child.id())).unwrap().flatten().filter_map(|t| {
            let stat = fs::read_to_string(t.path().join("stat")).ok()?;
            let f: Vec<&str> = stat.rsplit_once(')')?.1.split_whitespace().collect();
            stat.contains(&format!("({thread})")).then(|| f[11].parse::<u64>().unwrap() + f[12].parse::<u64>().unwrap())
        }).sum()
    }
    fn pages(&self, word: &str) -> i64 {
        self.ask(Request::Search { query: word.into(), limit: 5, offset: 0, names: 0 })["total_pages"].as_i64().unwrap()
    }
}
impl Drop for Bench { fn drop(&mut self) { let _ = self.child.kill(); let _ = self.child.wait(); } }

#[test]
fn de_la_racine_ajoutee_a_l_arret() {
    let mut b = Bench::new();
    fs::write(b.home().join("Cours/gaz.txt"), "La distillation de l'azote liquide demande une colonne et de la patience.").unwrap();

    // Une prise à l'utilisateur seul, et un seul démon.
    let socket = fouine_daemon::socket_path(&b.db()).unwrap();
    let s: Status = b.client().ask(&Request::Status).unwrap();
    assert_eq!((s.pid, s.database), (b.child.id(), b.db()));
    assert_eq!(fs::metadata(&socket).unwrap().permissions().mode() & 0o777, 0o600);
    assert_eq!(fs::metadata(socket.parent().unwrap()).unwrap().permissions().mode() & 0o777, 0o700);
    assert_eq!(start(&b.dir).wait().unwrap().code(), Some(64));

    // Des demandes refusées ne coupent pas la conversation.
    let mut c = b.client();
    for r in [Request::AddRoot { path: "/usr".into(), label: None }, Request::RemoveRoot { id: 99, purge: true },
              Request::Index { roots: vec![7], crawl: true, extract: true, only: None }, Request::Search { query: "\"".into(), limit: 1, offset: 0, names: 0 }] {
        assert_eq!(c.ask::<Value>(&r).unwrap_err().code, 64, "{r:?}");
    }

    let added: Added = c.ask(&Request::AddRoot { path: b.home().join("Cours"), label: None }).unwrap();
    let report = b.finished(added.pass);
    assert_eq!((report.roots[0].label.as_str(), report.roots[0].added, report.documents.extracted, report.error), ("Cours", 1, 1, None));
    assert_eq!(b.pages("azote"), 1);
    b.client().follow(|s| (s.phase == Phase::Idle).then_some(())).unwrap();

    // Ce qui change s'indexe tout seul, ce qui disparaît s'en va.
    fs::write(b.home().join("Cours/eau.txt"), "L'électrolyse de l'eau dégage du dihydrogène à la cathode.").unwrap();
    b.eventually("un fichier neuf s'indexe", || b.pages("cathode") == 1);
    fs::remove_file(b.home().join("Cours/gaz.txt")).unwrap();
    b.eventually("un fichier effacé s'en va", || b.pages("azote") == 0);

    // Une règle posée par la prise retire ses documents ; levée, elle les rend.
    let id = added.id;
    b.ask(Request::SetRules { id, rules: Some(r#"["*.txt"]"#.into()) });
    b.eventually("une règle posée", || b.pages("cathode") == 0);
    b.ask(Request::SetRules { id, rules: None });
    b.eventually("une règle levée", || b.pages("cathode") == 1);

    // Au repos, le fil des passes dort.
    b.client().follow(|s| (s.phase == Phase::Idle).then_some(())).unwrap();
    std::thread::sleep(Duration::from_millis(500));
    let before = b.ticks("passe");
    std::thread::sleep(Duration::from_secs(1));
    assert!(before > 0, "le fil des passes a travaillé");
    assert!(b.ticks("passe") - before <= 1);

    // Deux demandes pareilles n'en font qu'une ; l'arrêt leur donne un bilan.
    let Queued { pass } = b.client().ask(&Request::Index { roots: vec![id], crawl: true, extract: true, only: None }).unwrap();
    assert_eq!(b.finished(pass).roots[0].seen, 1);
    b.ask(Request::Stop);

    b.ask(Request::RemoveRoot { id, purge: true });
    assert_eq!(b.pages("cathode"), 0);

    // SIGTERM : la prise s'en va, et l'index sait que le démon est arrêté.
    rustix::process::kill_process(rustix::process::Pid::from_child(&b.child), rustix::process::Signal::TERM).unwrap();
    assert!(b.child.wait().unwrap().success());
    assert!(!socket.exists() && Client::connect(&b.db()).is_none());
    let store = fouine_core::Store::open_read_only(&b.db()).unwrap();
    assert_eq!(store.agent_status().unwrap().unwrap().phase, fouine_core::AgentPhase::Stopped);
    assert!(store.list_documents(&Default::default(), fouine_core::DocumentOrder::Path, 10, 0).unwrap().iter().all(|d| d.state == DocState::Extracted));
}
