//! Les lignes d'une page lue par Fouine, remises sur l'encre. L'index ne garde de chacune qu'un rectangle droit :
//! sur une page scannée de travers il prend aussi la ligne d'à côté, et le détecteur l'entoure d'une marge. Tout
//! se retrouve ici, à l'affichage : rien à relire, rien à ranger de plus.
use fouine_core::OcrLine;

/// Milieu, début, longueur et hauteur d'une ligne, en 612es de la largeur de la page, depuis le haut.
#[derive(Clone, Copy)]
struct Ligne { y: f64, x: f64, w: f64, h: f64 }
impl Ligne {
    fn milieu(&self, x: f64, pente: f64) -> f64 { self.y + pente * (x - self.x - self.w / 2.) }
    /// Sans ce que la pente y ajoute : un rectangle droit est d'autant plus haut que la ligne est longue.
    fn haut(&self, pente: f64) -> f64 { (self.h - pente.abs() * self.w).max(0.4 * self.h) }
}
fn mediane(mut v: Vec<f64>) -> Option<f64> { v.sort_by(f64::total_cmp); v.get(v.len() / 2).copied() }

/// Chaque mot dans la hauteur de sa ligne, là où elle passe, et sans la marge du détecteur au premier et au dernier :
/// le surlignage y commençait une demi-lettre avant le mot. Une ligne debout garde ses boîtes.
pub fn recale(lignes: &[OcrLine], taille: (f32, f32)) -> Vec<OcrLine> {
    let mut lignes = lignes.to_vec();
    let k = 612. * f64::from(taille.1 / taille.0);
    let droite = |l: &OcrLine| !l.words.is_empty() && l.words.iter().all(|m| m.h == l.h && m.y == l.y);
    let place = |l: &OcrLine| Ligne { y: (1. - l.y - l.h / 2.) * k, x: l.x * 612., w: l.w * 612., h: l.h * k };
    let pente = pente(lignes.iter().filter(|l| droite(l)).map(place).collect());
    for l in lignes.iter_mut().filter(|l| droite(l)) {
        let p = place(l);
        let haut = p.haut(pente);
        for m in &mut l.words {
            m.h = haut / k;
            m.y = 1. - p.milieu((m.x + m.w / 2.) * 612., pente) / k - m.h / 2.;
        }
        // Mesuré contre l'encre de 129 pages, en hauteurs de ligne.
        if let Some(m) = l.words.first_mut() { let marge = (0.155 * haut / 612.).min(m.w / 4.); m.x += marge; m.w -= marge; }
        if let Some(m) = l.words.last_mut() { m.w -= (0.085 * haut / 612.).min(m.w / 4.); }
    }
    lignes
}

/// De combien les lignes descendent vers la droite ; zéro si elles ne se marchent pas dessus, ou au moindre doute.
fn pente(mut v: Vec<Ligne>) -> f64 {
    v.retain(|l| l.w > 40.);
    v.sort_by(|a, b| a.y.total_cmp(&b.y));
    // Les hauteurs disent combien : une ligne longue y gagne plus qu'une courte.
    let pentes: Vec<f64> = v.iter().enumerate().flat_map(|(i, a)| v[..i].iter().filter(|b| (a.w - b.w).abs() > 120.).map(|b| (a.h - b.h) / (a.w - b.w))).collect();
    if pentes.len() < 16 { return 0. }
    let Some(dite) = mediane(pentes).filter(|p| (0.004..0.045).contains(p)) else { return 0. };
    // Deux lignes voisines, et le milieu de ce qu'elles ont en commun.
    let voisines: Vec<(Ligne, Ligne, f64)> = v.iter().enumerate().filter_map(|(i, a)| v[i + 1..].iter().take(7).find_map(|b| {
        let (x0, x1) = (a.x.max(b.x), (a.x + a.w).min(b.x + b.w));
        (x1 - x0 >= 0.5 * a.w.min(b.w)).then_some((*a, *b, (x0 + x1) / 2.))
    })).collect();
    if voisines.len() < 5 { return 0. }
    let ecart = |(a, b, x): &(Ligne, Ligne, f64), p: f64| b.milieu(*x, p) - a.milieu(*x, p);
    // Les marges disent le sens : à la bonne pente, le plus de débuts et de fins de ligne sont d'aplomb.
    let aplomb = |p: f64| [0., 1.].iter().map(|bord| {
        let mut x: Vec<f64> = v.iter().map(|l| l.x + bord * l.w + p * l.y).collect();
        x.sort_by(f64::total_cmp);
        let mut j = 0;
        x.iter().enumerate().map(|(i, a)| { while a - x[j] > 1.6 { j += 1; } i - j }).sum::<usize>()
    }).sum::<usize>();
    // La part de hauteur que deux longues lignes voisines se disputent, et l'inégalité des interlignes.
    let dispute = |p: f64| mediane(voisines.iter().filter(|(a, b, _)| a.w.min(b.w) > 120.)
        .map(|t| { let (a, b) = (t.0.haut(p), t.1.haut(p)); ((a + b) / 2. - ecart(t, p)) / a.min(b) }).collect()).unwrap_or(-1.);
    let inegal = |p: f64| {
        let m = mediane(voisines.iter().map(|t| ecart(t, p).abs()).collect()).unwrap_or(0.);
        voisines.iter().map(|t| (ecart(t, p).abs(), (t.0.x + t.0.w / 2. - t.1.x - t.1.w / 2.).abs()))
            .filter(|(e, _)| *e < 1.6 * m).map(|(e, decale)| ((e - m).abs() / m).min(0.6) * decale).sum::<f64>()
    };
    let essais = [-1., 1.].into_iter().flat_map(|sens| (5..16_i32).map(move |n| (sens * f64::from(n) / 10. * dite, -(n - 10).abs())));
    let Some((n, _, p)) = essais.map(|(p, pres)| (aplomb(p), pres, p)).max_by(|a, b| (a.0, a.1).cmp(&(b.0, b.1)).then(a.2.total_cmp(&b.2))) else { return 0. };
    let sure = n as f64 > 1.05 * aplomb(0.) as f64 && dispute(0.) > 0.05 && dispute(p) < dispute(0.) - 0.1 && inegal(p) <= inegal(-p);
    if sure { p } else { 0. }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fouine_core::WordBox;

    /// Une page de 612 sur 792, ses lignes tous les 14 points, hautes de 12, penchées de `p` ; une sur trois est courte.
    fn page(p: f64) -> Vec<OcrLine> {
        (0..30).map(|i| {
            let (y, w) = (80. + 14. * f64::from(i), if i % 3 == 2 { 140. } else { 420. });
            let (x, h) = (90. - p * y, 12. + p.abs() * w);
            // Le premier mot, le dernier et un au milieu ; la base compte depuis le bas.
            let bas = 1. - (y + p * w / 2. + h / 2.) / 792.;
            let words = [0., w / 2. - 20., w - 40.].map(|d| WordBox { x: (x + d) / 612., y: bas, w: 40. / 612., h: h / 792. }).to_vec();
            OcrLine { text: "un deux trois".into(), x: x / 612., y: bas, w: w / 612., h: h / 792., confidence: 1., words }
        }).collect()
    }

    #[test]
    fn une_page_de_travers_se_redresse() {
        for p in [0.02, -0.02, 0.012] {
            let l = page(p);
            let r = recale(&l, (612., 792.));
            for (i, l) in r.iter().enumerate() {
                let (y, w) = (80. + 14. * i as f64, if i % 3 == 2 { 140. } else { 420. });
                for (m, d) in l.words.iter().zip([20., w / 2., w - 20.]) {
                    let milieu = (1. - m.y - m.h / 2.) * 792.;
                    assert!((milieu - y - p * d).abs() < 1.2 && (m.h * 792. - 12.).abs() < 1.5, "pente {p}, ligne {i} : {milieu} pour {}, haut {}", y + p * d, m.h * 792.);
                }
            }
        }
    }

    #[test]
    fn une_page_droite_ne_perd_que_la_marge() {
        let l = page(0.);
        for (a, b) in l.iter().zip(recale(&l, (612., 792.))) {
            let (a, b) = (&a.words, &b.words);
            assert!(a.iter().zip(b).all(|(a, b)| (a.y - b.y).abs() < 1e-9 && (a.h - b.h).abs() < 1e-9) && (a[1].x, a[1].w) == (b[1].x, b[1].w));
            assert!(((b[0].x - a[0].x) * 612. - 1.86).abs() < 0.01 && ((a[2].w - b[2].w) * 612. - 1.02).abs() < 0.01 && a[2].x == b[2].x);
        }
        // Une ligne debout : ses mots n'ont pas sa hauteur.
        let mut debout = l[0].clone();
        debout.h = 0.4;
        assert_eq!(recale(std::slice::from_ref(&debout), (612., 792.))[0], debout);
    }
}
