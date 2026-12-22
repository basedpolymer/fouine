//! La mise à jour automatique : le service `fouined`, tenu par systemd ou par launchd. L'application le lit,
//! l'allume par `fouine daemon install` (la commande, rangée avec elle), l'éteint, le relance. Rien ici ne
//! bloque la fenêtre : tout passe par le fil des dossiers.
use crate::sante::Service;
use std::path::PathBuf;
use std::process::Command;

/// Un programme de Fouine : à côté de celui-ci, ou dans `../lib/fouine`. Dans le paquet d'un Mac, `Contents/Helpers`
/// passe d'abord : sur un disque insensible à la casse, « fouine » à côté de `Contents/MacOS/Fouine`, c'est lui-même.
pub fn programme(nom: &str) -> Option<PathBuf> {
    let ici = std::env::current_exe().ok()?.canonicalize().ok()?;
    let d = ici.parent()?;
    let lieux = if d.ends_with("Contents/MacOS") { vec![d.with_file_name("Helpers")] } else { vec![d.to_path_buf(), d.join("../lib/fouine")] };
    lieux.into_iter().map(|d| d.join(nom)).find(|p| p.is_file())
}

/// La commande `fouine`.
fn commande() -> Result<PathBuf, String> { programme("fouine").ok_or_else(|| t!("The fouine command is missing from this installation of Fouine.").into()) }

fn lance(c: &mut Command) -> Result<(), String> {
    let o = c.output().map_err(|e| e.to_string())?;
    if o.status.success() { return Ok(()) }
    let dit = String::from_utf8_lossy(&o.stderr);
    Err(dit.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("").trim().trim_start_matches("fouine: ").to_owned())
}

/// Écrit le service, le lance avec la session, et le démarre.
pub fn allume() -> Result<(), String> { lance(Command::new(commande()?).args(["daemon", "install"])) }

#[cfg(target_os = "macos")]
pub use launchd::*;
#[cfg(not(target_os = "macos"))]
pub use systemd::*;

/// `fouine daemon` sait tout de launchd : l'application ne fait que le lui demander.
#[cfg(target_os = "macos")]
mod launchd {
    use super::*;
    pub fn etat() -> Service {
        let Some(c) = programme("fouine") else { return Service::Inconnu };
        let v = Command::new(c).args(["daemon", "status", "--json"]).output().ok().and_then(|o| serde_json::from_slice::<serde_json::Value>(&o.stdout).ok());
        match v.and_then(|v| v["installed"].as_bool()) { Some(true) => Service::Active, Some(false) => Service::Absent, None => Service::Inconnu }
    }
    pub fn eteint() -> Result<(), String> { lance(Command::new(commande()?).args(["daemon", "uninstall"])) }
    /// Installer de nouveau réécrit le service et le redémarre.
    pub fn relance() -> Result<(), String> { allume() }
}

#[cfg(not(target_os = "macos"))]
mod systemd {
    use super::*;
    const UNITE: &str = "fouined.service";

    /// Ce que systemd en dit.
    pub fn etat() -> Service {
        match Command::new("systemctl").args(["--user", "is-enabled", UNITE]).output() {
            Ok(o) => lit(&String::from_utf8_lossy(&o.stdout), &String::from_utf8_lossy(&o.stderr)),
            Err(_) => Service::Inconnu,
        }
    }

    /// La réponse de `systemctl --user is-enabled`.
    fn lit(sortie: &str, erreur: &str) -> Service {
        match sortie.trim() {
            "enabled" | "enabled-runtime" | "linked" | "linked-runtime" | "static" | "indirect" | "alias" => Service::Active,
            "disabled" | "masked" | "masked-runtime" => Service::Desactive,
            "not-found" => Service::Absent,
            // Sans gestionnaire de session (« Failed to connect to user scope bus… ») : on ne sait pas.
            _ if erreur.contains("Failed to connect") => Service::Inconnu,
            _ if erreur.contains("No such file") || erreur.contains("not found") || erreur.contains("does not exist") => Service::Absent,
            _ => Service::Inconnu,
        }
    }

    /// L'unité écrite par `fouine daemon install` s'en va ; celle d'un paquet est seulement désactivée.
    pub fn eteint() -> Result<(), String> {
        let config = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()).map_or_else(|| fouine_core::paths::home().join(".config"), PathBuf::from);
        if config.join("systemd/user").join(UNITE).is_file() { lance(Command::new(commande()?).args(["daemon", "uninstall"])) }
        else { lance(Command::new("systemctl").args(["--user", "disable", "--now", UNITE])) }
    }

    pub fn relance() -> Result<(), String> { lance(Command::new("systemctl").args(["--user", "restart", UNITE])) }

    #[cfg(test)]
    mod tests {
        use super::*;
        #[test]
        fn ce_que_dit_systemctl() {
            assert_eq!(lit("enabled\n", ""), Service::Active);
            assert_eq!(lit("disabled\n", ""), Service::Desactive);
            assert_eq!(lit("", "Failed to connect to user scope bus via local transport: No such file or directory"), Service::Inconnu);
            assert_eq!(lit("not-found\n", ""), Service::Absent);
            assert_eq!(lit("", "Failed to get unit file state for fouined.service: No such file or directory"), Service::Absent);
            // Pas de session systemd : on ne sait pas.
            assert_eq!(lit("", "Failed to connect to bus: No medium found"), Service::Inconnu);
        }
    }
}
