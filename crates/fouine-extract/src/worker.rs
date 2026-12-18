//! Les processus lecteurs : tout ce qui ouvre un fichier de l'utilisateur se passe là.
use crate::{ExtractOptions, Media, Raster, extract, media, process::{self, Failure, Process, TICK}, render};
use fouine_core::{Extraction, FouineError, Result};
use serde::{Deserialize, Serialize};
use std::{ffi::OsString, path::{Path, PathBuf}, sync::{Condvar, Mutex, MutexGuard}, time::Duration};

/// Argument caché qui fait de l'exécutable un lecteur : `fouine __read`.
pub const WORKER_ARG: &str = "__read";

/// Mémoire privée d'un lecteur. Un document honnête tient dans quelques centaines de Mio.
const MAX_MEMORY: u64 = 2 << 30;
/// Un lecteur se renouvelle : ce que PDFium ne rend pas ne s'accumule pas.
const DOCUMENTS_PER_READER: usize = 500;

#[derive(Serialize, Deserialize)]
enum Task { Text, /// L'image d'une page.
    Image(u32), /// Durée et pistes d'un enregistrement.
    Media, /// Un morceau de son : début et durée, en secondes.
    Sound(u32, u32), /// Les numéros imprimés de ces pages d'un PDF.
    Labels(Vec<u32>) }

#[derive(Serialize, Deserialize)]
struct Request { path: OsString, ext: String, options: ExtractOptions, task: Task }

#[derive(Serialize, Deserialize)]
enum Answer { Text(Box<Extraction>), Image { width: u32, height: u32 }, Media(Media), Sound, Labels(Vec<(u32, String)>) }

/// Boucle du lecteur : demandes sur l'entrée standard, réponses sur la sortie standard.
pub fn worker_main() -> ! {
    std::panic::set_hook(Box::new(|_| {}));
    process::background();
    let _ = process::serve(Some(MAX_MEMORY), |request: Request, _| {
        let (path, ext) = (Path::new(&request.path), request.ext.as_str());
        let done = std::panic::catch_unwind(|| match request.task {
            Task::Text => extract(path, ext, &request.options).map(|e| (Answer::Text(Box::new(e)), vec![])),
            Task::Image(page) => render(path, ext, page, &request.options).map(|r| (Answer::Image { width: r.width, height: r.height }, r.pixels)),
            Task::Media => media::probe(path).map(|m| (Answer::Media(m), vec![])),
            Task::Sound(start, seconds) => media::sound(path, start, seconds).map(|pcm| (Answer::Sound, pcm)),
            Task::Labels(pages) => crate::pdf::labels(path, &pages).map(|l| (Answer::Labels(l), vec![])),
        }).unwrap_or_else(|panic| {
            let why = panic.downcast_ref::<String>().map(String::as_str).or(panic.downcast_ref::<&str>().copied()).unwrap_or("unknown");
            Err(FouineError::Extraction(format!("internal error in the reader: {why}")))
        });
        match done { Ok((answer, bytes)) => (Ok(answer), bytes), Err(e) => (Err(e), vec![]) }
    });
    std::process::exit(1)
}

#[derive(Default)]
struct Pool { idle: Vec<Process>, busy: usize }

/// Des lecteurs réutilisés, relancés s'ils tombent, tués à l'échéance.
pub struct WorkerPool { program: PathBuf, workers: usize, options: ExtractOptions, timeout: Option<Duration>, pool: Mutex<Pool>, freed: Condvar }

impl WorkerPool {
    /// `program` : l'exécutable qui comprend [`WORKER_ARG`] ; d'ordinaire `std::env::current_exe()`.
    pub fn new(program: &Path, workers: usize, options: ExtractOptions) -> Result<Self> {
        if !program.is_file() { return Err(FouineError::Usage(format!("reader program not found: {}", program.display()))); }
        Ok(Self { program: program.into(), workers: workers.max(1), options, timeout: None, pool: Mutex::default(), freed: Condvar::new() })
    }

    pub fn options(&self) -> &ExtractOptions { &self.options }

    /// La même échéance pour tous les documents, au lieu de celle que donne la taille.
    pub fn with_timeout(mut self, limit: Duration) -> Self { self.timeout = Some(limit); self }

    /// Bloquant, appelable de plusieurs fils à la fois. `stop` est sondé pendant l'attente ;
    /// vrai rend `Cancelled`.
    pub fn extract(&self, path: &Path, ext: &str, stop: &(dyn Fn() -> bool + Sync)) -> Result<Extraction> {
        match self.ask(path, ext, Task::Text, stop)?.0 { Answer::Text(e) => Ok(*e), _ => Err(mixed_up()) }
    }

    /// L'image d'une page à reconnaître.
    pub fn render(&self, path: &Path, ext: &str, page: u32, stop: &(dyn Fn() -> bool + Sync)) -> Result<Raster> {
        match self.ask(path, ext, Task::Image(page), stop)? {
            (Answer::Image { width, height }, pixels) => Ok(Raster { width, height, pixels }),
            _ => Err(mixed_up()),
        }
    }

    pub fn media(&self, path: &Path, stop: &(dyn Fn() -> bool + Sync)) -> Result<Media> {
        match self.ask(path, "", Task::Media, stop)?.0 { Answer::Media(m) => Ok(m), _ => Err(mixed_up()) }
    }

    /// `seconds` de son à partir de `start`, en mono 16 kHz, f32 petit-boutistes. Moins que demandé
    /// à la fin de l'enregistrement.
    pub fn sound(&self, path: &Path, start: u32, seconds: u32, stop: &(dyn Fn() -> bool + Sync)) -> Result<Vec<u8>> {
        match self.ask(path, "", Task::Sound(start, seconds), stop)? { (Answer::Sound, pcm) => Ok(pcm), _ => Err(mixed_up()) }
    }

    /// Les numéros imprimés de ces pages d'un PDF, quand ils diffèrent du rang.
    pub fn page_labels(&self, path: &Path, pages: &[u32], stop: &(dyn Fn() -> bool + Sync)) -> Result<Vec<(u32, String)>> {
        match self.ask(path, "pdf", Task::Labels(pages.to_vec()), stop)?.0 { Answer::Labels(l) => Ok(l), _ => Err(mixed_up()) }
    }

    fn ask(&self, path: &Path, ext: &str, task: Task, stop: &(dyn Fn() -> bool + Sync)) -> Result<(Answer, Vec<u8>)> {
        // La phrase du Swift ; l'image et le son relèvent de la reconnaissance.
        let (what, ocr) = match task { Task::Text | Task::Media | Task::Labels(_) => ("reading", false), Task::Image(_) => ("rendering", true), Task::Sound(..) => ("decoding the sound of", true) };
        let limit = self.timeout.unwrap_or_else(|| deadline(path, ext, matches!(task, Task::Image(_))));
        let late = |limit: Duration| {
            let message = format!("deadline exceeded ({} s): {what} {}", shown(limit), crate::tool::name(path));
            if ocr { FouineError::Ocr(message) } else { FouineError::Extraction(message) }
        };
        let request = Request { path: path.into(), ext: ext.into(), options: self.options.clone(), task };
        let (slot, mut reader) = Slot::take(self, stop)?;
        for attempt in 0.. {
            let mut current = match reader.take() {
                Some(r) => r,
                None => Process::start(&self.program, [WORKER_ARG]).map_err(|e| FouineError::Extraction(format!("cannot start the reader: {e}")))?,
            };
            match current.ask::<Result<Answer>>(&request, &[], limit, stop) {
                Ok((answer, bytes)) => {
                    if current.served < DOCUMENTS_PER_READER { slot.give_back(current); }
                    return answer.map(|a| (a, bytes));
                }
                Err(Failure::Cancelled) => return Err(FouineError::Cancelled),
                Err(Failure::Late(d)) => return Err(late(d)),
                // Un lecteur déjà servi est peut-être tombé d'un document précédent : une seconde chance.
                Err(Failure::Died(_)) if attempt == 0 && current.served > 1 => {}
                Err(Failure::Died(why)) => return Err(FouineError::Extraction(format!("the reader died on this document ({why})"))),
            }
        }
        unreachable!()
    }

    fn lock(&self) -> MutexGuard<'_, Pool> { self.pool.lock().unwrap_or_else(|e| e.into_inner()) }
}

fn mixed_up() -> FouineError { FouineError::Extraction("the reader answered something else".into()) }

/// Une place parmi les `workers`, rendue quoi qu'il arrive.
struct Slot<'a>(&'a WorkerPool);
impl<'a> Slot<'a> {
    fn take(owner: &'a WorkerPool, stop: &(dyn Fn() -> bool + Sync)) -> Result<(Self, Option<Process>)> {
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
    fn give_back(&self, reader: Process) { self.0.lock().idle.push(reader); }
}
impl Drop for Slot<'_> {
    fn drop(&mut self) {
        self.0.lock().busy -= 1;
        self.0.freed.notify_one();
    }
}

/// Un budget lu dans l'environnement, en secondes. Vide, illisible, nul ou négatif ne compte pas :
/// une faute de frappe ne désarme pas la garde (`Deadline.seconds` du Swift).
pub fn seconds_from(raw: Option<&str>) -> Option<f64> { raw?.trim().parse::<f64>().ok().filter(|s| s.is_finite() && *s > 0.0) }

/// Deux minutes, plus deux secondes par Mio, trente minutes au plus. Le Swift comptait les pages
/// d'un PDF ; le parent ne les connaît pas avant la lecture, la taille en tient lieu. Les variables
/// du Swift la forcent : `FOUINE_PDF_TIMEOUT` pour lire un PDF, `FOUINE_RENDER_TIMEOUT` pour l'image
/// d'une page, `FOUINE_READ_TIMEOUT` pour tout le reste.
pub fn deadline(path: &Path, ext: &str, rendering: bool) -> Duration {
    let var = |name: &str| seconds_from(std::env::var(name).ok().as_deref());
    let own = match (rendering, ext) { (true, _) => var("FOUINE_RENDER_TIMEOUT"), (false, "pdf") => var("FOUINE_PDF_TIMEOUT"), _ => None };
    let mib = std::fs::metadata(path).map_or(0, |m| m.len() >> 20);
    own.or_else(|| var("FOUINE_READ_TIMEOUT")).map_or(Duration::from_secs((120 + 2 * mib).min(1_800)), Duration::from_secs_f64)
}

/// `DeadlineExceeded.format` : une décimale sous la seconde.
fn shown(limit: Duration) -> String {
    let s = limit.as_secs_f64();
    if s < 1.0 { format!("{s:.1}") } else { format!("{}", s.round() as u64) }
}
