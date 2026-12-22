//! Les essais de `Tests/FouineMCPTests` de la version Swift, un module par fichier, mêmes données et
//! mêmes attentes. Un écart voulu est dit sur place et noté dans `docs/rust.md`. `ManifestTests` est sans
//! objet : le paquet `.mcpb` de Claude Desktop est celui du Mac. `ClientConfigTests` vit dans
//! `src/clients/tests.rs`, au plus près des fonctions privées qu'il éprouve.
#[path = "../support/mod.rs"]
mod support;

mod budget;
mod chapters;
mod citation_fields;
mod cursor;
mod fallback;
mod framing;
mod golden;
mod lazy_open;
mod link_field;
mod name_channel;
mod network_silence;
mod pagination;
mod query_refusal;
mod read_only;
mod scope;
mod search_honesty;
mod search_parameters;
mod source_parameter;
mod status_honesty;
mod status_probe;
mod stdout_hygiene;
mod tools_list;
mod why_field;
