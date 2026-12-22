//! Ce que les fils partagent.
use crate::presence::Presence;
use crate::protocol::{Documents, Phase, RootReport, Status};
use fouine_core::{AgentStatus, Store};
use fouine_names::Names;
use std::collections::{BTreeSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};
use std::time::{Duration, Instant};

/// Bilans gardés : assez pour qu'un client qui lit un état sur dix y trouve sa passe.
const REPORTS: usize = 8;

/// Une passe demandée.
#[derive(Debug, Clone, Default)]
pub(crate) struct Job {
    pub number: u64,
    /// Vide : toutes les racines.
    pub roots: Vec<i64>,
    pub crawl: bool,
    pub extract: bool,
    pub only: Option<i64>,
    /// Ce seul dossier de la racine à reparcourir : un fichier vient d'y être enregistré.
    pub below: Option<PathBuf>,
    /// Ce que les tranches précédentes ont fait.
    pub documents: Documents,
    pub crawled: Vec<RootReport>,
}

/// Ce qui attend d'être fait.
#[derive(Default)]
pub(crate) struct Todo {
    pub jobs: VecDeque<Job>,
    /// Racines où quelque chose a bougé.
    pub moved: BTreeSet<i64>,
    /// Dossiers où un fichier seul vient d'être enregistré, avec leur racine : ils passent devant
    /// tout, même le repos, car ils ne coûtent presque rien.
    pub quick: VecDeque<(i64, PathBuf)>,
    /// Entrées apparues, pour l'index des noms.
    pub paths: BTreeSet<PathBuf>,
    /// Reparcourir la machine.
    pub walk: bool,
    /// La surveillance est en place : un parcours peut commencer.
    pub watching: bool,
    pub reload: bool,
}

pub(crate) struct Daemon {
    pub store: Arc<Store>,
    pub program: PathBuf,
    pub presence: Presence,
    todo: Mutex<Todo>,
    woken: Condvar,
    status: Mutex<(u64, Status)>,
    changed: Condvar,
    names: RwLock<Option<Names>>,
    last_pass: AtomicU64,
    quit: AtomicBool,
    /// La passe en cours doit finir : on a demandé l'arrêt.
    cancel: AtomicBool,
    /// Des écritures attendent que la passe s'écarte.
    waiting: AtomicUsize,
    /// Tenu pendant une passe.
    busy: Mutex<()>,
    /// L'état n'a pas pu s'écrire en base, et on l'a dit.
    unpublished: AtomicBool,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> { m.lock().unwrap_or_else(PoisonError::into_inner) }

impl Daemon {
    pub fn new(store: Arc<Store>, program: PathBuf, presence: Presence) -> Self {
        let status = Status { version: env!("CARGO_PKG_VERSION").into(), pid: std::process::id(), database: store.path().into(), ..Default::default() };
        Self { store, program, presence, todo: Mutex::default(), woken: Condvar::new(), status: Mutex::new((0, status)), changed: Condvar::new(),
               names: RwLock::default(), last_pass: AtomicU64::new(0), quit: AtomicBool::new(false), cancel: AtomicBool::new(false),
               waiting: AtomicUsize::new(0), busy: Mutex::default(), unpublished: AtomicBool::new(false) }
    }

    pub fn quit(&self) {
        self.quit.store(true, Ordering::Relaxed);
        self.wake(|_| {});
        self.update(|s| s.phase = Phase::Stopped);
    }
    pub fn is_quitting(&self) -> bool { self.quit.load(Ordering::Relaxed) }

    /// La passe en cours doit-elle s'interrompre ?
    pub fn must_stop(&self) -> bool { self.is_quitting() || self.is_cancelled() || self.waiting.load(Ordering::Relaxed) > 0 }
    pub fn is_cancelled(&self) -> bool { self.cancel.load(Ordering::Relaxed) }

    /// Lire ce qui attend sans attendre que l'ordinateur soit libre. Le lot en cours s'arrête à la page
    /// près et ses conditions se décident de nouveau.
    pub fn read_now(&self, now: bool) {
        self.update(|s| s.reading_now = now);
        self.wake(|t| t.reload = true);
    }
    pub fn reads_now(&self) -> bool { lock(&self.status).1.reading_now }

    // Le travail.

    pub fn todo(&self) -> MutexGuard<'_, Todo> { lock(&self.todo) }
    pub fn has_work(&self) -> bool {
        let t = self.todo();
        self.is_quitting() || t.reload || !t.jobs.is_empty() || !t.moved.is_empty() || !t.quick.is_empty()
    }
    /// Change ce qui est à faire et réveille les fils.
    pub fn wake<T>(&self, change: impl FnOnce(&mut Todo) -> T) -> T {
        let out = change(&mut self.todo());
        self.woken.notify_all();
        out
    }
    /// Dort tant que `ready` est faux, `limit` au plus. Rend la main dès que le démon s'arrête.
    pub fn sleep(&self, limit: Duration, ready: impl Fn(&Todo) -> bool) {
        let end = Instant::now() + limit;
        let mut todo = self.todo();
        while !self.is_quitting() && !ready(&todo) {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() { return }
            todo = self.woken.wait_timeout(todo, left).unwrap_or_else(PoisonError::into_inner).0;
        }
    }

    /// Met une passe en file et rend son numéro. Une demande identique qui attend déjà sert aussi.
    pub fn ask(&self, mut job: Job) -> u64 {
        job.roots.sort_unstable();
        let number = self.wake(|t| {
            let same = |j: &&Job| (&j.roots, j.crawl, j.extract, j.only) == (&job.roots, job.crawl, job.extract, job.only) && j.documents == Documents::default();
            if let Some(j) = t.jobs.iter().find(same) { return j.number }
            job.number = self.last_pass.fetch_add(1, Ordering::Relaxed) + 1;
            t.walk |= job.roots.is_empty() && job.only.is_none() && job.crawl;
            t.jobs.push_back(job.clone());
            job.number
        });
        self.publish_queue();
        number
    }
    pub fn publish_queue(&self) {
        let queued: Vec<u64> = self.todo().jobs.iter().map(|j| j.number).filter(|n| *n > 0).collect();
        self.update(|s| s.queued = queued);
    }

    /// Arrête la passe et vide la file. Chaque passe abandonnée a quand même son bilan.
    pub fn stop(&self) {
        let dropped: Vec<Job> = self.wake(|t| { t.moved.clear(); t.quick.clear(); t.jobs.drain(..).collect() });
        // Une passe en cours verra l'arrêt ; sans elle, il ne doit pas tuer la suivante.
        if let Err(std::sync::TryLockError::WouldBlock) = self.busy.try_lock() { self.cancel.store(true, Ordering::Relaxed); }
        // « Arrêter » vaut aussi pour les scans qu'on avait demandés : sinon le lot suivant repartirait.
        // Un lot qui se prépare ne tient pas encore la machine : c'est par là qu'il l'apprend.
        self.read_now(false);
        for j in dropped { self.report(crate::protocol::Report { pass: j.number, stopped: true, documents: j.documents, roots: j.crawled, ..Default::default() }); }
        self.publish_queue();
    }

    /// Fait `f` pendant qu'aucune passe ne tourne ; celle en cours s'écarte et reprendra.
    pub fn between_passes<T>(&self, f: impl FnOnce() -> T) -> T {
        self.waiting.fetch_add(1, Ordering::Relaxed);
        let free = lock(&self.busy);
        self.waiting.fetch_sub(1, Ordering::Relaxed);
        let out = f();
        drop(free);
        out
    }
    pub fn begin(&self) -> MutexGuard<'_, ()> {
        let busy = lock(&self.busy);
        self.cancel.store(false, Ordering::Relaxed);
        busy
    }

    // Ce qu'on en dit.

    /// L'état en base, pour l'application et `fouine status`. Un refus ne coûte que la barre de
    /// progression : il se dit une fois, et le travail continue.
    pub fn publish(&self, s: &AgentStatus) {
        match self.store.write_agent_status(s) {
            Ok(()) => self.unpublished.store(false, Ordering::Relaxed),
            Err(e) => if !self.unpublished.swap(true, Ordering::Relaxed) {
                crate::journal::warn(&format!("agent state not published (agent_status): {e} — the work goes on, only the app's progress bar is blind"));
            },
        }
    }

    pub fn status(&self) -> Status { lock(&self.status).1.clone() }
    pub fn update(&self, change: impl FnOnce(&mut Status)) {
        let mut s = lock(&self.status);
        let before = s.1.clone();
        change(&mut s.1);
        if s.1 != before { s.0 += 1; self.changed.notify_all(); }
    }
    pub fn report(&self, mut r: crate::protocol::Report) {
        r.finished_at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        self.update(|s| {
            if s.reports.len() == REPORTS { s.reports.remove(0); }
            s.reports.push(r);
        });
    }
    /// L'état, s'il a changé depuis `seen` avant `limit`.
    pub fn next_status(&self, seen: u64, limit: Duration) -> Option<(u64, Status)> {
        let guard = lock(&self.status);
        let (s, _) = self.changed.wait_timeout_while(guard, limit, |s| s.0 == seen && !self.is_quitting()).unwrap_or_else(PoisonError::into_inner);
        (s.0 != seen).then(|| s.clone())
    }

    // Les noms.

    pub fn names(&self) -> RwLockReadGuard<'_, Option<Names>> { self.names.read().unwrap_or_else(PoisonError::into_inner) }
    pub fn names_mut(&self) -> RwLockWriteGuard<'_, Option<Names>> { self.names.write().unwrap_or_else(PoisonError::into_inner) }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use fouine_core::AgentPhase;

    pub(crate) fn daemon(dir: &tempfile::TempDir) -> Daemon {
        let store = Arc::new(Store::open(&dir.path().join("base.db")).unwrap());
        Daemon::new(store, PathBuf::from("/nulle/part"), Presence::start())
    }

    /// « Arrêter » pendant qu'un lot de scans se prépare, avant qu'il ne tienne la machine : il doit le voir
    /// en partant, et ses conditions se décider de nouveau.
    #[test]
    fn arreter_atteint_un_lot_qui_se_prepare() {
        let dir = tempfile::tempdir().unwrap();
        let d = daemon(&dir);
        d.read_now(true);
        d.wake(|t| t.reload = false);
        d.stop();
        let _lot = d.begin();
        assert!(!d.reads_now() && (d.must_stop() || d.has_work()));
    }
    /// Un état qui ne s'écrit plus ne coûte que la barre de progression : rien ne s'arrête, et
    /// l'échec ne se dit qu'une fois, jusqu'au retour.
    #[test]
    fn un_etat_qui_ne_s_ecrit_pas_ne_coute_que_la_barre() {
        let dir = tempfile::tempdir().unwrap();
        let d = daemon(&dir);
        let db = rusqlite::Connection::open(d.store.path()).unwrap();
        let table: String = db.query_row("SELECT name FROM sqlite_master WHERE name LIKE 'agent%' AND type = 'table'", [], |r| r.get(0)).unwrap();
        db.execute_batch(&format!("ALTER TABLE {table} RENAME TO cachee")).unwrap();
        d.publish(&AgentStatus::new(AgentPhase::Idle, ""));
        assert!(d.unpublished.load(Ordering::Relaxed));
        d.publish(&AgentStatus::new(AgentPhase::Idle, ""));
        db.execute_batch(&format!("ALTER TABLE cachee RENAME TO {table}")).unwrap();
        d.publish(&AgentStatus::new(AgentPhase::Idle, "queue-drained"));
        assert!(!d.unpublished.load(Ordering::Relaxed));
        assert_eq!(d.store.agent_status().unwrap().unwrap().detail, "queue-drained");
    }

}
