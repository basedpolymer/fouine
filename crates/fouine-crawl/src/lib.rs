//! Parcourir les dossiers : ce qui s'indexe, ce qui ne se lit jamais, ce qui a bougé.
mod crawl;
pub mod exclusions;
pub mod ignore;
pub mod policy;
mod walk;
mod watch;
mod why;

pub use crawl::{Crawler, NOT_ALLOWED, NOT_DOWNLOADED, RootCrawl, owner};
pub use exclusions::Rule;
pub use ignore::{IgnoreRules, RuleSource, StoredRules};
pub use walk::{Counts, Found, Scan, Walked, mounts_below, spread};
pub use watch::{Batch, Watcher};
pub use why::{Verdict, why};
