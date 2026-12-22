//! L'index SQLite : une connexion d'écriture sous verrou, des connexions de lecture réutilisées.
mod agent;
pub(crate) mod bm25;
mod docs;
mod extras;
mod language;
mod listing;
mod lock;
mod maintenance;
mod ocr;
mod passages;
mod roots;
mod settings;
#[cfg(test)]
pub(crate) mod testing;

pub use agent::{AgentPhase, AgentStatus};
pub use docs::Filing;
pub use extras::{DocInfo, Untitled, chapter_path};
pub use language::LanguageReport;
pub use listing::{DocumentChange, DocumentFilter, DocumentListing, DocumentOrder, Stats};
pub use lock::{LockHolder, LockRole, LockStatus, WriteGuard, busy, inspect as inspect_lock, is_busy};
pub(crate) use ocr::page_meta;
#[cfg(test)]
pub(crate) use {maintenance::verify_backup, ocr::page_meta_sql, roots::probe_root};
pub use roots::{PRIVACY_GUIDANCE, READ_DENIED, ROOT_MISSING, is_permission_denial};
pub use passages::Passage;
pub use maintenance::{BackupReport, DeepCheckReport, DocNameCheck, MaintainOptions, MaintainReport, Step, deep_check_seconds, megabytes};
pub use ocr::{OcrFilter, OcrPopulation, OcrRequeue, PageMeta, PendingOcr, decode_layout, encode_layout};

use crate::{FouineError, Result, paths, schema, text};
use lock::ExclusiveLock;
use rusqlite::functions::FunctionFlags;
use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use std::os::unix::ffi::OsStrExt;
use std::fs::{DirBuilder, OpenOptions, Permissions};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

/// Seuil « page douteuse » : sous 0,30 aucune ligne n'entre dans l'index, les pages
/// réellement douteuses vivent entre 0,30 et 0,60.
pub const DOUBTFUL_CONFIDENCE: f64 = 0.60;
/// Sous cette longueur, une page reconnue n'entre pas dans l'index.
pub const MIN_INDEXED_CHARS: usize = 20;
/// Lecteurs gardés ouverts (une recherche en tient jusqu'à cinq) ; au-delà, une connexion est
/// ouverte puis refermée.
const IDLE_READERS: usize = 6;

/// Partageable entre fils (`Arc<Store>`).
pub struct Store {
    path: PathBuf,
    immutable: bool,
    /// Le `-wal` d'un index ouvert sans ses journaux : tant qu'il n'existe pas, personne n'écrit,
    /// et l'index se lit immuable, sans rien créer à côté.
    copy_wal: Option<PathBuf>,
    writer: Option<Mutex<Connection>>,
    /// Chaque lecteur garde l'état du fichier vu à son ouverture immuable ; `None` : lecteur ordinaire.
    readers: Mutex<Vec<(Connection, Option<Stamp>)>>,
    lock: Arc<ExclusiveLock>,
    /// Les coupes du balayage parallèle de la recherche, et quand elles ont été faites.
    pub(crate) scan_cuts: Mutex<Option<(std::time::Instant, Vec<i64>)>>,
    reads: ReadInterrupt,
    /// La version du schéma que cette ouverture a trouvée et vidée, s'il y en avait une autre.
    rebuilt_from: Option<i64>,
    /// Les classements des dernières recherches, repris par leurs tranches suivantes.
    pub(crate) rankings: crate::query::search::Rankings,
    /// Une connexion gardée pour une seule question : quelqu'un a-t-il écrit depuis ? (`data_version`
    /// ne se compare que d'une lecture à l'autre de la même connexion.)
    watch: Mutex<Option<Connection>>,
    one_shot: std::sync::atomic::AtomicBool,
}

/// Interrompt, depuis un autre fil, les lectures en cours d'un `Store` (`sqlite3_interrupt`) : une
/// recherche que la frappe a dépassée rend la main tout de suite, en erreur. Une lecture qui commence
/// après n'est pas touchée.
#[derive(Clone, Default)]
pub struct ReadInterrupt(Arc<Mutex<Reading>>);

/// Les lectures en cours, chacune avec son numéro, et le dernier numéro donné.
#[derive(Default)]
struct Reading { last: u64, open: Vec<(u64, rusqlite::InterruptHandle)> }

impl ReadInterrupt {
    pub fn interrupt(&self) {
        for (_, h) in &self.0.lock().unwrap_or_else(PoisonError::into_inner).open { h.interrupt(); }
    }
    fn enter(&self, c: &Connection) -> u64 {
        let mut g = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        g.last += 1;
        let id = g.last;
        g.open.push((id, c.get_interrupt_handle()));
        id
    }
    fn leave(&self, id: u64) { self.0.lock().unwrap_or_else(PoisonError::into_inner).open.retain(|x| x.0 != id); }
}

impl Store {
    /// Ouvre en écriture, crée l'index s'il n'existe pas.
    pub fn open(path: &Path) -> Result<Self> { Self::open_with_timeout(path, Duration::from_secs(5)) }

    /// `lock_timeout` : combien de temps attendre le verrou d'écriture avant de renoncer.
    pub fn open_with_timeout(path: &Path, lock_timeout: Duration) -> Result<Self> {
        if path.is_dir() { return Err(not_an_index(path)) }
        let dir = path.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
        let ours = dir == paths::data_dir();
        let mut mk = DirBuilder::new();
        mk.recursive(true);
        if ours { mk.mode(0o700); }
        mk.create(dir).map_err(|e| FouineError::Database(format!("cannot create {}: {e}", dir.display())))?;
        if ours { restrict(dir, 0o700); }
        // Créé fermé : SQLite donne à -wal et -shm les droits de la base.
        OpenOptions::new().create(true).append(true).mode(0o600).open(path)
            .map_err(|e| FouineError::Database(format!("opening {}: {e}", path.display())))?;
        let c = connect(path, Access::Write)?;
        let lock = ExclusiveLock::new(paths::lock(path), lock_timeout);
        let mut rebuilt_from = None;
        if check_version(&c)? != Some(schema::VERSION) {
            let _guard = lock.acquire(None, None)?;
            // Un autre programme a pu créer ou refaire l'index pendant l'attente.
            match check_version(&c)? {
                None => create_schema(&c)?,
                Some(v) if v != schema::VERSION => { rebuild(&c)?; rebuilt_from = Some(v); }
                Some(_) => {}
            }
        }
        for suffix in ["", "-wal", "-shm"] { restrict(&with_suffix(path, suffix), 0o600); }
        Ok(Self { path: path.into(), immutable: false, copy_wal: None, writer: Some(Mutex::new(c)), readers: Mutex::default(), lock, reads: ReadInterrupt::default(), scan_cuts: Mutex::default(), rebuilt_from, rankings: Default::default(), watch: Mutex::default(), one_shot: Default::default() })
    }

    /// Ne crée JAMAIS rien : erreur si l'index n'existe pas. Une copie sans `-wal` ni `-shm` se lit
    /// immuable, sans en créer, jusqu'à ce qu'un programme y écrive.
    pub fn open_read_only(path: &Path) -> Result<Self> { Self::open_reader(path, false) }

    /// Pour une copie à laquelle personne n'écrit : ni `-wal` ni `-shm` ne sont lus ou créés.
    pub fn open_immutable(path: &Path) -> Result<Self> { Self::open_reader(path, true) }

    fn open_reader(path: &Path, immutable: bool) -> Result<Self> {
        if !path.exists() {
            return Err(FouineError::Database(format!(
                "no Fouine index at {} — index some folders first (`fouine root add <folder>` then `fouine index`)",
                path.display())));
        }
        if path.is_dir() { return Err(not_an_index(path)) }
        let (wal, shm) = (with_suffix(path, "-wal"), with_suffix(path, "-shm"));
        let copy_wal = (!immutable && !wal.exists() && !shm.exists()).then_some(wal);
        let frozen = immutable || copy_wal.is_some();
        let c = connect(path, if frozen { Access::Immutable } else { Access::Read })?;
        let stamp = if frozen { stamp(path, immutable) } else { None };
        let version = readable_version(&c, path).map_err(|e| {
            if !matches!(&e, FouineError::Database(m) if m.contains("unable to open")) { return e }
            let why = if with_suffix(path, "-wal").exists() {
                "the index has a write-ahead log that only a writer can recover (this happens after a crash, or \
                 when the .db was copied without its -wal). Run `fouine maintain` once, then try again.".to_owned()
            } else {
                format!("this copy of the index was made without its -wal and -shm companions — run `fouine maintain` \
                         once on it (FOUINE_DB={} fouine maintain), or make copies with `fouine backup`", path.display())
            };
            FouineError::Database(format!("cannot open {} read-only: {why}", path.display()))
        })?;
        if version.is_none() {
            return Err(FouineError::Database(format!(
                "{} is not a Fouine index (no schema_version in meta)", path.display())));
        }
        let lock = ExclusiveLock::new(paths::lock(path), Duration::from_secs(5));
        Ok(Self { path: path.into(), immutable, copy_wal, writer: None, readers: Mutex::new(vec![(c, stamp)]), lock, reads: ReadInterrupt::default(), scan_cuts: Mutex::default(), rebuilt_from: None, rankings: Default::default(), watch: Mutex::default(), one_shot: Default::default() })
    }

    pub fn path(&self) -> &Path { &self.path }

    /// `Some(v)` : l'index était d'un schéma plus ancien (`v`), cette ouverture l'a vidé en gardant
    /// dossiers, volumes et réglages ; la prochaine passe relit tout. À dire à l'utilisateur.
    pub fn rebuilt_from(&self) -> Option<i64> { self.rebuilt_from }

    /// Relue maintenant : un programme plus récent a pu migrer l'index sous un lecteur ouvert.
    /// Une autre version est refusée avec la même phrase qu'à l'ouverture.
    pub fn schema_version(&self) -> Result<Option<i64>> { self.read(|c| readable_version(c, &self.path)) }
    pub fn is_read_only(&self) -> bool { self.writer.is_none() }

    /// Prend le verrou d'écriture ; il est rendu quand la garde est lâchée.
    pub fn write_lock(&self, role: LockRole) -> Result<WriteGuard> { self.lock.acquire(Some(role), None) }
    pub fn write_lock_timeout(&self, role: LockRole, timeout: Duration) -> Result<WriteGuard> {
        self.lock.acquire(Some(role), Some(timeout))
    }
    /// Appelé une fois quand il faut attendre un autre détenteur.
    pub fn on_lock_wait(&self, f: impl Fn(&LockHolder, Duration) + Send + 'static) {
        self.lock.set_wait_handler(Box::new(f));
    }
    pub fn on_lock_log(&self, f: impl Fn(&str) + Send + 'static) { self.lock.set_log(Box::new(f)); }
    pub fn lock_status(&self) -> LockStatus { lock::inspect(self.lock.path()) }

    /// De quoi interrompre ses lectures en cours depuis un autre fil.
    pub fn read_interrupt(&self) -> ReadInterrupt { self.reads.clone() }

    /// Base, journal et mémoire partagée.
    pub fn database_bytes(&self) -> u64 {
        ["", "-wal", "-shm"].iter()
            .filter_map(|s| std::fs::metadata(with_suffix(&self.path, s)).ok()).map(|m| m.len()).sum()
    }

    /// Pendant une passe, l'écrivain garde plus de pages en mémoire (ses lots ne débordent plus dans
    /// le journal avant d'être validés), et FTS5 fusionne ses segments par seize au lieu de quatre :
    /// la fusion de fin de passe les réécrit de toute façon. Rejoué sur un dossier personnel, 63 %
    /// d'octets écrits en moins. `false` rend la mémoire, et des recherches aussi rapides qu'avant
    /// entre deux fusions. Le réglage de FTS5 est dans la base : une passe tuée le laisse, la
    /// suivante le remet.
    pub fn bulk_writes(&self, on: bool) -> Result<()> {
        self.with_writer(|c| Ok(c.pragma_update(None, "cache_size", if on { -BULK_CACHE_KIB } else { -DEFAULT_CACHE_KIB })?))?;
        self.write(|c| Ok(c.execute("INSERT INTO page_fts(page_fts, rank) VALUES ('automerge', ?)", [if on { 16 } else { 4 }]).map(|_| ())?))
    }

    /// Fin de passe : fusionne les segments FTS.
    pub fn optimize(&self) -> Result<()> {
        self.write(|c| Ok(c.execute_batch("INSERT INTO page_fts(page_fts) VALUES('optimize')")?))
    }

    /// Une lecture, sur un instantané cohérent. Un index ouvert sans journaux se relit dès que le
    /// fichier change (un programme y a écrit puis l'a fermé) et en lecteur ordinaire tant qu'un
    /// `-wal` dit qu'on y écrit ; une lecture pendant laquelle le fichier a changé est refaite.
    pub(crate) fn read<T>(&self, mut f: impl FnMut(&Connection) -> Result<T>) -> Result<T> {
        loop {
            let mode = self.mode();
            let pooled = {
                let mut idle = self.readers.lock().unwrap_or_else(PoisonError::into_inner);
                idle.retain(|r| r.1 == mode);
                idle.pop()
            };
            let mut c = match pooled {
                Some((c, _)) => c,
                None => connect(&self.path, if mode.is_some() { Access::Immutable } else { Access::Read })?,
            };
            let id = self.reads.enter(&c);
            let out = c.transaction().map_err(FouineError::from).and_then(|tx| f(&tx));
            self.reads.leave(id);
            if mode.is_some() && self.mode() != mode { continue }
            let mut idle = self.readers.lock().unwrap_or_else(PoisonError::into_inner);
            if idle.len() < IDLE_READERS { idle.push((c, mode)); }
            return out
        }
    }

    /// Pour un programme qui ne fait qu'une recherche puis s'en va : rien ne se garde d'une
    /// recherche à l'autre, et la connexion qui veille sur les écritures ne s'ouvre pas (0,6 ms).
    pub fn one_shot(&self) { self.one_shot.store(true, std::sync::atomic::Ordering::Relaxed); }

    /// L'état de l'index maintenant : deux époques égales, personne n'a écrit entre elles. `None` :
    /// on ne sait pas le dire, rien ne se garde d'une lecture à l'autre.
    pub(crate) fn epoch(&self) -> Option<crate::query::search::Epoch> {
        use crate::query::search::Epoch;
        if self.one_shot.load(std::sync::atomic::Ordering::Relaxed) { return None }
        if let Some(stamp) = self.mode() { return Some(Epoch(0, Some(stamp))) }
        let mut watch = self.watch.lock().unwrap_or_else(PoisonError::into_inner);
        if watch.is_none() { *watch = connect(&self.path, Access::Read).ok(); }
        let version = watch.as_ref()?.query_row("PRAGMA data_version", [], |r| r.get(0));
        if version.is_err() { *watch = None; }
        Some(Epoch(version.ok()?, None))
    }

    /// `Some` : lire immuable, sur le fichier tel qu'il est maintenant.
    fn mode(&self) -> Option<Stamp> {
        if self.immutable { return stamp(&self.path, true) }
        let wal = self.copy_wal.as_ref()?;
        if wal.exists() { None } else { stamp(&self.path, false) }
    }

    /// Une écriture d'indexation : verrou nommé, puis transaction.
    pub(crate) fn write<T>(&self, f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        if self.writer.is_none() { return Err(read_only()) }
        let _guard = self.lock.acquire(None, None)?;
        self.write_unnamed(f)
    }

    /// Réglages et état : une ligne, sans attendre la fin d'une passe qui tient le verrou.
    pub(crate) fn write_unnamed<T>(&self, f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        self.with_writer(|c| {
            let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let out = f(&tx)?;
            tx.commit()?;
            Ok(out)
        })
    }

    pub(crate) fn with_writer<T>(&self, f: impl FnOnce(&mut Connection) -> Result<T>) -> Result<T> {
        let w = self.writer.as_ref().ok_or_else(read_only)?;
        f(&mut w.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

const BULK_CACHE_KIB: i64 = 64 << 10;
const DEFAULT_CACHE_KIB: i64 = 2_000;
/// Ce que le journal garde de place entre deux écritures.
const WAL_LIMIT: i64 = 64 << 20;

/// Taille et date du fichier : un programme qui écrit puis ferme l'index y fond son journal et
/// les change. `fixed` : une copie déclarée immuable, jamais revue.
type Stamp = (u64, std::time::SystemTime);

fn stamp(path: &Path, fixed: bool) -> Option<Stamp> {
    if fixed { return Some((0, std::time::UNIX_EPOCH)) }
    std::fs::metadata(path).ok().map(|m| (m.len(), m.modified().unwrap_or(std::time::UNIX_EPOCH)))
}

pub(crate) fn now() -> f64 { jiff::Timestamp::now().as_millisecond() as f64 / 1000.0 }

pub(crate) fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut p = path.as_os_str().to_owned();
    p.push(suffix);
    p.into()
}

/// Sans effet sur un système de fichiers sans droits POSIX.
pub(crate) fn restrict(path: &Path, mode: u32) {
    if let Ok(m) = std::fs::metadata(path) && m.permissions().mode() & 0o7777 != mode {
        let _ = std::fs::set_permissions(path, Permissions::from_mode(mode));
    }
}

fn read_only() -> FouineError { FouineError::Database("the index is open read-only".into()) }

fn not_an_index(path: &Path) -> FouineError {
    FouineError::Database(format!(
        "{} is a folder, not a Fouine index — FOUINE_DB must point at the .db file", path.display()))
}

#[derive(Clone, Copy, PartialEq)]
enum Access { Write, Read, Immutable }

fn connect(path: &Path, access: Access) -> Result<Connection> {
    let write = access == Access::Write;
    let mut flags = OpenFlags::SQLITE_OPEN_NO_MUTEX;
    flags |= if write { OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE } else { OpenFlags::SQLITE_OPEN_READ_ONLY };
    let opened = if access == Access::Immutable {
        let mut uri = String::from("file:");
        for b in path.as_os_str().as_bytes() {
            if b.is_ascii_alphanumeric() || b"/._-".contains(b) { uri.push(*b as char); } else { uri += &format!("%{b:02X}"); }
        }
        Connection::open_with_flags(uri + "?mode=ro&immutable=1", flags | OpenFlags::SQLITE_OPEN_URI)
    } else { Connection::open_with_flags(path, flags) };
    let c = opened.map_err(|e| FouineError::Database(format!("opening {}: {e}", path.display())))?;
    c.busy_timeout(Duration::from_secs(5))?;
    c.set_prepared_statement_cache_capacity(64);
    c.pragma_update(None, "foreign_keys", true)?;
    if write {
        c.pragma_update(None, "journal_mode", "WAL")?;
        c.pragma_update(None, "synchronous", "NORMAL")?;
        // La fusion de fin de passe réécrit tout l'index plein texte d'un coup : sans limite, le
        // journal gardait sa taille ensuite (380 Mo pour un index de 1 Go d'un dossier personnel).
        c.pragma_update(None, "journal_size_limit", WAL_LIMIT)?;
    }
    c.create_scalar_function("fold", 1, FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        |ctx| Ok(ctx.get_raw(0).as_str_or_null()?.map(text::fold)))?;
    bm25::register(&c)?;
    Ok(c)
}

/// `None` : pas encore d'index dans ce fichier. Un index écrit par un programme plus récent est
/// refusé ; un plus ancien se rend tel quel, à refuser (lecteur) ou à refaire (écrivain).
fn check_version(c: &Connection) -> Result<Option<i64>> {
    let has_meta: bool = c.query_row(
        "SELECT count(*) > 0 FROM sqlite_master WHERE type = 'table' AND name = 'meta'", [], |r| r.get(0))?;
    if !has_meta { return Ok(None) }
    let v: Option<i64> = c.query_row(
        "SELECT CAST(v AS INTEGER) FROM meta WHERE k = 'schema_version'", [], |r| r.get(0)).optional()?;
    match v {
        Some(v) if v > schema::VERSION => Err(FouineError::Database(
            "this Fouine index was written by a newer version — update the fouine binary".into())),
        v => Ok(v),
    }
}

/// Un lecteur ne refait rien : un autre schéma attend le premier programme qui écrit.
fn readable_version(c: &Connection, path: &Path) -> Result<Option<i64>> {
    match check_version(c)? {
        Some(v) if v != schema::VERSION => Err(FouineError::Database(format!(
            "this Fouine index is too old (schema v{v}, this binary expects v{}) — the next indexing pass builds it again \
             (`fouine index`, or fouined; FOUINE_DB={})", schema::VERSION, path.display()))),
        v => Ok(v),
    }
}

/// Aucune migration : un index d'un autre schéma est vidé et recréé, la passe suivante relit tout.
/// Ne survit que ce que l'utilisateur a dit et qu'aucune passe ne retrouverait : ses dossiers,
/// ses volumes, ses réglages, pour les colonnes que les deux schémas ont en commun.
fn rebuild(c: &Connection) -> Result<()> {
    const KEPT: [&str; 3] = ["volumes", "roots", "settings"];
    let names = |sql: &str| -> Result<Vec<String>> { Ok(c.prepare(sql)?.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?) };
    let tx = c.unchecked_transaction()?;
    for t in KEPT {
        tx.execute_batch(&format!("DROP TABLE IF EXISTS temp.kept_{t}"))?;
        if tx.query_row("SELECT count(*) > 0 FROM sqlite_master WHERE type = 'table' AND name = ?", [t], |r| r.get(0))? {
            tx.execute_batch(&format!("CREATE TEMP TABLE kept_{t} AS SELECT * FROM main.{t}"))?;
        }
    }
    // Les tables virtuelles d'abord : elles emportent leurs tables d'ombre.
    for kind in ["LIKE 'CREATE VIRTUAL%'", "NOT LIKE 'CREATE VIRTUAL%'"] {
        for t in names(&format!("SELECT name FROM main.sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' AND sql {kind}"))? {
            tx.execute_batch(&format!("DROP TABLE IF EXISTS main.\"{}\"", t.replace('"', "\"\"")))?;
        }
    }
    fill_schema(&tx)?;
    for t in KEPT {
        let common = names(&format!("SELECT a.name FROM pragma_table_info('{t}') a JOIN pragma_table_info('kept_{t}') b ON a.name = b.name"))?;
        if !common.is_empty() {
            let columns = common.join(", ");
            tx.execute_batch(&format!("INSERT OR IGNORE INTO main.{t}({columns}) SELECT {columns} FROM temp.kept_{t}"))?;
        }
        tx.execute_batch(&format!("DROP TABLE IF EXISTS temp.kept_{t}"))?;
    }
    tx.commit()?;
    // Rend au disque la place de l'ancien index.
    Ok(c.execute_batch("VACUUM")?)
}

fn create_schema(c: &Connection) -> Result<()> {
    let tx = c.unchecked_transaction()?;
    fill_schema(&tx)?;
    Ok(tx.commit()?)
}

fn fill_schema(c: &Connection) -> Result<()> {
    c.execute_batch(schema::DDL)?;
    c.execute_batch(extras::DDL)?;
    c.execute("INSERT OR REPLACE INTO meta(k, v) VALUES ('schema_version', ?), ('fouine_version', ?), ('created_at', ?)",
        (schema::VERSION.to_string(), env!("CARGO_PKG_VERSION"), now().to_string()))?;
    Ok(())
}

#[cfg(test)]
mod tests;
