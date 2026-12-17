//! Le fil qui dessine les pages PDF. La vue publie les pages voulues ; il prend toujours la plus
//! urgente, donc un défilement rapide n'accumule rien.
use pdfium_render::prelude::*;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};

#[derive(Default)]
struct Voulu { chemin: Option<PathBuf>, tour: u64, pages: Vec<(u32, u32)> }

/// Ce que la vue demande : un document, puis des (page, largeur en pixels).
#[derive(Clone, Default)]
pub struct File(Arc<(Mutex<Voulu>, Condvar)>);

pub enum Rendu {
    Ouvert { tour: u64, tailles: Vec<(f32, f32)> },
    Page { tour: u64, page: u32, largeur: u32, hauteur: u32, rgba: Vec<u8>, texte: Option<(String, Vec<[f32; 4]>)> },
    Echec { tour: u64, motif: String },
}

impl File {
    fn verrou(&self) -> MutexGuard<'_, Voulu> { self.0.0.lock().unwrap_or_else(|e| e.into_inner()) }
    pub fn ouvre(&self, chemin: PathBuf, tour: u64) {
        *self.verrou() = Voulu { chemin: Some(chemin), tour, pages: vec![] };
        self.0.1.notify_one();
    }
    pub fn ferme(&self, tour: u64) { *self.verrou() = Voulu { tour, ..Default::default() }; self.0.1.notify_one(); }
    pub fn pages(&self, pages: Vec<(u32, u32)>) { self.verrou().pages = pages; self.0.1.notify_one(); }

    pub fn demarre(&self, envoie: impl Fn(Rendu) + Send + 'static) {
        let file = self.clone();
        std::thread::Builder::new().name("pdf".into()).spawn(move || {
            let mut fait = 0;
            loop {
                let (chemin, tour) = {
                    let mut v = file.verrou();
                    while v.tour == fait || v.chemin.is_none() { fait = v.tour; v = file.0.1.wait(v).unwrap_or_else(|e| e.into_inner()); }
                    (v.chemin.clone().unwrap_or_default(), v.tour)
                };
                fait = tour;
                if let Err(e) = file.sert(chemin, tour, &envoie) { envoie(Rendu::Echec { tour, motif: e }); }
            }
        }).expect("fil PDF");
    }

    /// Un document, jusqu'à ce que la vue en demande un autre.
    fn sert(&self, chemin: PathBuf, tour: u64, envoie: &impl Fn(Rendu)) -> Result<(), String> {
        let dit = |e: PdfiumError| format!("{e}");
        let doc = fouine_extract::pdfium().map_err(|e| e.to_string())?.load_pdf_from_file(&chemin, None).map_err(dit)?;
        let pages = doc.pages();
        envoie(Rendu::Ouvert { tour, tailles: pages.page_sizes().map_err(dit)?.iter().map(|r| (r.width().value, r.height().value)).collect() });
        let (mut faites, mut lues): (HashMap<u32, u32>, HashSet<u32>) = Default::default();
        loop {
            let (page, largeur) = {
                let mut v = self.verrou();
                loop {
                    if v.tour != tour { return Ok(()) }
                    faites.retain(|p, _| v.pages.iter().any(|(q, _)| q == p));
                    if let Some(x) = v.pages.iter().find(|(p, l)| faites.get(p) != Some(l)) { break *x; }
                    v = self.0.1.wait(v).unwrap_or_else(|e| e.into_inner());
                }
            };
            faites.insert(page, largeur);
            // Une page abîmée reste blanche, les autres se lisent.
            let Ok(p) = pages.get(page as i32 - 1) else { continue };
            let reglage = PdfRenderConfig::new().set_target_width(largeur as i32).set_maximum_height(16_000);
            let Ok(image) = p.render_with_config(&reglage) else { continue };
            let (l, h) = (image.width() as u32, image.height() as u32);
            let mut rgba = image.as_raw_bytes().to_vec();
            for q in rgba.as_chunks_mut::<4>().0 { q.swap(0, 2); q[3] = 255; }
            // Le texte une seule fois par page tant que le document est ouvert.
            let texte = lues.insert(page).then(|| texte(&p)).flatten();
            envoie(Rendu::Page { tour, page, largeur: l, hauteur: h, rgba, texte });
        }
    }
}

/// Le texte et la boîte de chaque caractère, en points depuis le haut à gauche.
fn texte(p: &PdfPage) -> Option<(String, Vec<[f32; 4]>)> {
    let haut = p.height().value;
    let (mut s, mut boites) = (String::new(), Vec::new());
    for c in p.text().ok()?.chars().iter() {
        let Some(ch) = c.unicode_char() else { continue };
        let ch = match ch { '\u{2}' | '\u{FFFE}' => '-', '\r' => ' ', c if c.is_control() && c != '\n' => ' ', c => c };
        let b = c.loose_bounds().map(|b| [b.left().value, haut - b.top().value, b.width().value, b.height().value]).unwrap_or_default();
        s.push(ch);
        boites.push(if ch.is_whitespace() { [0.; 4] } else { b });
    }
    Some((s, boites)).filter(|t| !t.0.trim().is_empty())
}
