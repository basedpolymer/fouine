//! Schéma v11 et constantes du classement. Aucune migration : un lecteur refuse un index d'un
//! autre schéma, le premier programme qui écrit le vide et la passe le refait (`store::rebuild`).

pub const VERSION: i64 = 11;
/// `rowid = doc_id * 100000 + page` : supprimer un document est une plage, pas un balayage.
pub const PAGES_PER_DOC: i64 = 100_000;
pub const MAX_PAGE: u32 = PAGES_PER_DOC as u32 - 1;

// Classement : réglé sur 963 jugements humains. Ne pas toucher sans refaire la mesure.
pub const PHRASE_BOOST: f64 = 0.8;
pub const NEAR_BOOST: f64 = 0.4;
pub const PROXIMITY_WINDOW: u32 = 12;
pub const DOCUMENT_NAME_BOOST: f64 = 0.3;
pub const TYPED_FORM_BOOST: f64 = 0.5;
pub const DIVERSITY_FULL_STRENGTH_PAGES: usize = 3;
pub const DIVERSITY_DEMOTION: f64 = 0.5;
pub const QUORUM_TRIGGER: i64 = 10;
pub const TOC_PROBE_DEPTH: usize = 50;
pub const APPROXIMATE_COUNT_THRESHOLD: i64 = 50_000;

pub const fn rowid(doc_id: i64, page: u32) -> i64 { doc_id * PAGES_PER_DOC + page as i64 }

/// Bornes incluses, pour `BETWEEN`.
pub const fn rowid_range(doc_id: i64) -> (i64, i64) {
    (doc_id * PAGES_PER_DOC, doc_id * PAGES_PER_DOC + PAGES_PER_DOC - 1)
}

/// Ce que `docs_fts` retient d'un chemin : le nom sans extension, puis le dossier parent.
pub fn document_index_name(rel_path: &str) -> String {
    let mut parts = rel_path.rsplit('/').filter(|s| !s.is_empty());
    let Some(last) = parts.next() else { return String::new() };
    let base = strip_extension(last);
    match parts.next() { Some(parent) => format!("{base} {parent}"), None => base.to_owned() }
}

/// Comme `deletingPathExtension` : « .profile » et « v1. » restent entiers, une extension
/// ne contient pas d'espace.
pub fn strip_extension(name: &str) -> &str {
    match name.rfind('.') {
        Some(i) if i > 0 && i + 1 < name.len() && !name[i + 1..].contains(' ') => &name[..i],
        _ => name,
    }
}

/// `page_fts` ne s'appelle pas « pages » (MATCH ambigu en jointure) et n'a pas de `prefix=` :
/// +30 % d'index pour n'accélérer que les préfixes de 2-3 lettres, refusés à l'analyse.
/// `ocr_layout` garde son rowid : `WITHOUT ROWID` ferait déborder chaque boîte (38 % perdus).
/// `vocab_tri` garde le détail complet : un MATCH trigramme est une requête de phrase. Son rowid
/// porte la longueur du mot : `rang * 64 + min(longueur, 63)` (voir [`VOCAB_LENGTH_SLOTS`]).
pub const DDL: &str = r#"
CREATE TABLE IF NOT EXISTS meta(
  k TEXT PRIMARY KEY,
  v TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS volumes(
  uuid      TEXT PRIMARY KEY,
  label     TEXT NOT NULL,
  last_seen REAL
);
CREATE TABLE IF NOT EXISTS roots(
  id       INTEGER PRIMARY KEY,
  vol_uuid TEXT NOT NULL REFERENCES volumes(uuid) ON DELETE CASCADE,
  rel_path TEXT NOT NULL,
  label    TEXT NOT NULL,
  enabled  INTEGER NOT NULL DEFAULT 1,
  ignore_rules TEXT,
  UNIQUE(vol_uuid, rel_path)
);
CREATE TABLE IF NOT EXISTS docs(
  id         INTEGER PRIMARY KEY,
  vol_uuid   TEXT    NOT NULL,
  rel_path   TEXT    NOT NULL,
  ext        TEXT    NOT NULL,
  top_folder TEXT    NOT NULL,
  size       INTEGER NOT NULL,
  mtime      REAL    NOT NULL,
  n_pages    INTEGER NOT NULL DEFAULT 0,
  state      INTEGER NOT NULL DEFAULT 0,
  ocr_state  INTEGER NOT NULL DEFAULT 0,
  lang       TEXT,
  err        TEXT,
  indexed_at REAL,
  inode      INTEGER NOT NULL DEFAULT 0,
  doc_date   REAL,
  UNIQUE(vol_uuid, rel_path)
);
CREATE INDEX IF NOT EXISTS idx_docs_state  ON docs(state, ocr_state);
CREATE INDEX IF NOT EXISTS idx_docs_folder ON docs(top_folder, ext);
CREATE INDEX IF NOT EXISTS idx_docs_inode  ON docs(vol_uuid, inode);
CREATE INDEX IF NOT EXISTS idx_docs_doc_date ON docs(doc_date);
CREATE VIRTUAL TABLE IF NOT EXISTS page_fts USING fts5(
  body,
  doc_id UNINDEXED,
  page   UNINDEXED,
  tokenize = 'unicode61 remove_diacritics 2'
);
CREATE VIRTUAL TABLE IF NOT EXISTS docs_fts USING fts5(
  name,
  tokenize = 'unicode61 remove_diacritics 2'
);
CREATE TABLE IF NOT EXISTS page_src(
  doc_id    INTEGER NOT NULL,
  page      INTEGER NOT NULL,
  src       INTEGER NOT NULL,
  nchars    INTEGER NOT NULL,
  engine    INTEGER NOT NULL DEFAULT 0,
  engine_rev TEXT,
  conf      REAL,
  PRIMARY KEY(doc_id, page)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS idx_page_src_conf ON page_src(src, conf);
CREATE TABLE IF NOT EXISTS ocr_queue(
  doc_id   INTEGER NOT NULL,
  page     INTEGER NOT NULL,
  prio     INTEGER NOT NULL,
  attempts INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY(doc_id, page)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS idx_ocr_prio ON ocr_queue(prio, attempts, doc_id, page);
CREATE TABLE IF NOT EXISTS ocr_layout(
  rowid INTEGER PRIMARY KEY,
  blob  BLOB    NOT NULL
);
CREATE VIRTUAL TABLE IF NOT EXISTS vocab_tri USING fts5(
  term,
  tokenize = 'trigram'
);
CREATE VIRTUAL TABLE IF NOT EXISTS vocab USING fts5vocab(page_fts, 'row');
CREATE TABLE IF NOT EXISTS vocab_seen(
  term TEXT PRIMARY KEY
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS settings(
  key        TEXT PRIMARY KEY,
  value      TEXT NOT NULL,
  updated_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS agent_status(
  key   TEXT PRIMARY KEY,
  value TEXT NOT NULL
);
"#;

/// Les mots du vocabulaire trigramme se lisent longueur comprise sans quitter l'index : une
/// queue de trois lettres y trouve des centaines de milliers de mots, dont seule une bande de
/// longueurs sert.
pub const VOCAB_LENGTH_SLOTS: i64 = 64;
/// Ce qui entre dans le vocabulaire de la recherche tolérante : un mot d'au moins quatre lettres
/// (le plus court voisin d'un mot de six), sans chiffre. Un nombre à un chiffre près est un autre
/// nombre, et les tableaux de mesures d'un dossier de cours en apportent des millions : les trois
/// quarts du vocabulaire, un cinquième de l'index.
pub const VOCAB_WORD: &str = "length(term) >= 4 AND term NOT GLOB '*[0-9]*'";
/// `?1` : le rang du dernier mot (`next_vocab_rank`).
pub const VOCAB_REFILL_TRI: &str = "INSERT INTO vocab_tri(rowid, term)
  SELECT (?1 + row_number() OVER ()) * 64 + min(length(term), 63), term FROM vocab
  WHERE length(term) >= 4 AND term NOT GLOB '*[0-9]*' AND term NOT IN (SELECT term FROM vocab_seen)";
pub const VOCAB_REFILL_SEEN: &str = "INSERT OR IGNORE INTO vocab_seen(term) SELECT term FROM vocab
  WHERE length(term) >= 4 AND term NOT GLOB '*[0-9]*'";
pub const VOCAB_LAST_RANK: &str = "SELECT coalesce(max(id), 0) / 64 FROM vocab_tri_content";

/// Vocabulaire des seules pages qu'on vient de reconnaître, sans relire tout l'index.
pub const HARVEST_DDL: &str = "CREATE VIRTUAL TABLE IF NOT EXISTS temp.ocr_harvest USING fts5(
  body,
  tokenize = 'unicode61 remove_diacritics 2'
);
CREATE VIRTUAL TABLE IF NOT EXISTS temp.ocr_harvest_vocab
  USING fts5vocab(ocr_harvest, 'row');
DELETE FROM temp.ocr_harvest;";
pub const HARVEST_TRI: &str = "INSERT INTO vocab_tri(rowid, term)
  SELECT (?1 + row_number() OVER ()) * 64 + min(length(v.term), 63), v.term FROM temp.ocr_harvest_vocab v
  WHERE length(v.term) >= 4 AND v.term NOT GLOB '*[0-9]*' AND NOT EXISTS (SELECT 1 FROM vocab_seen s WHERE s.term = v.term)";
pub const HARVEST_SEEN: &str = "INSERT OR IGNORE INTO vocab_seen(term)
  SELECT term FROM temp.ocr_harvest_vocab WHERE length(term) >= 4 AND term NOT GLOB '*[0-9]*'";

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nom_de_document() {
        assert_eq!(document_index_name("Livres/Atkins/Chimie physique.pdf"), "Chimie physique Atkins");
        assert_eq!(document_index_name("seul.tar.gz"), "seul.tar");
        assert_eq!(document_index_name(".profile"), ".profile");
        assert_eq!(document_index_name(""), "");
    }
    #[test]
    fn la_derniere_page_reste_dans_son_document() {
        let (lo, hi) = rowid_range(42);
        assert_eq!((lo, hi, rowid(42, MAX_PAGE)), (4_200_000, 4_299_999, 4_299_999));
        assert!(rowid(43, 0) > hi);
    }
}
