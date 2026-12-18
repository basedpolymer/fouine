//! Le verrou d'écriture nommé : un `flock` sur `<base>.lock`, où le détenteur écrit qui il est.
//! Les lectures ne le prennent jamais.
use crate::{FouineError, Result};
use jiff::Timestamp;
use rustix::fs::{FlockOperation, flock};
use std::fs::{File, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockRole { App, Cli, Daemon, Mcp }

impl LockRole {
    /// Le nom écrit dans le fichier et publié en JSON.
    pub fn name(self) -> &'static str {
        match self { Self::App => "app", Self::Cli => "cli", Self::Daemon => "agent", Self::Mcp => "mcp" }
    }
    pub fn from_name(s: &str) -> Option<Self> {
        [Self::App, Self::Cli, Self::Daemon, Self::Mcp].into_iter().find(|r| r.name() == s)
    }
    pub fn english(self) -> &'static str {
        match self {
            Self::App => "the app",
            Self::Cli => "the fouine command",
            Self::Daemon => "the agent",
            Self::Mcp => "the assistant server",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockHolder { pub pid: i32, pub role: LockRole, pub since: Timestamp }

const MAGIC: &str = "fouine-lock";

impl LockHolder {
    pub(crate) fn line(&self) -> String {
        format!("{MAGIC} 1 pid={} role={} since={}\n", self.pid, self.role.name(), iso(self.since))
    }

    pub fn parse(text: &str) -> Option<Self> {
        let line = text.lines().next()?;
        if !line.split(' ').any(|t| t == MAGIC) { return None }
        let field = |k: &str| line.split(' ').filter_map(|t| t.split_once('=')).find(|f| f.0 == k).map(|f| f.1);
        let pid = field("pid")?.parse().ok().filter(|p| *p > 0)?;
        Some(Self {
            pid,
            role: field("role").and_then(LockRole::from_name).unwrap_or(LockRole::Cli),
            since: field("since").and_then(|s| s.parse().ok()).unwrap_or_else(Timestamp::now),
        })
    }

    pub fn is_alive(&self) -> bool { pid_alive(self.pid) }

    /// « the database is being written by the agent (pid 12) since 14:03 »
    pub fn phrase(&self) -> String {
        let clock = self.since.to_zoned(jiff::tz::TimeZone::system()).strftime("%H:%M").to_string();
        format!("the database is being written by {} (pid {}) since {clock}", self.role.english(), self.pid)
    }
}

/// Un processus d'un autre utilisateur répond EPERM : il est bien vivant.
pub(crate) fn pid_alive(pid: i32) -> bool {
    rustix::process::Pid::from_raw(pid).is_some_and(|p| {
        !matches!(rustix::process::test_kill_process(p), Err(rustix::io::Errno::SRCH))
    })
}

pub(crate) fn iso(t: Timestamp) -> String { t.strftime("%Y-%m-%dT%H:%M:%SZ").to_string() }

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LockStatus { Free, Held(LockHolder), Stale(LockHolder) }

fn read_holder(path: &Path) -> Option<LockHolder> {
    LockHolder::parse(&String::from_utf8_lossy(&std::fs::read(path).ok()?))
}

/// Sonde sans attendre. Un nom laissé par un processus tué est effacé au passage :
/// son pid, réattribué, ferait croire à une écriture sans fin.
pub fn inspect(path: &Path) -> LockStatus {
    let holder = read_holder(path);
    let Ok(f) = File::open(path) else { return LockStatus::Free };
    if flock(&f, FlockOperation::NonBlockingLockExclusive).is_ok() {
        if holder.is_some() {
            let _ = OpenOptions::new().write(true).open(path).and_then(|w| w.set_len(0));
        }
        return LockStatus::Free;
    }
    match holder {
        None => LockStatus::Free,
        Some(h) if h.is_alive() => LockStatus::Held(h),
        Some(h) => LockStatus::Stale(h),
    }
}

/// La phrase entière se suffit : elle ne prend pas le préfixe « database: ».
const BUSY: &str = "database locked by another process — ";

/// Cette erreur dit-elle « un autre programme écrit » ?
pub fn is_busy(e: &FouineError) -> bool {
    matches!(e, FouineError::Database(m) if m.starts_with(BUSY))
}

/// « Un autre programme écrit » pour un verrou qui n'est pas celui-ci (la passe de reconnaissance) :
/// qui sait attendre l'un attend l'autre.
pub fn busy(what: &str) -> FouineError { FouineError::Database(format!("{BUSY}{what}")) }

type WaitHandler = Box<dyn Fn(&LockHolder, Duration) + Send>;
type LogHandler = Box<dyn Fn(&str) + Send>;

struct Inner {
    file: Option<File>,
    /// Une garde nommée et les écritures qu'elle couvre partagent le même `flock`.
    depth: usize,
    role: LockRole,
    on_wait: Option<WaitHandler>,
    log: Option<LogHandler>,
}

pub(super) struct ExclusiveLock { path: PathBuf, timeout: Duration, inner: Mutex<Inner> }

impl ExclusiveLock {
    pub fn new(path: PathBuf, timeout: Duration) -> Arc<Self> {
        let inner = Inner { file: None, depth: 0, role: LockRole::Cli, on_wait: None, log: None };
        Arc::new(Self { path, timeout, inner: Mutex::new(inner) })
    }
    pub fn path(&self) -> &Path { &self.path }
    fn inner(&self) -> MutexGuard<'_, Inner> { self.inner.lock().unwrap_or_else(PoisonError::into_inner) }
    pub fn set_wait_handler(&self, h: WaitHandler) { self.inner().on_wait = Some(h); }
    pub fn set_log(&self, h: LogHandler) { self.inner().log = Some(h); }

    pub fn acquire(self: &Arc<Self>, role: Option<LockRole>, timeout: Option<Duration>) -> Result<WriteGuard> {
        let mut inner = self.inner();
        if inner.depth == 0 {
            if let Some(r) = role { inner.role = r; }
            let f = self.lock_file(&inner, timeout.unwrap_or(self.timeout))?;
            inner.file = Some(f);
        }
        inner.depth += 1;
        Ok(WriteGuard { lock: self.clone() })
    }

    fn lock_file(&self, inner: &Inner, timeout: Duration) -> Result<File> {
        let fail = |e: std::io::Error| FouineError::Database(format!("lock {}: {e}", self.path.display()));
        let mut f = OpenOptions::new().create(true).read(true).write(true).truncate(false).mode(0o600)
            .open(&self.path).map_err(fail)?;
        let _ = f.set_permissions(std::fs::Permissions::from_mode(0o600));
        let (start, mut announced) = (Instant::now(), false);
        loop {
            match flock(&f, FlockOperation::NonBlockingLockExclusive) {
                Ok(()) => break,
                Err(rustix::io::Errno::WOULDBLOCK) => {}
                Err(e) => return Err(fail(e.into())),
            }
            let holder = read_holder(&self.path).filter(LockHolder::is_alive);
            if !announced {
                announced = true;
                if let (Some(h), Some(say)) = (&holder, &inner.on_wait) { say(h, timeout); }
            }
            if start.elapsed() >= timeout {
                return Err(busy(&match holder {
                    Some(h) => format!("{}; try again when that write is finished", h.phrase()),
                    None => format!("holder not named in {}; try again in a moment", self.path.display()),
                }));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let me = std::process::id() as i32;
        if let (Some(old), Some(log)) = (read_holder(&self.path).filter(|h| h.pid != me), &inner.log) {
            let state = if old.is_alive() { "abandoned" } else { "stale" };
            log(&format!("took over the {state} lock of {} (pid {}) — {}", old.role.english(), old.pid, self.path.display()));
        }
        let line = LockHolder { pid: me, role: inner.role, since: Timestamp::now() }.line();
        // Le nom est une courtoisie : le verrou tient sans lui (disque plein).
        let _ = f.set_len(0).and_then(|()| f.seek(SeekFrom::Start(0))).and_then(|_| f.write_all(line.as_bytes()));
        Ok(f)
    }
}

/// Le verrou d'écriture, rendu quand la garde est lâchée.
pub struct WriteGuard { lock: Arc<ExclusiveLock> }

impl Drop for WriteGuard {
    fn drop(&mut self) {
        let mut inner = self.lock.inner();
        inner.depth -= 1;
        if inner.depth == 0 && let Some(f) = inner.file.take() {
            let _ = f.set_len(0);
            let _ = flock(&f, FlockOperation::Unlock);
        }
    }
}
