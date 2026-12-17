//! Les noms de tous les fichiers et dossiers de la machine.
//!
//! Pas de trigrammes : les noms repliés de 700 000 entrées tiennent dans une douzaine de Mo, et les
//! relire en entier coûte moins d'une milliseconde par mot. L'index est un fichier plat, mappé en
//! mémoire, refait par un parcours et jamais modifié ; ce qui change entre deux parcours va dans un
//! petit index à part ([`Names::note`]).
mod index;
mod names;
mod search;
mod walk;

pub use index::Index;
pub use names::{NameHit, Names, answer, path_for};
pub use walk::{Plan, Report};

use fouine_core::text;

/// Où se trouve une entrée ; ce qui n'est pas à l'utilisateur passe après.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u8)]
pub enum Class { User = 0, System = 1, Hidden = 2, Cache = 3 }
impl Class {
    fn from_bits(b: u8) -> Self { [Self::User, Self::System, Self::Hidden, Self::Cache][(b & 3) as usize] }
}

/// La forme comparée : sans casse ni accents, « œ » écrit « oe ».
fn key(name: &str) -> String {
    let f = text::fold(&text::plain_letters(name));
    if f.contains(['œ', 'æ']) { f.replace('œ', "oe").replace('æ', "ae") } else { f }
}
