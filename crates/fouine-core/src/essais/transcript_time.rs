//! `TranscriptTimeTests.swift` : le moment d'un passage d'enregistrement, lu dans l'extrait.
use crate::query::place::{first_time, time_in_snippet};

#[test]
fn le_marqueur_retenu_est_le_dernier_avant_le_mot_trouve() {
    assert_eq!(time_in_snippet("[00:10] du solveur [12:40] charger la «commande» soldeur", "«"), Some(12 * 60 + 40));
}

#[test]
fn un_marqueur_apres_le_mot_ne_compte_jamais() {
    assert_eq!(time_in_snippet("[00:10] la «commande» [12:40] plus tard", "«"), Some(10));
}

#[test]
fn sans_marqueur_de_surlignage_on_lit_le_dernier_de_l_extrait() {
    assert_eq!(time_in_snippet("[00:10] un [01:00] deux", ""), Some(60));
}

#[test]
fn un_extrait_sans_horodatage_ne_rend_rien() { assert_eq!(time_in_snippet("la «commande» soldeur", "«"), None); }

#[test]
fn le_debut_de_la_page_prend_le_relais() {
    assert_eq!(first_time("[00:01] Dans cette video je vais"), Some(1));
    assert_eq!(first_time("une page sans horodatage"), None);
}

#[test]
fn les_deux_formes_de_l_horodatage() {
    for (token, seconds) in [("00:00", 0), ("09:05", 545), ("1:02:03", 3_723), ("10:59:59", 39_599)] {
        assert_eq!(first_time(&format!("[{token}]")), Some(seconds), "{token}");
    }
}

#[test]
fn ce_qui_n_est_pas_un_horodatage_n_en_devient_pas_un() {
    for token in ["voir p. 12", "1", "99:99", "1:2:3", "12:345", "ab:cd", ""] {
        assert_eq!(first_time(&format!("[{token}]")), None, "{token}");
    }
    assert_eq!(time_in_snippet("[voir p. 12] la «loi»", "«"), None);
}
