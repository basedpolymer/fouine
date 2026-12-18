//! `DeadlineTests.swift`, ce qui se vérifie sans processus lecteur : budgets et outils.
use super::*;
use crate::worker::{deadline, seconds_from};
use fouine_core::FouineError;
use std::time::Duration;

#[test]
fn les_budgets_lus_dans_l_environnement_ignorent_le_n_importe_quoi() {
    assert_eq!(seconds_from(Some("12.5")), Some(12.5));
    for bad in ["", "beaucoup", "0", "-3"] { assert_eq!(seconds_from(Some(bad)), None, "« {bad} »"); }
    assert_eq!(seconds_from(None), None);
}

#[test]
fn le_budget_grandit_avec_le_document_et_reste_borne() {
    // Le Swift comptait les pages ; ici la taille, que le parent connaît avant la lecture.
    let d = tmp();
    let (short, long, huge) = (d.path().join("a.pdf"), d.path().join("b.pdf"), d.path().join("c.pdf"));
    std::fs::write(&short, b"%PDF").unwrap();
    for (path, size) in [(&long, 600u64 << 20), (&huge, 100_000 << 20)] { std::fs::File::create(path).unwrap().set_len(size).unwrap(); }
    if std::env::var_os("FOUINE_PDF_TIMEOUT").is_some() || std::env::var_os("FOUINE_READ_TIMEOUT").is_some() { return }
    assert!(deadline(&long, "pdf", false) > deadline(&short, "pdf", false));
    assert!(deadline(&huge, "pdf", false) <= Duration::from_secs(1_800));
}

#[test]
fn un_outil_rend_sa_sortie_ou_dit_qu_il_manque() {
    assert_eq!(crate::tool::run("echo", "écho", ["fouine"], 1 << 10).unwrap(), b"fouine\n");
    assert_eq!(crate::tool::run("outil-qui-nexiste-pas", "outil absent", [""; 0], 1 << 10),
               Err(FouineError::Skipped("outil-qui-nexiste-pas is missing (missing-tool:outil-qui-nexiste-pas)".into())));
}
