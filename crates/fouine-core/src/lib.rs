//! Le cœur de Fouine : contrats, index SQLite, requêtes, classement, réglages.
pub mod contracts;
pub mod error;
pub mod paths;
pub mod relpath;
pub mod schema;
pub mod store;
pub mod text;
pub mod volumes;

pub use contracts::*;
pub use error::{FouineError, Result};
pub use store::*;
