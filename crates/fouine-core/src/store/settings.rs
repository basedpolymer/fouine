//! Réglages bruts. Ils s'écrivent sans le verrou nommé : changer un réglage pendant une
//! longue passe ne doit pas attendre sa fin.
use super::Store;
use super::lock::iso;
use crate::{Result, schema};
use std::collections::HashMap;

impl Store {
    pub fn settings_rows(&self) -> Result<HashMap<String, String>> {
        self.read(|c| {
            let mut st = c.prepare_cached("SELECT key, value FROM settings")?;
            let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            Ok(rows.collect::<Result<_, _>>()?)
        })
    }

    pub fn write_setting(&self, key: &str, value: &str) -> Result<()> {
        self.write_unnamed(|c| {
            c.execute("INSERT INTO settings(key, value, updated_at) VALUES (?,?,?) ON CONFLICT(key) DO UPDATE
                       SET value = excluded.value, updated_at = excluded.updated_at",
                (key, value, iso(jiff::Timestamp::now())))?;
            Ok(())
        })
    }

    pub fn remove_setting(&self, key: &str) -> Result<()> {
        self.write_unnamed(|c| { c.execute("DELETE FROM settings WHERE key = ?", [key])?; Ok(()) })
    }

    /// Fin de passe : alimente le vocabulaire de la recherche tolérante.
    pub fn warm_vocabulary(&self) -> Result<()> {
        self.write(|c| Ok(c.execute_batch(schema::VOCAB_REFILL)?))
    }
}
