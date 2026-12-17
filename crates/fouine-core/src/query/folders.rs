//! Un dossier demandé doit exister : une faute de frappe rendrait « aucun résultat ».
use super::parser::QueryError;

/// Remplace chaque étiquette par celle de la racine (la casse seule est pardonnée).
pub fn resolve(asked: &[String], known: &[String]) -> Result<Vec<String>, QueryError> {
    if known.is_empty() { return Ok(asked.to_vec()) }
    asked.iter().map(|a| {
        known.iter().find(|k| k.to_lowercase() == a.to_lowercase()).cloned().ok_or_else(|| {
            let mut known = known.to_vec();
            known.sort();
            QueryError::UnknownFolder { asked: a.clone(), known }
        })
    }).collect()
}
