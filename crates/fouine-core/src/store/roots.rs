//! Racines, volumes et règles d'exclusion.
use super::docs::{DOC_COLUMNS, doc_row, purge};
use super::{Store, now};
use crate::settings::PINNED_ROOTS;
use crate::{DocRow, FouineError, Result, RootRecord, VolumeRecord, relpath, volumes};
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// SQLite redonne l'identifiant libéré au prochain dossier ajouté : il hériterait de la priorité
/// de lecture de celui qu'on retire.
fn unpin(c: &Connection, id: i64) -> Result<()> {
    let key = PINNED_ROOTS.key;
    let Some(old) = c.query_row("SELECT value FROM settings WHERE key = ?", [key], |r| r.get::<_, String>(0)).optional()? else { return Ok(()) };
    let kept: Vec<&str> = old.split(',').map(str::trim).filter(|p| !p.is_empty() && p.parse() != Ok(id)).collect();
    if kept.is_empty() { c.execute("DELETE FROM settings WHERE key = ?", [key])?; }
    else { c.execute("UPDATE settings SET value = ? WHERE key = ?", (kept.join(","), key))?; }
    Ok(())
}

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
        self.read(places)
    }

    /// L'étiquette est aussi celle des documents (`top_folder`). Rend celle qui a été retenue.
    pub fn set_root_label(&self, id: i64, label: &str) -> Result<String> {
        let wanted = label.trim();
        if wanted.is_empty() { return Err(FouineError::Usage("empty label".into())) }
        self.write(|c| {
            let (vol, rel) = root_place(c, id)?.ok_or_else(|| unknown_root(id))?;
            let label = unique_label(c, wanted, &vol, &rel)?;
            c.execute("UPDATE roots SET label = ? WHERE id = ?", (&label, id))?;
            let all = places(c)?;
            for (d, path) in under(c, &vol, &rel)? {
                // Une racine plus profonde garde son étiquette sur ses documents.
                if owner(&all, &vol, &path).is_some_and(|o| o.id != id) { continue }
                c.prepare_cached("UPDATE docs SET top_folder = ? WHERE id = ?")?.execute((&label, d))?;
            }
            Ok(label)
        })
    }

    pub fn set_root_enabled(&self, id: i64, enabled: bool) -> Result<()> {
        self.write(|c| { c.execute("UPDATE roots SET enabled = ? WHERE id = ?", (enabled, id))?; Ok(()) })
    }

    /// Retire la racine, ses documents et leurs pages — sauf ceux d'une autre racine : plus
    /// profonde, ils sont à elle ; englobante et active, elle les reprend sous son étiquette.
    pub fn remove_root(&self, id: i64) -> Result<()> {
        self.write(|c| {
            let Some((vol, rel)) = root_place(c, id)? else { return Ok(()) };
            let all = places(c)?;
            let heirs: Vec<RootRecord> = all.iter().filter(|r| r.enabled && r.id != id).cloned().collect();
            for (d, path) in under(c, &vol, &rel)? {
                if owner(&all, &vol, &path).is_some_and(|o| o.id != id) { continue }
                match owner(&heirs, &vol, &path) {
                    Some(h) => { c.prepare_cached("UPDATE docs SET top_folder = ? WHERE id = ?")?.execute((&h.label, d))?; }
                    None => purge(c, d)?,
                }
            }
            c.execute("DELETE FROM roots WHERE id = ?", [id])?;
            unpin(c, id)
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
            let mut st = c.prepare("SELECT id, ignore_rules FROM roots WHERE ignore_rules IS NOT NULL")?;
            let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            Ok(rows.collect::<Result<_, _>>()?)
        })
    }

    pub fn set_ignore_rules_json(&self, root_id: i64, json: Option<&str>) -> Result<()> {
        self.write_unnamed(|c| {
            match c.execute("UPDATE roots SET ignore_rules = ? WHERE id = ?", (json, root_id))? {
                0 => Err(unknown_root(root_id)),
                _ => Ok(()),
            }
        })
    }

    /// Un dossier dont il ne reste que le nom était-il celui de documents de l'index ?
    pub fn has_docs_below(&self, vol_uuid: &str, rel_path: &str) -> Result<bool> {
        // « / » + 1 = « 0 » : tout ce qui commence par « dossier/ », pris dans l'ordre de l'index.
        let rel = relpath::normalized(rel_path);
        self.read(|c| Ok(c.prepare_cached("SELECT 1 FROM docs WHERE vol_uuid = ? AND rel_path > ? AND rel_path < ? LIMIT 1")?
            .exists((vol_uuid, format!("{rel}/"), format!("{rel}0")))?))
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

fn places(c: &Connection) -> Result<Vec<RootRecord>> {
    let mut st = c.prepare_cached("SELECT id, vol_uuid, rel_path, label, enabled FROM roots ORDER BY id")?;
    let rows = st.query_map([], |r| Ok(RootRecord {
        id: r.get(0)?, vol_uuid: r.get(1)?, rel_path: r.get(2)?, label: r.get(3)?, enabled: r.get(4)?,
    }))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// La racine la plus profonde qui contient ce chemin.
fn owner<'a>(roots: &'a [RootRecord], vol: &str, path: &str) -> Option<&'a RootRecord> {
    roots.iter().filter(|r| r.vol_uuid == vol && path.starts_with(&prefix(&r.rel_path).1)).max_by_key(|r| r.rel_path.len())
}

fn under(c: &Connection, vol: &str, rel: &str) -> Result<Vec<(i64, String)>> {
    let (n, prefix) = prefix(rel);
    Ok(c.prepare(&format!("SELECT id, rel_path FROM docs WHERE {UNDER}"))?
        .query_map((vol, n, prefix), |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?)
}

pub(super) fn root_place(c: &Connection, id: i64) -> Result<Option<(String, String)>> {
    Ok(c.query_row("SELECT vol_uuid, rel_path FROM roots WHERE id = ?", [id], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?)
}

fn unknown_root(id: i64) -> FouineError { FouineError::Usage(format!("unknown root {id}")) }

fn register_volume(c: &Connection, uuid: &str, label: &str) -> Result<()> {
    c.execute("INSERT INTO volumes(uuid, label, last_seen) VALUES (?, ?, ?)
               ON CONFLICT(uuid) DO UPDATE SET label = excluded.label, last_seen = excluded.last_seen",
        params![uuid, label, now()])?;
    Ok(())
}

/// Deux racines « Cours » se confondraient dans le filtre de dossier : la seconde devient « Cours 2 ».
fn unique_label(c: &Connection, wanted: &str, vol: &str, rel: &str) -> Result<String> {
    let taken: HashSet<String> = c.prepare("SELECT label FROM roots WHERE NOT (vol_uuid = ? AND rel_path = ?)")?
        .query_map((vol, rel), |r| r.get(0))?.collect::<Result<_, _>>()?;
    if !taken.contains(wanted) { return Ok(wanted.to_owned()) }
    Ok((2..).map(|n| format!("{wanted} {n}")).find(|l| !taken.contains(l)).unwrap())
}

/// Motif d'une racine que les droits refusent : le seul qui appelle un geste sur les droits.
/// Sur le Mac, le refus vient presque toujours des réglages de confidentialité.
pub const READ_DENIED: &str = if cfg!(target_os = "macos") { "read denied (privacy settings or file permissions)" } else { "read denied (file permissions)" };
/// Le geste qui lève ce refus sur le Mac, à dire après lui et jamais après un dossier disparu.
pub const PRIVACY_GUIDANCE: &str = "System Settings ▸ Privacy & Security ▸ Files and Folders ▸ Fouine: allow the folder concerned \
    (or “Full Disk Access”, which covers all of them). A command typed in a terminal has the permissions of that terminal.";
/// Motif d'une racine disparue : pas question d'envoyer l'utilisateur régler des droits.
pub const ROOT_MISSING: &str = "folder not found (moved, renamed or deleted)";

pub fn is_permission_denial(reason: &str) -> bool { reason == READ_DENIED }

/// Ce dossier se laisse-t-il lister ? AUCUN fichier n'est ouvert : le premier venu peut être un secret.
pub(crate) fn probe_root(path: &Path) -> Result<()> {
    let tried = std::fs::metadata(path).and_then(|m| {
        if m.is_dir() { std::fs::read_dir(path)?.next().transpose().map(drop) }
        else { Ok(rustix::fs::access(path, rustix::fs::Access::READ_OK)?) }
    });
    tried.map_err(|e| FouineError::RootUnreadable { path: path.display().to_string(), reason: match e.kind() {
        std::io::ErrorKind::PermissionDenied => READ_DENIED.into(),
        std::io::ErrorKind::NotFound => ROOT_MISSING.into(),
        _ => e.to_string(),
    } })
}
