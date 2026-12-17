//! Ce qui se fait quand il n'y a plus rien à indexer.
use crate::state::Daemon;

/// ICI se branchent la reconnaissance des scans et la transcription. Contrat :
/// - appelé par le fil `passe`, à basse priorité, aucune passe en cours ni en attente ;
/// - fait UN lot (`agent.ocrBudgetMinutes` au plus), prend le verrou avec `LockRole::Daemon` et le rend ;
/// - n'ouvre pas de lot sur batterie, en économie d'énergie ou machine chaude, selon `agent.requireAC`,
///   `agent.pauseOnLowPower` et `agent.pauseOnThermal` ;
/// - s'arrête à la page près dès que `stop` : un fichier qui change passe devant ;
/// - raconte par [`Daemon::update`] (une phase de plus dans `protocol::Phase`), puis remet `ocr_queue` ;
/// - rend vrai s'il reste du travail ; faux endort le fil jusqu'au prochain tour (`agent.pollSeconds`).
pub(crate) fn work(_daemon: &Daemon, _stop: &dyn Fn() -> bool) -> bool { false }
