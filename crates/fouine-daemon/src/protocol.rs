//! Ce qui se dit sur la prise : une demande JSON par ligne, une réponse JSON par ligne.
//! Le contrat est dans docs/demon.md.
use fouine_core::{CrawlSummary, FouineError, Result, paths};
use fouine_index::Counters;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

fn yes() -> bool { true }
fn ten() -> usize { 10 }

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Request {
    /// → [`Status`].
    Status,
    /// → un [`Status`] tout de suite, puis à chaque changement, jusqu'à ce que le client raccroche.
    Follow,
    /// → la même réponse que `fouine search --json`. `names` : combien de fichiers trouvés par leur nom.
    Search { query: String, #[serde(default = "ten")] limit: usize, #[serde(default)] offset: usize, #[serde(default)] names: usize },
    /// → la même réponse que `fouine names --json`.
    Names { query: String, #[serde(default = "ten")] limit: usize },
    /// Inscrit un dossier et l'indexe. → [`Added`].
    AddRoot { path: PathBuf, #[serde(default)] label: Option<String> },
    /// Cesse d'indexer ; `purge` efface aussi ses documents de l'index. → `{}`.
    RemoveRoot { id: i64, #[serde(default)] purge: bool },
    /// Remplace les exclusions gardées d'une racine (le JSON de `StoredRules`). → `{}`.
    SetRules { id: i64, rules: Option<String> },
    /// Une passe. Aucune racine : toutes, et les noms de la machine. → [`Queued`].
    Index { #[serde(default)] roots: Vec<i64>, #[serde(default = "yes")] crawl: bool, #[serde(default = "yes")] extract: bool,
            #[serde(default)] only: Option<i64> },
    /// Arrête la passe et celles qui attendent ; ce qui n'est pas lu le sera à la prochaine. → `{}`.
    Stop,
    /// Lire les scans et les enregistrements qui attendent sans attendre que l'ordinateur soit libre,
    /// jusqu'à la fin de la file, à `now: false` ou à `stop`. → `{}`.
    ReadScans { #[serde(default = "yes")] now: bool },
    /// Les réglages ont changé : les relire sans attendre. → `{}`.
    Reload,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Added { pub id: i64, pub label: String, pub pass: u64 }

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Queued { /// Le numéro à attendre dans `status.reports`.
    pub pass: u64 }

/// Une erreur, et le code de sortie que la commande en ferait.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Failure { pub message: String, pub code: i32 }

impl From<FouineError> for Failure {
    fn from(e: FouineError) -> Self { Self { message: e.to_string(), code: e.exit_code() } }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase { #[default] Starting, Idle, Crawl, Extract, /// Fusion de l'index, vocabulaire.
    Optimize, /// Scans lus, enregistrements écoutés : `done` et `total` comptent des pages.
    Ocr, /// Un autre programme écrit dans l'index, ou une condition de la reconnaissance manque.
    Waiting, Stopped }

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Status {
    pub version: String,
    pub pid: u32,
    pub database: PathBuf,
    pub phase: Phase,
    /// Le document en cours de lecture, ou ce qu'on attend.
    pub detail: String,
    /// Documents lus, et à lire, dans la passe en cours.
    pub done: usize,
    pub total: usize,
    /// La passe en cours.
    pub pass: Option<u64>,
    /// Les passes qui attendent.
    pub queued: Vec<u64>,
    /// Les dernières finies, la plus récente à la fin.
    pub reports: Vec<Report>,
    pub watch: Watch,
    pub names: Option<NamesState>,
    /// Pages qui attendent une reconnaissance.
    pub ocr_queue: i64,
    /// Les racines montées que le démon n'a pas le droit de lire, par étiquette : sur le Mac, ses
    /// autorisations ne sont pas celles du terminal.
    #[serde(default)]
    pub unreadable: Vec<String>,
    /// On a demandé de les lire maintenant ([`Request::ReadScans`]).
    #[serde(default)]
    pub reading_now: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Watch { pub folders: usize, /// Faux : le système refuse d'en surveiller plus, des passes régulières compensent.
    pub complete: bool }

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct NamesState { pub entries: usize, /// Apparues depuis le dernier parcours.
    pub recent: usize, /// Secondes epoch.
    pub built_at: u64, pub walking: bool }

/// Le bilan d'une passe.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Report {
    pub pass: u64,
    /// Secondes epoch.
    pub finished_at: u64,
    pub roots: Vec<RootReport>,
    pub documents: Documents,
    pub stopped: bool,
    /// Ce qui a arrêté la passe entière.
    pub error: Option<Failure>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RootReport { pub label: String, pub seen: usize, pub added: usize, pub updated: usize, pub removed: usize, pub skipped: usize,
                        pub moved: usize, pub error: Option<Failure> }

impl RootReport {
    pub fn new(label: &str, s: CrawlSummary) -> Self {
        Self { label: label.into(), seen: s.seen, added: s.added, updated: s.updated, removed: s.removed, skipped: s.skipped, moved: s.moved, error: None }
    }
    pub fn summary(&self) -> CrawlSummary {
        CrawlSummary { seen: self.seen, added: self.added, updated: self.updated, removed: self.removed, skipped: self.skipped, moved: self.moved }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Documents { pub total: usize, pub done: usize, pub extracted: usize, pub failed: usize, pub skipped: usize, pub pages: usize, pub queued: usize }

impl Documents {
    /// Une longue passe se fait en tranches : la suivante compte à partir de là.
    pub fn plus(self, c: &Counters) -> Self {
        Self { total: self.done + c.total, done: self.done + c.done, extracted: self.extracted + c.extracted, failed: self.failed + c.failed,
               skipped: self.skipped + c.skipped, pages: self.pages + c.pages, queued: self.queued + c.queued }
    }
}

/// `sun_path`, zéro final compris.
const LONGEST_SOCKET: usize = if cfg!(target_os = "macos") { 104 } else { 108 };

/// La prise, réservée à l'utilisateur. Chaque base a la sienne : une copie ouverte par `FOUINE_DB`
/// ne parle jamais au démon de l'index réel.
pub fn socket_path(database: &Path) -> Result<PathBuf> {
    let dir = paths::runtime_dir()
        .ok_or_else(|| FouineError::Usage("XDG_RUNTIME_DIR is not set: there is no private place for the socket of fouined".into()))?;
    let usual = paths::data_dir().join("fouine.db");
    let name = if database == usual { "fouined.sock".into() } else { format!("fouined-{:016x}.sock", fnv(database)) };
    let path = dir.join(name);
    if path.as_os_str().len() >= LONGEST_SOCKET {
        return Err(FouineError::Usage(format!("the socket of fouined would be {}: the system refuses a path of {LONGEST_SOCKET} bytes or more; \
                                               set XDG_RUNTIME_DIR to a shorter private folder", path.display())))
    }
    Ok(path)
}

/// Le même nombre dans tous les programmes, quelle que soit leur version (FNV-1a).
fn fnv(database: &Path) -> u64 {
    let dir = database.parent().map(|d| d.canonicalize().unwrap_or_else(|_| d.into())).unwrap_or_default();
    let whole = dir.join(database.file_name().unwrap_or_default());
    whole.as_os_str().as_bytes().iter().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ *b as u64).wrapping_mul(0x0100_0000_01b3))
}

/// L'autre bout de la prise est-il au même utilisateur ?
pub(crate) fn same_user(s: &UnixStream) -> bool {
    let me = rustix::process::getuid();
    #[cfg(target_os = "linux")]
    { rustix::net::sockopt::socket_peercred(s).is_ok_and(|c| c.uid == me) }
    #[cfg(not(target_os = "linux"))]
    {
        use std::os::fd::AsRawFd;
        let (mut uid, mut gid) = (libc::uid_t::MAX, libc::gid_t::MAX);
        // SAFETY: une prise ouverte, deux entiers à remplir.
        let read = unsafe { libc::getpeereid(s.as_raw_fd(), &mut uid, &mut gid) };
        read == 0 && uid == me.as_raw()
    }
}

pub struct Client { stream: BufReader<UnixStream> }

/// Une sonde (`status`, `doctor`, l'outil d'état du serveur MCP) n'attend pas un démon bloqué plus
/// longtemps que celle du Swift n'attendait launchd.
pub const PROBE: Duration = Duration::from_millis(500);

impl Client {
    /// `None` : aucun démon ne sert cette base. L'index se lit alors directement.
    pub fn connect(database: &Path) -> Option<Self> { Self::at(&socket_path(database).ok()?, Duration::from_secs(30)) }

    /// Pour savoir où en est le démon, pas pour lui confier un travail : chaque réponse vient en
    /// [`PROBE`] au plus, ou c'est qu'il ne répond pas.
    pub fn probe(database: &Path) -> Option<Self> { Self::at(&socket_path(database).ok()?, PROBE) }

    fn at(socket: &Path, wait: Duration) -> Option<Self> {
        let stream = UnixStream::connect(socket).ok()?;
        stream.set_read_timeout(Some(wait)).ok()?;
        stream.set_write_timeout(Some(wait.min(Duration::from_secs(5)))).ok()?;
        same_user(&stream).then(|| Self { stream: BufReader::new(stream) })
    }

    pub fn ask<T: DeserializeOwned>(&mut self, request: &Request) -> Result<T, Failure> {
        self.send(request)?;
        self.next()
    }

    fn send(&mut self, request: &Request) -> Result<(), Failure> {
        let mut line = serde_json::to_vec(request).expect("une demande");
        line.push(b'\n');
        self.stream.get_mut().write_all(&line).map_err(lost)
    }

    fn next<T: DeserializeOwned>(&mut self) -> Result<T, Failure> {
        let mut line = String::new();
        if self.stream.read_line(&mut line).map_err(lost)? == 0 { return Err(lost("it closed the connection")) }
        let mut answer: Value = serde_json::from_str(&line).map_err(lost)?;
        if let Some(e) = answer.get_mut("error") { return Err(serde_json::from_value(e.take()).map_err(lost)?) }
        serde_json::from_value(answer["ok"].take()).map_err(lost)
    }

    /// Chaque état jusqu'à ce que `see` rende quelque chose.
    pub fn follow<T>(&mut self, mut see: impl FnMut(Status) -> Option<T>) -> Result<T, Failure> {
        // Au repos, rien ne vient pendant des heures ; un démon mort, lui, ferme la prise.
        self.stream.get_ref().set_read_timeout(None).map_err(lost)?;
        self.send(&Request::Follow)?;
        loop { if let Some(out) = see(self.next()?) { return Ok(out) } }
    }
}

fn lost(e: impl std::fmt::Display) -> Failure { Failure { message: format!("fouined does not answer: {e}"), code: 1 } }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn les_demandes_s_ecrivent_a_la_main() {
        let read = |s| serde_json::from_str::<Request>(s).unwrap();
        assert_eq!(read(r#"{"do":"status"}"#), Request::Status);
        assert_eq!(read(r#"{"do":"names","query":"a b"}"#), Request::Names { query: "a b".into(), limit: 10 });
        assert_eq!(read(r#"{"do":"index"}"#), Request::Index { roots: vec![], crawl: true, extract: true, only: None });
        assert_eq!(read(r#"{"do":"add_root","path":"/a"}"#), Request::AddRoot { path: "/a".into(), label: None });
        assert!(serde_json::from_str::<Request>(r#"{"do":"rien"}"#).is_err());
    }

    #[test]
    fn une_sonde_n_attend_pas_un_demon_bloque() {
        let d = tempfile::tempdir().unwrap();
        let socket = d.path().join("s.sock");
        let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
        // Il prend la demande et n'y répond jamais.
        let _held = std::thread::spawn(move || { let s = listener.accept(); std::thread::sleep(Duration::from_secs(5)); drop(s) });
        let start = std::time::Instant::now();
        let failed = Client::at(&socket, PROBE).unwrap().ask::<Status>(&Request::Status).unwrap_err();
        assert!(start.elapsed() < Duration::from_secs(2) && failed.message.starts_with("fouined does not answer"), "{:?}", start.elapsed());
    }

    #[test]
    fn une_prise_par_base() {
        let d = tempfile::tempdir().unwrap();
        let [a, b] = ["a.db", "b.db"].map(|n| socket_path(&d.path().join(n)).unwrap());
        assert!(a != b && a.parent() == b.parent() && !a.ends_with("fouined.sock"));
    }
}
