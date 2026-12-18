//! Le journal de `fouined` : `$XDG_STATE_HOME/fouine/fouine.log` (ou `FOUINE_AGENT_LOG`), en 0600,
//! remplacé à 10 Mio par un `.1`. Chaque ligne passe aussi sur la sortie d'erreur, que systemd garde.
//! Ni chemin ni nom de document : une ligne se colle dans un rapport de bogue.
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, PoisonError};

/// Un seul fichier de secours.
pub(crate) const MAX_BYTES: u64 = 10 << 20;

pub(crate) struct Journal { path: PathBuf, file: Mutex<Option<File>>, echo: bool, complained: Mutex<bool> }

static JOURNAL: OnceLock<Journal> = OnceLock::new();

/// Le journal du démon. Sans [`open`], la sortie d'erreur seule.
pub(crate) fn open(path: &Path) { let _ = JOURNAL.set(Journal::new(path, true)); }

pub(crate) fn info(message: &str) { write("info ", message) }
pub(crate) fn warn(message: &str) { write("warn ", message) }
pub(crate) fn error(message: &str) { write("error", message) }

fn write(level: &str, message: &str) {
    match JOURNAL.get() { Some(j) => j.emit(level, message), None => eprintln!("fouined: {message}") }
}

/// La taille se vérifie aussi au tour : rien d'autre n'écrit dans ce fichier, mais un journal
/// grossi par une version d'avant ne doit pas attendre la prochaine ligne.
pub(crate) fn enforce_rotation() { if let Some(j) = JOURNAL.get() { j.enforce_rotation(); } }

impl Journal {
    pub(crate) fn new(path: &Path, echo: bool) -> Self {
        Self { path: path.into(), file: Mutex::new(None), echo, complained: Mutex::new(false) }
    }

    pub(crate) fn emit(&self, level: &str, message: &str) {
        let stamp = jiff::Zoned::now().strftime("%Y-%m-%d %H:%M:%S%.3f");
        let line = format!("{stamp} fouined[{}] {level} {message}\n", std::process::id());
        if self.echo { eprintln!("fouined: {message}"); }
        let mut file = self.file.lock().unwrap_or_else(PoisonError::into_inner);
        self.rotate_if_needed(&mut file);
        match file.as_mut() {
            Some(f) => { let _ = f.write_all(line.as_bytes()); }
            None if !self.echo => eprint!("{line}"),
            None => {}
        }
    }

    pub(crate) fn enforce_rotation(&self) { self.rotate_if_needed(&mut self.file.lock().unwrap_or_else(PoisonError::into_inner)); }

    fn rotate_if_needed(&self, file: &mut Option<File>) {
        if file.is_none() { *file = self.reopen(); }
        if file.as_ref().and_then(|f| f.metadata().ok()).is_some_and(|m| m.len() >= MAX_BYTES) {
            *file = None;
            let mut old = self.path.clone().into_os_string();
            old.push(".1");
            let _ = std::fs::rename(&self.path, old);
            *file = self.reopen();
        }
    }

    fn reopen(&self) -> Option<File> {
        let made = self.path.parent().map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| OpenOptions::new().create(true).append(true).mode(0o600).open(&self.path));
        match made {
            // Le mode ne vaut qu'à la création : un journal d'avant, lisible par tous, se referme ici.
            Ok(f) => { let _ = f.set_permissions(std::fs::Permissions::from_mode(0o600)); Some(f) }
            Err(e) => {
                let mut told = self.complained.lock().unwrap_or_else(PoisonError::into_inner);
                if !std::mem::replace(&mut *told, true) { eprintln!("fouined: cannot open the log {}: {e}", self.path.display()); }
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn mode(p: &Path) -> u32 { fs::metadata(p).unwrap().permissions().mode() & 0o777 }

    #[test]
    fn prive_date_et_signe() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("a/b/fouine.log");
        let j = Journal::new(&path, false);
        j.emit("info ", "un");
        j.emit("warn ", "deux");
        j.emit("error", "trois");
        assert_eq!(mode(&path), 0o600);
        let text = fs::read_to_string(&path).unwrap();
        let lines: Vec<_> = text.lines().collect();
        assert_eq!(lines.len(), 3);
        for (l, level) in lines.iter().zip(["info  un", "warn  deux", "error trois"]) {
            assert!(l.starts_with("20") && l.contains(&format!("fouined[{}] {level}", std::process::id())), "{l}");
        }
    }

    #[test]
    fn un_journal_lisible_par_tous_se_referme() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("fouine.log");
        fs::write(&path, "ancien journal\n").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        Journal::new(&path, false).emit("info ", "après");
        assert_eq!(mode(&path), 0o600);
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.starts_with("ancien journal\n") && text.contains("après"));
    }

    #[test]
    fn dix_megaoctets_et_un_seul_secours() {
        assert_eq!(MAX_BYTES, 10 << 20);
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("fouine.log");
        let j = Journal::new(&path, false);
        for round in 0..2 {
            fs::write(&path, vec![b'x'; MAX_BYTES as usize]).unwrap();
            *j.file.lock().unwrap() = None;
            j.emit("info ", &format!("tour {round}"));
        }
        let mut names: Vec<_> = fs::read_dir(d.path()).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        names.sort();
        assert_eq!(names, ["fouine.log", "fouine.log.1"]);
        assert!(fs::metadata(&path).unwrap().len() < 1024 && fs::read_to_string(&path).unwrap().contains("tour 1"));
        assert_eq!(mode(&path), 0o600);
    }

    /// Des octets écrits par un autre descripteur font tourner le journal au tour suivant, sans
    /// attendre une ligne ; le fichier rouvert reste privé et s'écrit.
    #[test]
    fn la_rotation_voit_les_octets_venus_d_ailleurs() {
        let d = tempfile::tempdir().unwrap();
        let (path, old) = (d.path().join("fouine.log"), d.path().join("fouine.log.1"));
        let j = Journal::new(&path, false);
        j.emit("info ", "amorce");
        let grow = || {
            let mut f = OpenOptions::new().append(true).open(&path).unwrap();
            f.write_all(&vec![b'a'; MAX_BYTES as usize]).unwrap();
        };
        grow();
        assert!(!old.exists(), "rien ne tourne tant que personne ne regarde");
        j.enforce_rotation();
        assert!(fs::metadata(&old).unwrap().len() >= MAX_BYTES && fs::metadata(&path).unwrap().len() < 1024);
        assert_eq!(mode(&path), 0o600);
        j.emit("info ", "après rotation");
        assert!(fs::read_to_string(&path).unwrap().contains("après rotation"));
        // Un seul secours, remplacé : jamais plus de deux fois la borne.
        grow();
        j.enforce_rotation();
        j.emit("info ", "tour 2");
        let mut names: Vec<_> = fs::read_dir(d.path()).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        names.sort();
        assert_eq!(names, ["fouine.log", "fouine.log.1"]);
        assert!(fs::metadata(&path).unwrap().len() + fs::metadata(&old).unwrap().len() < 3 * MAX_BYTES);
    }

    #[test]
    fn un_dossier_impossible_n_arrete_rien() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("fichier"), "").unwrap();
        let j = Journal::new(&d.path().join("fichier/fouine.log"), false);
        j.emit("info ", "perdu");
        j.emit("info ", "perdu aussi");
        assert!(!d.path().join("fichier/fouine.log").exists());
    }
}
