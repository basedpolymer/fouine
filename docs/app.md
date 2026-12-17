# L'application (`crates/fouine-app`)

Rune, figé à un commit ; tout ce qui en dépend reste dans cette caisse. `moteur.rs` : les fils qui
lisent l'index, seule la dernière demande compte. `pdf.rs` : le fil qui dessine. `etat.rs` : les
gestes. `vue.rs` : l'écran. `surligne.rs` : retrouver sur la page les mots que le moteur a marqués.

Voir sans écran : `fouine-app mots cherchés --realtime --snap a.png --at 3 --size 1600x900`.
Polices sous licence OFL, dans `polices/`.
