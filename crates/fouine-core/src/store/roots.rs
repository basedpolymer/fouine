//! Racines, volumes et règles d'exclusion.
use super::docs::{DOC_COLUMNS, doc_row, purge};
use super::{Store, now};
use crate::{DocRow, FouineError, Result, RootRecord, VolumeRecord, relpath, volumes};
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::Read;
use std::path::Path;

impl Store {
    /// Refuse un dossier illisible AVANT de l'inscrire ; un dossier vide est accepté.
    pub fn add_root(&self, path: &Path, label: Option<&str>) -> Result<i64> {
        probe_root(path)?;
        let r = volumes::resolve(path)?;
        let wanted = match label {
            Some(l) if !l.is_empty() => l.to_owned(),
            _ => r.rel_path.rsplit('/').next().filter(|s| !s.is_empty()).unwrap_or(&r.volume.label).to_owned(),
        };
        self.write(|c| {
            register_volume(c, &r.volume.uuid, &r.volume.label)?;
            let label = unique_label(c, &wanted, &r.volume.uuid, &r.rel_path)?;
            Ok(c.query_row(
                "INSERT INTO roots(vol_uuid, rel_path, label, enabled) VALUES (?, ?, ?, 1)
                 ON CONFLICT(vol_uuid, rel_path) DO UPDATE SET label = excluded.label, enabled = 1
                 RETURNING id", (&r.volume.uuid, &r.rel_path, label), |r| r.get(0))?)
        })
    }

    pub fn roots(&self) -> Result<Vec<RootRecord>> {
        self.read(|c| {
            let mut st = c.prepare_cached("SELECT id, vol_uuid, rel_path, label, enabled FROM roots ORDER BY id")?;
            let rows = st.query_map([], |r| Ok(RootRecord {
                id: r.get(0)?, vol_uuid: r.get(1)?, rel_path: r.get(2)?, label: r.get(3)?, enabled: r.get(4)?,
            }))?;
            Ok(rows.collect::<Result<_, _>>()?)
        })
    }

    /// L'étiquette est aussi celle des documents (`top_folder`). Rend celle qui a été retenue.
    pub fn set_root_label(&self, id: i64, label: &str) -> Result<String> {
        let wanted = label.trim();
        if wanted.is_empty() { return Err(FouineError::Usage("empty label".into())) }
        self.write(|c| {
            let (vol, rel) = root_place(c, id)?.ok_or_else(|| unknown_root(id))?;
            let label = unique_label(c, wanted, &vol, &rel)?;
            c.execute("UPDATE roots SET label = ? WHERE id = ?", (&label, id))?;
            let (n, prefix) = prefix(&rel);
            c.execute(&format!("UPDATE docs SET top_folder = ?4 WHERE {UNDER}"), (vol, n, prefix, &label))?;
            Ok(label)
        })
    }

    pub fn set_root_enabled(&self, id: i64, enabled: bool) -> Result<()> {
        self.write(|c| { c.execute("UPDATE roots SET enabled = ? WHERE id = ?", (enabled, id))?; Ok(()) })
    }

    /// Retire la racine, ses documents et leurs pages.
    pub fn remove_root(&self, id: i64) -> Result<()> {
        self.write(|c| {
            let Some((vol, rel)) = root_place(c, id)? else { return Ok(()) };
            let (n, prefix) = prefix(&rel);
            let ids: Vec<i64> = c.prepare(&format!("SELECT id FROM docs WHERE {UNDER}"))?
                .query_map((vol, n, prefix), |r| r.get(0))?.collect::<Result<_, _>>()?;
            for d in ids { purge(c, d)?; }
            c.execute("DELETE FROM roots WHERE id = ?", [id])?;
            Ok(())
        })
    }

    pub fn volumes(&self) -> Result<Vec<VolumeRecord>> {
        self.read(|c| {
            let mut st = c.prepare_cached("SELECT uuid, label, last_seen FROM volumes ORDER BY label")?;
            let rows = st.query_map([], |r| Ok(VolumeRecord { uuid: r.get(0)?, label: r.get(1)?, last_seen: r.get(2)? }))?;
            Ok(rows.collect::<Result<_, _>>()?)
        })
    }

    pub fn register_volume(&self, uuid: &str, label: &str) -> Result<()> {
        self.write(|c| register_volume(c, uuid, label))
    }

    /// JSON `["Santé/","*.md"]` ou rien.
    pub fn ignore_rules_json(&self, root_id: i64) -> Result<Option<String>> {
        Ok(self.ignore_rules_by_root()?.remove(&root_id))
    }

    pub fn ignore_rules_by_root(&self) -> Result<HashMap<i64, String>> {
        self.read(|c| {
            if !has_ignore_rules(c)? { return Ok(HashMap::new()) }
            let mut st = c.prepare("SELECT id, ignore_rules FROM roots WHERE ignore_rules IS NOT NULL")?;
            let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            Ok(rows.collect::<Result<_, _>>()?)
        })
    }

    pub fn set_ignore_rules_json(&self, root_id: i64, json: Option<&str>) -> Result<()> {
        self.write_unnamed(|c| {
            // Un index venu du Mac peut ne pas encore avoir la colonne.
            if !has_ignore_rules(c)? { c.execute_batch("ALTER TABLE roots ADD COLUMN ignore_rules TEXT")?; }
            match c.execute("UPDATE roots SET ignore_rules = ? WHERE id = ?", (json, root_id))? {
                0 => Err(unknown_root(root_id)),
                _ => Ok(()),
            }
        })
    }

    pub fn docs_under_root(&self, root_id: i64) -> Result<Vec<DocRow>> {
        self.read(|c| {
            let Some((vol, rel)) = root_place(c, root_id)? else { return Ok(vec![]) };
            let (n, prefix) = prefix(&rel);
            let mut st = c.prepare_cached(&format!("SELECT {DOC_COLUMNS} FROM docs WHERE {UNDER} ORDER BY id"))?;
            let rows = st.query_map((vol, n, prefix), doc_row)?;
            Ok(rows.collect::<Result<_, _>>()?)
        })
    }
}

/// Sous une racine, avec [`prefix`] : ni `LIKE` (jokers dans les noms), ni « Livres2 » pour « Livres ».
pub(super) const UNDER: &str = "vol_uuid = ?1 AND substr(rel_path, 1, ?2) = ?3";

/// Longueur en scalaires (c'est ce que compte `substr`) et préfixe, vides pour un volume entier.
pub(super) fn prefix(rel: &str) -> (i64, String) {
    if rel.is_empty() { return (0, String::new()) }
    let p = relpath::normalized(rel) + "/";
    (p.chars().count() as i64, p)
}

pub(super) fn root_place(c: &Connection, id: i64) -> Result<Option<(String, String)>> {
    Ok(c.query_row("SELECT vol_uuid, rel_path FROM roots WHERE id = ?", [id], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?)
}

fn unknown_root(id: i64) -> FouineError { FouineError::Usage(format!("unknown root {id}")) }

fn register_volume(c: &Connection, uuid: &str, label: &str) -> Result<()> {
    c.execute("INSERT INTO volumes(uuid, label, last_seen, fsevent_id) VALUES (?, ?, ?, 0)
               ON CONFLICT(uuid) DO UPDATE SET label = excluded.label, last_seen = excluded.last_seen",
        params![uuid, label, now()])?;
    Ok(())
}

fn has_ignore_rules(c: &Connection) -> Result<bool> {
    Ok(c.query_row("SELECT count(*) > 0 FROM pragma_table_info('roots') WHERE name = 'ignore_rules'", [], |r| r.get(0))?)
}

/// Deux racines « Cours » se confondraient dans le filtre de dossier : la seconde devient « Cours 2 ».
fn unique_label(c: &Connection, wanted: &str, vol: &str, rel: &str) -> Result<String> {
    let taken: HashSet<String> = c.prepare("SELECT label FROM roots WHERE NOT (vol_uuid = ? AND rel_path = ?)")?
        .query_map((vol, rel), |r| r.get(0))?.collect::<Result<_, _>>()?;
    if !taken.contains(wanted) { return Ok(wanted.to_owned()) }
    Ok((2..).map(|n| format!("{wanted} {n}")).find(|l| !taken.contains(l)).unwrap())
}

/// Lit vraiment un octet sous cette racine : un dossier peut se lister et refuser ses fichiers.
pub fn probe_root(path: &Path) -> Result<()> {
    let refuse = |reason: String| Err(FouineError::RootUnreadable { path: path.display().to_string(), reason });
    let why = |e: std::io::Error| match e.kind() {
        std::io::ErrorKind::PermissionDenied => "read denied (file permissions)".to_owned(),
        std::io::ErrorKind::NotFound => "folder not found (moved, renamed or deleted)".to_owned(),
        _ => e.to_string(),
    };
    let one_byte = |p: &Path| std::fs::File::open(p).and_then(|mut f| f.read(&mut [0]));
    let meta = match std::fs::metadata(path) { Ok(m) => m, Err(e) => return refuse(why(e)) };
    if !meta.is_dir() { return one_byte(path).map(|_| ()).or_else(|e| refuse(why(e))) }
    let (mut queue, mut visited, mut last) = (VecDeque::from([path.to_path_buf()]), 0, None);
    while let Some(dir) = queue.pop_front().filter(|_| visited < 64) {
        visited += 1;
        let entries = match std::fs::read_dir(&dir) {
            Ok(e) => e,
            Err(e) if dir == path => return refuse(why(e)),
            Err(_) => continue,
        };
        for e in entries.flatten().filter(|e| !e.file_name().as_encoded_bytes().starts_with(b".")) {
            match e.file_type() {
                Ok(t) if t.is_file() => match one_byte(&e.path()) { Ok(_) => return Ok(()), Err(e) => last = Some(why(e)) },
                Ok(t) if t.is_dir() => queue.push_back(e.path()),
                _ => {}
            }
        }
    }
    last.map_or(Ok(()), refuse)
}
