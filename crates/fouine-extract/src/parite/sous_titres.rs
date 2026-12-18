//! `SubtitleAndNotebookTests.swift` : srt, vtt, ipynb.
use super::*;
use fouine_core::FouineError;

fn lines(text: &str) -> Vec<&str> { text.lines().filter(|l| !l.is_empty()).collect() }

#[test]
fn un_srt() {
    let d = tmp();
    let srt = "1\n00:01:02,345 --> 00:01:05,678\n<i>Première</i> réplique &amp; sous-titre\n\n2\n00:01:06,000 --> 00:01:08,500\nDeuxième réplique\nsur deux lignes\n\n3\n00:01:09,000 --> 00:01:10,000\n{\\an8}Troisième réplique";
    let r = read(&write(d.path(), "film.srt", srt.as_bytes())).unwrap();
    assert_eq!(r.pages.len(), 1);
    let text = &r.pages[0].text;
    for absent in ["00:01:02", "345", "00:01:05", "678", "-->", "<i>", "</i>", "{\\an8}"] { assert!(!text.contains(absent), "{absent} : {text}"); }
    assert_eq!(lines(text), ["Première réplique & sous-titre", "Deuxième réplique sur deux lignes", "Troisième réplique"]);
}

#[test]
fn un_vtt_avec_en_tete_notes_position_et_doublons() {
    let d = tmp();
    let vtt = "WEBVTT - Transcription de cours\n\nNOTE\nCommentaire technique\nsur plusieurs lignes à ignorer\n\ncue-intro\n\
               00:00:01.000 --> 00:00:03.000 align:start line:0%\n<c.yellow>Introduction au cours</c>\n\n\
               00:00:03.000 --> 00:00:05.000\nIntroduction au cours\n\n00:00:05.000 --> 00:00:08.000\nPartie suivante &lt;suite&gt;";
    let r = read(&write(d.path(), "cours.vtt", vtt.as_bytes())).unwrap();
    assert_eq!(r.pages.len(), 1);
    let text = &r.pages[0].text;
    for absent in ["WEBVTT", "Commentaire technique", "00:00:01", "-->", "align:start", "line:0%", "cue-intro", "<c.yellow>"] {
        assert!(!text.contains(absent), "{absent} : {text}");
    }
    assert_eq!(lines(text), ["Introduction au cours", "Partie suivante <suite>"]);
}

#[test]
fn un_fichier_de_sous_titres_vide_est_nomme() {
    let d = tmp();
    for (name, data) in [("empty.srt", &b""[..]), ("empty.vtt", b"WEBVTT\n\nNOTE commentaire seulement\n")] {
        assert!(matches!(read(&write(d.path(), name, data)), Err(FouineError::Skipped(m)) if m.contains("empty subtitle file")), "{name}");
    }
}

#[test]
fn un_carnet_de_trois_cellules_sans_ses_sorties() {
    let d = tmp();
    let notebook = serde_json::json!({ "nbformat": 4, "nbformat_minor": 2, "metadata": { "language": "python" }, "cells": [
        { "cell_type": "markdown", "source": "# Analyse de Fourier\nIntroduction aux séries de Fourier." },
        { "cell_type": "code", "execution_count": 1, "source": ["import numpy as np\n", "x = np.linspace(0, 1, 100)\n", "print(x.shape)"],
          "outputs": [{ "output_type": "stream", "name": "stdout", "text": ["(100,)\nSortie volumineuse rejetee"] }] },
        { "cell_type": "raw", "source": ["Donnees brutes experimentales", "Deuxieme ligne brute"] } ] });
    let r = read(&write(d.path(), "analyse.ipynb", notebook.to_string().as_bytes())).unwrap();
    assert_eq!(r.pages.len(), 1);
    let text = &r.pages[0].text;
    for kept in ["Analyse de Fourier", "import numpy as np", "print(x.shape)", "Donnees brutes experimentales"] { assert!(text.contains(kept), "{kept} : {text}"); }
    assert!(!text.contains("Sortie volumineuse rejetee") && !text.contains("(100,)"), "{text}");
    // Le titre Markdown devient un chapitre.
    assert_eq!(r.meta.chapters.iter().map(|c| c.title.as_str()).collect::<Vec<_>>(), ["Analyse de Fourier"]);
}

#[test]
fn un_carnet_sans_cellules_ou_qui_n_est_pas_du_json() {
    let d = tmp();
    let not_one = Err(FouineError::Extraction("not a Jupyter notebook".into()));
    assert_eq!(read(&write(d.path(), "no_cells.ipynb", br#"{"metadata":{"kernelspec":{"name":"python3"}}}"#)), not_one);
    assert_eq!(read(&write(d.path(), "invalide.ipynb", "ceci n'est pas du json".as_bytes())), not_one);
}
