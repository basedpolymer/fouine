//! `OpenDiagnosisTests.swift` : ce que dit une ouverture en lecture qui échoue.
//!
//! Écart voulu (docs/rust.md) : le `.db` recopié seul, après un point de reprise, se lit sans
//! rien créer à côté, là où GRDB refusait ; la phrase « made without its -wal and -shm » reste
//! pour le cas où SQLite refuse vraiment. L'essai le prouve, et que la copie se lit.
use super::*;

fn failure(path: &std::path::Path) -> Option<String> {
    match Store::open_read_only(path) {
        Ok(_) => None,
        Err(FouineError::Database(m)) => Some(m),
        Err(e) => panic!("attendu Database, reçu {e:?}"),
    }
}

#[test]
fn a_folder_is_not_an_index() {
    let dir = tempfile::tempdir().unwrap();
    let message = failure(dir.path()).unwrap();
    assert!(message.contains("is a folder, not a Fouine index"), "{message}");
    assert!(!message.contains("maintain"), "{message}");
}

#[test]
fn a_plain_copy_of_the_database_reads() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source.db");
    let store = Store::open(&source).unwrap();
    store.write_agent_status(&AgentStatus::new(AgentPhase::Idle, "")).unwrap();
    store.maintain(MaintainOptions::default(), |_| {}).unwrap();
    drop(store);
    let copy = dir.path().join("copie.db");
    std::fs::copy(&source, &copy).unwrap();
    assert!(!dir.path().join("copie.db-wal").exists());
    assert_eq!(failure(&copy), None);
    let reader = Store::open_read_only(&copy).unwrap();
    assert_eq!(reader.agent_status().unwrap().map(|a| a.phase), Some(AgentPhase::Idle));
    let companions = || ["-wal", "-shm"].map(|s| dir.path().join(format!("copie.db{s}")).exists());
    assert_eq!(companions(), [false, false], "décision 5 : rien n'est créé à côté de la copie");
    // Un programme écrit puis ferme entre deux lectures : son journal est fondu dans le fichier,
    // et le lecteur relit le fichier.
    Store::open(&copy).unwrap().write_agent_status(&AgentStatus::new(AgentPhase::Ocr, "")).unwrap();
    assert_eq!(companions(), [false, false]);
    assert_eq!(reader.agent_status().unwrap().map(|a| a.phase), Some(AgentPhase::Ocr));
    // Un programme qui écrit en ce moment : le lecteur suit son journal.
    let writer = Store::open(&copy).unwrap();
    writer.write_agent_status(&AgentStatus::new(AgentPhase::Idle, "")).unwrap();
    assert_eq!(reader.agent_status().unwrap().map(|a| a.phase), Some(AgentPhase::Idle));
    drop((writer, reader));
    assert_eq!(failure(&copy), None, "après une ouverture en écriture, la copie se lit");
}

#[test]
fn a_missing_index_keeps_its_own_message() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("nulle-part.db");
    assert_eq!(failure(&missing).unwrap(), format!(
        "no Fouine index at {} — index some folders first (`fouine root add <folder>` then `fouine index`)", missing.display()));
}
