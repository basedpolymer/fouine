//! La commande `fouine`. Sortie en anglais, contrat dans docs/cli.md.
fn main() {
    if std::env::args().nth(1).as_deref() == Some(fouine_extract::WORKER_ARG) { fouine_extract::worker_main(); }
    eprintln!("fouine: not wired yet");
    std::process::exit(1);
}
