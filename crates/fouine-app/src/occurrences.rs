//! D'une occurrence à la suivante dans la page, dans l'ordre où on la lit. Pur : la vue fournit
//! les rectangles et retrouve sa cible par `id`.

/// Une occurrence surlignée. `rect` : x, y, largeur, hauteur, origine EN BAS (repère d'une page PDF).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Occurrence { pub rect: [f64; 4], pub id: usize }

/// Le pas d'un curseur dans `n` occurrences : il part de la première (ou de la dernière en
/// reculant) et boucle dans la page. Changer de page est le rôle des flèches de passage : un
/// curseur qui le ferait seul perdrait la page trouvée.
pub fn pas(n: usize, ici: Option<usize>, sens: isize) -> Option<usize> {
    if n == 0 { return None }
    Some(match ici.filter(|i| *i < n) { Some(i) => (i as isize + sens).rem_euclid(n as isize) as usize, None if sens >= 0 => 0, None => n - 1 })
}

/// Vers les occurrences d'un seul terme : la prochaine après le curseur, où qu'il soit, puis la première.
/// `termes` : le terme de chaque occurrence de la page, dans l'ordre de lecture.
pub fn vers(termes: &[usize], ici: Option<usize>, terme: usize) -> Option<usize> {
    let apres = ici.map_or(0, |i| i + 1);
    let mut siennes = (0..termes.len()).filter(|k| termes[*k] == terme);
    siennes.clone().find(|k| *k >= apres).or_else(|| siennes.next())
}

/// Combien d'occurrences a chaque terme présent, dans l'ordre tapé, et le rang du curseur parmi les siennes.
pub fn comptes(termes: &[usize], ici: Option<usize>) -> Vec<(usize, usize, Option<usize>)> {
    let mut v: Vec<(usize, usize, Option<usize>)> = vec![];
    for (k, t) in termes.iter().enumerate() {
        let i = v.iter().position(|x| x.0 == *t).unwrap_or_else(|| { v.push((*t, 0, None)); v.len() - 1 });
        v[i].1 += 1;
        if ici == Some(k) { v[i].2 = Some(v[i].1); }
    }
    v.sort_by_key(|x| x.0);
    v
}

/// Haut vers bas, puis gauche vers droite. Trier par hauteur seule ne suffit pas : « Azote » monte
/// plus haut que « azote » sur la même ligne. Un rectangle rejoint la ligne ouverte tant que son
/// milieu reste au-dessus du bas de celui qui l'a ouverte.
pub fn ordre_de_lecture(v: Vec<Occurrence>, rotation: i32) -> Vec<Occurrence> {
    let tour = rotation.rem_euclid(360);
    let mut places: Vec<(usize, [f64; 4], Occurrence)> = v.into_iter().enumerate().map(|(i, o)| (i, affiche(o.rect, tour), o)).collect();
    let haut = |r: &[f64; 4]| r[1] + r[3];
    places.sort_by(|a, b| haut(&b.1).total_cmp(&haut(&a.1)).then(a.1[0].total_cmp(&b.1[0])).then(a.0.cmp(&b.0)));
    let mut lignes: Vec<Vec<(usize, [f64; 4], Occurrence)>> = vec![];
    let mut plancher = f64::INFINITY;
    for p in places {
        let milieu = p.1[1] + p.1[3] / 2.;
        match lignes.last_mut() {
            Some(l) if milieu >= plancher => l.push(p),
            _ => { plancher = p.1[1]; lignes.push(vec![p]); }
        }
    }
    lignes.into_iter().flat_map(|mut l| { l.sort_by(|a, b| a.1[0].total_cmp(&b.1[0]).then(a.0.cmp(&b.0))); l.into_iter().map(|p| p.2) }).collect()
}

/// Le rectangle tel que la page tournée le montre, même repère. Seul l'ordre en sort : une
/// translation ne le change pas.
fn affiche([x, y, w, h]: [f64; 4], tour: i32) -> [f64; 4] {
    match tour {
        90 => [y, -(x + w), h, w],
        180 => [-(x + w), -(y + h), w, h],
        270 => [-(y + h), x, h, w],
        _ => [x, y, w, h],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn o(id: usize, x: f64, y: f64, h: f64) -> Occurrence { Occurrence { rect: [x, y, 40., h], id } }

    fn ids(v: Vec<Occurrence>, rotation: i32) -> Vec<usize> { ordre_de_lecture(v, rotation).iter().map(|o| o.id).collect() }

    #[test]
    fn deux_lignes_trois_colonnes_dans_le_desordre() {
        // Sur la première ligne, un mot en capitales monte plus haut sans passer devant son voisin de gauche.
        let v = vec![o(5, 450., 680., 12.), o(1, 250., 700., 15.), o(3, 50., 680., 12.), o(2, 450., 700., 12.), o(0, 50., 700., 12.), o(4, 250., 681., 12.)];
        assert_eq!(ids(v, 0), [0, 1, 2, 3, 4, 5]);
    }

    #[test]
    fn une_page_tournee_se_lit_dans_son_sens() {
        let v = vec![o(0, 50., 700., 20.), o(1, 300., 700., 20.), o(2, 50., 400., 20.), o(3, 300., 400., 20.)];
        for (rotation, ordre) in [(0, [0, 1, 2, 3]), (90, [2, 0, 3, 1]), (180, [3, 2, 1, 0]), (270, [1, 3, 0, 2]), (-90, [1, 3, 0, 2]), (450, [2, 0, 3, 1])] {
            let mut melange = v.clone();
            melange.reverse();
            assert_eq!(ids(melange, rotation), ordre, "{rotation}");
        }
    }

    #[test]
    fn un_compte_par_terme_et_le_chemin_vers_chacun() {
        let page = [1, 0, 1, 2, 0, 1];
        assert_eq!(comptes(&page, None), [(0, 2, None), (1, 3, None), (2, 1, None)]);
        assert_eq!(comptes(&page, Some(2)), [(0, 2, None), (1, 3, Some(2)), (2, 1, None)]);
        // La prochaine de CE terme, d'où qu'on parte, et la première après la dernière.
        assert_eq!([None, Some(0), Some(2), Some(5)].map(|i| vers(&page, i, 1)), [Some(0), Some(2), Some(5), Some(0)]);
        assert_eq!((vers(&page, Some(3), 0), vers(&page, Some(4), 0), vers(&page, None, 7)), (Some(4), Some(1), None));
    }

    #[test]
    fn le_curseur_boucle_dans_la_page() {
        let mut ici = pas(3, None, 1);
        let mut vus = vec![];
        for _ in 0..3 { ici = pas(3, ici, 1); vus.push(ici.unwrap()); }
        assert_eq!(vus, [1, 2, 0]);
        assert_eq!(pas(3, Some(0), -1), Some(2));
        assert_eq!((pas(3, None, -1), pas(3, Some(7), 1)), (Some(2), Some(0)));
        assert_eq!(pas(0, None, 1), None);
    }
}
