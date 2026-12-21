//! Un dossier ou un type de fichier demandé doit exister : une faute de frappe rendrait « aucun
//! résultat ».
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

/// Les types demandés s'additionnent : un seul présent suffit.
pub fn check_extensions(asked: &[String], known: &[String]) -> Result<(), QueryError> {
    let present = |a: &String| known.iter().any(|k| k.eq_ignore_ascii_case(a));
    if asked.is_empty() || known.is_empty() || asked.iter().any(present) { return Ok(()) }
    Err(QueryError::UnknownExtension { asked: asked[0].clone(), known: known.iter().take(NAMED_EXTENSIONS).cloned().collect() })
}

/// Types cités par le refus, les plus fréquents : un dossier personnel en a des centaines.
const NAMED_EXTENSIONS: usize = 20;
