//! Le démon au repos devant une file de scans, sans modèle : il attend, le dit, et s'arrête proprement.
use fouine_daemon::protocol::{Added, Client, Phase, Queued, Request};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// macOS lit les scans sans modèle : là, ce sont des enregistrements qui attendent le leur.
const EXT: &str = if cfg!(target_os = "macos") { "wav" } else { "bmp" };
const MODEL: &str = if cfg!(target_os = "macos") { "fouine models install speech" } else { "fouine models install ocr" };

/// De quoi entrer dans la file, écrit à la main : quatre secondes de son, ou une image blanche assez lourde.
fn scan(path: &Path) {
    if EXT == "wav" {
        let (rate, size) = (16_000u32, 4 * 32_000u32);
        let mut wav = [&b"RIFF"[..], &(36 + size).to_le_bytes(), b"WAVEfmt "].concat();
        for n in [16, 1 | 1 << 16, rate, 2 * rate, 2 | 16 << 16] { wav.extend(n.to_le_bytes()); }
        wav.extend([&b"data"[..], &size.to_le_bytes()].concat());
        wav.extend((0..size / 2).flat_map(|i| (if i / 40 % 2 == 0 { 8_000i16 } else { -8_000 }).to_le_bytes()));
        return fs::write(path, wav).unwrap()
    }
    let (side, size) = (400u32, 400 * 400 * 3u32);
    let mut bmp = b"BM".to_vec();
    for n in [54 + size, 0, 54, 40, side, side, 1 | 24 << 16, 0, size, 2835, 2835, 0, 0] { bmp.extend(n.to_le_bytes()); }
    bmp.resize(54 + size as usize, 255);
    fs::write(path, bmp).unwrap();
}

#[test]
fn la_file_attend_son_modele_et_le_journal_le_dit() {
    let dir = tempfile::tempdir_in("/tmp").unwrap();
    let root = dir.path().canonicalize().unwrap();
    for d in ["home/scans", "run", "modeles"] { fs::create_dir_all(root.join(d)).unwrap(); }
    for n in ["a", "b"] { scan(&root.join(format!("home/scans/{n}.{EXT}"))); }
    let db = root.join("base/fouine.db");
    // SAFETY: avant tout fil.
    unsafe { std::env::set_var("XDG_RUNTIME_DIR", root.join("run")); }
    // Les conditions de la machine sont désarmées : l'essai ne dépend ni de sa chaleur ni de sa charge.
    let mut child = Command::new(env!("CARGO_BIN_EXE_fouined")).env("FOUINE_DB", &db).env("HOME", root.join("home"))
        .env("XDG_RUNTIME_DIR", root.join("run")).env_remove("XDG_STATE_HOME").env_remove("FOUINE_AGENT_LOG")
        .env("FOUINE_MODELS", root.join("modeles")).env("FOUINE_AGENT_POLL_SECONDS", "5")
        .env("FOUINE_AGENT_REQUIRE_AC", "0").env("FOUINE_AGENT_PAUSE_LOW_POWER", "0").env("FOUINE_AGENT_PAUSE_ON_THERMAL", "0")
        .env("FOUINE_AGENT_PAUSE_IN_USE", "0").stderr(Stdio::null()).spawn().unwrap();
    let end = Instant::now() + Duration::from_secs(20);
    let client = || loop {
        if let Some(c) = Client::connect(&db) { return c }
        assert!(Instant::now() < end, "le démon ne répond pas");
        std::thread::sleep(Duration::from_millis(20));
    };
    let added: Added = client().ask(&Request::AddRoot { path: root.join("home/scans"), label: None }).unwrap();
    let report = client().follow(|s| s.reports.into_iter().find(|r| r.pass == added.pass)).unwrap();
    assert_eq!(report.documents.queued, 2, "{report:?}");

    let waiting = client().follow(|s| (s.phase == Phase::Waiting).then_some(s)).unwrap();
    assert!(waiting.detail.contains(MODEL) && waiting.ocr_queue == 2, "{waiting:?}");
    let store = fouine_core::Store::open_read_only(&db).unwrap();
    let told = store.agent_status().unwrap().unwrap();
    assert_eq!((told.phase, told.total), (fouine_core::AgentPhase::Waiting, 2));

    let log = root.join(if cfg!(target_os = "macos") { "home/Library/Logs/io.github.basedpolymer.fouine/fouine.log" } else { "home/.local/state/fouine/fouine.log" });
    assert_eq!(fs::metadata(&log).unwrap().permissions().mode() & 0o777, 0o600);
    let text = fs::read_to_string(&log).unwrap();
    for line in ["started (pid", "OCR conditions TURNED OFF by the settings", "OCR conditions: AC power", "settings forced by the environment",
                 "OCR waiting — "] {
        assert!(text.contains(line), "{line}\n{text}");
    }
    assert!(!text.contains(&format!("a.{EXT}")) && !text.contains("/scans"), "aucun nom de document\n{text}");
    // Une autre passe, et la file attend toujours le même modèle : ni lot lancé pour rien, ni redite.
    let again: Queued = client().ask(&Request::Index { roots: vec![], crawl: true, extract: true, only: None }).unwrap();
    client().follow(|s| s.reports.into_iter().find(|r| r.pass == again.pass)).unwrap();
    client().follow(|s| (s.phase == Phase::Waiting).then_some(s)).unwrap();
    let text = fs::read_to_string(&log).unwrap();
    assert_eq!(text.matches("OCR waiting — ").count(), 1, "une attente se dit une fois\n{text}");
    assert!(!text.contains("OCR: batch of"), "{text}");

    // Lire maintenant : l'état le dit, la file attend toujours son modèle ; « arrêter » l'annule.
    client().ask::<serde_json::Value>(&Request::ReadScans { now: true }).unwrap();
    client().follow(|s| (s.reading_now && s.phase == Phase::Waiting).then_some(())).unwrap();
    client().ask::<serde_json::Value>(&Request::Stop).unwrap();
    client().follow(|s| (!s.reading_now && s.phase == Phase::Waiting && s.ocr_queue == 2).then_some(())).unwrap();

    // Une racine qu'on ne peut plus lire arrête la reconnaissance, et le journal le dit une fois.
    fs::create_dir_all(root.join("home/Vrac")).unwrap();
    let _: Added = client().ask(&Request::AddRoot { path: root.join("home/Vrac"), label: None }).unwrap();
    fs::set_permissions(root.join("home/Vrac"), fs::Permissions::from_mode(0o000)).unwrap();
    let blocked = client().follow(|s| s.detail.contains("unreadable root(s): Vrac").then_some(s)).unwrap();
    fs::set_permissions(root.join("home/Vrac"), fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(blocked.phase, Phase::Waiting);
    let text = fs::read_to_string(&log).unwrap();
    assert_eq!(text.matches("root “Vrac” IGNORED — permission denied").count(), 1, "{text}");

    rustix::process::kill_process(rustix::process::Pid::from_child(&child), rustix::process::Signal::TERM).unwrap();
    assert!(child.wait().unwrap().success());
    let told = store.agent_status().unwrap().unwrap();
    assert_eq!((told.phase, told.detail.as_str()), (fouine_core::AgentPhase::Stopped, "signal-received(SIGTERM)"));
    assert!(fs::read_to_string(&log).unwrap().trim_end().ends_with("info  stopped"));
}
