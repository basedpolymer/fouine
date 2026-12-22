//! `fouine-speech <gpu|cpu> <fils> <modèle>` : reçoit du son, rend des mots et leurs instants.
//! Se parle par `fouine_engine::Speech`, jamais à la main.
use fouine_engine::{Heard, SpeechRequest, Word};
use fouine_extract::process::{background, serve};
use std::path::Path;
use transcribe_cpp::{Backend, Model, ModelOptions, RunOptions, Session, SessionOptions, TimestampKind, devices};

/// Vulkan, ou Metal sur un Mac à puce Apple. Un Mac Intel n'a que son processeur : `fouine-engine` ne demande pas la carte.
#[cfg(not(target_os = "macos"))]
const CARD: (Backend, &str) = (Backend::Vulkan, "Vulkan");
#[cfg(target_os = "macos")]
const CARD: (Backend, &str) = (Backend::Metal, "Metal");

/// Ce que le calcul prend en plus du modèle, et qu'on laisse au bureau.
const HEADROOM: u64 = 900 << 20;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [device, threads, model] = &args[..] else { eprintln!("fouine-speech is started by fouine"); std::process::exit(64) };
    if std::env::var_os("FOUINE_ENGINE_LOG").is_none() { transcribe_cpp::disable_logging(); }
    background();
    let mut engine = None;
    let end = serve(None, |request: Option<SpeechRequest>, sound| {
        let answer = match request {
            None => build(device == "gpu", threads.parse().unwrap_or(4), Path::new(model)).map(|(e, name)| { engine = Some(e); Answer::Ready(name) }),
            Some(r) => engine.as_mut().ok_or_else(|| "not loaded".to_owned()).and_then(|e| hear(e, &r, &sound)).map(Answer::Heard),
        };
        (answer, vec![])
    });
    if let Err(e) = end { eprintln!("fouine-speech: {e}"); }
    std::process::exit(1)
}

#[derive(serde::Serialize)]
#[serde(untagged)]
enum Answer { Ready(String), Heard(Heard) }

fn build(gpu: bool, threads: i32, path: &Path) -> Result<(Session, String), String> {
    if gpu {
        let needed = std::fs::metadata(path).map_or(0, |m| m.len()) + HEADROOM;
        let free = devices().iter().filter(|d| d.kind.eq_ignore_ascii_case(CARD.1)).map(|d| d.memory_free).max();
        match free {
            None => return Err(format!("no {} graphics card", CARD.1)),
            // Zéro : le pilote ne le dit pas.
            Some(free) if free > 0 && free < needed => return Err(format!("{} MB free on it, {} needed", free >> 20, needed >> 20)),
            _ => {}
        }
    }
    let options = ModelOptions { backend: if gpu { CARD.0 } else { Backend::Cpu }, ..Default::default() };
    let model = Model::load_with(path, &options).map_err(|e| e.to_string())?;
    let session = model.session_with(&SessionOptions { n_threads: threads, ..Default::default() }).map_err(|e| e.to_string())?;
    Ok((session, if gpu { "graphics card".into() } else { format!("processor ({threads} threads)") }))
}

fn hear(session: &mut Session, request: &SpeechRequest, sound: &[u8]) -> Result<Heard, String> {
    let pcm: Vec<f32> = sound.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect();
    let can = session.model().capabilities().map_err(|e| e.to_string())?;
    let language = if can.supports_language_detect { None } else {
        request.languages.iter().find(|l| can.languages.contains(l)).or(request.languages.first()).cloned()
    };
    let options = RunOptions { language, timestamps: TimestampKind::Word, ..Default::default() };
    let t = session.run(&pcm, &options).map_err(|e| e.to_string())?;
    let words = if t.words.is_empty() {
        t.segments.iter().map(|s| (s.t0_ms, &s.text)).chain(t.segments.is_empty().then_some((0, &t.text))).map(|(t, text)| Word { start: t as f64 / 1000.0, text: text.clone() }).collect()
    } else { t.words.iter().map(|w| Word { start: w.t0_ms as f64 / 1000.0, text: w.text.clone() }).collect() };
    Ok(Heard { words, language: t.language })
}
