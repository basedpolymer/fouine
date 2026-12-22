//! Types partagés par toutes les caisses. Modifier ce fichier, c'est toucher tout le monde :
//! ajouter un champ est libre, renommer ou retirer se coordonne.
use serde::{Deserialize, Serialize};

macro_rules! codes {
    ($(#[$m:meta])* $name:ident { $($(#[$v:meta])* $var:ident = $n:literal),+ $(,)? }) => {
        $(#[$m])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        #[repr(i64)]
        pub enum $name { $($(#[$v])* $var = $n),+ }
        impl $name {
            pub const ALL: &[Self] = &[$(Self::$var),+];
            pub fn code(self) -> i64 { self as i64 }
            pub fn from_code(n: i64) -> Option<Self> { match n { $($n => Some(Self::$var),)+ _ => None } }
        }
    };
}

codes!(/// D'où vient le texte d'une page (`page_src.src`).
    PageSource { Native = 0, Ocr = 2, Transcript = 3 });
codes!(/// `page_src.engine`. `Vision` : le lecteur de macOS. `External` : une reconnaissance faite ailleurs (`fouine ocr import`).
    OcrEngineId { None = 0, Vision = 1, External = 2, PaddleOcr = 3 });
codes!(DocState { Discovered = 0, Extracted = 1, Failed = 2, Skipped = 3 });
codes!(OcrState { NotNeeded = 0, Queued = 1, Partial = 2, Done = 3, Failed = 4 });

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageText { /// À partir de 1.
    pub page: u32, pub text: String, pub source: PageSource }

/// Ce que rend la lecture d'un document.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Extraction {
    /// Seulement les pages qui portent du texte.
    pub pages: Vec<PageText>,
    /// Total du document (≥ `pages.len()`).
    pub page_count: u32,
    /// Pages à reconnaître. L'une d'elles peut aussi être dans `pages` : son peu de texte sert en attendant.
    pub ocr_candidates: Vec<u32>,
    pub meta: DocMeta,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DocMeta {
    pub title: Option<String>,
    pub author: Option<String>,
    /// Date inscrite DANS le document, secondes epoch, jour civil à midi UTC.
    pub doc_date: Option<f64>,
    /// Code ISO 639-1, ou `und` si le texte ne permet pas de trancher.
    pub lang: Option<String>,
    /// Remarque à montrer sans en faire un échec (pages tronquées, pièces jointes écartées…).
    pub note: Option<String>,
    /// Table des matières du document (signets PDF, navigation EPUB, titres), dans l'ordre.
    #[serde(default)]
    pub chapters: Vec<Chapter>,
    /// Numéros IMPRIMÉS quand ils diffèrent du rang : `(page, "xii")`. Vide = les mêmes.
    #[serde(default)]
    pub page_labels: Vec<(u32, String)>,
    /// Sans préfixe d'adresse, minuscules : `10.1021/ja00001a001`.
    #[serde(default)]
    pub doi: Option<String>,
    /// 13 chiffres, sans tirets, clé vérifiée.
    #[serde(default)]
    pub isbn: Option<String>,
    /// Empreinte du TEXTE normalisé (casse, accents, blancs) : deux copies du même livre
    /// la partagent même si les fichiers diffèrent. `None` quand il y a trop peu de texte.
    #[serde(default)]
    pub fingerprint: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Chapter { /// Première page du chapitre, à partir de 1.
    pub page: u32, /// 1 = le plus haut niveau.
    pub level: u8, pub title: String }

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExtractLimits {
    pub max_file_bytes: u64,
    pub max_text_bytes: usize,
    /// Pagination des formats sans pages, en caractères.
    pub page_split_chars: usize,
    pub max_split_pages: usize,
    pub ocr_threshold_chars: usize,
}
impl Default for ExtractLimits {
    fn default() -> Self {
        Self { max_file_bytes: 2 << 30, max_text_bytes: 50 << 20, page_split_chars: 4_000,
               max_split_pages: 5_000, ocr_threshold_chars: 100 }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OcrLine { pub text: String, /// Normalisés 0..1, origine en BAS à gauche.
    pub x: f64, pub y: f64, pub w: f64, pub h: f64, pub confidence: f64,
    /// La place de chaque mot de `text` (séparés par des blancs), même repère. Vide si elle n'est pas
    /// connue : une reconnaissance importée n'a que les lignes.
    #[serde(default)]
    pub words: Vec<WordBox> }

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WordBox { pub x: f64, pub y: f64, pub w: f64, pub h: f64 }

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OcrPage {
    /// Lignes retenues seulement.
    pub text: String,
    /// Toutes les lignes, y compris rejetées.
    pub lines: Vec<OcrLine>,
    pub engine: OcrEngineId,
    pub engine_rev: String,
    pub mean_confidence: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DocRecord {
    pub vol_uuid: String,
    /// Relatif à la racine du VOLUME, NFC.
    pub rel_path: String,
    /// Minuscules, sans point.
    pub ext: String,
    /// = `roots.label`.
    pub top_folder: String,
    pub size: i64,
    pub mtime: f64,
    pub n_pages: i64,
    pub state: DocState,
    pub ocr_state: OcrState,
    pub lang: Option<String>,
    pub err: Option<String>,
    /// 0 = inconnu ou instable sur ce système de fichiers.
    pub inode: i64,
    pub doc_date: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DocRow { pub id: i64, pub record: DocRecord }

/// Le même fichier à un autre endroit : seul le chemin change, le texte et l'OCR restent.
#[derive(Debug, Clone, PartialEq)]
pub struct DocRelocation { pub id: i64, pub rel_path: String, pub top_folder: String, pub ext: String, pub inode: i64 }

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RootRecord { pub id: i64, pub vol_uuid: String, pub rel_path: String, pub label: String, pub enabled: bool }

#[derive(Debug, Clone, PartialEq)]
pub struct VolumeRecord { pub uuid: String, pub label: String, pub last_seen: Option<f64> }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CrawlMode { Full, Delta }

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CrawlSummary { pub seen: usize, pub added: usize, pub updated: usize, pub removed: usize, pub skipped: usize, pub moved: usize }

impl std::ops::AddAssign for CrawlSummary {
    fn add_assign(&mut self, o: Self) {
        self.seen += o.seen; self.added += o.added; self.updated += o.updated;
        self.removed += o.removed; self.skipped += o.skipped; self.moved += o.moved;
    }
}

/// Un nombre publié en JSON, arrondi à `places` décimales ; zéro plutôt que `null` pour NaN ou ±∞.
pub fn rounded(value: f64, places: i32) -> f64 {
    if !value.is_finite() { return 0.0 }
    let unit = 10f64.powi(places);
    (value * unit).round() / unit
}
