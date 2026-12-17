//! Les processus lecteurs. Protocole : longueur (u64 petit-boutiste) puis JSON, dans les deux sens.
use crate::{ExtractOptions, extract};
use fouine_core::{Extraction, FouineError, Result};
use rustix::{event::{PollFd, PollFlags, poll}, process as sys};
use serde::{Deserialize, Serialize};
use std::{
    ffi::OsString, fs::File, io::{self, Read, Write}, os::unix::process::{CommandExt, ExitStatusExt}, path::{Path, PathBuf},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio}, sync::{Condvar, Mutex, MutexGuard}, time::{Duration, Instant},
};

/// Argument caché qui fait de l'exécutable un lecteur : `fouine __read`.
pub const WORKER_ARG: &str = "__read";

/// Mémoire privée d'un lecteur. Un document honnête tient dans quelques centaines de Mio.
const MAX_MEMORY: u64 = 2 << 30;
/// Un lecteur se renouvelle : ce que PDFium ne rend pas ne s'accumule pas.
const DOCUMENTS_PER_READER: usize = 500;
/// Pas d'attente entre deux regards sur `stop`.
const TICK: Duration = Duration::from_millis(50);
const MAX_FRAME: u64 = 512 << 20;

#[derive(Serialize, Deserialize)]
struct Request { path: OsString, ext: String, options: ExtractOptions }

fn write_frame(out: &mut impl Write, value: &impl Serialize) -> io::Result<()> {
    let body = serde_json::to_vec(value)?;
    out.write_all(&(body.len() as u64).to_le_bytes())?;
    out.write_all(&body)?;
    out.flush()
}

/// Boucle du lecteur : demandes sur l'entrée standard, réponses sur la sortie standard.
pub fn worker_main() -> ! {
    let _ = serve();
    std::process::exit(1)
}

fn serve() -> io::Result<()> {
    // Une bibliothèque qui écrirait sur la sortie standard casserait le protocole.
    let mut out = File::from(rustix::io::fcntl_dupfd_cloexec(rustix::stdio::stdout(), 3)?);
    rustix::stdio::dup2_stdout(File::options().write(true).open("/dev/null")?)?;
    let limit = |n| sys::Rlimit { current: Some(n), maximum: Some(n) };
    sys::setrlimit(sys::Resource::Data, limit(MAX_MEMORY))?;
    sys::setrlimit(sys::Resource::Core, limit(0))?;
    let _ = sys::nice(10);
    std::panic::set_hook(Box::new(|_| {}));

    // L'entrée fermée veut dire que le parent est mort, même au milieu d'une lecture. (Le
    // signal de mort du parent suit le FIL qui a lancé l'enfant, pas le processus.)
    let (send, requests) = std::sync::mpsc::channel::<Vec<u8>>();
    std::thread::spawn(move || {
        let mut input = io::stdin().lock();
        while let Ok(body) = read_frame(&mut input) { let _ = send.send(body); }
        let _ = sys::kill_current_process_group(sys::Signal::KILL);
    });
    for body in requests {
        let request: Request = serde_json::from_slice(&body)?;
        let answer = std::panic::catch_unwind(|| extract(Path::new(&request.path), &request.ext, &request.options))
            .unwrap_or_else(|panic| {
                let why = panic.downcast_ref::<String>().map(String::as_str).or(panic.downcast_ref::<&str>().copied()).unwrap_or("unknown");
                Err(FouineError::Extraction(format!("internal error in the reader: {why}")))
            });
        write_frame(&mut out, &answer)?;
    }
    Ok(())
}

fn read_frame(input: &mut impl Read) -> io::Result<Vec<u8>> {
    let mut len = [0; 8];
    input.read_exact(&mut len)?;
    let mut body = vec![0; u64::from_le_bytes(len).min(1 << 24) as usize];
    input.read_exact(&mut body)?;
    Ok(body)
}

enum Failure {
    /// Le processus est tombé : son état de sortie.
    Died(String),
    Late(Duration),
    Cancelled,
}

struct Reader { child: Child, input: ChildStdin, output: ChildStdout, served: usize, reaped: bool }

impl Reader {
    fn start(program: &Path) -> io::Result<Self> {
        // Un groupe à lui : le tuer emporte aussi les outils qu'il aurait lancés.
        let mut child = Command::new(program).arg(WORKER_ARG).process_group(0)
            .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
        let (input, output) = (child.stdin.take().unwrap(), child.stdout.take().unwrap());
        Ok(Self { child, input, output, served: 0, reaped: false })
    }

    fn ask(&mut self, request: &Request, limit: Duration, stop: &(dyn Fn() -> bool + Sync)) -> Result<Result<Extraction>, Failure> {
        self.served += 1;
        if write_frame(&mut self.input, request).is_err() { return Err(self.autopsy()); }
        let deadline = Instant::now() + limit;
        let (mut answer, mut chunk) = (Vec::new(), vec![0; 64 << 10]);
        loop {
            if stop() { return Err(Failure::Cancelled); }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() { return Err(Failure::Late(limit)); }
            let wait = left.min(TICK).try_into().expect("durée courte");
            match poll(&mut [PollFd::new(&self.output, PollFlags::IN)], Some(&wait)) {
                Ok(0) | Err(rustix::io::Errno::INTR) => continue,
                Ok(_) => {}
                Err(_) => return Err(self.autopsy()),
            }
            match self.output.read(&mut chunk) {
                Ok(0) | Err(_) => return Err(self.autopsy()),
                Ok(n) => answer.extend_from_slice(&chunk[..n]),
            }
            let Some((head, body)) = answer.split_first_chunk::<8>() else { continue };
            let size = u64::from_le_bytes(*head);
            if size > MAX_FRAME { return Err(Failure::Died("oversized answer".into())); }
            if body.len() as u64 == size {
                return serde_json::from_slice(body).map_err(|e| Failure::Died(format!("garbled answer: {e}")));
            }
        }
    }

    fn kill(&mut self) {
        let _ = sys::kill_process_group(sys::Pid::from_child(&self.child), sys::Signal::KILL);
    }

    fn autopsy(&mut self) -> Failure {
        self.kill();
        // Une fois ramassé, son numéro peut servir à un autre : ne plus jamais le tuer.
        self.reaped = true;
        Failure::Died(match self.child.wait() {
            Ok(status) => status.signal().map_or_else(|| status.to_string(), |s| format!("signal {s}")),
            Err(e) => e.to_string(),
        })
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        if self.reaped { return; }
        self.kill();
        let _ = self.child.wait();
    }
}

#[derive(Default)]
struct Pool { idle: Vec<Reader>, busy: usize }

/// Des lecteurs réutilisés, relancés s'ils tombent, tués à l'échéance.
pub struct WorkerPool { program: PathBuf, workers: usize, options: ExtractOptions, timeout: Option<Duration>, pool: Mutex<Pool>, freed: Condvar }

impl WorkerPool {
    /// `program` : l'exécutable qui comprend [`WORKER_ARG`] ; d'ordinaire `std::env::current_exe()`.
    pub fn new(program: &Path, workers: usize, options: ExtractOptions) -> Result<Self> {
        if !program.is_file() { return Err(FouineError::Usage(format!("reader program not found: {}", program.display()))); }
        Ok(Self { program: program.into(), workers: workers.max(1), options, timeout: None, pool: Mutex::default(), freed: Condvar::new() })
    }

    /// La même échéance pour tous les documents, au lieu de celle que donne la taille.
    pub fn with_timeout(mut self, limit: Duration) -> Self { self.timeout = Some(limit); self }

    /// Bloquant, appelable de plusieurs fils à la fois. `stop` est sondé pendant l'attente ;
    /// vrai rend `Cancelled`.
    pub fn extract(&self, path: &Path, ext: &str, stop: &(dyn Fn() -> bool + Sync)) -> Result<Extraction> {
        let request = Request { path: path.into(), ext: ext.into(), options: self.options.clone() };
        let limit = self.timeout.unwrap_or_else(|| deadline(path));
        let (slot, mut reader) = Slot::take(self, stop)?;
        for attempt in 0.. {
            let mut current = match reader.take() {
                Some(r) => r,
                None => Reader::start(&self.program).map_err(|e| FouineError::Extraction(format!("cannot start the reader: {e}")))?,
            };
            match current.ask(&request, limit, stop) {
                Ok(answer) => {
                    if current.served < DOCUMENTS_PER_READER { slot.give_back(current); }
                    return answer;
                }
                Err(Failure::Cancelled) => return Err(FouineError::Cancelled),
                Err(Failure::Late(d)) => return Err(FouineError::Extraction(format!("reading gave up after {} s", d.as_secs()))),
                // Un lecteur déjà servi est peut-être tombé d'un document précédent : une seconde chance.
                Err(Failure::Died(_)) if attempt == 0 && current.served > 1 => {}
                Err(Failure::Died(why)) => return Err(FouineError::Extraction(format!("the reader died on this document ({why})"))),
            }
        }
        unreachable!()
    }

    fn lock(&self) -> MutexGuard<'_, Pool> { self.pool.lock().unwrap_or_else(|e| e.into_inner()) }
}

/// Une place parmi les `workers`, rendue quoi qu'il arrive.
struct Slot<'a>(&'a WorkerPool);
impl<'a> Slot<'a> {
    fn take(owner: &'a WorkerPool, stop: &(dyn Fn() -> bool + Sync)) -> Result<(Self, Option<Reader>)> {
        let mut pool = owner.lock();
        loop {
            if stop() { return Err(FouineError::Cancelled); }
            if pool.busy < owner.workers {
                pool.busy += 1;
                return Ok((Self(owner), pool.idle.pop()));
            }
            pool = owner.freed.wait_timeout(pool, TICK).unwrap_or_else(|e| e.into_inner()).0;
        }
    }
    fn give_back(&self, reader: Reader) { self.0.lock().idle.push(reader); }
}
impl Drop for Slot<'_> {
    fn drop(&mut self) {
        self.0.lock().busy -= 1;
        self.0.freed.notify_one();
    }
}

/// Deux minutes, plus deux secondes par Mio, trente minutes au plus. `FOUINE_READ_TIMEOUT`
/// (secondes) la force ; une valeur nulle ou illisible ne désarme pas la garde.
fn deadline(path: &Path) -> Duration {
    let forced = std::env::var("FOUINE_READ_TIMEOUT").ok().and_then(|v| v.parse().ok()).filter(|s| *s > 0);
    let mib = std::fs::metadata(path).map_or(0, |m| m.len() >> 20);
    Duration::from_secs(forced.unwrap_or((120 + 2 * mib).min(1_800)))
}
