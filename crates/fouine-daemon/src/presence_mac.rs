//! Quelqu'un se sert-il de ce Mac ? Le temps depuis le dernier geste (IOKit), et ce qui retient
//! l'extinction de l'écran : une vidéo garde l'ordinateur occupé, comme sous Linux. Ni fenêtre
//! d'autorisation, ni lien avec le serveur de fenêtres : un LaunchAgent le peut.
use fouine_engine::machine::mac;
use std::time::Duration;

const AWAY_AFTER: Duration = Duration::from_secs(120);

pub(crate) struct Presence;

impl Presence {
    pub fn start() -> Self { Self }

    /// `Some(true)` : quelqu'un est là. `None` : rien ne le dit. Quelques microsecondes : à chaque page.
    pub fn in_use(&self) -> Option<bool> { judge(mac::since_last_input(), mac::display_kept_on()) }

    /// D'où vient la réponse, pour le journal.
    pub fn source(&self) -> &'static str { "last input, display" }
}

fn judge(idle: Option<Duration>, display_kept_on: Option<bool>) -> Option<bool> {
    let touched = idle.map(|d| d < AWAY_AFTER);
    if touched == Some(true) || display_kept_on == Some(true) { return Some(true) }
    touched.or(display_kept_on)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn un_geste_recent_ou_une_video() {
        let s = |n| Some(Duration::from_secs(n));
        assert_eq!(judge(s(5), Some(false)), Some(true));
        assert_eq!(judge(s(600), Some(true)), Some(true), "une vidéo, sans personne au clavier");
        assert_eq!(judge(s(600), Some(false)), Some(false));
        assert_eq!(judge(s(600), None), Some(false));
        assert_eq!(judge(None, None), None, "une sonde muette ne bloque rien");
        assert!(Presence::start().in_use().is_some(), "ce Mac répond");
    }
}
