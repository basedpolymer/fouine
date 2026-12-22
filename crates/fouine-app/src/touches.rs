//! Les raccourcis tels que la machine les écrit. Le code et le catalogue disent « Ctrl D », « Shift Ctrl F »,
//! « Alt ← », « Return » ; sur un Mac, c'est ici, et ici seulement, qu'ils deviennent ⌘D, ⇧⌘F, ⌥←, ↩.
//! Rune, lui, reçoit ⌘ là où Linux envoie Ctrl (`Key::Command`).

const MAC: bool = cfg!(target_os = "macos");

/// Une touche montrée seule : dans la barre du bas, au bout d'une ligne de menu.
pub fn touche(k: &str) -> String { if MAC { du_mac(k) } else { k.to_owned() } }

/// Pour les lecteurs d'écran (`shortcut_hint`), qui l'attendent comme le système l'écrit : « Ctrl+Shift+F » ou ⇧⌘F.
pub fn indice(k: &'static str) -> String {
    if !MAC { return k.to_owned() }
    let (mut mods, touche) = k.rsplit_once('+').map_or((vec![], k), |(m, t)| (m.split('+').collect(), t));
    // L'ordre d'Apple : ⌃⌥⇧⌘.
    mods.sort_by_key(|m| ["Alt", "Shift", "Ctrl"].iter().position(|x| x == m));
    mods.into_iter().map(|m| match m { "Alt" => "⌥", "Shift" => "⇧", _ => "⌘" }).chain([if touche == "Return" { "↩" } else { touche }]).collect()
}

/// Les touches nommées dans un texte. « Return » en toutes lettres reste un mot : seule la touche entre
/// parenthèses, après un modificateur ou montrée seule devient ↩.
pub fn du_mac(s: &str) -> String {
    if matches!(s, "Return" | "Entrée") { return "↩".into() }
    const REGLES: [(&str, &str); 13] = [("Shift Ctrl ", "⇧⌘"), ("Maj Ctrl ", "⇧⌘"), ("Ctrl ", "⌘"), ("Alt ", "⌥"), ("⌘Return", "⌘↩"), ("⌘Entrée", "⌘↩"),
        ("(Shift Return)", "(⇧↩)"), ("(Maj Entrée)", "(⇧↩)"), ("(Return)", "(↩)"), ("(Entrée)", "(↩)"), ("Shift Return", "⇧↩"), ("Maj Entrée", "⇧↩"),
        // F1 règle la luminosité d'un Mac : son aide est ⌘?.
        ("F1", "⌘?")];
    REGLES.iter().fold(s.to_owned(), |s, (d, v)| if s.contains(d) { s.replace(d, v) } else { s })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn les_touches_a_la_facon_du_mac() {
        for (a, b) in [("Ctrl D", "⌘D"), ("Shift Ctrl F", "⇧⌘F"), ("Maj Ctrl F", "⇧⌘F"), ("Ctrl Return", "⌘↩"), ("Alt ←", "⌥←"), ("Return", "↩"),
            ("Passage suivant (Entrée)", "Passage suivant (↩)"), ("Settings (Ctrl ,); the guide: F1", "Settings (⌘,); the guide: ⌘?"),
            ("Mot suivant : Ctrl G ; précédent : Maj Ctrl G", "Mot suivant : ⌘G ; précédent : ⇧⌘G"),
            // Un mot de la phrase n'est pas une touche dessinée.
            ("Off, the search starts when you press Return.", "Off, the search starts when you press Return.")] {
            assert_eq!(du_mac(a), b);
        }
    }

    #[test]
    fn ce_que_dit_un_lecteur_d_ecran() {
        let v = ["Ctrl+Shift+F", "Shift+Return", "Ctrl+,", "Return"].map(indice);
        assert_eq!(v, if MAC { ["⇧⌘F", "⇧↩", "⌘,", "↩"] } else { ["Ctrl+Shift+F", "Shift+Return", "Ctrl+,", "Return"] });
    }
}
