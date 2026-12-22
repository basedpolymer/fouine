//! Outil d'atelier : `lire [--images] [--media] [--transcribe MIN] [--json] [--jobs N] FICHIER…` lit des documents par les
//! processus lecteurs et dit l'état, les pages et le débit. Sert aussi de lecteur aux tests.
use fouine_core::FouineError;
use fouine_extract::{ExtractOptions, WORKER_ARG, WorkerPool, worker_main};
use std::{io::Write, path::PathBuf, sync::{Mutex, atomic::{AtomicUsize, Ordering}}, time::Instant};

/// Un auxiliaire plafonné à 256 Mo, à qui l'essai demande d'en prendre plus, lui ou un outil.
fn greedy() -> ! {
    let _ = fouine_extract::process::serve(Some(256 << 20), |wanted: String, _| {
        let took = match wanted.as_str() {
            "sobre" => vec![1u8; 64 << 20].len(),
            "outil" => {
                let status = std::process::Command::new("/usr/bin/perl").args(["-e", "$x = 'a' x (600 << 20); sleep 30"]).status().unwrap();
                usize::from(!status.success())
            }
            // Ce qu'il reste, en Mo, de 128 Mo pris en petits morceaux puis libérés.
            #[cfg(target_os = "macos")]
            "rendu" => {
                let used = || fouine_core::macos::footprint(std::process::id()).unwrap();
                let before = used();
                let held: Vec<Vec<u8>> = (0..1024).map(|_| vec![1; 128 << 10]).collect();
                assert!(used() > before + (100 << 20));
                drop(held);
                fouine_core::macos::give_memory_back();
                (used().saturating_sub(before) >> 20) as usize
            }
            _ => { let held: Vec<Vec<u8>> = (0..).map(|_| { std::thread::sleep(std::time::Duration::from_millis(1)); vec![1u8; 4 << 20] }).take(1024).collect(); held.len() }
        };
        (took, vec![])
    });
    std::process::exit(1)
}

fn main() {
    let mut args = std::env::args_os().skip(1).peekable();
    if args.peek().is_some_and(|a| a == WORKER_ARG) { worker_main(); }
    if args.peek().is_some_and(|a| a == "__gourmand") { greedy(); }
    let (mut options, mut json, mut jobs, mut files, mut direct) = (ExtractOptions::default(), false, 4, Vec::<PathBuf>::new(), false);
    while let Some(a) = args.next() {
        match a.to_str() {
            Some("--images") => options.images = true,
            Some("--media") => options.media = true,
            Some("--transcribe") => options.transcribe_minutes = args.next().and_then(|n| n.to_str()?.parse().ok()).expect("--transcribe MIN"),
            Some("--json") => json = true,
            // Dans ce processus, sans lecteur ni plafond de mémoire : pour un débogueur.
            Some("--direct") => direct = true,
            Some("--jobs") => jobs = args.next().and_then(|n| n.to_str()?.parse().ok()).expect("--jobs N"),
            _ => files.push(a.into()),
        }
    }
    if direct {
        for path in &files {
            let (ext, t) = (path.extension().unwrap_or_default().to_string_lossy().to_lowercase(), Instant::now());
            match fouine_extract::extract(path, &ext, &options) {
                Ok(r) => println!("extracted\t{} ms\t{} p.\t{} ocr\t{} o", t.elapsed().as_millis(), r.page_count, r.ocr_candidates.len(), r.pages.iter().map(|p| p.text.len()).sum::<usize>()),
                Err(e) => println!("{e}"),
            }
        }
        return
    }
    let pool = WorkerPool::new(&std::env::current_exe().unwrap(), jobs, options).unwrap();
    let (next, pages, out, start) = (AtomicUsize::new(0), AtomicUsize::new(0), Mutex::new(std::io::stdout()), Instant::now());
    std::thread::scope(|s| for _ in 0..jobs {
        s.spawn(|| while let Some(path) = files.get(next.fetch_add(1, Ordering::Relaxed)) {
            let ext = path.extension().unwrap_or_default().to_string_lossy().to_lowercase();
            let t = Instant::now();
            let result = pool.extract(path, &ext, &|| false);
            let ms = t.elapsed().as_millis();
            pages.fetch_add(result.as_ref().map_or(0, |r| r.page_count as usize), Ordering::Relaxed);
            let mut out = out.lock().unwrap();
            let _ = if json { writeln!(out, "{}", serde_json::json!({ "path": path.to_string_lossy(), "ms": ms as u64, "result": result })) } else {
                match result {
                    Ok(r) => writeln!(out, "extracted\t{ext}\t{ms} ms\t{} p.\t{} ocr\t{} o\t{:?}\t{}", r.page_count, r.ocr_candidates.len(), r.pages.iter().map(|p| p.text.len()).sum::<usize>(), r.meta, path.display()),
                    Err(e) => writeln!(out, "{}\t{ext}\t{ms} ms\t{e}\t{}", if matches!(e, FouineError::Extraction(_)) { "failed" } else { "skipped" }, path.display()),
                }
            };
        });
    });
    let s = start.elapsed().as_secs_f64();
    eprintln!("{} documents, {} pages, {s:.1} s, {:.0} pages/s", files.len(), pages.load(Ordering::Relaxed), pages.load(Ordering::Relaxed) as f64 / s);
}
