//! Le cœur de Fouine : contrats, index SQLite, requêtes, classement, réglages.
pub mod cite;
pub mod contracts;
pub mod deeplink;
pub mod error;
pub mod paths;
pub mod query;
pub mod reading;
pub mod relpath;
pub mod schema;
pub mod store;
pub mod text;
pub mod volumes;

pub use contracts::*;
pub use deeplink::DeepLink;
pub use error::{FouineError, Result};
pub use reading::{Page, PageReading};
pub use query::{FacetKey, FuzzyMode, FuzzyScope, Hit, SearchQuery, SearchResults, parser::{QueryError, parse, query}};
pub use store::*;
