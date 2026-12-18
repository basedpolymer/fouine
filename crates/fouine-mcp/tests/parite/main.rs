//! Les essais de `Tests/FouineMCPTests` de la version Swift, un module par fichier, mêmes données et
//! mêmes attentes. Un écart voulu est dit sur place et noté dans `docs/rust.md`.
#[path = "../support/mod.rs"]
mod support;

mod budget;
mod cursor;
mod fallback;
mod framing;
mod golden;
mod lazy_open;
