//! `HitRelevanceTests.swift` : la pertinence relative d'un résultat, `100 %` au meilleur. Le Rust
//! prend le meilleur dans la liste (le plus négatif) : un score meilleur que lui n'existe pas.
use crate::query::relevance_percentages as pct;

#[test]
fn le_meilleur_vaut_100_et_les_autres_leur_part() { assert_eq!(pct(&[-10.0, -8.6, -8.1, -5.0]), [100, 86, 81, 50]); }

#[test]
fn un_score_nul_ne_dit_rien_donc_vaut_100() {
    assert_eq!(pct(&[0.0, 0.0]), [100, 100]);
    assert!(pct(&[]).is_empty());
}

/// Dans une liste qui classe, une page au score nul ne porte rien de ce qui départage : 0 %.
#[test]
fn un_score_nul_dans_une_liste_qui_classe() { assert_eq!(pct(&[-10.0, 0.0]), [100, 0]); }

#[test]
fn le_pourcentage_reste_borne() {
    assert_eq!(pct(&[-10.0, -20.0])[1], 100, "le meilleur est le plus négatif, jamais plus de 100");
    assert_eq!(pct(&[-10.0, 3.0])[1], 100, "des signes contraires : rien à comparer");
}
