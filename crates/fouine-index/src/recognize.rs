//! La passe de reconnaissance : les pages sans texte et les enregistrements en file, l'un après
//! l'autre devant la carte graphique.
//!
//! Des fils préparent (image dessinée, son décodé) pendant que celui de l'appelant reconnaît, écrit
//! et raconte. Chaque page est rangée dès qu'elle est lue : couper la passe ne coûte que la page en cours.
//!
//! Le verrou d'écriture n'est pris que le temps de ranger une page : la lire prend cent fois plus
//! longtemps, et l'indexation passe pendant ce temps. Une seule passe de reconnaissance par index.
use crate::{allowed, contents};
use fouine_core::store::{OcrFilter, PendingOcr};
use fouine_core::volumes::{self, Mounts};
use fouine_core::{FouineError, LockHolder, LockRole, LockStatus, MIN_INDEXED_CHARS, OcrPage, Result, Store, is_busy, paths, relpath};
use fouine_engine::machine::Governor;
use fouine_engine::{Answered, Ocr, Speech, canonical_language, paragraphs, quietest};
use fouine_extract::{MEDIA_EXTENSIONS, Raster, WINDOW, WorkerPool, detect_language, windows};
use std::fs::{File, OpenOptions, TryLockError};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{RecvTimeoutError, sync_channel};
use std::sync::{Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// Assez pour occuper la carte, assez peu pour qu'un dossier épinglé entre-temps passe bientôt devant.
const BATCH: usize = 256;
/// Documents dont on cherche la langue à la fin d'une passe.
const LANGUAGES: usize = 300;
const SAMPLE_CHARS: usize = 4_000;
/// De part et d'autre d'une coupe, le son où chercher un silence, en secondes.
const MARGIN: u32 = 15;
const BYTES_PER_SECOND: usize = 64_000;

#[derive(Debug, Clone)]
pub struct RecognitionOptions {
    /// Ce seul document.
    pub only: Option<i64>,
    /// L'étiquette de la racine qui passe la première.
    pub first: Option<String>,
    /// Pages préparées à la fois.
    pub jobs: usize,
    /// Fils de calcul, quand il n'y a pas de carte graphique.
    pub threads: usize,
    pub deadline: Option<Instant>,
    /// Langues parlées, par préférence (BCP 47).
    pub languages: Vec<String>,
    /// Écouter aussi les enregistrements.
    pub transcribe: bool,
    pub role: LockRole,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct RecognitionCounters {
    /// Pages lues, morceaux d'enregistrement écoutés, échecs de ce tour (une page a trois essais).
    pub pages: usize, pub recordings: usize, pub failed: usize,
    pub characters: usize,
    /// Secondes de son écoutées.
    pub sound: f64,
    /// Temps passé à reconnaître, préparation exclue.
    pub reading: Duration, pub listening: Duration,
}

#[derive(Debug, Clone, Default)]
pub struct RecognitionSummary {
    pub counters: RecognitionCounters,
    /// Pages encore en file, tous documents confondus.
    pub left: usize,
    pub cancelled: bool,
    pub out_of_time: bool,
    /// Pourquoi une partie de la file n'a pas pu être traitée : modèle absent, moteur en panne.
    pub blocked: Vec<FouineError>,
    /// Volumes débranchés, dont les pages attendent.
    pub absent_volumes: Vec<String>,
    /// Temps passé à attendre que la machine refroidisse.
    pub paused: Duration,
}

#[derive(Debug)]
pub enum RecognitionEvent<'a> {
    /// Un moteur est prêt : ce qu'il fait, et sur quoi.
    Ready { what: &'static str, device: &'a str },
    Warning(&'a str),
    /// Le garde-fou thermique change d'avis.
    Thermal(&'a str),
    /// Un autre programme écrit dans l'index : on attend qu'il ait fini.
    Waiting(&'a str),
    Done { page: &'a PendingOcr, counters: &'a RecognitionCounters },
    Failed { page: &'a PendingOcr, why: &'a str, counters: &'a RecognitionCounters },
}

pub struct Recognition<'a> {
    pub store: &'a Store,
    pub readers: &'a WorkerPool,
    pub stop: &'a (dyn Fn() -> bool + Sync),
}

/// Un morceau d'enregistrement prêt à écouter. `offset` : où il commence, en secondes.
struct Sound { pcm: Vec<u8>, offset: f64 }

/// Un seul moteur à la fois sur la carte, gardé d'un lot à l'autre. L'abandonner rend sa mémoire.
#[derive(Default)]
struct Engines { reader: Option<Readers>, listener: Option<Speech> }

/// Les lecteurs de scans libres : [`Ocr::AT_ONCE`] processus, qu'un fil prend et rend.
struct Readers { free: Mutex<Vec<Ocr>>, back: Condvar }

impl Readers {
    fn with<T>(&self, f: impl FnOnce(&mut Ocr) -> T) -> T {
        let mut free = self.free.lock().unwrap_or_else(PoisonError::into_inner);
        let mut engine = loop {
            match free.pop() { Some(e) => break e, None => free = self.back.wait(free).unwrap_or_else(PoisonError::into_inner) }
        };
        drop(free);
        let out = f(&mut engine);
        self.free.lock().unwrap_or_else(PoisonError::into_inner).push(engine);
        self.back.notify_one();
        out
    }
}

/// Une page dessinée puis lue, ce que le moteur en a dit, le temps qu'il y a mis.
struct Page { read: Answered<OcrPage>, notices: Vec<String>, took: Duration }
type Stop<'a> = &'a (dyn Fn() -> bool + Sync);
type Observe<'a> = &'a mut dyn FnMut(RecognitionEvent);

/// Ce qui vaut pour toute la passe.
struct Run<'a> { options: &'a RecognitionOptions, governor: Governor }

/// Pourquoi un lot s'est arrêté avant sa fin.
enum End { Finished, Cancelled, OutOfTime, /// Le moteur ne sert plus à rien.
    Unusable(FouineError) }

impl Recognition<'_> {
    /// `Err` : la base ou le verrou. Le reste est dans le bilan, et les pages non faites dans la file.
    pub fn run(&self, options: &RecognitionOptions, observe: &mut dyn FnMut(RecognitionEvent)) -> Result<RecognitionSummary> {
        let mut sum = RecognitionSummary::default();
        let media: Vec<String> = MEDIA_EXTENSIONS.iter().map(|e| (*e).to_owned()).collect();
        let mut filter = OcrFilter { document: options.only, ..Default::default() };
        if !options.transcribe { filter.not_ext = media.clone(); }
        if self.store.pending_ocr_pages(&filter, 1)?.is_empty() { return Ok(sum) }
        // Refuser tout de suite : attendre ne servirait qu'à charger un modèle pour rien.
        let _alone = Alone::take(self.store, options.role)?;
        drop(self.store.write_lock_timeout(options.role, Duration::ZERO)?);

        let run = Run { options, governor: Governor::of_this_machine(options.jobs) };
        let mut words = Vocabulary { texts: vec![], bytes: 0 };
        let mut engines = Engines::default();
        let mut done = Ok(());
        for folder in options.first.iter().map(|f| Some(f.clone())).chain([None]) {
            filter.folder = folder;
            done = self.drain(&mut filter, &media, &run, &mut engines, &mut sum, &mut words, observe);
            if done.is_err() || sum.cancelled || sum.out_of_time { break }
        }
        drop(engines);
        sum.paused = run.governor.waited();
        for n in run.governor.notes() { observe(RecognitionEvent::Thermal(&n)); }
        done?;
        if !words.texts.is_empty() { self.turn(options.role, observe, || words.flush(self.store))?; }
        if sum.counters.pages + sum.counters.recordings > 0 && !sum.cancelled && !sum.out_of_time {
            self.turn(options.role, observe, || self.store.backfill_languages(LANGUAGES, SAMPLE_CHARS, |pages| Some(detect_language(pages))))?;
            // Un livre scanné a maintenant un sommaire lisible.
            match contents::catch_up(self.store, options.jobs, self.stop, |found| self.turn(options.role, observe, || self.store.file_contents(found))) {
                Err(e) if e.is_fatal() => return Err(e),
                _ => {}
            }
        }
        sum.left = self.store.ocr_queue_length()?.max(0) as usize;
        Ok(sum)
    }

    /// Le verrou d'écriture le temps de `f`. Si un autre programme le tient, on le dit une fois et l'on
    /// attend qu'il le rende : il n'y a rien d'autre à faire d'une page lue que la ranger.
    fn turn<T>(&self, role: LockRole, observe: Observe, f: impl FnOnce() -> Result<T>) -> Result<T> {
        let me = std::process::id() as i32;
        let mut told = false;
        let guard = loop {
            // Sonder d'abord : `write_lock_timeout` raconterait chaque essai à qui l'écoute.
            let held = match self.store.lock_status() { LockStatus::Held(h) if h.pid != me => Some(h), _ => None };
            if held.is_none() {
                match self.store.write_lock_timeout(role, Duration::from_secs(1)) {
                    Ok(g) => break g,
                    Err(e) if is_busy(&e) => {}
                    Err(e) => return Err(e),
                }
            }
            if (self.stop)() { return Err(FouineError::Cancelled) }
            if !told {
                told = true;
                let who = held.map_or_else(|| "another program is writing to the database".into(), |h| h.phrase());
                observe(RecognitionEvent::Waiting(&format!("{who} — waiting for it to finish")));
            }
            std::thread::sleep(Duration::from_millis(200));
        };
        let out = f();
        drop(guard);
        out
    }

    /// Vide la file que laisse voir `filter`. Ce qu'un moteur absent ou un volume débranché empêche
    /// de traiter sort du filtre, pas de la file.
    #[allow(clippy::too_many_arguments)]
    fn drain(&self, filter: &mut OcrFilter, media: &[String], run: &Run, engines: &mut Engines, sum: &mut RecognitionSummary,
             words: &mut Vocabulary, observe: Observe) -> Result<()> {
        loop {
            let batch = self.store.pending_ocr_pages(filter, BATCH)?;
            if batch.is_empty() { return Ok(()) }
            let (sounds, scans): (Vec<_>, Vec<_>) = batch.into_iter().partition(|p| media.contains(&p.ext));
            for (pages, heard) in [(scans, false), (sounds, true)] {
                if pages.is_empty() { continue }
                let end = if heard {
                    engines.reader = None;
                    self.listen(&pages, run, &mut engines.listener, sum, words, observe)?
                } else {
                    engines.listener = None;
                    self.read(&pages, run, &mut engines.reader, sum, words, observe)?
                };
                match end {
                    End::Finished => {}
                    End::Cancelled => { sum.cancelled = true; return Ok(()) }
                    End::OutOfTime => { sum.out_of_time = true; return Ok(()) }
                    End::Unusable(why) => {
                        sum.blocked.push(why);
                        if heard { filter.not_ext = media.to_vec(); } else { filter.only_ext = media.to_vec(); }
                    }
                }
            }
            filter.not_volumes.clone_from(&sum.absent_volumes);
        }
    }

    /// Lue par le fil qui l'a dessinée : le moteur n'attend ni l'écriture de la précédente, ni l'autre moteur.
    fn read(&self, pages: &[PendingOcr], run: &Run, kept: &mut Option<Readers>, sum: &mut RecognitionSummary, words: &mut Vocabulary,
            observe: Observe) -> Result<End> {
        let role = run.options.role;
        if kept.is_none() {
            let first = Ocr::new(run.options.threads).and_then(|mut e| e.load(self.stop).map(|()| e));
            // Les autres se chargent à leur première page.
            let all = first.and_then(|e| std::iter::once(Ok(e)).chain((1..Ocr::AT_ONCE).map(|_| Ocr::new(run.options.threads))).collect::<Result<Vec<_>>>());
            let mut engines = match all {
                Ok(e) => e,
                Err(FouineError::Cancelled) => return Ok(End::Cancelled),
                Err(e) => return Ok(End::Unusable(e)),
            };
            for n in engines[0].notices() { observe(RecognitionEvent::Warning(&n)); }
            observe(RecognitionEvent::Ready { what: "reading scans", device: engines[0].device().unwrap_or_default() });
            *kept = Some(Readers { free: Mutex::new(engines), back: Condvar::new() });
        }
        let engines = kept.as_ref().expect("chargés");
        let read = |p: &PendingOcr, path: &Path, stop: Stop| {
            let image: Raster = self.readers.render(path, &p.ext, p.page, stop)?;
            Ok(engines.with(|engine| {
                let started = Instant::now();
                let read = engine.read(&image, &run.options.languages, stop);
                Page { read, notices: engine.notices(), took: started.elapsed() }
            }))
        };
        self.each(pages, run.options.jobs.max(Ocr::AT_ONCE), run, sum, observe, read, |p, page: Page, sum, observe| {
            for n in &page.notices { observe(RecognitionEvent::Warning(n)); }
            let read = match page.read? { Ok(r) => r, Err(why) => return Ok(Err(why)) };
            sum.counters.reading += page.took / Ocr::AT_ONCE as u32;
            let full = words.full();
            let kept = self.turn(role, observe, || {
                if full { words.flush(self.store)?; }
                // Relue ou effacée pendant qu'on la lisait : ce qu'on en a lu ne vaut plus.
                if !self.store.ocr_queued(p.doc_id, p.page)? { return Ok(false) }
                self.store.complete_ocr(p.doc_id, p.page, &read).map(|()| true)
            })?;
            if !kept { return Ok(Ok(())) }
            sum.counters.pages += 1;
            if read.text.chars().count() >= MIN_INDEXED_CHARS {
                sum.counters.characters += read.text.chars().count();
                words.add(read.text);
            }
            Ok(Ok(()))
        })
    }

    fn listen(&self, pages: &[PendingOcr], run: &Run, kept: &mut Option<Speech>, sum: &mut RecognitionSummary, words: &mut Vocabulary,
              observe: Observe) -> Result<End> {
        let (options, role) = (run.options, run.options.role);
        if kept.is_none() {
            let mut engine = match Speech::new(options.threads).and_then(|mut e| e.load(self.stop).map(|()| e)) {
                Ok(e) => e,
                Err(FouineError::Cancelled) => return Ok(End::Cancelled),
                Err(e) => return Ok(End::Unusable(e)),
            };
            for n in engine.notices() { observe(RecognitionEvent::Warning(&n)); }
            observe(RecognitionEvent::Ready { what: "listening to recordings", device: engine.device().unwrap_or_default() });
            *kept = Some(engine);
        }
        let engine = kept.as_mut().expect("chargé");
        let mut languages: Vec<String> = options.languages.iter().filter_map(|l| canonical_language(l))
            .filter_map(|l| l.split('-').next().map(str::to_owned)).collect();
        languages.dedup();
        // Une liste où rien n'est une langue ne doit pas laisser le modèle deviner seul.
        if languages.is_empty() {
            observe(RecognitionEvent::Warning(&format!("no language of “{}” is known: fr-FR, en-US are used instead", options.languages.join(","))));
            languages = vec!["fr".into(), "en".into()];
        }
        // Un morceau d'avance suffit, et chacun pèse quarante mégaoctets.
        self.each(pages, 1, run, sum, observe, |p, path, stop| self.sound(p, path, stop), |p, sound: Sound, sum, observe| {
            let started = Instant::now();
            let heard = engine.hear(&sound.pcm, &languages, self.stop);
            for n in engine.notices() { observe(RecognitionEvent::Warning(&n)); }
            let heard = match heard? { Ok(h) => h, Err(why) => return Ok(Err(why)) };
            sum.counters.listening += started.elapsed();
            sum.counters.sound += sound.pcm.len() as f64 / BYTES_PER_SECOND as f64;
            let (text, times) = paragraphs(&heard.words, sound.offset);
            let full = words.full();
            let kept = self.turn(role, observe, || {
                if full { words.flush(self.store)?; }
                if !self.store.ocr_queued(p.doc_id, p.page)? { return Ok(false) }
                self.store.complete_transcript(p.doc_id, p.page, &text, &times, engine.revision()).map(|()| true)
            })?;
            if !kept { return Ok(Ok(())) }
            sum.counters.recordings += 1;
            sum.counters.characters += text.chars().count();
            words.add(text);
            Ok(Ok(()))
        })
    }

    /// Le son d'une « page », coupé dans un silence à chaque bout qu'un autre morceau prolonge.
    fn sound(&self, p: &PendingOcr, path: &Path, stop: Stop) -> Result<Sound> {
        let lost = || FouineError::Extraction("the recording changed since it was indexed: run `fouine index`".into());
        let media = self.readers.media(path, stop)?;
        let total = self.store.doc_row(p.doc_id)?.ok_or_else(lost)?.record.n_pages;
        let count = windows(media.seconds);
        // Les balises occupent les premières pages, la parole les dernières.
        let nth = u32::try_from(i64::from(p.page) - 1 - (total - i64::from(count))).ok().filter(|n| *n < count).ok_or_else(lost)?;
        let (first, last) = (nth == 0, nth + 1 == count);
        let start = nth * WINDOW - if first { 0 } else { MARGIN };
        let end = if last { media.seconds.ceil() as u32 + 1 } else { (nth + 1) * WINDOW + MARGIN };
        let mut pcm = self.readers.sound(path, start, end - start, stop)?;
        let span = 2 * MARGIN as usize * BYTES_PER_SECOND;
        if !last && pcm.len() > span {
            // Compté depuis le début : le décodeur rend parfois un échantillon de plus ou de moins.
            let from = ((end - start) as usize * BYTES_PER_SECOND - span).min(pcm.len());
            pcm.truncate(from + quietest(&pcm[from..]));
        }
        let cut = if first { 0 } else { quietest(&pcm[..span.min(pcm.len())]) };
        pcm.drain(..cut);
        Ok(Sound { pcm, offset: f64::from(start) + cut as f64 / BYTES_PER_SECOND as f64 })
    }

    /// Prépare sur `jobs` fils, traite sur celui-ci. `work` rend `Ok(Err(why))` quand cette page seule
    /// a échoué, `Err` quand il faut s'arrêter.
    #[allow(clippy::too_many_arguments)]
    fn each<T: Send>(&self, pages: &[PendingOcr], jobs: usize, run: &Run, sum: &mut RecognitionSummary,
                     observe: Observe, prepare: impl Fn(&PendingOcr, &Path, Stop) -> Result<T> + Sync,
                     mut work: impl FnMut(&PendingOcr, T, &mut RecognitionSummary, Observe) -> Result<std::result::Result<(), String>>)
        -> Result<End> {
        let (deadline, role, governor) = (run.options.deadline, run.options.role, &run.governor);
        let jobs = jobs.clamp(1, pages.len());
        let (next, over, mounts) = (AtomicUsize::new(0), AtomicBool::new(false), Mounts::now());
        let late = || deadline.is_some_and(|d| Instant::now() >= d);
        // Le temps écoulé n'attend pas qu'une page de trop finisse de se dessiner.
        let halt = || over.load(Ordering::Relaxed) || (self.stop)();
        let prepared = |p: &PendingOcr| {
            let mount = mounts.absolute(&p.vol_uuid, "").ok_or_else(|| FouineError::VolumeNotMounted { uuid: p.vol_uuid.clone() })?;
            let path = relpath::resolve(&mount, &p.rel_path);
            allowed(&path).and_then(|()| prepare(p, &path, &halt)).map_err(|e| match e {
                FouineError::Cancelled | FouineError::Database(_) => e,
                // Un câble débranché ferait échouer chaque page du volume, trois fois chacune.
                _ if volumes::mount_point(&p.vol_uuid).is_none() => FouineError::VolumeNotMounted { uuid: p.vol_uuid.clone() },
                e => e,
            })
        };
        std::thread::scope(|s| {
            // Lâché à la sortie : les fils qui attendaient d'envoyer s'arrêtent.
            let (send, receive) = sync_channel(jobs);
            for worker in 0..jobs {
                let (send, prepared, next, halt) = (send.clone(), &prepared, &next, &halt);
                // Une machine qui chauffe garde ses préparateurs au repos, sauf les premiers.
                s.spawn(move || while governor.admit(worker, deadline, halt) && let Some(p) = pages.get(next.fetch_add(1, Ordering::Relaxed)) {
                    if send.send((p, prepared(p))).is_err() { return }
                });
            }
            drop(send);
            let mut end = || {
                loop {
                    let (p, ready) = match receive.recv_timeout(Duration::from_millis(500)) {
                        Ok(r) => r,
                        // Une suspension se dit quand elle commence, pas quand elle finit.
                        Err(RecvTimeoutError::Timeout) => { for n in governor.notes() { observe(RecognitionEvent::Thermal(&n)); } continue }
                        Err(RecvTimeoutError::Disconnected) => break,
                    };
                    for n in governor.notes() { observe(RecognitionEvent::Thermal(&n)); }
                    if (self.stop)() { return Ok(End::Cancelled) }
                    if late() { return Ok(End::OutOfTime) }
                    let failed = match ready {
                        Ok(ready) => match work(p, ready, sum, observe) {
                            Ok(Ok(())) => { observe(RecognitionEvent::Done { page: p, counters: &sum.counters }); continue }
                            Ok(Err(why)) => why,
                            Err(FouineError::Cancelled) => return Ok(End::Cancelled),
                            Err(e) if e.is_fatal() => return Err(e),
                            Err(e) => return Ok(End::Unusable(e)),
                        },
                        Err(FouineError::Cancelled) => return Ok(End::Cancelled),
                        Err(FouineError::VolumeNotMounted { uuid }) => {
                            if !sum.absent_volumes.contains(&uuid) { sum.absent_volumes.push(uuid); }
                            continue
                        }
                        Err(e) if e.is_fatal() => return Err(e),
                        Err(FouineError::Ocr(why)) => why,
                        Err(e) => e.to_string(),
                    };
                    let counted = self.turn(role, observe, || {
                        let queued = self.store.ocr_queued(p.doc_id, p.page)?;
                        if queued { self.store.fail_ocr(p.doc_id, p.page, &failed)?; }
                        Ok(queued)
                    });
                    match counted {
                        Ok(false) => continue,
                        Err(FouineError::Cancelled) => return Ok(End::Cancelled),
                        Err(e) => return Err(e),
                        Ok(true) => {}
                    }
                    sum.counters.failed += 1;
                    observe(RecognitionEvent::Failed { page: p, why: &failed, counters: &sum.counters });
                }
                // Les préparateurs se sont arrêtés d'eux-mêmes : l'échéance ou l'arrêt.
                if (self.stop)() { return Ok(End::Cancelled) }
                if late() { return Ok(End::OutOfTime) }
                Ok(End::Finished)
            };
            let end = end();
            over.store(true, Ordering::Relaxed);
            end
        })
    }
}

/// Les mots nouveaux de la recherche tolérante, versés par paquets : relire tout le vocabulaire
/// après chaque passe prendrait plus de temps que la passe. Versés avec la page suivante, sous le
/// même tour de verrou.
struct Vocabulary { texts: Vec<String>, bytes: usize }

impl Vocabulary {
    fn add(&mut self, text: String) {
        self.bytes += text.len();
        self.texts.push(text);
    }
    fn full(&self) -> bool { self.bytes > 1 << 20 }
    fn flush(&mut self, store: &Store) -> Result<()> {
        self.bytes = 0;
        let texts = std::mem::take(&mut self.texts);
        if !texts.is_empty() { store.warm_vocabulary_with(&texts)?; }
        Ok(())
    }
}

/// Une seule passe de reconnaissance par index : deux liraient les mêmes pages. Ce verrou-là est tenu
/// toute la passe ; il ne gêne personne d'autre.
struct Alone(File);

impl Alone {
    fn take(store: &Store, role: LockRole) -> Result<Self> {
        let path = paths::lock(store.path()).with_extension("ocr.lock");
        let fail = |e: std::io::Error| FouineError::Database(format!("lock {}: {e}", path.display()));
        let mut f = OpenOptions::new().create(true).truncate(false).read(true).write(true).mode(0o600).open(&path).map_err(fail)?;
        // Sans tenant nommé, le verrou vient d'être rendu : un processus lancé à cet instant par un
        // autre fil en garde une copie jusqu'à son `exec`. Une seconde suffit à le laisser partir.
        let end = std::time::Instant::now() + Duration::from_secs(1);
        loop {
            match f.try_lock() {
                Ok(()) => break,
                Err(TryLockError::WouldBlock) => {
                    let holder = LockHolder::parse(&std::fs::read_to_string(&path).unwrap_or_default()).filter(LockHolder::is_alive);
                    if holder.is_none() && std::time::Instant::now() < end { std::thread::sleep(Duration::from_millis(20)); continue }
                    let who = holder.map_or_else(|| "another program".into(), |h| format!("{} (pid {})", h.role.english(), h.pid));
                    return Err(fouine_core::busy(&format!("{who} is already reading the scans of this index; try again when it is finished")));
                }
                Err(TryLockError::Error(e)) => return Err(fail(e)),
            }
        }
        let _ = f.set_len(0).and_then(|()| writeln!(f, "fouine-lock 1 pid={} role={}", std::process::id(), role.name()));
        Ok(Self(f))
    }
}

impl Drop for Alone { fn drop(&mut self) { let _ = self.0.set_len(0); } }
