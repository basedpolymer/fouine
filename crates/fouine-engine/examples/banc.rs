//! Mesure les deux moteurs sur des fichiers : `banc ocr <dossier> image…` écrit les lignes lues de chaque image,
//! `banc parole <sortie.tsv> son…` une ligne par enregistrement. Modèles dans `FOUINE_MODELS`,
//! programmes dans `FOUINE_ENGINES`.
use fouine_engine::{Ocr, Speech};
use fouine_extract::{ExtractOptions, WorkerPool, render};
use std::{fmt::Write, path::Path, time::Instant};

const THREADS: usize = 6;

fn main() {
    if std::env::args().nth(1).is_some_and(|a| a == fouine_extract::WORKER_ARG) { fouine_extract::worker_main(); }
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [what, out, files @ ..] = &args[..] else { panic!("banc <ocr|parole> <sortie> fichier…") };
    let go = || false;
    let (mut times, mut sound) = (vec![], 0.0);
    if what == "ocr" {
        let (mut lines, mut placed) = (0, 0);
        std::fs::create_dir_all(out).unwrap();
        let mut ocr = Ocr::new(THREADS).unwrap();
        ocr.load(&go).unwrap();
        println!("{}", ocr.device().unwrap());
        for f in files.iter().map(Path::new) {
            let image = render(f, &f.extension().unwrap().to_string_lossy(), 1, &ExtractOptions::default()).unwrap();
            let t = Instant::now();
            let page = ocr.read(&image, &["fr-FR".into(), "en-US".into()], &go).unwrap().unwrap();
            times.push(t.elapsed().as_secs_f64());
            // Sans les mots recollés, qui compteraient comme des mots en trop.
            let raw: Vec<_> = page.lines.iter().map(|l| l.text.as_str()).collect();
            std::fs::write(Path::new(out).join(f.file_stem().unwrap()).with_extension("txt"), raw.join("\n")).unwrap();
            (lines, placed) = (lines + raw.len(), placed + page.lines.iter().filter(|l| l.words.len() == l.text.split_whitespace().count()).count());
        }
        println!("{lines} lignes, {placed} avec la place de chaque mot");
        for n in ocr.notices() { println!("{n}"); }
    } else {
        let readers = WorkerPool::new(&std::env::current_exe().unwrap(), 1, ExtractOptions::default()).unwrap();
        let mut speech = Speech::new(THREADS).unwrap();
        let mut table = String::new();
        for f in files.iter().map(Path::new) {
            let pcm = readers.sound(f, 0, 3600, &go).unwrap();
            let t = Instant::now();
            let heard = speech.hear(&pcm, &["fr".into()], &go).unwrap().unwrap();
            times.push(t.elapsed().as_secs_f64());
            sound += pcm.len() as f64 / 64_000.0;
            let words: Vec<_> = heard.words.iter().map(|w| w.text.trim()).collect();
            writeln!(table, "{}\t{}", f.file_name().unwrap().to_string_lossy(), words.join(" ")).unwrap();
        }
        std::fs::write(out, table).unwrap();
        println!("{}", speech.device().unwrap());
        for n in speech.notices() { println!("{n}"); }
    }
    let total: f64 = times.iter().sum();
    times.sort_by(f64::total_cmp);
    println!("{} fichiers en {total:.1} s : médiane {:.2} s, le plus long {:.2} s", times.len(), times[times.len() / 2], times[times.len() - 1]);
    if sound > 0.0 { println!("{sound:.0} s de son : {:.1} fois le temps réel", sound / total); }
}
