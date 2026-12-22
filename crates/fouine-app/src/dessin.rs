//! Le dessin des pages (PDF, DjVu, bandes dessinées, photos), dans un processus à part : un fichier
//! défectueux y fait tomber PDFium ou un décodeur sans emporter la fenêtre. Ici vivent les deux côtés,
//! l'enfant ([`dessinateur`]) et le fil qui lui parle ([`File`]).
use fouine_extract::{Viewer, process::{self, Failure, Process}};
use pdfium_render::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

/// Argument caché qui fait de l'application un dessinateur.
pub const DESSIN: &str = "__dessin";
const MEMOIRE: u64 = 3 << 30;
const PATIENCE: Duration = Duration::from_secs(20);
/// Chutes tolérées dans un document avant de renoncer à ses images.
const CHUTES: usize = 8;

#[derive(Serialize, Deserialize)]
enum Demande { Ouvre { chemin: OsString, ext: String }, Page { page: u32, largeur: u32, texte: bool } }
#[derive(Serialize, Deserialize)]
enum Reponse { Ouvert(Vec<(f32, f32)>), Page { largeur: u32, hauteur: u32, texte: Option<Texte> }, Echec(String) }
/// Le texte d'une page et la boîte de chaque caractère, en points depuis le haut à gauche de la page
/// telle qu'elle se dessine (recadrée, tournée).
pub type Texte = (String, Vec<[f32; 4]>);

/// Ce format se montre page à page ; les autres, par le texte de l'index.
pub fn dessinable(ext: &str) -> bool { PDF.contains(&ext) || Viewer::handles(ext) }
/// Dessinés par PDFium.
const PDF: [&str; 2] = ["pdf", "ai"];

// L'enfant

enum Ouvert { Pdf(PdfDocument<'static>), Autre(Viewer) }

pub fn dessinateur() -> ! {
    let mut ouvert: Option<Ouvert> = None;
    let fin = process::serve(Some(MEMOIRE), |d: Demande, _| match d {
        Demande::Ouvre { chemin, ext } => {
            ouvert = None;
            match ouvre(Path::new(&chemin), &ext) { Ok((doc, t)) => { ouvert = Some(doc); (Reponse::Ouvert(t), vec![]) } Err(e) => (Reponse::Echec(e), vec![]) }
        }
        Demande::Page { page, largeur, texte } => match ouvert.as_mut().ok_or("no document open".to_owned()).and_then(|d| dessine(d, page, largeur, texte)) {
            Ok(r) => r,
            Err(e) => (Reponse::Echec(e), vec![]),
        },
    });
    std::process::exit(fin.is_err() as i32)
}
fn ouvre(chemin: &Path, ext: &str) -> Result<(Ouvert, Vec<(f32, f32)>), String> {
    if !PDF.contains(&ext) {
        let v = Viewer::open(chemin, ext).map_err(|e| e.to_string())?;
        let t = v.sizes().iter().map(|t| (t.0 as f32, t.1 as f32)).collect();
        return Ok((Ouvert::Autre(v), t))
    }
    let doc = fouine_extract::pdfium().map_err(|e| e.to_string())?.load_pdf_from_file(chemin, None).map_err(|e| e.to_string())?;
    let t: Vec<_> = doc.pages().page_sizes().map_err(|e| e.to_string())?.iter().map(|r| (r.width().value, r.height().value)).collect();
    if t.is_empty() { return Err("no page".into()) }
    Ok((Ouvert::Pdf(doc), t))
}
fn dessine(doc: &mut Ouvert, page: u32, largeur: u32, texte: bool) -> Result<(Reponse, Vec<u8>), String> {
    let doc = match doc {
        Ouvert::Pdf(doc) => doc,
        Ouvert::Autre(v) => {
            let image = v.draw(page, largeur).map_err(|e| e.to_string())?;
            let taille = v.sizes()[page as usize - 1];
            let rgba = image.pixels.as_chunks::<3>().0.iter().flat_map(|p| [p[0], p[1], p[2], 255]).collect();
            let texte = texte.then(|| calque(&v.lines(page), (taille.0 as f32, taille.1 as f32)));
            return Ok((Reponse::Page { largeur: image.width, hauteur: image.height, texte }, rgba))
        }
    };
    let p = doc.pages().get(page as i32 - 1).map_err(|e| e.to_string())?;
    let reglage = PdfRenderConfig::new().set_target_width(largeur as i32).set_maximum_height(16_000);
    let image = p.render_with_config(&reglage).map_err(|e| e.to_string())?;
    let mut rgba = image.as_raw_bytes().to_vec();
    for q in rgba.as_chunks_mut::<4>().0 { q.swap(0, 2); q[3] = 255; }
    Ok((Reponse::Page { largeur: image.width() as u32, hauteur: image.height() as u32, texte: texte.then(|| lis(&p)) }, rgba))
}
/// Un huitième de point : la conversion de pdfium rend des pixels entiers.
const FIN: f32 = 8.;

fn lis(p: &PdfPage) -> Texte {
    // Les boîtes de pdfium sont dans l'espace de la page entière (MediaBox), l'image montre la page
    // recadrée (CropBox) et tournée (/Rotate) : sur un livre recadré, chaque surlignage tombait à
    // côté de son mot. pdfium passe de l'un à l'autre comme il dessine ; les deux coins, pour une
    // page tournée.
    let fin = PdfRenderConfig::new().scale_page_by_factor(FIN);
    let vers = |x: PdfPoints, y: PdfPoints| p.points_to_pixels(x, y, &fin).ok().map(|(a, b)| (a as f32 / FIN, b as f32 / FIN));
    let (mut s, mut boites) = (String::new(), Vec::new());
    let Ok(t) = p.text() else { return (s, boites) };
    for c in t.chars().iter() {
        let Some(ch) = c.unicode_char() else { continue };
        let ch = match ch { '\u{2}' | '\u{FFFE}' => '-', '\r' => ' ', c if c.is_control() && c != '\n' => ' ', c => c };
        let b = c.loose_bounds().ok().and_then(|b| {
            let ((x0, y0), (x1, y1)) = (vers(b.left(), b.top())?, vers(b.right(), b.bottom())?);
            Some([x0.min(x1), y0.min(y1), (x1 - x0).abs(), (y1 - y0).abs()])
        }).unwrap_or_default();
        s.push(ch);
        boites.push(if ch.is_whitespace() || b.iter().any(|v| !v.is_finite()) { [0.; 4] } else { b });
    }
    if s.trim().is_empty() { Default::default() } else { (s, boites) }
}

// La fenêtre

#[derive(Default)]
struct Voulu { chemin: Option<(PathBuf, String)>, tour: u64, pages: Vec<(u32, u32)>, fini: bool }

/// Ce que la vue demande : un document, puis des (page, largeur en pixels). Le fil prend toujours la
/// page la plus urgente, donc un défilement rapide n'accumule rien.
#[derive(Clone, Default)]
pub struct File(Arc<(Mutex<Voulu>, Condvar)>);

pub enum Rendu {
    Ouvert { tour: u64, tailles: Vec<(f32, f32)> },
    /// `texte` : seulement au premier dessin de la page ; vide si elle n'en a pas.
    Page { tour: u64, page: u32, largeur: u32, hauteur: u32, rgba: Vec<u8>, texte: Option<Texte> },
    Echec { tour: u64, motif: String },
}

impl File {
    fn verrou(&self) -> MutexGuard<'_, Voulu> { self.0.0.lock().unwrap_or_else(|e| e.into_inner()) }
    pub fn ouvre(&self, chemin: PathBuf, ext: String, tour: u64) {
        *self.verrou() = Voulu { chemin: Some((chemin, ext)), tour, ..Default::default() };
        self.0.1.notify_one();
    }
    pub fn ferme(&self, tour: u64) { *self.verrou() = Voulu { tour, ..Default::default() }; self.0.1.notify_one(); }
    /// Une fenêtre se ferme : son fil s'arrête, et le processus qui dessinait avec lui.
    pub fn finit(&self) { *self.verrou() = Voulu { tour: u64::MAX, fini: true, ..Default::default() }; self.0.1.notify_one(); }
    pub fn pages(&self, pages: Vec<(u32, u32)>) { self.verrou().pages = pages; self.0.1.notify_one(); }

    pub fn demarre(&self, envoie: impl Fn(Rendu) + Send + 'static) {
        let file = self.clone();
        std::thread::Builder::new().name("dessin".into()).spawn(move || {
            let (mut fait, mut enfant) = (0, None);
            loop {
                let ((chemin, ext), tour) = {
                    let mut v = file.verrou();
                    while v.tour == fait || v.chemin.is_none() { if v.fini { return } fait = v.tour; v = file.0.1.wait(v).unwrap_or_else(|e| e.into_inner()); }
                    (v.chemin.clone().unwrap_or_default(), v.tour)
                };
                fait = tour;
                if let Err(motif) = file.sert(&chemin, ext, tour, &mut enfant, &envoie) { envoie(Rendu::Echec { tour, motif }); }
            }
        }).expect("fil du dessin");
    }

    /// Une demande à l'enfant, lancé au besoin. `Ok(None)` : la vue est passée à autre chose.
    fn demande(&self, enfant: &mut Option<Process>, d: &Demande, tour: u64) -> Result<Option<(Reponse, Vec<u8>)>, String> {
        let mut p = match enfant.take() {
            Some(p) => p,
            None => Process::start(&fouine_core::paths::this_program(), [DESSIN]).map_err(|e| e.to_string())?,
        };
        match p.ask(d, &[], PATIENCE, &|| self.verrou().tour != tour) {
            Ok(r) => { *enfant = Some(p); Ok(Some(r)) }
            Err(Failure::Cancelled) => Ok(None),
            Err(Failure::Late(_)) => Err("drawing took too long".into()),
            Err(Failure::Died(m)) => Err(format!("the drawing process died: {m}")),
        }
    }

    /// Un document, jusqu'à ce que la vue en demande un autre.
    fn sert(&self, chemin: &Path, ext: String, tour: u64, enfant: &mut Option<Process>, envoie: &impl Fn(Rendu)) -> Result<(), String> {
        let ouvre = Demande::Ouvre { chemin: chemin.into(), ext };
        match self.demande(enfant, &ouvre, tour)? {
            Some((Reponse::Ouvert(tailles), _)) => envoie(Rendu::Ouvert { tour, tailles }),
            Some((Reponse::Echec(m), _)) => return Err(m),
            _ => return Ok(()),
        }
        let (mut faites, mut lues): (HashMap<u32, u32>, HashSet<u32>) = Default::default();
        // Les pages qui ont fait tomber l'enfant : elles restent blanches, les autres se lisent.
        let (mut fatales, mut chutes) = (HashSet::new(), Vec::new());
        loop {
            let (page, largeur) = {
                let mut v = self.verrou();
                loop {
                    if v.tour != tour { return Ok(()) }
                    // La vue oublie l'image ET le texte d'une page qui s'éloigne.
                    faites.retain(|p, _| v.pages.iter().any(|(q, _)| q == p));
                    lues.retain(|p| faites.contains_key(p));
                    if let Some(x) = v.pages.iter().find(|(p, l)| faites.get(p) != Some(l) && !fatales.contains(p)) { break *x; }
                    v = self.0.1.wait(v).unwrap_or_else(|e| e.into_inner());
                }
            };
            faites.insert(page, largeur);
            match self.demande(enfant, &Demande::Page { page, largeur, texte: !lues.contains(&page) }, tour) {
                Ok(Some((Reponse::Page { largeur, hauteur, texte }, rgba))) => {
                    lues.insert(page);
                    envoie(Rendu::Page { tour, page, largeur, hauteur, rgba, texte });
                }
                Ok(None) => return Ok(()),
                // Une page abîmée, l'enfant tient toujours.
                Ok(Some(_)) => { fatales.insert(page); }
                Err(m) => {
                    // Une seconde chance : la première chute venait peut-être d'ailleurs.
                    if chutes.contains(&page) { fatales.insert(page); } else { faites.remove(&page); }
                    chutes.push(page);
                    if chutes.len() >= CHUTES { return Err(m) }
                    if !matches!(self.demande(enfant, &ouvre, tour)?, Some((Reponse::Ouvert(_), _))) { return Err(m) }
                }
            }
        }
    }
}

/// Le texte d'un scan ou d'un DjVu, posé sur son image : chaque mot dans sa boîte, ou toute la ligne dans la
/// sienne si l'index ne connaît pas les mots. Les lettres s'y partagent la place selon leur largeur habituelle.
pub fn calque(lignes: &[fouine_core::OcrLine], taille: (f32, f32)) -> Texte {
    let large = |c: char| match c {
        'i' | 'l' | 'j' | 'I' | '.' | ',' | ';' | ':' | '\'' | '’' | '!' | '|' => 0.5,
        't' | 'f' | 'r' | '(' | ')' | '-' => 0.7, ' ' => 0.55,
        'm' | 'w' | 'M' | 'W' => 1.6, c if c.is_uppercase() => 1.3, _ => 1.,
    };
    let (mut s, mut boites) = (String::new(), vec![]);
    let mut pose = |texte: &str, [x, y, w, h]: [f64; 4]| {
        let total: f32 = texte.chars().map(large).sum();
        let (mut x, y, w, h) = (x as f32 * taille.0, (1. - y - h) as f32 * taille.1, w as f32 * taille.0, h as f32 * taille.1);
        for c in texte.chars() {
            let pas = w * large(c) / total;
            s.push(c);
            boites.push(if c.is_whitespace() { [0.; 4] } else { [x, y, pas, h] });
            x += pas;
        }
    };
    for l in lignes.iter().filter(|l| !l.text.trim().is_empty() && [l.x, l.y, l.w, l.h].iter().all(|v| v.is_finite())) {
        let mots: Vec<&str> = l.text.split_whitespace().collect();
        if mots.len() == l.words.len() && l.words.iter().all(|m| [m.x, m.y, m.w, m.h].iter().all(|v| v.is_finite())) {
            for (i, (mot, m)) in mots.iter().zip(&l.words).enumerate() {
                if i > 0 { pose(" ", [0.; 4]); }
                pose(mot, [m.x, m.y, m.w, m.h]);
            }
        } else { pose(&l.text, [l.x, l.y, l.w, l.h]); }
        pose("\n", [0.; 4]);
    }
    (s, boites)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn le_calque_couvre_la_ligne() {
        let l = fouine_core::OcrLine { text: "le mot".into(), x: 0.1, y: 0.8, w: 0.5, h: 0.05, confidence: 1., words: vec![] };
        let (s, b) = calque(&[l], (600., 800.));
        assert_eq!((s.as_str(), b.len()), ("le mot\n", 7));
        // L'origine de la base est en bas, celle de l'écran en haut.
        assert!((b[0][0] - 60.).abs() < 0.1 && (b[0][1] - 120.).abs() < 0.1);
        assert!((b[5][0] + b[5][2] - 360.).abs() < 0.1 && b[3][0] > b[1][0] + b[1][2]);
    }
    #[test]
    fn le_calque_suit_les_mots() {
        use fouine_core::WordBox;
        let words = vec![WordBox { x: 0.1, y: 0.8, w: 0.1, h: 0.05 }, WordBox { x: 0.5, y: 0.8, w: 0.1, h: 0.05 }];
        let l = fouine_core::OcrLine { text: "le mot".into(), x: 0.1, y: 0.8, w: 0.5, h: 0.05, confidence: 1., words };
        let (s, b) = calque(&[l], (600., 800.));
        assert_eq!((s.as_str(), b.len()), ("le mot\n", 7));
        assert!((b[1][0] + b[1][2] - 120.).abs() < 0.1 && (b[3][0] - 300.).abs() < 0.1 && (b[5][0] + b[5][2] - 360.).abs() < 0.1);
    }
}
