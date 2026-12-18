//! `DeadlineTests.swift` : la garde de temps. Le Swift l'appliquait dans le processus, autour d'un
//! appel ; ici c'est le processus lecteur entier qui est tué à l'échéance, avec ses outils.
use fouine_core::FouineError;
use fouine_extract::{ExtractOptions, WorkerPool};
use std::{path::Path, sync::Mutex, time::{Duration, Instant}};

mod aide;
use aide::{pdf::{filler, pdf}, reader, script};

/// Les essais qui posent une variable d'environnement passent un par un.
static ENV: Mutex<()> = Mutex::new(());

fn pool(program: &Path, limit: Option<u64>) -> WorkerPool {
    let p = WorkerPool::new(program, 1, ExtractOptions::default()).unwrap();
    match limit { Some(ms) => p.with_timeout(Duration::from_millis(ms)), None => p }
}

fn alive(pid: i32) -> bool { Path::new(&format!("/proc/{pid}")).exists() && !std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default().contains(") Z ") }

#[test]
fn un_corps_rapide_rend_sa_valeur_et_ses_erreurs() {
    let d = tempfile::tempdir().unwrap();
    let doc = d.path().join("a.txt");
    std::fs::write(&doc, "bonjour").unwrap();
    let readers = pool(&reader(), Some(10_000));
    assert_eq!(readers.extract(&doc, "txt", &|| false).unwrap().pages[0].text, "bonjour");
    // L'erreur du lecteur passe telle quelle, sans être prise pour une échéance.
    let broken = d.path().join("a.docx");
    std::fs::write(&broken, "pas un zip").unwrap();
    let here = fouine_extract::extract(&broken, "docx", &ExtractOptions::default());
    assert!(here.is_err());
    assert_eq!(readers.extract(&broken, "docx", &|| false), here);
}

#[test]
fn l_echeance_tombe_et_tue_le_lecteur_avec_ses_outils() {
    let d = tempfile::tempdir().unwrap();
    let doc = d.path().join("a.txt");
    std::fs::write(&doc, "bonjour").unwrap();
    // Le lecteur lance un outil qui ne revient pas (`BoundedTool` du Swift) et attend.
    let pids = d.path().join("pids");
    let slow = script(d.path(), "lent", &format!("echo $$ > {0}; sleep 100 & echo $! >> {0}; wait", pids.display()));
    let started = Instant::now();
    let got = pool(&slow, Some(300)).extract(&doc, "txt", &|| false);
    // La limite posée, pas le temps écoulé : la charge de la machine n'y change rien.
    assert_eq!(got, Err(FouineError::Extraction("deadline exceeded (0.3 s): reading a.txt".into())));
    assert!(started.elapsed() < Duration::from_secs(30));
    let pids: Vec<i32> = std::fs::read_to_string(&pids).unwrap().lines().map(|l| l.parse().unwrap()).collect();
    assert_eq!(pids.len(), 2);
    let gone = Instant::now() + Duration::from_secs(10);
    while pids.iter().any(|p| alive(*p)) && Instant::now() < gone { std::thread::sleep(Duration::from_millis(20)) }
    assert!(!pids.iter().any(|p| alive(*p)), "le lecteur ou son outil a survécu à l'échéance");
}

#[test]
fn l_image_d_une_page_en_retard_est_une_faute_de_reconnaissance() {
    let d = tempfile::tempdir().unwrap();
    let doc = d.path().join("a.pdf");
    std::fs::write(&doc, "%PDF").unwrap();
    let slow = script(d.path(), "lent", "sleep 60");
    assert_eq!(pool(&slow, Some(200)).render(&doc, "pdf", 1, &|| false), Err(FouineError::Ocr("deadline exceeded (0.2 s): rendering a.pdf".into())));
}

#[test]
fn un_pdf_qui_deborde_son_budget_echoue() {
    let _one = ENV.lock().unwrap_or_else(|e| e.into_inner());
    let d = tempfile::tempdir().unwrap();
    let doc = d.path().join("lent.pdf");
    std::fs::write(&doc, pdf(&(0..40).map(|i| filler(&format!("P{i}"), 8)).collect::<Vec<_>>())).unwrap();
    // SAFETY : les seuls essais de ce fichier qui lisent l'environnement prennent le même verrou.
    unsafe { std::env::set_var("FOUINE_PDF_TIMEOUT", "0.001") };
    let got = pool(&reader(), None).extract(&doc, "pdf", &|| false);
    unsafe { std::env::remove_var("FOUINE_PDF_TIMEOUT") };
    assert!(matches!(&got, Err(FouineError::Extraction(m)) if m.contains("deadline exceeded")), "{got:?}");
    // Le même PDF, avec le budget ordinaire.
    let fine = pool(&reader(), None).extract(&doc, "pdf", &|| false).unwrap();
    assert_eq!((fine.page_count, fine.pages.len()), (40, 40));
}
