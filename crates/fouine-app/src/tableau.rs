//! Une feuille de calcul, dessinée en tableau : des colonnes de même largeur sur toutes ses pages, les
//! nombres à droite, l'en-tête en haut de chaque page.
use crate::moteur::Doc;
use crate::surligne::Formes;
use crate::theme::{self, Theme};
use crate::vue::mot;
use fouine_core::{Chapter, number::Decimal};
use fouine_extract::{BREAK, HIDDEN, SKIPPED};
use rune::tok::TextStyle;
use rune::{Align, Color, El, SpanStyle, TextHighlight, col, el, row};
use std::borrow::Cow;
use std::ops::Range;
use std::sync::{Arc, Mutex};

/// Une rangée d'une ligne, le blanc de chaque côté d'une cellule, et la largeur où un texte passe à la ligne.
const HAUT: f32 = 26.;
const BLANC: f32 = 9.;
const PLEINE: f32 = 330.;
/// Le bord du papier.
pub const MARGE: f32 = 22.;
/// À partir d'ici, une feuille est assez longue pour qu'un numéro de rangée aide à s'y retrouver.
const LONGUE: usize = 40;

#[derive(Debug, Default)]
struct Colonne { /// Le plus long texte qui doit y tenir.
    texte: String, titre: String, nombres: bool }

/// Une feuille du classeur, mesurée sur toutes ses pages.
#[derive(Debug)]
pub struct Feuille {
    /// Les rangs de ses pages dans le document, et combien de rangées précèdent chacune.
    pages: Range<usize>, avant: Vec<usize>,
    nom: Option<String>, colonnes: Vec<Colonne>,
    /// La rangée des titres, sur la première page, et ses cellules.
    entete: Option<(usize, Vec<String>)>,
    numeros: bool,
    mesures: Mutex<Option<Arc<Mesures>>>,
}

/// Les largeurs à un zoom : de chaque colonne, et des caractères d'un nombre.
#[derive(Debug)]
struct Mesures { zoom: f32, colonnes: Vec<f32>, signes: [f32; 128] }
const SIGNES: &str = "0123456789,.-+E%:/ ";
fn mesure(s: &str, police: TextStyle) -> f32 { if s.is_empty() { 0. } else { rune::text::measure(s, &[], police, None).0 } }
impl Mesures {
    /// La largeur d'un texte. Celle d'un nombre est la somme de ses signes, aucun ne se rapproche du
    /// suivant : une page en tient des centaines.
    fn large(&self, s: &str) -> f32 { if s.bytes().all(|b| SIGNES.as_bytes().contains(&b)) { s.bytes().map(|b| self.signes[usize::from(b)]).sum() } else { mesure(s, Feuille::police(self.zoom)) } }
}

/// Ce qu'une cellule montre, sans la valeur que son format cache.
fn montre(cellule: &str) -> &str { cellule.split(HIDDEN).next().unwrap_or(cellule).trim_end() }
/// Un nombre, une date, une heure, un montant : ce qu'un tableur range à droite.
fn chiffree(cellule: &str) -> bool {
    if cellule.contains(HIDDEN) || Decimal::parse(cellule).is_some() { return true; }
    cellule.starts_with(|c: char| c.is_ascii_digit() || "-+€$£(".contains(c)) && cellule.contains(|c: char| c.is_ascii_digit())
        && cellule.chars().all(|c| c.is_ascii_digit() || c.is_whitespace() || ",.:/+-%E€$£()".contains(c))
}

impl Feuille {
    /// Les feuilles d'un document : une par chapitre, une seule pour un csv. `lue` : une page qui n'est pas
    /// d'une feuille (le texte d'une image du classeur) reste un texte.
    pub fn toutes(pages: &[(u32, Arc<str>)], chapitres: &[Chapter], lue: impl Fn(u32) -> bool) -> Vec<Self> {
        let mut out: Vec<Self> = vec![];
        let mut i = 0;
        while i < pages.len() {
            if lue(pages[i].0) { i += 1; continue; }
            let suite = pages[i + 1..].iter().take_while(|p| !lue(p.0) && !chapitres.iter().any(|c| c.page == p.0)).count();
            let nom = chapitres.iter().find(|c| c.page == pages[i].0).map(|c| c.title.clone()).filter(|_| chapitres.len() > 1);
            out.push(Self::de(&pages[i..=i + suite], i, nom));
            i += suite + 1;
        }
        out
    }

    fn de(pages: &[(u32, Arc<str>)], debut: usize, nom: Option<String>) -> Self {
        let (mut avant, mut rangees, mut numeros) = (vec![], 0, true);
        for (_, texte) in pages {
            avant.push(rangees);
            rangees += texte.lines().count();
            numeros &= !texte.contains(SKIPPED);
        }
        let haut: Vec<Vec<&str>> = pages[0].1.lines().take(24).map(|l| l.split('\t').collect()).collect();
        let entete = entete(&haut);

        #[derive(Default)]
        struct Vue<'a> { serre: (usize, &'a str), libre: (usize, &'a str), nombres: usize, textes: usize, libres: usize }
        let mut vues: Vec<Vue> = vec![];
        let lignes = pages.iter().flat_map(|p| p.1.lines()).enumerate().filter(|(r, _)| entete != Some(*r));
        for (_, ligne) in lignes {
            let mut cellules = ligne.split('\t').enumerate().peekable();
            while let Some((c, cellule)) = cellules.next() {
                if vues.len() <= c { vues.push(Vue::default()); }
                if cellule.is_empty() { continue; }
                let (v, nombre) = (&mut vues[c], chiffree(cellule));
                if nombre { v.nombres += 1; } else { v.textes += 1; }
                // Un texte devant une cellule vide déborde sur elle, comme dans un tableur.
                let libre = !nombre && cellules.peek().is_none_or(|x| x.1.is_empty());
                v.libres += usize::from(libre);
                let place = if libre { &mut v.libre } else { &mut v.serre };
                if cellule.len() > place.0 { let n = montre(cellule).split(BREAK).map(|l| l.chars().count()).max().unwrap_or(0); if n > place.0 { *place = (n, cellule); } }
            }
        }
        let entete = entete.map(|r| (r, haut[r].iter().map(|c| montre(c).replace(BREAK, " ")).collect::<Vec<_>>()));
        let n = vues.len().max(entete.as_ref().map_or(0, |e| e.1.len()));
        vues.resize_with(n, Vue::default);
        let colonnes = vues.iter().enumerate().map(|(c, v)| {
            // Une phrase seule au-dessus des nombres n'élargit pas leur colonne ; une colonne de phrases, si.
            let large = if v.libres * 2 >= v.nombres + v.textes && v.libre.0 > v.serre.0 { v.libre.1 } else { v.serre.1 };
            let titre = entete.as_ref().and_then(|e| e.1.get(c)).map_or("", String::as_str);
            Colonne {
                texte: montre(large).split(BREAK).max_by_key(|l| l.chars().count()).unwrap_or_default().to_owned(),
                titre: titre.to_owned(),
                nombres: v.nombres > v.textes,
            }
        }).collect();
        Self { pages: debut..debut + pages.len(), avant, nom, colonnes, entete, numeros: numeros && rangees > LONGUE, mesures: Mutex::default() }
    }

    fn police(zoom: f32) -> TextStyle { TextStyle { size: theme::CORPS.size * zoom, line_height: theme::CORPS.line_height * zoom, ..theme::CORPS } }
    fn gras(zoom: f32) -> TextStyle { TextStyle { size: theme::PETIT_FORT.size * zoom, line_height: theme::PETIT_FORT.line_height * zoom, ..theme::PETIT_FORT } }

    fn mesures(&self, zoom: f32) -> Arc<Mesures> {
        let mut g = self.mesures.lock().expect("mesures");
        if let Some(m) = g.as_ref().filter(|m| m.zoom == zoom) { return m.clone(); }
        // Un titre passe à la ligne, trois fois à peu près, sans couper un mot.
        let titre = |t: &str| t.split_whitespace().map(|m| mesure(m, Self::gras(zoom))).fold(mesure(t, Self::gras(zoom)) * 0.4, f32::max);
        // Seule, une colonne de texte prend la page.
        let pleine = if self.colonnes.len() == 1 { 2.2 * PLEINE } else { PLEINE } * zoom;
        // Une colonne vide garde sa place, étroite.
        let colonnes = self.colonnes.iter().map(|c| if c.texte.is_empty() && c.titre.is_empty() { (2. * BLANC * zoom).ceil() }
            else { (mesure(&c.texte, Self::police(zoom)).max(titre(&c.titre)).clamp(16. * zoom, pleine) + 2. * BLANC * zoom + 1.).ceil() }).collect();
        let mut signes = [0.; 128];
        for b in SIGNES.bytes() { signes[usize::from(b)] = mesure(&char::from(b).to_string().repeat(32), Self::police(zoom)) / 32.; }
        g.insert(Arc::new(Mesures { zoom, colonnes, signes })).clone()
    }
    /// La place des numéros de rangée.
    fn marge(&self, zoom: f32) -> f32 {
        if !self.numeros { return 0.; }
        let n = self.avant.last().copied().unwrap_or(0) + 1_000;
        ((n.ilog10() + 1) as f32 * 8. * zoom + 2. * BLANC * zoom).ceil()
    }
    /// La largeur du tableau, papier compris.
    pub fn large(&self, zoom: f32) -> f32 { 2. * MARGE + self.marge(zoom) + self.mesures(zoom).colonnes.iter().sum::<f32>() }
    /// La hauteur d'une page, à peu près : assez pour que la barre de défilement ne saute pas.
    pub fn haute(&self, zoom: f32) -> f32 { let n = self.avant.len(); (self.avant.last().copied().unwrap_or(0) as f32 / (n.max(2) - 1) as f32).max(4.) * HAUT * zoom + 110. }

    /// Le bord gauche et le bord droit de la cellule de la `k`-ième occurrence.
    pub fn cote(&self, texte: &str, formes: &Formes, k: usize, zoom: f32) -> Option<(f32, f32)> {
        let mut n = 0;
        for ligne in lignes(texte, formes) {
            let m = formes.dans(&ligne);
            if let Some(m) = m.get(k - n) {
                let l = &self.mesures(zoom).colonnes;
                let c = ligne[..m.start].matches('\t').count().min(l.len().checked_sub(1)?);
                let x = MARGE + self.marge(zoom) + l[..c].iter().sum::<f32>();
                return Some((x, x + l[c]));
            }
            n += m.len();
        }
        None
    }

    /// Les rangées de la page `i` du document. `surligne` rend les marques d'une ligne et avance le compte des occurrences.
    pub fn page(&self, i: usize, texte: &str, formes: &Formes, t: &Theme, zoom: f32, mut surligne: impl FnMut(&str) -> Vec<TextHighlight>) -> El {
        let (m, marge, rang) = (self.mesures(zoom), self.marge(zoom), i - self.pages.start);
        let large = marge + m.colonnes.iter().sum::<f32>();
        let gras = Self::gras(zoom);
        let mut f = col().w(large);
        if rang == 0 && let Some(nom) = &self.nom { f = f.child(mot(nom.clone(), theme::FORT, t.encre).wrap().pb(10.)); }
        let bandeau = |e: El| row().w_full().items_end().sticky_top(0.).fill(t.papier).border_sides([0., 0., 1.5, 0.], t.encre.alpha(0.45)).child(e);
        // Sans titres, les lettres du tableur ; ailleurs que sur leur page, les titres sont rappelés.
        match &self.entete {
            Some((_, titres)) if rang > 0 => f = f.child(bandeau(self.titres(titres.iter().map(String::as_str), &m, gras, t))),
            None if self.numeros => f = f.child(bandeau(self.titres((0..m.colonnes.len()).map(lettres).collect::<Vec<_>>().iter().map(String::as_str), &m, TextStyle { weight: 400., ..gras }, t))),
            _ => {}
        }
        // Une marge par suite de rangées d'une ligne : elle reste en vue quand le tableau va de côté.
        let numeros = |de: usize, n: usize| el().w(marge).h_full().fill(t.papier).sticky_left(0.).child(
            mot((de..de + n).map(|n| n.to_string()).collect::<Vec<_>>().join("\n"), TextStyle { weight: 400., line_height: HAUT * zoom, ..gras }, t.doux.alpha(0.75)).w(marge).pr(BLANC * zoom).wrap().align(Align::End));
        let premier = self.avant[rang] + 1;
        let mut suite: Vec<El> = vec![];
        let ferme = |f: El, suite: &mut Vec<El>, fin: usize| {
            if suite.is_empty() { return f; }
            let n = suite.len();
            let rangees = col().children(suite.drain(..));
            f.child(if self.numeros { row().child(numeros(premier + fin - n, n)).child(rangees) } else { rangees })
        };
        for (j, (ligne, brute)) in lignes(texte, formes).into_iter().zip(texte.lines()).enumerate() {
            let titre = rang == 0 && self.entete.as_ref().is_some_and(|e| e.0 == j);
            let marques = surligne(&ligne);
            let cellules: Vec<(&str, &str)> = ligne.split('\t').zip(brute.split('\t')).collect();
            let pose = Pose { feuille: self, m: &m, t, cle: format!("r{i}-{j}") };
            if !titre && let Some(r) = pose.d_un_trait(&ligne, &cellules, &marques) { suite.push(r); continue; }
            f = ferme(f, &mut suite, j);
            let r = pose.par_cellules(&cellules, &marques, titre);
            let r = if self.numeros { row().w(large).child(if titre { el().w(marge).h_full().fill(t.papier).sticky_left(0.) } else { numeros(premier + j, 1) }).child(r) } else { r };
            f = f.child(if titre { bandeau(r) } else { r });
        }
        let n = texte.lines().count();
        ferme(f, &mut suite, n)
    }

    fn titres<'a>(&self, noms: impl Iterator<Item = &'a str>, m: &Mesures, police: TextStyle, t: &Theme) -> El {
        let zoom = m.zoom;
        let marge = self.marge(zoom);
        row().items_end().children((marge > 0.).then(|| el().w(marge).h_full().fill(t.papier).sticky_left(0.)))
            .children(noms.zip(&m.colonnes).enumerate().map(|(c, (nom, w))| mot(nom, police, t.doux).w(*w).px(BLANC * zoom).py(2.5 * zoom).wrap().align(if self.colonnes[c].nombres { Align::End } else { Align::Start })))
    }
}

/// Une rangée à dessiner.
struct Pose<'a> { feuille: &'a Feuille, m: &'a Mesures, t: &'a Theme, cle: String }
impl Pose<'_> {
    fn droite(&self, c: usize, (cellule, brute): (&str, &str), titre: bool) -> bool {
        // Un texte qui tient dans une colonne de nombres se range comme eux : une unité, « nd ».
        chiffree(brute) || self.feuille.colonnes.get(c).is_some_and(|x| x.nombres && (titre || cellule.chars().count() <= x.texte.chars().count()))
    }
    fn lisible(&self, e: El) -> El { e.selectable(true).selection_color(Color::srgb(0x3f7fbf).alpha(0.32)) }
    fn filet(&self, e: El) -> El { e.border_sides([0., 0., 1., 0.], self.t.trait_.alpha(0.45)) }

    /// La rangée en un seul texte, chaque tabulation étirée jusqu'à la cellule suivante : dix fois moins
    /// d'éléments, et la copie rend la rangée telle quelle. `None` si une cellule doit passer à la ligne.
    fn d_un_trait(&self, ligne: &str, cellules: &[(&str, &str)], marques: &[TextHighlight]) -> Option<El> {
        let (z, l) = (self.m.zoom, &self.m.colonnes);
        let blanc = self.m.signes[usize::from(b' ')];
        let (mut styles, mut bord, mut fin, mut vides, mut debut, mut retrait) = (vec![], 0., 0., 0, 0, 0.);
        for (c, (cellule, brute)) in cellules.iter().enumerate() {
            let colonne = *l.get(c)?;
            if !cellule.is_empty() {
                if cellule.contains('\n') { return None; }
                let n = self.m.large(cellule);
                let x = if self.droite(c, (cellule, brute), false) { bord + colonne - BLANC * z - n } else { bord + BLANC * z };
                if c == 0 { retrait = x; } else {
                    let ecart = (x - fin) / vides as f32 - blanc;
                    if ecart < 0. { return None; }
                    styles.push(SpanStyle::new(debut - vides, debut).letter_spacing(ecart));
                }
                (fin, vides) = (x + n, 0);
            }
            bord += colonne;
            debut += cellule.len() + 1;
            vides += 1;
        }
        let large: f32 = l.iter().sum();
        if fin > large { return None; }
        let tabs = ligne.match_indices('\t').map(|(i, _)| (i..i + 1, " "));
        let e = mot(ligne, Feuille::police(z), if ligne == "⋮" { self.t.doux } else { self.t.encre }).key(self.cle.clone()).replace_ranges(tabs).span_styles(styles).text_highlights(marques.to_vec());
        Some(self.filet(self.lisible(e).w(large).h(HAUT * z).pl(retrait).pt(2.5 * z)))
    }

    /// La rangée cellule par cellule : les titres, et les textes qui passent à la ligne.
    fn par_cellules(&self, cellules: &[(&str, &str)], marques: &[TextHighlight], titre: bool) -> El {
        let (z, l) = (self.m.zoom, &self.m.colonnes);
        let mut r = row().w(l.iter().sum::<f32>()).min_h(HAUT * z);
        let (mut debut, mut vides, mut x) = (0, 0, 0.);
        for (c, (cellule, brute)) in cellules.iter().enumerate() {
            let place = debut..debut + cellule.len();
            debut = place.end + 1;
            let w = l.get(c).copied().unwrap_or(0.);
            if cellule.is_empty() { (vides, x) = (vides + 1, x + w); continue; }
            let droite = self.droite(c, (cellule, brute), titre);
            // Un texte prend aussi les colonnes vides qui le suivent, jusqu'au bord.
            let libres = if droite || titre { 0 } else { cellules[c + 1..].iter().take_while(|x| x.0.is_empty()).count() };
            let fin = if !droite && !titre && c + libres + 1 == cellules.len() { l.len() } else { c + libres + 1 };
            // Un titre se coupe à sa colonne, pas où le tableur l'avait coupé.
            let dit = if titre { cellule.replace('\n', " ") } else { (*cellule).to_owned() };
            let mut e = self.lisible(mot(dit, if titre { Feuille::gras(z) } else { Feuille::police(z) }, self.t.encre)).key(format!("{}-{c}", self.cle)).w(w + l[c + 1..fin].iter().sum::<f32>()).ml(x)
                .px(BLANC * z).py(2.5 * z).wrap().align(if droite { Align::End } else { Align::Start }).text_highlights(morceaux(marques, &place));
            // Copiées, les cellules vides gardent leur place.
            if vides > 0 { e = e.copy_prefix("\t".repeat(vides)); }
            r = r.child(e);
            // Ce que ce texte a pris aux colonnes vides, la cellule suivante ne le saute plus.
            (vides, x) = (0, -l[c + 1..fin.min(c + 1 + libres)].iter().sum::<f32>());
        }
        if titre { r.items_end() } else { self.filet(r) }
    }
}

/// A, B, … Z, AA : la lettre d'une colonne.
fn lettres(c: usize) -> String {
    let (mut n, mut s) = (c + 1, vec![]);
    while n > 0 { s.push(b'A' + ((n - 1) % 26) as u8); n = (n - 1) / 26; }
    s.iter().rev().map(|b| *b as char).collect()
}

/// La rangée des titres : la première qui n'a que des textes, avec des nombres sous la plupart.
fn entete(haut: &[Vec<&str>]) -> Option<usize> {
    haut.iter().take(12).enumerate().find(|(r, titres)| {
        let pleins = titres.iter().filter(|c| !c.is_empty()).count();
        if pleins < 2 || titres.iter().any(|c| chiffree(c)) { return false; }
        let (mut sous, mut nus) = (0, 0);
        for ligne in haut[r + 1..].iter().filter(|l| l.iter().any(|c| !c.is_empty())).take(4) {
            for (c, _) in ligne.iter().enumerate().filter(|x| chiffree(x.1)) { if titres.get(c).is_some_and(|x| !x.is_empty()) { sous += 1; } else { nus += 1; } }
        }
        sous > nus
    }).map(|x| x.0)
}

/// Les rangées d'une page telles qu'on les dessine : une cellule montre la valeur que son format cache
/// si c'est elle, et elle seule, que la recherche a trouvée.
pub fn lignes<'a>(texte: &'a str, formes: &Formes) -> Vec<Cow<'a, str>> {
    texte.lines().map(|ligne| {
        if !ligne.contains([HIDDEN, BREAK]) { return Cow::Borrowed(ligne); }
        let cellules: Vec<String> = ligne.split('\t').map(|cellule| match cellule.split_once(HIDDEN) {
            Some((vue, cachee)) => { let cachee = cachee.trim_start_matches('(').trim_end_matches(')'); if formes.dans(vue).is_empty() && !formes.dans(cachee).is_empty() { cachee } else { vue }.to_owned() }
            None => cellule.replace(BREAK, "\n"),
        }).collect();
        Cow::Owned(cellules.join("\t"))
    }).collect()
}

/// Les marques d'une ligne qui tombent dans cette cellule. Une expression à cheval sur deux cellules se
/// marque dans les deux ; le saut mène à la première.
fn morceaux(marques: &[TextHighlight], place: &Range<usize>) -> Vec<TextHighlight> {
    marques.iter().filter_map(|m| {
        let (a, b) = ((m.start as usize).max(place.start), (m.end as usize).min(place.end));
        (a < b).then(|| {
            let mut h = TextHighlight::new(a - place.start..b - place.start, m.bg).radius(m.radius);
            (h.fg, h.ring, h.key) = (m.fg, m.ring, m.key.clone().filter(|_| a == m.start as usize));
            h
        })
    }).collect()
}

impl Doc {
    /// La feuille qui tient la page de ce rang.
    pub fn tableau(&self, i: usize) -> Option<&Feuille> { self.tableaux.iter().find(|f| f.pages.contains(&i)) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feuille(textes: &[&str]) -> Feuille {
        let pages: Vec<(u32, Arc<str>)> = textes.iter().enumerate().map(|(i, t)| (i as u32 + 1, Arc::from(*t))).collect();
        Feuille::toutes(&pages, &[], |_| false).remove(0)
    }

    #[test]
    fn les_titres_et_les_colonnes() {
        let f = feuille(&["Essai du 3 mars, une phrase bien plus longue que ses nombres\n\nTemps (s)\tAbsorbance\tRemarque\n0\t0,218\n10\t0,329\tune bulle\n", "20\t1,5\n"]);
        assert_eq!(f.entete.as_ref().map(|e| e.0), Some(2));
        assert_eq!(f.colonnes.iter().map(|c| c.nombres).collect::<Vec<_>>(), [true, true, false]);
        // La phrase du haut déborde, la remarque élargit sa colonne.
        assert_eq!(f.colonnes.iter().map(|c| c.texte.as_str()).collect::<Vec<_>>(), ["10", "0,218", "une bulle"]);
        assert_eq!(f.colonnes[0].titre, "Temps (s)");
        assert_eq!((f.avant.as_slice(), f.numeros), ([0, 5].as_slice(), false));
        for sans in ["12\t13\n14\t15\n", "nom\tprénom\nun\tdeux\n", "titre\n1\t2\n"] { assert!(feuille(&[sans]).entete.is_none(), "{sans}"); }
        assert_eq!([0, 25, 26, 701, 702].map(lettres), ["A", "Z", "AA", "ZZ", "AAA"]);
    }

    #[test]
    fn la_valeur_cachee_ne_se_montre_que_trouvee() {
        let texte = "12%\u{205F}(0,1234)\tun\u{2028}deux\t5";
        let dit = |mot: &str| lignes(texte, &Formes::new([mot], Default::default())).join("|");
        assert_eq!(dit("rien"), "12%\tun\ndeux\t5");
        assert_eq!(dit("0,1234"), "0,1234\tun\ndeux\t5");
        assert_eq!(dit("12"), "12%\tun\ndeux\t5");
        for (c, oui) in [("1 512,50 €", true), ("12/04/2003", true), ("16:16:16", true), ("-3,2E-05", true), ("kg\u{205F}(3)", true), ("P1", false), ("3 kg", false), ("-", false), ("", false)] { assert_eq!(chiffree(c), oui, "{c}"); }
    }

    #[test]
    fn une_marque_a_cheval_sur_deux_cellules() {
        let mut m = TextHighlight::new(2..7, Color::BLACK);
        m.key = Some("o0-0".into());
        let dans = |r: Range<usize>| morceaux(std::slice::from_ref(&m), &r).into_iter().map(|h| (h.start, h.end, h.key)).collect::<Vec<_>>();
        assert_eq!(dans(0..4), [(2, 4, Some("o0-0".into()))]);
        assert_eq!(dans(5..9), [(0, 2, None)]);
        assert!(dans(8..9).is_empty());
    }
}
