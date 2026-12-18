//! Entretien, contrôle et sauvegarde de l'index.
use super::{LockRole, Store, now, restrict, with_suffix};
use crate::{FouineError, OcrState, PageSource, Result, disk, paths, schema};
use rusqlite::{Connection, OptionalExtension, backup::Backup};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Les durées s'affichent au dixième, et s'écrivent en JSON en millisecondes entières.
fn whole_ms<S: serde::Serializer>(ms: &f64, s: S) -> std::result::Result<S::Ok, S::Error> { s.serialize_i64(ms.round() as i64) }

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Step { pub name: String, #[serde(serialize_with = "whole_ms")] pub elapsed_ms: f64 }

#[derive(Debug, Clone, Serialize)]
pub struct BackupReport { pub destination: PathBuf, pub bytes: u64, #[serde(serialize_with = "whole_ms")] pub elapsed_ms: f64,
    pub quick_check: String, pub fts_integrity: String,
    /// Le carnet de passages, copié à côté.
    #[serde(skip_serializing_if = "Option::is_none")] pub notebook: Option<PathBuf> }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct DocNameCheck { pub docs: i64, pub names: i64, pub consistent: bool }

#[derive(Debug, Clone, Serialize)]
pub struct DeepCheckReport {
    pub quick_check: String,
    /// « ok » ou « failed ».
    pub fts_integrity: String,
    #[serde(skip)]
    pub fts_details: Vec<(&'static str, String)>,
    pub page_count: i64,
    pub page_size: i64,
    pub freelist_count: i64,
    pub fragmentation_pct: f64,
    pub fragmentation_bytes: i64,
    pub wal_bytes: u64,
    pub journal_mode: String,
    pub doc_names: DocNameCheck,
    pub steps: Vec<Step>,
    #[serde(serialize_with = "whole_ms")]
    pub elapsed_ms: f64,
}

impl DeepCheckReport {
    pub fn sound(&self) -> bool { self.quick_check.eq_ignore_ascii_case("ok") && self.fts_integrity == "ok" }
}

/// Ce que dure un contrôle complet : environ 0,12 s par mégaoctet, mesuré sur un index de 1,8 Go.
pub fn deep_check_seconds(db_bytes: u64) -> u64 { (megabytes(db_bytes) as f64 * 0.12).round().max(3.0) as u64 }

/// En mégaoctets binaires arrondis, jamais zéro.
pub fn megabytes(bytes: u64) -> u64 { ((bytes as f64 / f64::from(1 << 20)).round() as u64).max(1) }

#[derive(Debug, Clone, Copy, Default)]
pub struct MaintainOptions { pub vacuum: bool, /// `VACUUM` même s'il n'y a rien à rendre.
    pub force: bool, /// Reconstruit la table des noms, efface les échecs d'OCR sans objet.
    pub repair: bool }

#[derive(Debug, Clone, Serialize)]
pub struct MaintainReport {
    pub bytes_before: u64,
    pub bytes_after: u64,
    pub bytes_reclaimed: u64,
    pub freelist_before: i64,
    pub freelist_after: i64,
    pub vacuum_executed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ocr_failures_cleared: Option<usize>,
    #[serde(rename = "total_elapsed_ms", serialize_with = "whole_ms")]
    pub elapsed_ms: f64,
    pub steps: Vec<Step>,
}

fn ms(t: Instant) -> f64 { t.elapsed().as_secs_f64() * 1000.0 }
fn fail(m: String) -> FouineError { FouineError::Failed(m) }
fn pragma<T: rusqlite::types::FromSql>(c: &Connection, name: &str) -> Result<T> { Ok(c.query_row(&format!("PRAGMA {name}"), [], |r| r.get(0))?) }
const CHECKS: [(&str, &str); 2] = [("page_fts", "INSERT INTO page_fts(page_fts) VALUES('integrity-check')"),
                                   ("vocab_tri", "INSERT INTO vocab_tri(vocab_tri) VALUES('integrity-check')")];

impl Store {
    /// Copie cohérente, vérifiée AVANT de prendre son nom : une sauvegarde existante n'est
    /// remplacée que par une bonne.
    pub fn backup(&self, destination: &Path, force: bool) -> Result<BackupReport> { self.backup_with(destination, force, disk::free_bytes) }

    /// `free` : la place libre d'un dossier, remplaçable par les essais.
    pub(crate) fn backup_with(&self, destination: &Path, force: bool, free: impl Fn(&Path) -> Option<u64>) -> Result<BackupReport> {
        let start = Instant::now();
        let io = |e: std::io::Error| fail(format!("backup failed: {e}"));
        let name = destination.file_name().ok_or_else(|| fail(format!("not a file path: {}", destination.display())))?;
        let parent = destination.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
        std::fs::create_dir_all(parent).map_err(io)?;
        let parent = parent.canonicalize().map_err(io)?;
        let source = self.path.canonicalize().map_err(io)?;
        let target = parent.join(name);
        if target == source { return Err(fail(format!("destination cannot be the source database: {}", destination.display()))) }
        if source.parent().is_some_and(|d| target.starts_with(d)) {
            return Err(fail(format!("destination cannot be inside the database directory: {}", destination.display())));
        }
        if target.is_dir() { return Err(fail(format!("destination is a folder: {}", destination.display()))) }
        let notebook = Some((self.notebook_path(), paths::notebook(&target))).filter(|n| n.0.exists());
        if let Some(there) = [Some(&target), notebook.as_ref().map(|n| &n.1)].into_iter().flatten().find(|p| p.exists() && !force) {
            return Err(fail(format!("destination file already exists: {} (use --force to overwrite)", there.display())));
        }
        let size = self.database_bytes();
        let required = (size.max(4096) * 6).div_ceil(5);
        if let Some(free) = free(&parent).filter(|f| *f < required) {
            return Err(fail(format!("insufficient disk space at destination: {free} bytes available, {required} bytes required \
                                     (1.2x database size of {size} bytes)")));
        }
        let partial = with_suffix(&target, &format!(".partial-{}", std::process::id()));
        let clean = || for s in ["", "-wal", "-shm", "-journal"] { let _ = std::fs::remove_file(with_suffix(&partial, s)); };
        clean();
        let copy = || -> Result<()> {
            let failed = |e: rusqlite::Error| fail(format!("backup failed: {e}"));
            let mut to = Connection::open(&partial).map_err(failed)?;
            restrict(&partial, 0o600);
            self.read(|from| Backup::new(from, &mut to).and_then(|b| b.run_to_completion(4096, Duration::ZERO, None)).map_err(failed))?;
            verify_backup(&to)?;
            to.close().map_err(|e| failed(e.1))
        };
        let done = copy().and_then(|()| {
            for s in ["-wal", "-shm"] { let _ = std::fs::remove_file(with_suffix(&target, s)); }
            std::fs::rename(&partial, &target).map_err(io)
        });
        clean();
        done?;
        if let Some((from, to)) = &notebook {
            let partial = with_suffix(to, &format!(".partial-{}", std::process::id()));
            let copy = || -> rusqlite::Result<()> {
                let mut c = Connection::open(&partial)?;
                restrict(&partial, 0o600);
                let from = Connection::open_with_flags(from, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)?;
                Backup::new(&from, &mut c)?.run_to_completion(1024, Duration::ZERO, None)?;
                c.close().map_err(|e| e.1)
            };
            let copied = copy().map_err(|e| fail(format!("backup of the notebook failed: {e}"))).and_then(|()| std::fs::rename(&partial, to).map_err(io));
            let _ = std::fs::remove_file(&partial);
            copied?;
        }
        let bytes = std::fs::metadata(&target).map_or(size, |m| m.len());
        Ok(BackupReport { destination: target, bytes, elapsed_ms: ms(start), quick_check: "ok".into(), fts_integrity: "ok".into(),
                          notebook: notebook.map(|n| n.1) })
    }

    /// Une ligne de `docs_fts` par document ?
    pub fn check_document_names(&self) -> Result<DocNameCheck> {
        self.read(|c| Ok(c.query_row("SELECT (SELECT count(*) FROM docs), (SELECT count(*) FROM docs_fts)", [], |r| {
            let (docs, names) = (r.get(0)?, r.get(1)?);
            Ok(DocNameCheck { docs, names, consistent: docs == names })
        })?))
    }

    pub fn rebuild_document_names(&self) -> Result<usize> {
        self.write(|c| {
            c.execute("DELETE FROM docs_fts", [])?;
            let rows: Vec<(i64, String)> = c.prepare("SELECT id, rel_path FROM docs")?.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<_, _>>()?;
            for (id, path) in &rows { super::docs::index_name(c, *id, path)?; }
            Ok(rows.len())
        })
    }

    /// Un document sans page reconnue ni page en file n'a pas pu échouer à l'OCR.
    pub fn clear_ocr_failures_without_scans(&self) -> Result<usize> {
        self.write(|c| Ok(c.execute("UPDATE docs SET ocr_state = ?, err = NULL WHERE ocr_state = ? AND err LIKE 'OCR gave up after %'
                AND NOT EXISTS (SELECT 1 FROM page_src s WHERE s.doc_id = docs.id AND s.src = ?)
                AND NOT EXISTS (SELECT 1 FROM ocr_queue q WHERE q.doc_id = docs.id)",
            (OcrState::NotNeeded.code(), OcrState::Failed.code(), PageSource::Ocr.code()))?))
    }

    /// Relit toute la base. `on_step` reçoit le nom de chaque étape avant qu'elle commence.
    pub fn deep_check(&self, on_step: impl Fn(&str)) -> Result<DeepCheckReport> {
        let start = Instant::now();
        let mut steps = Vec::new();
        let mut step = |name: &str, t: Instant| steps.push(Step { name: name.into(), elapsed_ms: ms(t) });
        let t = Instant::now();
        on_step("quick_check");
        let (quick_check, page_count, page_size, freelist_count, journal_mode): (String, i64, i64, i64, String) = self.read(|c| Ok((
            pragma(c, "quick_check")?, pragma(c, "page_count")?, pragma(c, "page_size")?, pragma(c, "freelist_count")?, pragma(c, "journal_mode")?)))?;
        step("quick_check", t);
        let t = Instant::now();
        on_step("docs_fts");
        let doc_names = self.check_document_names()?;
        step("docs_fts", t);
        let t = Instant::now();
        on_step("fts5_integrity");
        let guard = self.write_lock(LockRole::Cli)?;
        let fts_details = self.with_writer(|c| Ok(CHECKS.map(|(name, sql)| (name, c.execute_batch(sql).map_or_else(|e| e.to_string(), |()| "ok".into()))).to_vec()))?;
        drop(guard);
        step("fts5_integrity", t);
        Ok(DeepCheckReport {
            quick_check, page_count, page_size, freelist_count, journal_mode, doc_names,
            fts_integrity: if fts_details.iter().all(|d| d.1 == "ok") { "ok" } else { "failed" }.into(), fts_details,
            fragmentation_pct: if page_count > 0 { crate::rounded(freelist_count as f64 / page_count as f64 * 100.0, 1) } else { 0.0 },
            fragmentation_bytes: freelist_count * page_size,
            wal_bytes: std::fs::metadata(with_suffix(&self.path, "-wal")).map_or(0, |m| m.len()),
            steps, elapsed_ms: ms(start),
        })
    }

    pub fn maintain(&self, o: MaintainOptions, say: impl Fn(&str)) -> Result<MaintainReport> { self.maintain_with(o, say, disk::free_bytes) }

    pub(crate) fn maintain_with(&self, o: MaintainOptions, say: impl Fn(&str), free: impl Fn(&Path) -> Option<u64>) -> Result<MaintainReport> {
        let _guard = self.write_lock(LockRole::Cli)?;
        let start = Instant::now();
        let bytes_before = self.database_bytes();
        let (mut steps, mut ocr_failures_cleared) = (Vec::new(), None);
        let mut done = |name: &str, t: Instant| steps.push(Step { name: name.into(), elapsed_ms: ms(t) });
        if o.repair {
            let t = Instant::now();
            let n = self.rebuild_document_names()?;
            done("docs_fts rebuild", t);
            say(&format!("rebuilt {n} document name(s) in docs_fts"));
            let t = Instant::now();
            let n = self.clear_ocr_failures_without_scans()?;
            done("OCR failure marks", t);
            say(&if n > 0 { format!("cleared the OCR failure mark of {n} document(s) without any scanned page") }
                 else { "no OCR failure mark to clear".into() });
            ocr_failures_cleared = Some(n);
        }
        let run = |sql: &str| self.with_writer(|c| Ok(c.execute_batch(sql)?));
        for (name, sql) in [("page_fts optimize", "INSERT INTO page_fts(page_fts) VALUES('optimize')"),
                            ("vocab_tri optimize", "INSERT INTO vocab_tri(vocab_tri) VALUES('optimize')"),
                            ("PRAGMA optimize", "PRAGMA optimize"), ("wal_checkpoint(TRUNCATE)", "PRAGMA wal_checkpoint(TRUNCATE)")] {
            let t = Instant::now();
            run(sql)?;
            done(name, t);
        }
        let (freelist_before, page_size): (i64, i64) = self.read(|c| Ok((pragma(c, "freelist_count")?, pragma(c, "page_size")?)))?;
        let mut vacuum_executed = false;
        if o.vacuum {
            let required = bytes_before * 2;
            let dir = self.path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
            if let Some(free) = free(dir).filter(|f| *f < required) {
                return Err(fail(format!("insufficient disk space for VACUUM: {free} bytes available, {required} bytes required \
                                         (2x database size of {bytes_before} bytes)")));
            }
            if freelist_before == 0 && !o.force {
                say("freelist is 0 pages (0 bytes), VACUUM skipped (use --force to run anyway)");
            } else {
                let mb = megabytes(bytes_before);
                say(&format!("running VACUUM: estimated gain {} bytes, reading {mb} MB, this can take ~{} s...", freelist_before * page_size,
                             mb.div_ceil(800)));
                let t = Instant::now();
                run("VACUUM")?;
                done("VACUUM", t);
                let t = Instant::now();
                run("PRAGMA wal_checkpoint(TRUNCATE)")?;
                done("wal_checkpoint(TRUNCATE) after VACUUM", t);
                vacuum_executed = true;
            }
        }
        let freelist_after = self.read(|c| pragma(c, "freelist_count"))?;
        let bytes_after = self.database_bytes();
        Ok(MaintainReport { bytes_before, bytes_after, bytes_reclaimed: bytes_before.saturating_sub(bytes_after), freelist_before, freelist_after,
                            vacuum_executed, ocr_failures_cleared, elapsed_ms: ms(start), steps })
    }

    /// Fin de passe : alimente le vocabulaire de la recherche tolérante. Tout relire prend une
    /// douzaine de secondes sur un gros index : après une petite passe, seules les pages des
    /// documents touchés depuis la dernière fois sont relues.
    pub fn warm_vocabulary(&self) -> Result<()> {
        self.write(|c| {
            let started = now();
            let since: Option<f64> = c.query_row("SELECT CAST(v AS REAL) FROM meta WHERE k = 'vocab_warmed_at'", [], |r| r.get(0)).optional()?;
            let rowids: Option<Vec<i64>> = since.map(|t| Ok::<_, FouineError>(c.prepare(&format!(
                "SELECT p.id FROM docs d JOIN page_fts_docsize p ON p.id BETWEEN d.id * 100000 AND d.id * 100000 + 99999
                 WHERE d.indexed_at >= ? LIMIT {}", FULL_REFILL_FROM))?
                .query_map([t], |r| r.get(0))?.collect::<Result<_, _>>()?)).transpose()?;
            match rowids.filter(|r| r.len() < FULL_REFILL_FROM) {
                None => {
                    c.execute(schema::VOCAB_REFILL_TRI, [last_rank(c)?])?;
                    c.execute(schema::VOCAB_REFILL_SEEN, [])?;
                }
                Some(r) => {
                    let mut page = c.prepare("SELECT body FROM page_fts WHERE rowid = ?")?;
                    harvest(c, r.iter().map(|id| Ok(page.query_row([id], |r| r.get(0))?)))?;
                }
            }
            c.execute("INSERT OR REPLACE INTO meta(k, v) VALUES ('vocab_warmed_at', ?)", [started.to_string()])?;
            Ok(())
        })
    }

    /// Le même, pour des textes qu'on a sous la main. Rend le nombre de mots nouveaux.
    pub fn warm_vocabulary_with(&self, texts: &[String]) -> Result<usize> {
        if texts.iter().all(|t| t.trim().is_empty()) { return Ok(0) }
        self.write(|c| harvest(c, texts.iter().map(|t| Ok(t.clone()))))
    }
}

/// La copie est-elle saine ? `quick_check`, puis le contrôle des deux tables FTS5.
pub(crate) fn verify_backup(c: &Connection) -> Result<()> {
    let check: String = pragma(c, "quick_check").map_err(|e| fail(format!("backup integrity verification failed: {e}")))?;
    if !check.eq_ignore_ascii_case("ok") {
        return Err(fail(format!("backup integrity verification failed: PRAGMA quick_check returned '{check}'")))
    }
    for (_, sql) in CHECKS { c.execute_batch(sql).map_err(|e| fail(format!("backup FTS5 integrity-check failed: {e}")))?; }
    Ok(())
}

fn last_rank(c: &Connection) -> Result<i64> { Ok(c.query_row(schema::VOCAB_LAST_RANK, [], |r| r.get(0))?) }

/// Autour de ce nombre de pages, relire tout le vocabulaire revient moins cher.
const FULL_REFILL_FROM: usize = 5_000;

fn harvest(c: &Connection, texts: impl Iterator<Item = Result<String>>) -> Result<usize> {
    c.execute_batch(schema::HARVEST_DDL)?;
    let mut st = c.prepare("INSERT INTO temp.ocr_harvest(body) VALUES (?)")?;
    for t in texts { st.execute([t?])?; }
    let n = c.execute(schema::HARVEST_TRI, [last_rank(c)?])?;
    c.execute_batch(schema::HARVEST_SEEN)?;
    c.execute_batch("DELETE FROM temp.ocr_harvest")?;
    Ok(n)
}
