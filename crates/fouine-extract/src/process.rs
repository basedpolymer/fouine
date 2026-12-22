//! Un programme auxiliaire : des demandes sur son entrée, des réponses sur sa sortie. Une trame :
//! deux longueurs (u64 petit-boutistes), du JSON, puis des octets bruts (pixels, son).
//!
//! L'enfant appelle [`serve`], le parent [`Process::start`] puis [`Process::ask`]. Après un
//! [`Failure`], la réponse attendue peut encore arriver : ce [`Process`] ne sert plus, on l'abandonne.
use rustix::{event::{PollFd, PollFlags, poll}, process as sys};
use serde::{Serialize, de::DeserializeOwned};
use std::{
    ffi::OsStr, fs::File, io::{self, Read, Write}, os::unix::process::{CommandExt, ExitStatusExt}, path::Path,
    process::{Child, ChildStdin, ChildStdout, Command, Stdio}, time::{Duration, Instant},
};

/// Pas d'attente entre deux regards sur `stop`.
pub(crate) const TICK: Duration = Duration::from_millis(50);
const MAX_FRAME: u64 = 512 << 20;
const HEAD: usize = 16;

fn write_frame(out: &mut impl Write, value: &impl Serialize, bytes: &[u8]) -> io::Result<()> {
    let body = serde_json::to_vec(value)?;
    out.write_all(&(body.len() as u64).to_le_bytes())?;
    out.write_all(&(bytes.len() as u64).to_le_bytes())?;
    out.write_all(&body)?;
    out.write_all(bytes)?;
    out.flush()
}

fn lengths(head: &[u8; HEAD]) -> (u64, u64) {
    let at = |n: usize| u64::from_le_bytes(head[n..n + 8].try_into().expect("huit octets"));
    (at(0), at(8))
}

fn read_frame(input: &mut impl Read) -> io::Result<(Vec<u8>, Vec<u8>)> {
    let mut head = [0; HEAD];
    input.read_exact(&mut head)?;
    let (json, bytes) = lengths(&head);
    if json.saturating_add(bytes) > MAX_FRAME { return Err(io::Error::other("oversized request")); }
    let (mut body, mut blob) = (vec![0; json as usize], vec![0; bytes as usize]);
    input.read_exact(&mut body)?;
    input.read_exact(&mut blob)?;
    Ok((body, blob))
}

/// Laisse la main au reste de la machine : pour une passe, pas pour une page qu'on attend de voir.
pub fn background() { let _ = sys::nice(10); }

/// La boucle du côté enfant. `max_memory` : mémoire privée permise, en octets.
pub fn serve<Q: DeserializeOwned, A: Serialize>(max_memory: Option<u64>, mut answer: impl FnMut(Q, Vec<u8>) -> (A, Vec<u8>)) -> io::Result<()> {
    // Une bibliothèque qui écrirait sur la sortie standard casserait le protocole.
    let mut out = File::from(rustix::io::fcntl_dupfd_cloexec(rustix::stdio::stdout(), 3)?);
    rustix::stdio::dup2_stdout(File::options().write(true).open("/dev/null")?)?;
    let limit = |n| sys::Rlimit { current: Some(n), maximum: Some(n) };
    // Ce que ce processus lit est à l'utilisateur, et sur son disque : rien ne se télécharge pour lui.
    fouine_core::local::LocalOnly::process();
    #[cfg(not(target_os = "macos"))]
    if let Some(n) = max_memory { sys::setrlimit(sys::Resource::Data, limit(n))?; }
    #[cfg(target_os = "macos")]
    let sentry = max_memory.map(sentry::start).transpose()?;
    sys::setrlimit(sys::Resource::Core, limit(0))?;

    // L'entrée fermée veut dire que le parent est mort, même au milieu d'une lecture. (Le
    // signal de mort du parent suit le FIL qui a lancé l'enfant, pas le processus.)
    let (send, requests) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut input = io::stdin().lock();
        while let Ok(frame) = read_frame(&mut input) { let _ = send.send(frame); }
        crate::guard::sweep(std::process::id());
        // Lancé à la main, l'enfant est dans le groupe de quelqu'un d'autre.
        if sys::getpgrp() == sys::getpid() { let _ = sys::kill_current_process_group(sys::Signal::KILL); }
        std::process::exit(0)
    });
    for (body, bytes) in requests {
        #[cfg(target_os = "macos")]
        let _watched = sentry.as_ref().map(sentry::Sentry::watch);
        let (value, bytes) = answer(serde_json::from_slice(&body)?, bytes);
        write_frame(&mut out, &value, &bytes)?;
    }
    Ok(())
}

/// L'état de sortie d'un processus qui a dépassé sa mémoire (`ENOMEM`).
const OUT_OF_MEMORY: i32 = 12;

/// macOS accepte `RLIMIT_DATA` et n'en fait rien : un fil relève la mémoire pendant chaque demande, et
/// arrête le processus au plafond. Au repos, il dort.
#[cfg(target_os = "macos")]
mod sentry {
    use fouine_core::macos::{children, footprint};
    use std::{io, sync::{Arc, atomic::{AtomicBool, Ordering}}, thread::Thread, time::Duration};

    /// Un gibioctet se remplit en un quart de seconde au plus vite.
    const EVERY: Duration = Duration::from_millis(20);

    pub struct Sentry { busy: Arc<AtomicBool>, thread: Thread }
    pub struct Watched<'a>(&'a Sentry);

    pub fn start(max: u64) -> io::Result<Sentry> {
        let busy = Arc::new(AtomicBool::new(false));
        let seen = busy.clone();
        let thread = std::thread::Builder::new().name("fouine-memory".into()).spawn(move || loop {
            if !seen.load(Ordering::Acquire) { std::thread::park(); continue }
            if footprint(std::process::id()).is_some_and(|used| used > max) {
                crate::guard::sweep(std::process::id());
                // SAFETY: `_exit` ne revient pas et ne lance aucun destructeur, dont un pourrait attendre
                // le fil fautif. Pas `abort` : le Mac en ferait un rapport de plantage à l'écran.
                unsafe { libc::_exit(super::OUT_OF_MEMORY) }
            }
            // Un outil a le même plafond, et sa mort n'emporte que lui.
            for tool in children() {
                if footprint(tool).is_some_and(|used| used > max) && let Some(pid) = rustix::process::Pid::from_raw(tool as i32) {
                    let _ = rustix::process::kill_process(pid, rustix::process::Signal::KILL);
                }
            }
            std::thread::sleep(EVERY);
        })?.thread().clone();
        Ok(Sentry { busy, thread })
    }

    impl Sentry {
        pub fn watch(&self) -> Watched<'_> {
            self.busy.store(true, Ordering::Release);
            self.thread.unpark();
            Watched(self)
        }
    }
    impl Drop for Watched<'_> { fn drop(&mut self) { self.0.busy.store(false, Ordering::Release); } }
}

#[derive(Debug)]
pub enum Failure {
    /// Le processus est tombé : son état de sortie.
    Died(String),
    Late(Duration),
    Cancelled,
}

/// Sous Linux, un enfant hérite de la priorité du fil qui le lance. Pas sur le Mac : le démon le dit ici.
#[cfg(target_os = "macos")]
static BEHIND: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
#[cfg(target_os = "macos")]
pub fn keep_children_behind() { BEHIND.store(true, std::sync::atomic::Ordering::Relaxed); }

/// La commande qui lance ce programme ; après le reste, disque compris, si le démon l'a demandé.
/// `taskpolicy` se remplace par lui (même numéro), et les outils qu'il lancera suivent.
pub fn command(program: &Path) -> Command {
    #[cfg(target_os = "macos")]
    if BEHIND.load(std::sync::atomic::Ordering::Relaxed) {
        let mut c = Command::new("/usr/sbin/taskpolicy");
        c.args(["-c", "utility", "-d", "throttle"]).arg(program);
        return c
    }
    Command::new(program)
}

/// Le côté parent. Abandonné, l'enfant est tué avec tout ce qu'il a lancé.
pub struct Process { child: Child, input: ChildStdin, output: ChildStdout, pub served: usize, reaped: bool }

impl Process {
    pub fn start<A: AsRef<OsStr>>(program: &Path, args: impl IntoIterator<Item = A>) -> io::Result<Self> {
        // Pour comprendre une panne de pilote : ce que l'enfant écrit sur sa sortie d'erreur.
        let told = if std::env::var_os("FOUINE_ENGINE_LOG").is_some() { Stdio::inherit() } else { Stdio::null() };
        // Un groupe à lui : le tuer emporte aussi les outils qu'il aurait lancés.
        let mut command = command(program);
        command.args(args).process_group(0).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(told);
        // Un programme qu'on vient d'écrire peut rester « occupé » le temps qu'un autre fil, qui
        // vient de bifurquer, ferme sa copie du descripteur (ETXTBSY) : on réessaie un peu.
        let mut tries = 0;
        let mut child = loop {
            match command.spawn() {
                Err(e) if e.kind() == io::ErrorKind::ExecutableFileBusy && tries < 50 => { tries += 1; std::thread::sleep(std::time::Duration::from_millis(20)) }
                r => break r?,
            }
        };
        let (input, output) = (child.stdin.take().unwrap(), child.stdout.take().unwrap());
        Ok(Self { child, input, output, served: 0, reaped: false })
    }

    pub fn id(&self) -> u32 { self.child.id() }

    pub fn ask<A: DeserializeOwned>(&mut self, request: &impl Serialize, bytes: &[u8], limit: Duration, stop: &(dyn Fn() -> bool + Sync))
        -> Result<(A, Vec<u8>), Failure> {
        self.served += 1;
        if write_frame(&mut self.input, request, bytes).is_err() { return Err(self.autopsy()); }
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
            let Some(head) = answer.first_chunk::<HEAD>() else { continue };
            let (json, bytes) = lengths(head);
            let size = json.saturating_add(bytes);
            if size > MAX_FRAME { return Err(Failure::Died("oversized answer".into())); }
            if (answer.len() - HEAD) as u64 == size {
                let blob = answer.split_off(HEAD + json as usize);
                return serde_json::from_slice(&answer[HEAD..]).map(|value| (value, blob)).map_err(|e| Failure::Died(format!("garbled answer: {e}")));
            }
            answer.reserve((size as usize + HEAD).saturating_sub(answer.len()));
        }
    }

    fn kill(&mut self) {
        let _ = sys::kill_process_group(sys::Pid::from_child(&self.child), sys::Signal::KILL);
    }

    fn autopsy(&mut self) -> Failure {
        self.kill();
        // Une fois ramassé, son numéro peut servir à un autre : ne plus jamais le tuer.
        self.reaped = true;
        let ended = self.child.wait();
        crate::guard::sweep(self.child.id());
        Failure::Died(match ended {
            Ok(status) if status.code() == Some(OUT_OF_MEMORY) => "out of memory".into(),
            Ok(status) => status.signal().map_or_else(|| status.to_string(), |s| format!("signal {s}")),
            Err(e) => e.to_string(),
        })
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        if self.reaped { return; }
        self.kill();
        let _ = self.child.wait();
        crate::guard::sweep(self.child.id());
    }
}
