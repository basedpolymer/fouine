//! La passe de reconnaissance : les pages sans texte et les enregistrements en file, l'un après
//! l'autre devant la carte graphique.
//!
//! Des fils préparent (image dessinée, son décodé) pendant que celui de l'appelant reconnaît, écrit
//! et raconte. Chaque page est rangée dès qu'elle est lue : couper la passe ne coûte que la page en cours.
use crate::allowed;
use fouine_core::store::{OcrFilter, PendingOcr};
use fouine_core::volumes::{self, Mounts};
use fouine_core::{FouineError, LockRole, MIN_INDEXED_CHARS, OcrPage, Result, Store, relpath};
use fouine_engine::{Answered, Ocr, Speech, paragraphs, quietest};
use fouine_extract::{MEDIA_EXTENSIONS, Raster, WINDOW, WorkerPool, detect_language, windows};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::sync_channel;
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
}

#[derive(Debug)]
pub enum RecognitionEvent<'a> {
    /// Un moteur est prêt : ce qu'il fait, et sur quoi.
    Ready { what: &'static str, device: &'a str },
    Warning(&'a str),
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
struct Engines { reader: Option<Ocr>, listener: Option<Speech> }
type Stop<'a> = &'a (dyn Fn() -> bool + Sync);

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
        let _guard = self.store.write_lock_timeout(options.role, Duration::ZERO)?;

        let mut words = Vocabulary { store: self.store, texts: vec![], bytes: 0 };
        let mut engines = Engines::default();
        for folder in options.first.iter().map(|f| Some(f.clone())).chain([None]) {
            filter.folder = folder;
            self.drain(&mut filter, &media, options, &mut engines, &mut sum, &mut words, observe)?;
            if sum.cancelled || sum.out_of_time { break }
        }
        drop(engines);
        words.flush()?;
        if sum.counters.pages + sum.counters.recordings > 0 && !sum.cancelled && !sum.out_of_time {
            self.store.backfill_languages(LANGUAGES, SAMPLE_CHARS, |pages| Some(detect_language(pages)))?;
        }
        sum.left = self.store.ocr_queue_length()?.max(0) as usize;
        Ok(sum)
    }

    /// Vide la file que laisse voir `filter`. Ce qu'un moteur absent ou un volume débranché empêche
    /// de traiter sort du filtre, pas de la file.
    #[allow(clippy::too_many_arguments)]
    fn drain(&self, filter: &mut OcrFilter, media: &[String], options: &RecognitionOptions, engines: &mut Engines, sum: &mut RecognitionSummary,
             words: &mut Vocabulary, observe: &mut dyn FnMut(RecognitionEvent)) -> Result<()> {
        loop {
            let batch = self.store.pending_ocr_pages(filter, BATCH)?;
            if batch.is_empty() { return Ok(()) }
            let (sounds, scans): (Vec<_>, Vec<_>) = batch.into_iter().partition(|p| media.contains(&p.ext));
            for (pages, heard) in [(scans, false), (sounds, true)] {
                if pages.is_empty() { continue }
                let end = if heard {
                    engines.reader = None;
                    self.listen(&pages, options, &mut engines.listener, sum, words, observe)?
                } else {
                    engines.listener = None;
                    self.read(&pages, options, &mut engines.reader, sum, words, observe)?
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

    fn read(&self, pages: &[PendingOcr], options: &RecognitionOptions, kept: &mut Option<Ocr>, sum: &mut RecognitionSummary, words: &mut Vocabulary,
            observe: &mut dyn FnMut(RecognitionEvent)) -> Result<End> {
        if kept.is_none() {
            let mut engine = match Ocr::new(options.threads).and_then(|mut e| e.load(self.stop).map(|()| e)) {
                Ok(e) => e,
                Err(FouineError::Cancelled) => return Ok(End::Cancelled),
                Err(e) => return Ok(End::Unusable(e)),
            };
            for n in engine.notices() { observe(RecognitionEvent::Warning(&n)); }
            observe(RecognitionEvent::Ready { what: "reading scans", device: engine.device().unwrap_or_default() });
            *kept = Some(engine);
        }
        let engine = kept.as_mut().expect("chargé");
        let draw = |p: &PendingOcr, path: &Path, stop: Stop| self.readers.render(path, &p.ext, p.page, stop);
        self.each(pages, options.jobs, options.deadline, sum, observe, draw, |p, image: Raster, sum, observe| {
            let started = Instant::now();
            let read: Answered<OcrPage> = engine.read(&image, self.stop);
            for n in engine.notices() { observe(RecognitionEvent::Warning(&n)); }
            let read = match read? { Ok(r) => r, Err(why) => return Ok(Err(why)) };
            sum.counters.reading += started.elapsed();
            self.store.complete_ocr(p.doc_id, p.page, &read)?;
            sum.counters.pages += 1;
            if read.text.chars().count() >= MIN_INDEXED_CHARS {
                sum.counters.characters += read.text.chars().count();
                words.add(read.text)?;
            }
            Ok(Ok(()))
        })
    }

    fn listen(&self, pages: &[PendingOcr], options: &RecognitionOptions, kept: &mut Option<Speech>, sum: &mut RecognitionSummary, words: &mut Vocabulary,
              observe: &mut dyn FnMut(RecognitionEvent)) -> Result<End> {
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
        let mut languages: Vec<String> = options.languages.iter().filter_map(|l| l.split(['-', '_']).next()).map(str::to_lowercase).collect();
        languages.dedup();
        // Un morceau d'avance suffit, et chacun pèse quarante mégaoctets.
        self.each(pages, 1, options.deadline, sum, observe, |p, path, stop| self.sound(p, path, stop), |p, sound: Sound, sum, observe| {
            let started = Instant::now();
            let heard = engine.hear(&sound.pcm, &languages, self.stop);
            for n in engine.notices() { observe(RecognitionEvent::Warning(&n)); }
            let heard = match heard? { Ok(h) => h, Err(why) => return Ok(Err(why)) };
            sum.counters.listening += started.elapsed();
            sum.counters.sound += sound.pcm.len() as f64 / BYTES_PER_SECOND as f64;
            let (text, times) = paragraphs(&heard.words, sound.offset);
            self.store.complete_transcript(p.doc_id, p.page, &text, &times, engine.revision())?;
            sum.counters.recordings += 1;
            sum.counters.characters += text.chars().count();
            words.add(text)?;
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
    fn each<T: Send>(&self, pages: &[PendingOcr], jobs: usize, deadline: Option<Instant>, sum: &mut RecognitionSummary,
                     observe: &mut dyn FnMut(RecognitionEvent), prepare: impl Fn(&PendingOcr, &Path, Stop) -> Result<T> + Sync,
                     mut work: impl FnMut(&PendingOcr, T, &mut RecognitionSummary, &mut dyn FnMut(RecognitionEvent)) -> Result<std::result::Result<(), String>>)
        -> Result<End> {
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
            for _ in 0..jobs {
                let (send, prepared, next, over) = (send.clone(), &prepared, &next, &over);
                s.spawn(move || while let Some(p) = pages.get(next.fetch_add(1, Ordering::Relaxed)) {
                    if over.load(Ordering::Relaxed) || send.send((p, prepared(p))).is_err() { return }
                });
            }
            drop(send);
            let end = || {
                for (p, ready) in receive {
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
                    self.store.fail_ocr(p.doc_id, p.page, &failed)?;
                    sum.counters.failed += 1;
                    observe(RecognitionEvent::Failed { page: p, why: &failed, counters: &sum.counters });
                }
                Ok(End::Finished)
            };
            let end = end();
            over.store(true, Ordering::Relaxed);
            end
        })
    }
}

/// Les mots nouveaux de la recherche tolérante, versés par paquets : relire tout le vocabulaire
/// après chaque passe prendrait plus de temps que la passe.
struct Vocabulary<'a> { store: &'a Store, texts: Vec<String>, bytes: usize }

impl Vocabulary<'_> {
    fn add(&mut self, text: String) -> Result<()> {
        self.bytes += text.len();
        self.texts.push(text);
        if self.bytes > 1 << 20 { self.flush() } else { Ok(()) }
    }
    fn flush(&mut self) -> Result<()> {
        self.bytes = 0;
        let texts = std::mem::take(&mut self.texts);
        if !texts.is_empty() { self.store.warm_vocabulary_with(&texts)?; }
        Ok(())
    }
}
