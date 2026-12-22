//! Fouine, l'application. `fouine-app [requête]`.
#[macro_use]
mod textes;
mod aide;
mod apropos;
mod carte;
mod code;
mod contenus;
mod dessin;
mod dossiers;
mod enregistrement;
mod etat;
mod export;
mod fenetre;
mod figure;
mod formule;
mod guide;
mod lecture;
mod markdown;
mod liste;
#[cfg(target_os = "macos")]
mod macos;
mod memoire;
mod menu;
mod moteur;
mod occurrences;
mod ouverture;
mod illisibles;
mod page;
mod planche;
mod racines;
mod recherche;
mod resultats;
mod reglages;
mod sante;
mod scan;
mod service;
mod systeme;
mod surligne;
mod tableau;
mod tex;
mod toile;
mod theme;
mod touches;
mod transcription;
mod vue;

use etat::Etat;
use rune::{App, AppHandle, AppSpec};
use std::cell::RefCell;

thread_local! { static POIGNEE: RefCell<Option<AppHandle<Etat>>> = const { RefCell::new(None) }; }
/// De quoi changer l'état depuis un rappel qui n'y a pas accès (le défilement).
pub(crate) fn poignee() -> Option<AppHandle<Etat>> { POIGNEE.with(|p| p.borrow().clone()) }

fn main() {
    rune::marks::mark("fouine.main");
    // Les processus lecteurs sont ce même programme.
    if std::env::args_os().nth(1).is_some_and(|a| a == fouine_extract::WORKER_ARG) { fouine_extract::worker_main(); }
    if std::env::args_os().nth(1).is_some_and(|a| a == dessin::DESSIN) { dessin::dessinateur(); }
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
    #[cfg(target_os = "macos")]
    macos::nomme_les_menus();
    // Là où aucun lanceur ne porte l'identifiant (un essai sans paquet), la fenêtre garde sa tête. Le paquet d'un
    // Mac a son icône, dessinée sur la grille d'Apple.
    #[cfg(not(target_os = "macos"))]
    let _ = rune::set_app_icon(include_bytes!("../../../Packaging/linux/icons/256.png").as_slice());
    let spec = AppSpec {
        fonts: theme::POLICES, families: theme::FAMILLES, min_size: Some((640., 420.)),
        poll: Some(|s: &mut Etat, t, tx| s.horloge(t) | s.suit_lecteur(t, tx)),
        ..AppSpec::new("Fouine", (1400., 900.), || unreachable!("App::init builds the state"), vue::vue)
    };
    let app = App::new(spec);
    // Sur un Mac, le champ de recherche est dans la barre de titre.
    #[cfg(target_os = "macos")]
    let app = app.titlebar(rune::Titlebar::new(vue::BARRE));
    let h = app.handle();
    POIGNEE.with(|p| *p.borrow_mut() = Some(h.clone()));
    // L'état, et la première recherche, partent avant la boucle de Rune : l'index s'ouvre et
    // répond pendant que la fenêtre se crée (une vingtaine de ms), pas après.
    let (a, b, c) = (h.clone(), h.clone(), h.clone());
    let file = dessin::File::default();
    file.demarre(move |r| a.update(move |s, tx| s.dessin(r, tx)));
    let moteur = moteur::Moteur::demarre(fouine_core::paths::database(), move |n| b.update(move |s, tx| s.recoit(n, tx)));
    let dossiers = dossiers::Dossiers::demarre(fouine_core::paths::database(), move |n| c.update(move |s, tx| s.annonce(n, tx)));
    let mut etat = Etat::new(moteur, file, dossiers, &demande.requete);
    etat.fen.moi = Some(h);
    rune::marks::mark("fouine.etat");
    let app = app.init(move || { rune::marks::mark("fouine.init"); etat }).on_key_capture(Etat::touche);
    let app = systeme::branche(app, &demande, ecran);
    #[cfg(feature = "mesure")]
    let app = mesure(app);
    app.run();
}

/// `FOUINE_IMAGES=fichier` : une ligne par image dessinée (l'heure en ms depuis 1970, la durée de
/// la construction et de l'encodage en ms), pour mesurer le défilement. `FOUINE_MARQUES=fichier` :
/// les étapes du lancement, en ms depuis le début du processus, deux secondes après la première
/// image. Pas dans le paquet.
#[cfg(feature = "mesure")]
fn mesure(app: App<Etat>) -> App<Etat> {
    use std::io::Write;
    use std::time::{Instant, SystemTime, UNIX_EPOCH};
    let app = match std::env::var_os("FOUINE_MARQUES") {
        Some(chemin) => {
            let depart = Instant::now() - rune::process_age().unwrap_or_default();
            app.on_ready(move |_| {
                let chemin = chemin.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_secs(2));
                    let mut m = rune::marks::marks();
                    m.sort_by_key(|x| x.1);
                    let lignes: String = m.iter().map(|(nom, t)| format!("{:9.2} {nom}\n", t.saturating_duration_since(depart).as_secs_f64() * 1000.)).collect();
                    let _ = std::fs::write(&chemin, lignes);
                });
            })
        }
        None => app,
    };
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
