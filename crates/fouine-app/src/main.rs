//! Fouine, l'application. `fouine-app [requête]`.
#[macro_use]
mod textes;
mod aide;
mod apropos;
mod carte;
mod code;
mod contenus;
mod dossiers;
mod etat;
mod export;
mod guide;
mod lecture;
mod markdown;
mod liste;
mod memoire;
mod moteur;
mod occurrences;
mod ouverture;
mod illisibles;
mod page;
mod pdf;
mod racines;
mod recherche;
mod resultats;
mod reglages;
mod sante;
mod service;
mod systeme;
mod surligne;
mod theme;
mod transcription;
mod vue;

use etat::Etat;
use rune::{App, AppHandle, AppSpec};
use std::cell::RefCell;

thread_local! { static POIGNEE: RefCell<Option<AppHandle<Etat>>> = const { RefCell::new(None) }; }
/// De quoi changer l'état depuis un rappel qui n'y a pas accès (le défilement).
pub(crate) fn poignee() -> Option<AppHandle<Etat>> { POIGNEE.with(|p| p.borrow().clone()) }

fn main() {
    // Les processus lecteurs sont ce même programme.
    if std::env::args_os().nth(1).is_some_and(|a| a == fouine_extract::WORKER_ARG) { fouine_extract::worker_main(); }
    if std::env::args_os().nth(1).is_some_and(|a| a == pdf::DESSIN) { pdf::dessinateur(); }
    let args = rune::extra_args();
    if args.first().is_some_and(|a| a == "--self-test") {
        std::process::exit(apropos::diagnostic(args.get(1).map_or("polymere", String::as_str)).min(1) as i32);
    }
    // Une seule Fouine par index : une seconde lui passe sa demande et s'en va.
    let demande = systeme::demande(args.iter().map(String::as_str));
    let ecran = !std::env::args().any(|a| a.starts_with("--snap") || a.starts_with("--tree") || a.starts_with("--script"));
    // Le nom du paquet : le bureau y rattache la fenêtre, son icône et son lanceur.
    rune::set_app_id(systeme::ID);
    rune::url_schemes(["fouine"]);
    if ecran && !rune::single_instance(&systeme::identifiant()) { return }
    let spec = AppSpec {
        fonts: theme::POLICES, families: theme::FAMILLES, min_size: Some((640., 420.)),
        poll: Some(|s: &mut Etat, t, _| s.horloge(t)),
        ..AppSpec::new("Fouine", (1400., 900.), || unreachable!("App::init builds the state"), vue::vue)
    };
    let app = App::new(spec);
    let h = app.handle();
    POIGNEE.with(|p| *p.borrow_mut() = Some(h.clone()));
    let depart = demande.requete.clone();
    let app = app.init(move || {
        let (a, b, c) = (h.clone(), h.clone(), h.clone());
        let file = pdf::File::default();
        file.demarre(move |r| a.update(move |s, tx| s.dessin(r, tx)));
        let moteur = moteur::Moteur::demarre(fouine_core::paths::database(), move |n| b.update(move |s, tx| s.recoit(n, tx)));
        let dossiers = dossiers::Dossiers::demarre(fouine_core::paths::database(), move |n| c.update(move |s, tx| s.annonce(n, tx)));
        Etat::new(moteur, file, dossiers, &depart)
    }).on_key_capture(Etat::touche);
    let app = systeme::branche(app, &demande, ecran);
    #[cfg(feature = "mesure")]
    let app = mesure(app);
    app.run();
}

/// `FOUINE_IMAGES=fichier` : une ligne par image dessinée (l'heure en ms depuis 1970, la durée de
/// la construction et de l'encodage en ms), pour mesurer le défilement. Pas dans le paquet.
#[cfg(feature = "mesure")]
fn mesure(app: App<Etat>) -> App<Etat> {
    use std::io::Write;
    use std::time::{Instant, SystemTime, UNIX_EPOCH};
    let Some(chemin) = std::env::var_os("FOUINE_IMAGES") else { return app };
    let Ok(f) = std::fs::File::create(chemin) else { return app };
    let mut f = std::io::LineWriter::new(f);
    app.on_frame_encoded(move |e| {
        if e.outcome() != rune::FrameOutcome::Drawn { return }
        let heure = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().saturating_sub(Instant::now().saturating_duration_since(e.at()));
        let ms = |d: Option<f64>| d.unwrap_or(0.);
        let _ = writeln!(f, "{:.3} {:.3} {:.3}", heure.as_secs_f64() * 1000., ms(e.update_ms()), ms(e.encode_ms()));
    })
}
