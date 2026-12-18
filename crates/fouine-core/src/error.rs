//! L'erreur unique de Fouine et les codes de sortie qui en découlent (docs/cli.md).
use std::fmt;

pub type Result<T, E = FouineError> = std::result::Result<T, E>;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum FouineError {
    VolumeNotMounted { uuid: String },
    RootUnreadable { path: String, reason: String },
    Database(String),
    BudgetExhausted { remaining: usize },
    /// Faute d'usage : requête refusée, réglage inconnu, dossier interdit…
    Usage(String),
    Unsupported { ext: String },
    FileTooLarge { bytes: u64 },
    /// Le document existe et n'a rien à donner (chiffré, sans texte, outil absent) :
    /// il devient `skipped`, pas `failed`.
    Skipped(String),
    Extraction(String),
    Ocr(String),
    /// Arrêt demandé pendant la lecture : le document reste `discovered`.
    Cancelled,
    /// Une opération refusée ou manquée qui n'est ni l'index, ni l'usage : sauvegarde, entretien.
    Failed(String),
}

impl FouineError {
    pub fn exit_code(&self) -> i32 {
        match self {
            Self::VolumeNotMounted { .. } => 2,
            Self::Database(_) => 3,
            Self::BudgetExhausted { .. } => 4,
            Self::RootUnreadable { .. } => 5,
            Self::Usage(_) => 64,
            _ => 1,
        }
    }
    /// Arrête la passe entière, par opposition à une erreur propre à un document.
    pub fn is_fatal(&self) -> bool {
        matches!(self, Self::VolumeNotMounted { .. } | Self::Database(_) | Self::BudgetExhausted { .. })
    }
}

impl fmt::Display for FouineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::VolumeNotMounted { uuid } => write!(f, "volume not mounted (UUID {uuid}) — plug it back in and try again"),
            Self::RootUnreadable { path, reason } => write!(f, "unreadable root: {path} — {reason}"),
            Self::Database(m) if crate::store::is_busy(self) => f.write_str(m),
            Self::Database(m) => write!(f, "database: {m}"),
            Self::BudgetExhausted { remaining } => write!(f, "budget exhausted, {remaining} item(s) left in the queue"),
            // `Ocr` porte aussi les modèles et les moteurs : sans préfixe, contrairement au Swift.
            Self::Usage(m) | Self::Skipped(m) | Self::Ocr(m) | Self::Failed(m) => f.write_str(m),
            Self::Extraction(m) => write!(f, "extraction: {m}"),
            Self::Unsupported { ext } => write!(f, "unsupported format: .{ext}"),
            Self::FileTooLarge { bytes } => write!(f, "file too large ({bytes} B)"),
            Self::Cancelled => f.write_str("stopped before this document was read"),
        }
    }
}
impl std::error::Error for FouineError {}

impl From<rusqlite::Error> for FouineError {
    fn from(e: rusqlite::Error) -> Self { Self::Database(e.to_string()) }
}
