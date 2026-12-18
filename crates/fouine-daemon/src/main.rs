//! `fouined`. Une base différente se désigne par `FOUINE_DB`, comme pour la commande.
use std::path::{Path, PathBuf};

fn main() {
    match std::env::args().nth(1).as_deref() {
        None => {}
        Some(fouine_extract::WORKER_ARG) => fouine_extract::worker_main(),
        Some(fouine_daemon::NAMES_WALK_ARG) => match std::env::args_os().nth(2) {
            Some(file) => fouine_daemon::names_walk_main(Path::new(&file)),
            None => { eprintln!("fouined: {} needs a file", fouine_daemon::NAMES_WALK_ARG); std::process::exit(64) }
        },
        Some("--version") => { println!("{}", env!("CARGO_PKG_VERSION")); return }
        Some("--help" | "-h") => {
            println!("fouined keeps the index of Fouine up to date and answers on a private socket.\n\n\
                      It takes no option: settings are those of `fouine config`, FOUINE_DB points at another index.\n\
                      To start it with your session: `fouine daemon install`.");
            return;
        }
        Some(other) => { eprintln!("fouined: unknown option {other}"); std::process::exit(64) }
    }
    // Le lien reste bon quand une mise à jour remplace le fichier.
    let same = Path::new("/proc/self/exe");
    let program = if same.is_file() { same.into() } else { std::env::current_exe().unwrap_or_else(|_| PathBuf::from("fouined")) };
    if let Err(e) = fouine_daemon::run(&fouine_core::paths::database(), program) {
        eprintln!("fouined: {e}");
        std::process::exit(e.exit_code());
    }
}
