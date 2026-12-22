//! Le cœur de Fouine : contrats, index SQLite, requêtes, classement, réglages.
pub mod cite;
pub mod contracts;
pub mod deeplink;
pub mod disk;
pub mod error;
#[cfg(test)]
mod essais;
pub mod local;
#[cfg(target_os = "macos")]
pub mod macos;
pub mod number;
pub mod open;
pub mod paths;
pub mod query;
pub mod reading;
pub mod relpath;
pub mod schema;
pub mod settings;
pub mod store;
pub mod text;
pub mod tool;
pub mod volumes;

pub use contracts::*;
pub use deeplink::DeepLink;
pub use error::{FouineError, Result};
pub use reading::{Page, PageReading};
pub use query::{FacetKey, FuzzyMode, FuzzyScope, Hit, SearchQuery, SearchResults, parser::{QueryError, parse, query}};
pub use settings::Settings;
pub use store::*;
