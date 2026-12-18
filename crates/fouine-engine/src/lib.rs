//! La reconnaissance vue du côté qui la demande : quels modèles sont là, et deux processus à part,
//! `fouine-ocr` et `fouine-speech`. Ils tiennent seuls les bibliothèques de la carte graphique et ne
//! reçoivent que des pixels et des échantillons : ni chemin, ni base. Les quitter rend la mémoire.
mod link;
pub mod machine;
pub mod models;
mod ocr;
mod speech;

pub use link::{Answered, program};
pub use ocr::{MIN_CONFIDENCE, Ocr, PageRequest, assemble, ocr_stand_in};
pub use speech::{Heard, Speech, SpeechRequest, Word, canonical_language, paragraphs, quietest};
