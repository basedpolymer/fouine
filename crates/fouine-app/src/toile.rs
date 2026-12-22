//! Une page web, mise en page comme un cours : titres, listes, tableaux, encadrés, dessins, et ses formules composées.
//! Le texte est celui de l'index ; le fichier, relu, dit comment il se présente. S'il a changé depuis, ou s'il n'est
//! plus là, chaque ligne redevient un paragraphe.
use crate::etat::Etat;
use crate::figure::{self, Feuille};
use crate::formule;
use crate::surligne::{Formes, Marque};
use crate::tex;
use crate::theme::{self, Theme};
use crate::vue::mot;
use fouine_core::text;
use fouine_extract::{Block, Kind, Style};
use rune::text::SpanStyle;
use rune::tok::TextStyle;
use rune::{Color, El, InlineImage, Pixels, Span, TextHighlight, col, el, rich, row};
use std::{collections::HashMap, ops::Range, path::Path, sync::Arc};

#[derive(Debug)]
pub struct Toile { /// Les blocs de chaque page, dans l'ordre des pages.
    pub pages: Vec<Vec<Block>>, pub feuille: Arc<Feuille>, /// Le fichier : ses images se nomment d'après lui.
    chemin: Option<Arc<Path>> }

impl Toile {
    /// `pages` : celles de l'index. Son texte écrit « CO2 » pour « CO₂ » : celui du fichier, le même par ailleurs, le remplace.
    pub fn de(chemin: Option<&Path>, pages: &mut [(u32, Arc<str>)]) -> Self {
        let web = chemin.and_then(|c| fouine_extract::layout_of(c, &Default::default()).ok()).unwrap_or_default();
        let mut faites: HashMap<u32, _> = web.pages.into_iter().map(|p| (p.page, p)).collect();
        let pages = pages.iter_mut().map(|(n, t)| match faites.remove(n).filter(|l| l.text == **t || text::plain_letters(&l.text) == **t) {
            Some(l) => { *t = l.text.into(); l.blocks }
            None => lignes(t),
        }).collect();
        Self { pages, feuille: Arc::new(Feuille::de(&web.style)), chemin: chemin.map(Arc::from) }
    }
}

fn lignes(texte: &str) -> Vec<Block> {
    let mut debut = 0;
    texte.split_inclusive('\n').filter_map(|l| {
        let ici = debut + l.len() - l.trim_start().len();
        debut += l.len();
        let range = ici..ici + l.trim().len();
        (!range.is_empty()).then(|| Block { range, kind: Kind::Paragraph, indent: 0, boxes: vec![], styles: vec![], breaks: vec![] })
    }).collect()
}

/// Ce qui s'écrit d'un seul tenant : un paragraphe, ou ce qu'une formule sur sa ligne en sépare.
struct Morceau { range: Range<usize>, texte: String, formules: Vec<(Range<usize>, bool)>, seule: bool, /// Les espaces rendues insécables : un octet de plus chacune.
    fixes: Vec<usize> }
impl Morceau {
    fn de(range: Range<usize>, brut: &str, formules: Vec<(Range<usize>, bool)>, seule: bool) -> Self {
        // « ; » et « » » ne passent pas seuls à la ligne, « « » n'y reste pas.
        let fixes: Vec<usize> = brut.match_indices(' ').map(|x| x.0).filter(|i| !formules.iter().any(|f| f.0.contains(i)))
            .filter(|i| brut[i + 1..].starts_with([';', ':', '?', '!', '»', '%']) || brut[..*i].ends_with('«')).collect();
        let mut m = Self { range, texte: String::with_capacity(brut.len() + fixes.len()), formules: vec![], seule, fixes };
        let mut de = 0;
        for i in &m.fixes { m.texte.push_str(&brut[de..*i]); m.texte.push('\u{a0}'); de = i + 1; }
        m.texte.push_str(&brut[de..]);
        m.formules = formules.into_iter().map(|(f, s)| (m.place(f.start)..m.place(f.end), s)).collect();
        m
    }
    /// Où est, dans ce qui s'écrit, un octet du morceau.
    fn place(&self, octet: usize) -> usize { octet + self.fixes.partition_point(|i| *i < octet) }
}

/// Une formule et la ponctuation qui la touche, d'un bloc : « ( » ne reste pas seul en fin de ligne, « ; » n'ouvre pas
/// la suivante. Rend ce que l'image remplace, et son TeX.
fn collee(texte: &str, f: &Range<usize>) -> (Range<usize>, String) {
    let (avant, apres) = (&texte[..f.start], &texte[f.end..]);
    let ouvre = avant.len() - avant.trim_end_matches(['(', '[']).len();
    let ferme = apres.char_indices().find(|(i, c)| !(['.', ',', ';', ':', '!', '?', ')', ']', '»'].contains(c) || *c == '\u{a0}' && apres[i + 2..].starts_with([';', ':', '!', '?', '»']))).map_or(apres.len(), |x| x.0);
    let dedans = &texte[f.start + 2..f.end - 2];
    if ouvre + ferme == 0 { return (f.clone(), dedans.to_owned()) }
    let ecrit = |s: &str| if s.is_empty() { String::new() } else { format!("\\text{{{}}}", s.replace('\u{a0}', "~")) };
    (f.start - ouvre..f.end + ferme, format!("{}{{{dedans}}}{}", ecrit(&avant[avant.len() - ouvre..]), ecrit(&apres[..ferme])))
}

fn morceaux(page: &str, b: &Block) -> Vec<Morceau> {
    let r = b.range.clone();
    let Some(brut) = page.get(r.clone()) else { return vec![] };
    if b.kind == Kind::Code { return vec![Morceau { range: r, texte: brut.to_owned(), formules: vec![], seule: false, fixes: vec![] }] }
    // Les légendes d'un dessin, une par ligne.
    if matches!(b.kind, Kind::Figure(_)) { return lignes(brut).into_iter().map(|l| Morceau::de(r.start + l.range.start..r.start + l.range.end, &brut[l.range], vec![], false)).collect() }
    // Les retours à la ligne ne viennent que du fichier, sauf ceux de `<br>`. Un octet pour un octet.
    let mut octets: Vec<u8> = brut.bytes().map(|o| if o == b'\n' { b' ' } else { o }).collect();
    for x in &b.breaks {
        let avant = page[r.start..*x].trim_end().len();
        if let Some(n) = brut[avant..x - r.start].rfind('\n').map(|n| avant + n).or_else(|| brut[x - r.start..].starts_with('\n').then_some(x - r.start)) { octets[n] = b'\n'; }
    }
    let mut texte = String::from_utf8(octets).unwrap_or_else(|_| brut.to_owned());
    let formules = tex::formules(&texte);
    // Une formule n'a pas de retour à la ligne : son image en tient lieu.
    for (f, _) in &formules { if texte[f.clone()].contains('\n') { let plate = texte[f.clone()].replace('\n', " "); texte.replace_range(f.clone(), &plate); } }
    let coupe = !matches!(b.kind, Kind::Heading(_) | Kind::Cell { .. } | Kind::Term);
    let mut out = vec![];
    let mut pose = |de: Range<usize>, seule: bool| {
        let s = &texte[de.clone()];
        let debut = de.start + s.len() - s.trim_start().len();
        let fin = debut + s.trim().len();
        if debut == fin { return }
        let dedans = formules.iter().filter(|f| f.0.start >= debut && f.0.end <= fin).map(|f| (f.0.start - debut..f.0.end - debut, f.1)).collect();
        out.push(Morceau::de(r.start + debut..r.start + fin, &texte[debut..fin], dedans, seule));
    };
    let mut debut = 0;
    for (f, seule) in formules.iter().filter(|f| f.1 && coupe) {
        pose(debut..f.start, false);
        pose(f.clone(), *seule);
        debut = f.end;
    }
    pose(debut..texte.len(), false);
    out
}

fn marques(b: &Block, m: &Morceau, formes: &Formes) -> Vec<Marque> { if b.kind == Kind::Code { formes.marques(&m.texte) } else { tex::marques(formes, &m.texte) } }

/// Le terme de chaque mot surligné d'une page, dans l'ordre où elle les montre.
pub fn termes(page: &str, blocs: &[Block], formes: &Formes) -> Vec<usize> {
    blocs.iter().flat_map(|b| morceaux(page, b).iter().flat_map(|m| marques(b, m, formes)).map(|m| m.1).collect::<Vec<_>>()).collect()
}

/// À peu près ce qu'il y a au-dessus du premier mot trouvé, en points.
pub fn hauteur_avant(page: &str, blocs: &[Block], formes: &Formes, par_ligne: f32, ligne: f32, zoom: f32) -> f32 {
    let mut y = 0.;
    for b in blocs {
        if morceaux(page, b).iter().any(|m| !marques(b, m, formes).is_empty()) { return y }
        y += match &b.kind {
            Kind::Figure(svg) => figure::taille(svg).map_or(0., |t| t[1] * zoom),
            // Une rangée n'est haute qu'une fois.
            Kind::Cell { column, .. } if *column > 0 => 0.,
            _ => (b.range.len() as f32 / par_ligne).ceil() * ligne + 12.,
        };
    }
    0.
}

/// De quoi dessiner une page.
struct Page<'a, 'h> { s: &'a Etat, i: usize, texte: &'a str, blocs: &'a [Block], formes: &'a Formes, toile: &'a Toile, police: TextStyle, t: &'a Theme, zoom: f32,
    j: usize, habille: &'h mut dyn FnMut(Vec<Marque>) -> Vec<TextHighlight> }

/// Les éléments d'une page. `habille` donne à chaque mot trouvé sa couleur et sa clé, dans l'ordre de `termes`.
#[allow(clippy::too_many_arguments)]
pub fn page(s: &Etat, i: usize, texte: &str, toile: &Toile, formes: &Formes, police: TextStyle, t: &Theme, large: f32, habille: &mut dyn FnMut(Vec<Marque>) -> Vec<TextHighlight>) -> Vec<El> {
    let Some(blocs) = toile.pages.get(i) else { return vec![] };
    Page { s, i, texte, blocs, formes, toile, police, t, zoom: s.lect.zoom, j: 0, habille }.groupe(0..blocs.len(), 0, large)
}

fn corps(p: TextStyle, k: f32) -> TextStyle { TextStyle { size: p.size * k, line_height: p.line_height * k, ..p } }

impl Page<'_, '_> {
    /// Les blocs `r`, déjà dans `fond` encadrés.
    fn groupe(&mut self, r: Range<usize>, fond: usize, large: f32) -> Vec<El> {
        let blocs = self.blocs;
        let (mut out, mut i) = (vec![], r.start);
        while i < r.end {
            let table = |b: &Block| match b.kind { Kind::Cell { table, .. } => Some(table), _ => None };
            // Un encadré ouvert dans une cellule reste dans son tableau : son numéro est plus grand.
            let boite = |b: &Block| b.boxes.get(fond).copied().filter(|x| table(b).is_none_or(|t| *x < t));
            let suite = |f: &dyn Fn(&Block) -> bool| (i..r.end).find(|k| !f(&blocs[*k])).unwrap_or(r.end);
            if let Some(b) = boite(&blocs[i]) {
                let fin = suite(&|x| boite(x) == Some(b));
                let dedans = self.groupe(i..fin, fond + 1, large - 17.);
                out.push(row().w_full().py(2.).gap(14.).child(el().w(3.).self_stretch().radius(1.5).fill(self.t.trait_)).child(col().grow(1.).min_w(0.).gap(10.).children(dedans)));
                i = fin;
            } else if let Some(x) = table(&blocs[i]) {
                let fin = suite(&|b| table(b) == Some(x) && boite(b).is_none());
                out.push(self.tableau(i..fin, large));
                i = fin;
            } else {
                out.push(self.bloc(&blocs[i], i, large));
                i += 1;
            }
        }
        out
    }

    fn bloc(&mut self, b: &Block, rang: usize, large: f32) -> El {
        let (t, police) = (self.t, self.police);
        // Une liste dans une liste se décale d'autant que la puce est large.
        let puce = 28. * self.zoom;
        let retrait = f32::from(b.indent) * puce;
        match &b.kind {
            Kind::Heading(n) => {
                let k = [1.6, 1.35, 1.17, 1.05, 1., 1.][(usize::from(*n).max(1) - 1).min(5)];
                col().w_full().pt(8.).children(self.ecrit(b, corps(police, k), true, large))
            }
            Kind::Rule => el().w_full().h(1.).fill(t.trait_),
            Kind::Term => col().w_full().pl(retrait).children(self.ecrit(b, police, true, large - retrait)),
            Kind::Caption => col().w_full().px(large * 0.04).pb(8.).children(self.ecrit(b, corps(police, 0.86), false, large * 0.92)),
            Kind::Code => {
                let fixe = corps(theme::CODE, self.zoom);
                col().w_full().padding(12.).radius(6.).fill(t.bureau.alpha(0.6)).children(self.ecrit(b, fixe, false, large - 24.))
            }
            Kind::Item(n) => {
                let signe = n.map_or_else(|| "•".to_owned(), |n| format!("{n}."));
                row().w_full().pl((retrait - puce).max(0.)).child(row().w(puce).shrink().child(mot(signe, police, t.doux)))
                    .child(col().grow(1.).min_w(0.).gap(8.).children(self.ecrit(b, police, false, large - retrait.max(puce))))
            }
            Kind::Figure(svg) => self.figure(b, svg, rang, large),
            Kind::Picture(src, voulue) => self.image(src, *voulue, rang, large),
            Kind::Paragraph | Kind::Cell { .. } => col().w_full().pl(retrait).gap(10.).children(self.ecrit(b, police, false, large - retrait)),
        }
    }

    /// Le texte d'un bloc, un élément par morceau.
    fn ecrit(&mut self, b: &Block, police: TextStyle, gras: bool, large: f32) -> Vec<El> { self.pose(b, morceaux(self.texte, b), police, gras, large) }
    fn pose(&mut self, b: &Block, morceaux: Vec<Morceau>, police: TextStyle, gras: bool, large: f32) -> Vec<El> {
        morceaux.into_iter().map(|m| {
            let mut trouves = marques(b, &m, self.formes);
            let (mut spans, mut styles) = (vec![], vec![]);
            if gras { spans.push(Span::new(0, m.texte.len()).weight(700.)); }
            for (r, st) in &b.styles {
                let (a, z) = (r.start.max(m.range.start), r.end.min(m.range.end));
                if a >= z { continue }
                let (a, z) = (m.place(a - m.range.start), m.place(z - m.range.start));
                let s = Span::new(a, z);
                spans.push(match st {
                    Style::Strong => s.weight(700.), Style::Emphasis => s.italic(), Style::Link => s.underline(self.t.trait_),
                    Style::Small => s.size(police.size * 0.78).color(self.t.doux),
                    Style::Code => s.mono().size(police.size * 0.85),
                    Style::Superscript | Style::Subscript => {
                        styles.push(SpanStyle::new(a, z).baseline_offset(police.size * if *st == Style::Superscript { 0.34 } else { -0.16 }));
                        s.size(police.size * 0.7)
                    }
                });
            }
            let echelle = self.s.lect.echelle.get();
            let mut e = rich(m.texte.clone(), spans).font(police).color(self.t.encre).span_styles(styles);
            for (r, seule) in &m.formules {
                // Surlignée, elle prend l'encre des mots surlignés.
                let trouvee = trouves.iter().position(|x| x.0 == *r);
                let encre = if trouvee.is_some() { self.t.sur } else { self.t.encre };
                let image = |s: &str| formule::image(s, *seule, police.size, encre, echelle);
                let source = &m.texte[r.start + 2..r.end - 2];
                let (tenue, avec) = if m.seule { (r.clone(), source.to_owned()) } else { collee(&m.texte, r) };
                let Some((r, f)) = image(&avec).map(|f| (tenue, f)).or_else(|| Some((r.clone(), image(source)?))) else { continue };
                // La couleur couvre toute l'image, ponctuation comprise.
                if let Some(k) = trouvee { trouves[k].0 = r.clone(); }
                // Plus large que la page, elle rétrécit.
                let k = (large / f.large.max(1.)).min(1.);
                e = e.inline_image(r, InlineImage::new(f.pixels, f.large * k, f.haut * k, f.bas * k).bleed(f.marge * k).label(tex::clair(source)));
            }
            let m_ = (self.habille)(trouves);
            self.j += 1;
            let e = e.key(format!("b{}-{}", self.i, self.j)).wrap().selectable(true).selection_color(Color::srgb(0x3f7fbf).alpha(0.32)).text_highlights(m_);
            if m.seule || matches!(b.kind, Kind::Figure(_)) { row().w_full().justify_center().py(if m.seule { 4. } else { 0. }).child(e) } else if b.kind == Kind::Code { e.w_full().wrap_anywhere() } else { e.w_full() }
        }).collect()
    }

    /// Un dessin sur son papier. Ses légendes sont dans l'image ; on ne récrit dessous que celles où un mot est trouvé.
    fn figure(&mut self, b: &Block, svg: &Arc<str>, rang: usize, large: f32) -> El {
        let dit = self.texte.get(b.range.clone()).unwrap_or("").split_whitespace().collect::<Vec<_>>().join(" ");
        let place = figure::taille(svg).map(|[l, h]| { let k = (self.zoom * 1.15).min(large / l); [l * k, h * k] });
        let image = place.and_then(|p| self.s.figure((self.i, rang), || Source::Svg(svg.clone(), self.toile.feuille.clone()), p[0].max(p[1]))).map(|x| x.0);
        let vue = match (place, image) {
            (Some([l, h]), Some(px)) => Some(el().key(format!("d{}-{rang}", self.i)).role("img").label(dit).w(l).h(h).fill(Color::WHITE).radius(3.).pixels(&px)),
            _ => None,
        };
        let mut lues = morceaux(self.texte, b);
        if vue.is_some() { lues.retain(|m| !marques(b, m, self.formes).is_empty()); }
        let legendes = self.pose(b, lues, corps(self.police, 0.8), false, large);
        col().w_full().items_center().gap(6.).py(4.).children(vue).children(legendes)
    }

    /// Une image de la page : rien tant qu'on ne connaît pas sa taille, rien si elle manque.
    fn image(&mut self, src: &Arc<str>, voulue: Option<u32>, rang: usize, large: f32) -> El {
        let source = || Source::Image(self.toile.chemin.clone(), src.clone(), self.toile.feuille.clone());
        let Some((px, Some([l, h]))) = self.s.figure((self.i, rang), source, large) else { return el() };
        // Une icône ou un point de suivi n'apprend rien.
        if l.min(h) < 16. { return el() }
        let k = (voulue.map_or(l, |v| v as f32).clamp(16., 4_000.) * self.zoom * 1.15).min(large) / l;
        col().w_full().items_center().py(4.).child(el().key(format!("d{}-{rang}", self.i)).role("img").w(l * k).h(h * k).fill(Color::WHITE).radius(3.).pixels(&px))
    }

    fn tableau(&mut self, r: Range<usize>, large: f32) -> El {
        const BLANC: f32 = 8.;
        let (blocs, police) = (self.blocs, corps(self.police, 0.9));
        // Une cellule de plusieurs paragraphes a plusieurs blocs.
        let mut cases: Vec<(u32, usize, bool, Range<usize>)> = vec![];
        for i in r {
            let Kind::Cell { row, column, head, .. } = blocs[i].kind else { continue };
            match cases.last_mut() {
                Some(c) if (c.0, c.1) == (row, column as usize) => c.3.end = i + 1,
                _ => cases.push((row, column as usize, head, i..i + 1)),
            }
        }
        let n = cases.iter().map(|c| c.1 + 1).max().unwrap_or(1).min(200);
        // Jusqu'où va chaque cellule : devant une case vide, elle déborde.
        let fins: Vec<usize> = (0..cases.len()).map(|k| cases.get(k + 1).filter(|s| s.0 == cases[k].0 && s.1 > cases[k].1).map_or(n, |s| s.1).max(cases[k].1 + 1)).collect();
        let (mut serre, mut libre) = (vec![24f32; n], vec![24f32; n]);
        for (c, fin) in cases.iter().zip(&fins).filter(|(c, fin)| **fin == c.1 + 1 && c.1 < n) {
            for (min, pleine) in c.3.clone().flat_map(|i| morceaux(self.texte, &blocs[i])).map(|m| self.mesure(&m, police, c.2)) {
                serre[c.1] = serre[c.1].max(min);
                libre[c.1] = libre[c.1].max(pleine).max(min);
            }
            let _ = fin;
        }
        let larges = colonnes(&serre, &libre, large - 2. * BLANC * n as f32);
        let (mut rangees, mut k) = (vec![], 0);
        while k < cases.len() {
            let fin = (k..cases.len()).find(|x| cases[*x].0 != cases[k].0).unwrap_or(cases.len());
            let (mut ligne, tete) = (row(), cases[k..fin].iter().all(|c| c.2));
            let vide: f32 = larges[..cases[k].1.min(n)].iter().map(|l| l + 2. * BLANC).sum();
            if vide > 0. { ligne = ligne.child(el().w(vide).shrink()); }
            for (c, jusque) in cases[k..fin].iter().zip(&fins[k..fin]) {
                let l: f32 = larges[c.1.min(n - 1)..(*jusque).min(n)].iter().map(|l| l + 2. * BLANC).sum();
                let dedans: Vec<El> = c.3.clone().flat_map(|i| self.ecrit(&blocs[i], police, c.2, l - 2. * BLANC)).collect();
                ligne = ligne.child(col().w(l).shrink().min_w(0.).px(BLANC).py(5.).gap(4.).children(dedans));
            }
            if tete { ligne = ligne.fill(self.t.bureau.alpha(0.6)); }
            rangees.push(col().child(ligne).child(el().w_full().h(1.).fill(self.t.trait_)));
            k = fin;
        }
        col().w_full().items_center().py(4.).child(col().children(rangees))
    }

    /// La place d'un morceau : la plus petite, celle de son plus long mot, et celle où il tient sur une ligne.
    fn mesure(&self, m: &Morceau, police: TextStyle, gras: bool) -> (f32, f32) {
        let em = police.size;
        let mut mots = m.texte.clone();
        let (mut min, mut formules) = (0f32, 0.);
        for (r, seule) in m.formules.iter().rev() {
            let Some(f) = formule::image(&m.texte[r.start + 2..r.end - 2], *seule, em, self.t.encre, self.s.lect.echelle.get()) else { continue };
            min = min.max(f.large);
            formules += f.large;
            mots.replace_range(r.clone(), "");
        }
        let style = if gras { TextStyle { weight: 700., ..police } } else { police };
        let long = mots.split(|c: char| c.is_whitespace() || c == '-').max_by_key(|x| x.chars().count()).map_or(0., |x| rune::text::measure(x, &[], style, None).0);
        let ligne = mots.split('\n').map(|l| rune::text::measure(l, &[], style, None).0).fold(0., f32::max);
        // Une adresse entière n'élargit pas sa colonne : elle se coupe.
        ((min + 1.).max((long + 2.).min(em * 9.)), ligne + formules + 2.)
    }
}

/// La largeur de chaque colonne : ce qu'elle demande si tout tient, sinon son plus long mot et sa part du reste.
fn colonnes(serre: &[f32], libre: &[f32], large: f32) -> Vec<f32> {
    let (min, tout): (f32, f32) = (serre.iter().sum(), libre.iter().sum());
    if tout <= large { return libre.to_vec() }
    if min >= large { return serre.iter().map(|s| s * (large / min).max(0.)).collect() }
    let part = (large - min) / (tout - min);
    serre.iter().zip(libre).map(|(s, l)| s + (l - s) * part).collect()
}

/// Où prendre un dessin : écrit dans la page, ou une image qu'elle nomme.
#[derive(Clone)]
pub enum Source { Svg(Arc<str>, Arc<Feuille>), Image(Option<Arc<Path>>, Arc<str>, Arc<Feuille>) }
/// Un dessin rempli : ses pixels, et sa taille d'origine en points.
pub struct Fait { pub large: u32, pub haut: u32, pub rgba: Vec<u8>, pub taille: Option<[f32; 2]> }

impl Source {
    /// `cote` : le plus grand côté à remplir, en pixels. Un dessin absurde ne prend que lui-même.
    pub fn remplit(&self, cote: u32) -> Option<Fait> {
        std::panic::catch_unwind(|| {
            let svg = |s: &str, f: &Feuille| figure::remplit(s, f, cote).ok().map(|(large, haut, rgba)| Fait { large, haut, rgba, taille: figure::taille(s).or(Some([large as f32 / 2., haut as f32 / 2.])) });
            match self {
                Self::Svg(s, f) => svg(s, f),
                Self::Image(page, src, f) => match fouine_extract::drawing(page.as_deref().unwrap_or(Path::new("")), src, cote)? {
                    fouine_extract::Drawing::Svg(s) => svg(&s, f),
                    fouine_extract::Drawing::Pixels(r, [l, h]) => Some(Fait { large: r.width, haut: r.height, rgba: r.pixels.as_chunks::<3>().0.iter().flat_map(|p| [p[0], p[1], p[2], 255]).collect(), taille: Some([l as f32, h as f32]) }),
                },
            }
        }).ok().flatten()
    }
}

/// Ce qui s'affiche d'une figure : son image, et sa taille en points si on la connaît.
type Dessin = (Pixels, Option<[f32; 2]>);
/// Une figure demandée : sa finesse, son image quand elle est prête, et quand elle a servi.
#[derive(Default)]
struct Figure { cote: u32, image: Option<Pixels>, taille: Option<[f32; 2]>, refusee: bool, vue: u64 }
/// Les dessins gardés d'un document : au-delà, celui qui n'a pas servi depuis le plus longtemps s'en va.
const GARDEES: usize = 24;
#[derive(Default)]
pub struct Figures { par: HashMap<(usize, usize), Figure>, heure: u64 }

impl Figures {
    pub fn oublie(&mut self) { self.par.clear(); }
    /// L'image et sa taille, ou rien si elle se refuse ; et s'il faut la demander.
    fn prend(&mut self, cle: (usize, usize), cote: u32) -> (Option<Dessin>, bool) {
        self.heure += 1;
        let f = self.par.entry(cle).or_default();
        f.vue = self.heure;
        let demande = !f.refusee && f.cote != cote;
        f.cote = cote;
        let image = (!f.refusee).then(|| (f.image.clone().unwrap_or_default(), f.taille));
        if self.par.len() > GARDEES && let Some(v) = self.par.iter().min_by_key(|x| x.1.vue).map(|x| *x.0) { self.par.remove(&v); }
        (image, demande)
    }
    pub fn recoit(&mut self, cle: (usize, usize), cote: u32, fait: Option<Fait>) {
        let Some(f) = self.par.get_mut(&cle).filter(|f| f.cote == cote) else { return };
        match fait { Some(x) => { f.taille = x.taille; f.image = Some(Pixels::from_rgba(x.large, x.haut, x.rgba)); } None => f.refusee = true }
    }
}

impl Etat {
    /// Le dessin d'une figure, blanc tant qu'il se fait ; rien s'il ne se dessine pas.
    fn figure(&self, cle: (usize, usize), source: impl FnOnce() -> Source, cote: f32) -> Option<Dessin> {
        // Par paliers : la fenêtre qu'on élargit ne redemande pas tout à chaque point.
        let cote = ((cote * self.lect.echelle.get() / 128.).ceil() * 128.).clamp(128., 4_096.) as u32;
        let (image, demande) = self.lect.figures.borrow_mut().prend(cle, cote);
        if demande { self.moteur.figure(crate::moteur::Figure { tour: self.lect.tour(), cle, source: source(), cote }); }
        image
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::surligne::Termes;

    fn page_de(html: &str) -> (String, Vec<Block>) { let p = fouine_extract::layout(html, &Default::default()).remove(0); (p.text, p.blocks) }
    fn textes(html: &str) -> Vec<String> { let (t, b) = page_de(html); b.iter().flat_map(|b| morceaux(&t, b)).map(|m| m.texte).collect() }

    #[test]
    fn une_formule_sur_sa_ligne_coupe_le_paragraphe() {
        assert_eq!(textes("<p>Soit\nle débit \\(q\\) : \\[q =\nvS\\] où \\(v\\) est<br>la vitesse.</p>"), ["Soit le débit \\(q\\)\u{a0}:", "\\[q = vS\\]", "où \\(v\\) est\nla vitesse."]);
        // Pas dans un titre ni dans une cellule : ils tiennent d'un bloc.
        assert_eq!(textes("<h2>La loi \\[x\\] ici</h2><table><tr><td>a \\[b\\] c</td></tr></table>"), ["La loi \\[x\\] ici", "a \\[b\\] c"]);
        let (t, b) = page_de("<pre>a \\(x\\)\n  b</pre>");
        assert!(morceaux(&t, &b[0])[0].formules.is_empty());
    }

    #[test]
    fn la_ponctuation_tient_a_ce_qui_la_precede() {
        let (t, b) = page_de("<p>Le « lit » : \\(a ; b\\) ; <b>puis</b> (\\(q\\)), fin</p>");
        let m = &morceaux(&t, &b[0])[0];
        assert_eq!(m.texte, "Le «\u{a0}lit\u{a0}»\u{a0}: \\(a ; b\\)\u{a0}; puis (\\(q\\)), fin");
        let gras = &b[0].styles[0].0;
        assert_eq!(&m.texte[m.place(gras.start)..m.place(gras.end)], "puis");
        let colle: Vec<_> = m.formules.iter().map(|f| collee(&m.texte, &f.0)).map(|(r, tex)| (&m.texte[r], tex)).collect();
        assert_eq!(colle, [("\\(a ; b\\)\u{a0};", "{a ; b}\\text{~;}".to_owned()), ("(\\(q\\)),", "\\text{(}{q}\\text{),}".to_owned())]);
        assert!(crate::formule::image(&colle[0].1, false, 20., Color::BLACK, 1.).is_some());
    }

    #[test]
    fn les_mots_se_comptent_comme_ils_se_montrent() {
        let f = Formes::new(["sum", "gravier"], Termes::default());
        let (t, b) = page_de("<p>Le gravier \\(\\sum_i m_{gravier}+gravier\\) et sum.</p><table><tr><td>gravier</td></tr></table>");
        // La formule entière ne compte qu'une fois, et `\\sum` n'est pas un mot.
        assert_eq!(termes(&t, &b, &f).len(), 4);
        assert_eq!(hauteur_avant(&t, &b, &f, 80., 30., 1.), 0.);
    }

    #[test]
    fn les_colonnes_se_partagent_la_page() {
        assert_eq!(colonnes(&[10., 10.], &[40., 50.], 200.), [40., 50.]);
        assert_eq!(colonnes(&[10., 10.], &[40., 110.], 85.), [25., 60.]);
        assert_eq!(colonnes(&[100., 300.], &[200., 300.], 200.), [50., 150.]);
    }

    #[test]
    fn les_dessins_gardes_sont_comptes() {
        let mut f = Figures::default();
        assert!(matches!(f.prend((0, 0), 256), (Some((_, None)), true)));
        assert!(!f.prend((0, 0), 256).1, "demandé une fois");
        f.recoit((0, 0), 128, None);
        assert!(f.prend((0, 0), 256).0.is_some(), "une réponse à une demande dépassée ne compte pas");
        f.recoit((0, 0), 256, Some(Fait { large: 1, haut: 1, rgba: vec![0; 4], taille: Some([8., 9.]) }));
        assert!(matches!(f.prend((0, 0), 256), (Some((_, Some([8., 9.]))), false)));
        f.recoit((0, 0), 256, None);
        assert!(matches!(f.prend((0, 0), 512), (None, false)), "refusé : on ne le redemande pas");
        for i in 0..60 { f.prend((1, i), 256); }
        assert_eq!(f.par.len(), GARDEES);
    }

    #[test]
    fn un_fichier_change_redevient_des_paragraphes() {
        let t = Toile::de(None, &mut [(1, "Un titre\n\n  du texte ".into())]);
        assert_eq!(t.pages[0].iter().map(|b| b.range.clone()).collect::<Vec<_>>(), [0..8, 12..20]);
    }
}
