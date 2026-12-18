//! La mise à jour automatique, c'est le service `fouined` de systemd. L'application le lit, l'allume
//! par `fouine daemon install` (la commande, rangée à côté d'elle), l'éteint, le relance. Rien ici ne
//! bloque la fenêtre : tout passe par le fil des dossiers.
use crate::sante::Service;
use std::path::PathBuf;
use std::process::Command;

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

/// La commande `fouine`, à côté de ce programme.
fn commande() -> Result<PathBuf, String> {
    let p = std::env::current_exe().map_err(|e| e.to_string())?.with_file_name("fouine");
    if p.is_file() { Ok(p) } else { Err(t!("The fouine command is missing next to Fouine: {path}", path = p.display())) }
}

fn lance(c: &mut Command) -> Result<(), String> {
    let o = c.output().map_err(|e| e.to_string())?;
    if o.status.success() { return Ok(()) }
    let dit = String::from_utf8_lossy(&o.stderr);
    Err(dit.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("").trim().trim_start_matches("fouine: ").to_owned())
}

/// Écrit l'unité, la lance avec la session, et la démarre.
pub fn allume() -> Result<(), String> { lance(Command::new(commande()?).args(["daemon", "install"])) }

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
