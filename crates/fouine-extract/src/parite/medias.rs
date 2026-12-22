//! `MediaExtractorTests.swift` : les balises des sons et vidéos, et les refus nommés. La reconnaissance
//! de la parole (Speech d'Apple, ses tranches, son verrou, ses paragraphes) est ici celle du moteur
//! et de la passe de reconnaissance : ses essais vivent avec elles.
use super::*;
use fouine_core::FouineError;
use std::process::Command;

fn fixture(name: &str) -> PathBuf { Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Tests/Fixtures/media").join(name) }
fn listening(minutes: u32) -> crate::ExtractOptions { crate::ExtractOptions { transcribe_minutes: minutes, ..options() } }

/// Un enregistrement fabriqué par ffmpeg, sans balise ; `None` si l'outil manque.
fn made(d: &Path, name: &str, input: &[&str]) -> Option<PathBuf> {
    let path = d.join(name);
    let ok = Command::new(crate::tool::find("ffmpeg")?).args(["-v", "error", "-nostdin", "-f", "lavfi"]).args(input).args(["-map_metadata", "-1", "-fflags", "+bitexact", "-y"]).arg(&path).status().is_ok_and(|s| s.success());
    ok.then_some(path)
}

#[test]
fn un_son_balise_fait_une_page_native() {
    let r = read(&fixture("voix.m4a")).unwrap();
    assert_eq!((r.page_count, r.pages.len(), r.pages[0].page, r.pages[0].source), (1, 1, 1, fouine_core::PageSource::Native));
    let text = &r.pages[0].text;
    assert!(text.contains("Title: Cristallisation") && text.contains("Artist: Fouine Fixtures") && text.contains("Duration: 00:0"), "{text}");
    assert!(r.ocr_candidates.is_empty());
}

#[test]
fn une_video_balisee_donne_les_memes_champs() {
    let text = &read(&fixture("clip.mp4")).unwrap().pages[0].text;
    assert!(text.contains("Title: Cristallisation") && text.contains("Artist: Fouine Fixtures"), "{text}");
}

#[test]
fn un_son_sans_balise_est_refuse_par_son_nom() {
    assert_eq!(read(&fixture("voix.aiff")), Err(FouineError::Skipped("no metadata".into())));
}

#[test]
fn sans_l_outil_le_motif_nomme_l_extension_et_l_outil() {
    // Le Swift retirait ffmpeg de ses dossiers ; ici les dossiers du système passent avant tout,
    // alors l'essai complet ne tourne que sur une machine sans ffprobe.
    let d = tmp();
    let path = write(d.path(), "cours.mkv", b"pas un vrai matroska");
    if crate::tool::find("ffprobe").is_none() {
        assert_eq!(read(&path), Err(FouineError::Skipped("mkv: ffprobe is missing (missing-tool:ffprobe)".into())));
    }
    let Err(FouineError::Skipped(m)) = crate::tool::run("fouine-outil-absent", "cours.mkv", ["-i"], 1) else { panic!("un outil absent doit être un refus") };
    assert_eq!(fouine_core::tool::missing_in(&format!("mkv: {m}")), Some("fouine-outil-absent"));
}

#[test]
fn les_medias_restent_hors_du_registre_par_defaut() {
    for ext in ["mp3", "m4a", "mp4", "mkv", "flac"] {
        assert!(!crate::supported_extensions(&Default::default()).contains(ext), "{ext}");
        assert!(crate::MEDIA_EXTENSIONS.contains(&ext), "{ext}");
    }
    let path = Path::new("/nonexistent/a.mp3");
    assert_eq!(read_with(path, &crate::ExtractOptions { images: false, media: false, ..Default::default() }), Err(FouineError::Unsupported { ext: "mp3".into() }));
    assert!(!matches!(read_with(path, &crate::ExtractOptions { media: true, ..Default::default() }), Err(FouineError::Unsupported { .. })));
}

#[test]
fn une_video_muette_dit_qu_il_manque_le_son() {
    let d = tmp();
    let Some(path) = made(d.path(), "muette.mov", &["-i", "color=c=black:s=160x120:d=4", "-c:v", "mpeg4"]) else { return };
    assert_eq!(read_with(&path, &listening(120)), Err(FouineError::Skipped("no metadata (no audio track)".into())));
    assert_eq!(read(&path), Err(FouineError::Skipped("no metadata".into())));
}

#[test]
fn un_enregistrement_trop_long_nomme_le_plafond() {
    let d = tmp();
    let Some(path) = made(d.path(), "long.aiff", &["-i", "sine=frequency=440:duration=75:sample_rate=8000"]) else { return };
    assert_eq!(read_with(&path, &listening(1)), Err(FouineError::Skipped("no metadata (longer than 1 min)".into())));
}

#[test]
fn chaque_forme_de_sans_balise_est_un_refus() {
    // Les cinq formes du Swift. « no speech » se décide ici à la lecture (moins de trois secondes de son) ;
    // le Swift le décidait après l'écoute. « unknown duration » : un flux sans durée annoncée.
    let d = tmp();
    if let Some(path) = made(d.path(), "bref.aiff", &["-i", "sine=duration=0.4:sample_rate=8000"]) {
        assert_eq!(read_with(&path, &listening(120)), Err(FouineError::Skipped("no metadata (no speech)".into())));
    }
    if let Some(path) = made(d.path(), "flux.ts", &["-i", "sine=duration=2:sample_rate=8000", "-c:a", "mp2"]) {
        // Un flux de transport annonce sa durée ; s'il ne le fait pas, le motif est celui-ci.
        if let Err(FouineError::Skipped(m)) = read_with(&path, &listening(120)) { assert!(m.starts_with("no metadata"), "{m}"); }
    }
    let to_hear = |seconds, audio, minutes| crate::media::to_hear(crate::Media { seconds, audio }, minutes);
    assert_eq!([to_hear(9.0, false, 120), to_hear(0.0, true, 120), to_hear(0.4, true, 120), to_hear(7_300.0, true, 120)],
               [Err("no audio track".into()), Err("unknown duration".into()), Err("no speech".into()), Err("longer than 120 min".into())]);
}

#[test]
fn les_fenetres_couvrent_tout_l_enregistrement() {
    // 25 minutes : trois fenêtres de dix minutes, la dernière de cinq.
    assert_eq!(crate::windows(1_500.0), 3);
    assert_eq!(2 * crate::WINDOW, 1_200);
    assert_eq!(crate::media::to_hear(crate::Media { seconds: 0.0, audio: true }, 120), Err("unknown duration".into()));
}

#[test]
fn les_horodatages_au_dela_d_une_heure_restent_lisibles() {
    assert_eq!([0.0, 125.0, 7_505.0].map(crate::timestamp), ["00:00", "02:05", "2:05:05"]);
}

#[test]
fn ffprobe_et_ffmpeg_n_ouvrent_que_des_fichiers_locaux() {
    // Le Swift lisait les arguments ; ici, une liste de lecture qui pointe vers une adresse
    // écoutée : rien ne doit s'y connecter, ni à la lecture des balises ni au décodage du son.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let d = tmp();
    let playlist = format!("#EXTM3U\n#EXT-X-TARGETDURATION:1\n#EXTINF:1,\nhttp://127.0.0.1:{port}/a.ts\n#EXT-X-ENDLIST\n");
    let path = write(d.path(), "piege.mkv", playlist.as_bytes());
    let _ = read_with(&path, &listening(120));
    let _ = crate::media::sound(&path, 0, 1);
    assert!(listener.accept().is_err(), "un outil s'est connecté au réseau");
}
