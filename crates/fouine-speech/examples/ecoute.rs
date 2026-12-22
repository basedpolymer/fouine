//! Mesure le modèle de la parole sans `fouine` autour :
//! `ecoute <modèle.gguf> <gpu|cpu> <auto|nom|xx> son.f32…` (16 kHz, mono, f32 petit-boutiste).
//! `FILS` règle le nombre de fils (6 d'office). `nom` force la langue écrite en tête du nom du fichier (`fr-…`). Une ligne par son : nom,
//! secondes de son, secondes de calcul, langue rendue, texte.
use std::{path::Path, time::Instant};
use transcribe_cpp::{Backend, Model, ModelOptions, RunOptions, SessionOptions, TimestampKind};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [model, device, language, files @ ..] = &args[..] else { panic!("ecoute <modèle> <gpu|cpu> <auto|nom|xx> son…") };
    transcribe_cpp::disable_logging();
    let options = ModelOptions { backend: match device.as_str() { "gpu" if cfg!(target_os = "macos") => Backend::Metal, "gpu" => Backend::Vulkan, _ => Backend::Cpu }, ..Default::default() };
    let start = Instant::now();
    let model = Model::load_with(Path::new(model), &options).unwrap();
    let mut session = model.session_with(&SessionOptions { n_threads: std::env::var("FILS").ok().and_then(|n| n.parse().ok()).unwrap_or(6), ..Default::default() }).unwrap();
    eprintln!("chargé en {:.1} s", start.elapsed().as_secs_f64());
    for f in files.iter().map(Path::new) {
        let bytes = std::fs::read(f).unwrap();
        let pcm: Vec<f32> = bytes.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect();
        let name = f.file_stem().unwrap().to_string_lossy();
        let language = match language.as_str() { "auto" => None, "nom" => name.split('-').next().map(str::to_owned), l => Some(l.to_owned()) };
        let t = Instant::now();
        let out = session.run(&pcm, &RunOptions { language, timestamps: TimestampKind::Word, ..Default::default() }).unwrap();
        println!("{name}\t{:.2}\t{:.3}\t{}\t{}", pcm.len() as f64 / 16_000.0, t.elapsed().as_secs_f64(), out.language.unwrap_or_default(), out.text.trim());
    }
}
