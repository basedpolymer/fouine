//! L'enregistrement écouté dans Fouine : une barre au-dessus de la transcription, et l'image d'une vidéo.
//! Rien ne se charge avant ▶ : GStreamer (AVFoundation sur un Mac), que Rune ouvre à la première lecture, ne pèse ni sur le
//! lancement ni sur l'ouverture d'un document. Ce qu'il ne lit pas ici s'ouvre dehors, et on le dit.
use crate::etat::Etat;
use crate::moteur::{Contenu, Dehors, Doc};
use crate::theme::{self, Theme};
use crate::transcription::{FENETRE, blocs, debut, en_cours, moment};
use crate::vue::mot;
use rune::{Color, Cursor, El, Phase, Player, PlayerState, SurfaceFit, Tx, col, el, row};
use std::time::Duration;

/// Sans durée au bout de ce délai, GStreamer attend un greffon qu'il n'a pas. Il ne le dit pas toujours :
/// un mp3 sans `id3demux` reste muet, sans erreur.
const DELAI: f64 = 8.;
/// Le rythme de la barre : la position s'écrit à la seconde.
const PAS: Duration = Duration::from_millis(200);
/// Un pas au clavier, ou d'un lecteur d'écran.
const SAUT: f64 = 10.;
const VIDEOS: [&str; 8] = ["mp4", "m4v", "mov", "mkv", "webm", "avi", "mpg", "mpeg"];

pub struct Lecteur { doc: i64, ext: String, player: Player, lance: f64,
    /// Où la lecture a été demandée : là qu'elle reprend dehors si elle échoue.
    demande: u32,
    /// Où la main tient la barre.
    glisse: Option<f64>,
    /// Ce que l'écran montre : la seconde, si ça joue, la durée, la taille de l'image.
    vu: (u32, bool, Option<u32>, Option<(u32, u32)>),
    /// Le paragraphe en cours (page, rang), et si la page le suit : faire défiler soi-même l'arrête.
    paragraphe: Option<(u32, usize)>, pub suit: bool,
    /// La barre a mené ailleurs : la page y va d'un coup, le paragraphe vers le haut.
    saut: bool }

impl Lecteur {
    fn temps(&self) -> f64 { self.glisse.unwrap_or_else(|| self.player.time()).max(0.) }
    fn saute(&mut self, t: f64) { self.saut = true; self.va(t) }
    fn va(&mut self, t: f64) { self.demande = t.max(0.) as u32; self.suit = true; self.player.seek(t.max(0.)); }
}

/// Ce que macOS ne lit pas : inutile d'attendre qu'il échoue.
const SOURDS_MAC: [&str; 11] = ["ogg", "oga", "opus", "ogv", "mkv", "mka", "webm", "avi", "wma", "wmv", "flv"];

/// Ce que la lecture ne sait pas faire ici : une erreur, ou un silence trop long.
fn echoue(etat: &PlayerState, duree: Option<f64>, attente: f64) -> bool {
    matches!(etat, PlayerState::Failed(_)) || duree.is_none() && attente > DELAI
}

impl Etat {
    /// Ce format s'écoute dehors : ce système ne le lit pas, ou il vient d'y échouer.
    fn sourd(&self, ext: &str) -> bool { cfg!(target_os = "macos") && SOURDS_MAC.contains(&ext) || self.lect.sourds.contains(ext) }

    /// La seconde écoutée, si c'est ce document.
    pub fn temps_ecoute(&self, doc: i64) -> Option<f64> { self.lect.lecteur.as_ref().filter(|l| l.doc == doc).map(Lecteur::temps) }

    /// Écoute l'enregistrement à ce moment, ici si on peut.
    pub fn ecoute(&mut self, secondes: u32, tx: &mut Tx) {
        let Some(d) = &self.lect.doc else { return };
        let ext = d.ext.to_lowercase();
        let Some(c) = d.chemin.clone().filter(|_| !self.sourd(&ext)) else { return self.ecoute_dehors(secondes, tx) };
        if self.lect.lecteur.as_ref().is_none_or(|l| l.doc != d.id) {
            // Une vidéo naît muette dans Rune.
            let player = if VIDEOS.contains(&ext.as_str()) { let p = Player::file(c); p.set_muted(false); p } else { Player::audio(c) };
            self.lect.lecteur = Some(Lecteur { doc: d.id, ext, player, lance: tx.clock(), demande: secondes, glisse: None, vu: Default::default(), paragraphe: None, suit: true, saut: false });
        }
        if let Some(l) = &mut self.lect.lecteur { l.va(f64::from(secondes)); l.player.play(); }
        self.joue_seul();
        tx.wake_after(PAS);
    }
    /// ▶ et pause.
    pub fn joue_ou_pause(&mut self, tx: &mut Tx) {
        let Some(id) = self.lect.doc.as_ref().map(|d| d.id) else { return };
        match self.lect.lecteur.as_mut().filter(|l| l.doc == id) {
            Some(l) if l.player.is_playing() => l.player.pause(),
            Some(l) => { l.suit = true; l.player.play(); self.joue_seul(); }
            None => { if let Some(m) = self.moment_lu() { self.ecoute(m, tx); } }
        }
        tx.wake_after(PAS);
    }
    pub fn suspend(&mut self) { if let Some(l) = &self.lect.lecteur { l.player.pause(); } }
    /// Plus de son : le document se ferme, la fenêtre se cache.
    pub fn tait(&mut self) { self.lect.lecteur = None; }

    /// Le lecteur du bureau, à ce moment de l'enregistrement.
    pub fn ecoute_dehors(&mut self, secondes: u32, tx: &mut Tx) {
        // Jamais deux sons à la fois.
        self.suspend();
        match self.lect.doc.as_ref().map(|d| d.chemin.clone()) {
            Some(Some(c)) => self.moteur.dehors(Dehors { chemin: c, page: None, dossier: false, programme: false, temps: Some(secondes) }),
            Some(None) => self.dire(t!("The file is not there: is its disk plugged in?").into(), tx),
            None => {}
        }
    }

    /// À chaque image : la barre avance, le paragraphe en cours change. Vrai si l'écran change.
    pub fn suit_lecteur(&mut self, t: f64, tx: &mut Tx) -> bool {
        let Some(l) = &mut self.lect.lecteur else { return false };
        let duree = l.player.duration().filter(|d| *d > 0.);
        if echoue(&l.player.state(), duree, t - l.lance) {
            let (ext, demande) = (l.ext.clone(), l.demande);
            self.lect.lecteur = None;
            self.lect.sourds.insert(ext);
            self.ecoute_dehors(demande, tx);
            self.dire(t!("Fouine cannot play this recording here: it opens in its player.").into(), tx);
            return true
        }
        let joue = l.player.is_playing();
        if joue || l.player.is_seeking() { tx.wake_after(PAS); }
        let vu = (l.temps() as u32, joue, duree.map(|d| d as u32), l.player.natural_size());
        if vu == l.vu { return false }
        l.vu = vu;
        let (temps, suit) = (l.temps(), l.suit);
        let ici = self.lect.doc.as_ref().and_then(|d| paragraphe(d, temps));
        let Some(l) = &mut self.lect.lecteur else { return true };
        if ici != l.paragraphe && let Some((page, j)) = ici && std::mem::replace(&mut l.paragraphe, ici).is_some() && suit {
            let loin = std::mem::take(&mut l.saut) || page != self.lect.page;
            // Le défilement que la lecture provoque n'est pas un geste.
            let i = self.rang(page);
            self.lect.vise_ici(page, tx.clock());
            let cle = format!("p{i}/s{i}-{j}");
            if loin { self.lect.page = page; tx.scroll_key_to(cle, (self.lect.zone[1] * 0.2).round()); } else { tx.scroll_into_view(cle); }
        }
        self.lect.lecteur.iter_mut().for_each(|l| l.paragraphe = ici);
        true
    }
}

/// Le paragraphe où tombe une seconde : sa page, et son rang dans la page.
pub fn paragraphe(d: &Doc, t: f64) -> Option<(u32, usize)> {
    let Contenu::Texte { pages, .. } = &d.contenu else { return None };
    let page = d.premiere + t as u32 / FENETRE;
    let texte = &pages.iter().find(|p| p.0 == page)?.1;
    en_cours(&blocs(texte), t, debut(page + 1, d.premiere)).map(|j| (page, j))
}

fn rond(cle: &str, voix: &str, dessin: El, t: &Theme) -> El {
    row().key(cle).role("button").label(voix).focusable(true).size(32., 32.).center().radius(16.).fill(t.papier).border(1., t.trait_)
        .hover(t.encre.alpha(0.06)).cursor(Cursor::Pointer).child(dessin)
}

/// Le paquet de GStreamer qui lit ce format, vérifié format par format.
fn greffons(ext: &str) -> &'static str { if matches!(ext.to_lowercase().as_str(), "ogg" | "oga" | "opus") { "base" } else { "good" } }

/// La barre d'un enregistrement, et l'image d'une vidéo dessous.
pub fn barre(s: &Etat, d: &Doc, t: &Theme) -> Option<El> {
    if !d.duree || d.chemin.is_none() { return None }
    let tenue = || row().key("lecteur").w_full().h(46.).px(16.).gap(12.).items_center().fill(t.panneau).border_sides([0., 0., 1., 0.], t.trait_);
    let jouer = |joue: bool| if joue {
        let trait_ = || el().w(3.).h(12.).fill(t.encre);
        rond("jouer", t!("Pause"), row().gap(4.).child(trait_()).child(trait_()), t)
    } else { rond("jouer", t!("Listen"), mot("▶", theme::PETIT, t.encre), t) }.on_press(|s: &mut Etat, tx: &mut Tx| s.joue_ou_pause(tx));
    let Some(l) = s.lect.lecteur.as_ref().filter(|l| l.doc == d.id) else {
        let quand = moment(s.moment_lu()?);
        let sourd = s.sourd(&d.ext.to_lowercase());
        let dit = if sourd { t!("Listen from {time}, in its player", time = quand) } else { t!("Listen from {time}", time = quand) };
        return Some(tenue().child(jouer(false)).child(mot(dit, theme::CORPS, t.encre).shrink_by(0.))
            .children(sourd.then(|| mot(if cfg!(target_os = "macos") { t!("macOS does not play this format by itself.").into() } else { t!("GStreamer does not read this format here: its “{plugins}” plugins may be missing.", plugins = greffons(&d.ext)) }, theme::PETIT, t.doux).truncate().min_w(0.))))
    };
    let (temps, duree) = (l.temps(), l.vu.2.map(f64::from));
    let part = duree.map_or(0., |d| (temps / d.max(1.)).clamp(0., 1.)) as f32;
    let dit = match duree { Some(d) => t!("{time} of {total}", time = moment(temps as u32), total = moment(d as u32)), None => moment(temps as u32) };
    let mut tete = row().key("position").role("slider").label(t!("Position in the recording, {time}", time = dit)).grow(1.).min_w(40.).h(30.).items_center();
    if let Some(d) = duree {
        let vise = move |x: f32, l: f32| f64::from((x / l.max(1.)).clamp(0., 1.)) * d;
        tete = tete.focusable(true).cursor(Cursor::Pointer).range_value(temps.min(d), 0., d).range_step(SAUT)
            .on_step(move |s: &mut Etat, n, tx: &mut Tx| if let Some(l) = &mut s.lect.lecteur { let t = (l.temps() + f64::from(n) * SAUT).min(d); l.saute(t); tx.wake_after(PAS); })
            .on_drag(move |s: &mut Etat, g, tx| {
                let Some(l) = &mut s.lect.lecteur else { return };
                l.glisse = Some(vise(g.x, g.w));
                // L'image suit la main ; le son, seulement où elle lâche.
                if g.phase == Phase::Up { let t = l.glisse.take().unwrap_or(0.); if !g.cancelled() { l.saute(t); } } else if !l.player.is_audio() { l.player.seek_fast(vise(g.x, g.w)); }
                tx.instant();
                tx.wake_after(PAS);
            });
    }
    let filet = |c: Color| el().h(4.).radius(2.).fill(c);
    tete = tete.child(filet(t.accent).grow(part)).child(el().size(12., 12.).radius(6.).fill(t.encre)).child(filet(t.trait_).grow(1. - part));
    let barre = tenue().child(jouer(l.vu.1)).child(mot(moment(temps as u32), theme::CORPS, t.encre).min_w(44.).shrink_by(0.)).child(tete)
        .child(mot(duree.map_or_else(|| "…".into(), |d| moment(d as u32)), theme::CORPS, t.doux).shrink_by(0.));
    if l.player.is_audio() { return Some(barre) }
    // L'image prend au plus de quoi laisser lire la transcription dessous.
    let (l0, h0) = l.vu.3.unwrap_or((16, 9));
    let h = (s.lect.zone[0] * h0 as f32 / l0.max(1) as f32).min(s.haut_image());
    Some(col().key("ecran").w_full().child(barre).child(el().key("image").role("img").label(t!("The picture of the video")).w_full().h(h.round()).fill(Color::BLACK).video(&l.player, SurfaceFit::Fit)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn un_silence_trop_long_vaut_un_echec() {
        let (charge, casse) = (PlayerState::Loading, PlayerState::Failed("missing plugin".into()));
        assert!(echoue(&casse, None, 0.) && echoue(&charge, None, 9.));
        assert!(!echoue(&charge, None, 1.) && !echoue(&PlayerState::Playing, Some(60.), 100.));
    }
}
