//! L'onglet « Lecture » : ce que Fouine lit (images, sons et vidéos, ce qui s'y dit), dans quelles
//! langues, avec quels modèles, et combien de lecteurs à la fois.
use crate::etat::Etat;
use crate::reglages::{aide, case, impose, note_imposee, titre, trait_};
use crate::textes::{nombre, octets, pour_cent, texte};
use crate::theme::{self, Theme};
use crate::vue::{bouton, mot};
use fouine_core::settings::{self, Spec};
use fouine_engine::models::{self, Model};
use rune::{El, Tx, col, el, row};
use std::time::Duration;

/// Les langues proposées : celles que les modèles connaissent, dites par le cœur ; une langue
/// déjà réglée avec sa région s'y ajoute.
const LANGUES: &[&str] = settings::LANGUAGES;

/// Une langue déjà réglée avec sa région (fr-FR) prend la place de la langue seule : deux cases
/// « Français » et « Français (France) » ne diraient pas laquelle compte.
fn proposees(choisies: &[String]) -> Vec<String> {
    let de = |c: &str| c.split(['-', '_']).next().unwrap_or_default().to_lowercase();
    let mut codes: Vec<String> = LANGUES.iter().flat_map(|l| {
        let reglees: Vec<String> = choisies.iter().filter(|c| de(c) == *l).cloned().collect();
        if reglees.is_empty() { vec![l.to_string()] } else { reglees }
    }).collect();
    codes.extend(choisies.iter().filter(|c| !LANGUES.contains(&de(c).as_str())).cloned());
    codes
}

fn langue(code: &str) -> Option<&'static str> {
    Some(match code {
        "fr" => cle!("French"), "en" => cle!("English"), "de" => cle!("German"), "es" => cle!("Spanish"), "it" => cle!("Italian"),
        "pt" => cle!("Portuguese"), "nl" => cle!("Dutch"), "pl" => cle!("Polish"), "el" => cle!("Greek"), "ja" => cle!("Japanese"),
        "zh" => cle!("Chinese"), "ar" => cle!("Arabic"), "ko" => cle!("Korean"), "vi" => cle!("Vietnamese"),
        // Celles-ci, macOS seul les lit, sur un scan.
        "cs" => cle!("Czech"), "da" => cle!("Danish"), "id" => cle!("Indonesian"), "ms" => cle!("Malay"), "nb" => cle!("Norwegian"), "ro" => cle!("Romanian"),
        "ru" => cle!("Russian"), "sv" => cle!("Swedish"), "th" => cle!("Thai"), "tr" => cle!("Turkish"), "uk" => cle!("Ukrainian"),
        _ => return None,
    })
}
fn region(code: &str) -> Option<&'static str> {
    Some(match code {
        "FR" => cle!("France"), "US" => cle!("United States"), "GB" => cle!("United Kingdom"), "DE" => cle!("Germany"), "ES" => cle!("Spain"),
        "IT" => cle!("Italy"), "PT" => cle!("Portugal"), "BR" => cle!("Brazil"), "NL" => cle!("Netherlands"), "PL" => cle!("Poland"),
        "JP" => cle!("Japan"), "SA" => cle!("Saudi Arabia"), "KR" => cle!("South Korea"), "CA" => cle!("Canada"),
        "BE" => cle!("Belgium"), "CH" => cle!("Switzerland"), "Hans" => cle!("Simplified"), "Hant" => cle!("Traditional"),
        _ => return None,
    })
}

/// « Français (France) » ; une région inconnue laisse la langue seule ; un code inconnu reste tel quel.
pub fn nom_langue(code: &str) -> String {
    let mut morceaux = code.split(['-', '_']);
    let Some(l) = morceaux.next().and_then(langue) else { return code.to_owned() };
    match morceaux.next().and_then(region) {
        Some(r) => format!("{} ({})", texte(l), texte(r)),
        None => texte(l).to_owned(),
    }
}

/// Un modèle qui s'installe : où en est-il.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Installation { pub en_cours: Option<(&'static str, u64, u64)>, pub fin: Option<(&'static str, Result<(), String>)> }

/// Les octets déjà là : les morceaux finis, et le `.part` de celui qui arrive.
fn arrives(m: &Model, dir: &std::path::Path) -> u64 {
    m.pieces.iter().map(|p| {
        let taille = |n: &str| std::fs::metadata(dir.join(n)).map_or(0, |x| x.len());
        taille(p.name).max(taille(&format!("{}.part", p.name))).min(p.bytes)
    }).sum()
}

impl Etat {
    /// `fouine models install`, sans terminal : le téléchargement se suit à la taille de ce qui arrive.
    fn installe(&mut self, m: &'static Model) {
        if self.reg.modele.en_cours.is_some() { return }
        let dir = models::dir();
        self.reg.modele = Installation { en_cours: Some((m.name, arrives(m, &dir), m.bytes())), fin: None };
        let Some(h) = crate::poignee() else { return };
        let fini = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (h2, f2, d2) = (h.clone(), fini.clone(), dir.clone());
        std::thread::spawn(move || {
            while !f2.load(std::sync::atomic::Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(500));
                let n = arrives(m, &d2);
                h2.update(move |s, _| if let Some(e) = &mut s.reg.modele.en_cours { e.1 = n });
            }
        });
        std::thread::spawn(move || {
            let r = m.install(&dir, None, &mut |_| {}).map_err(|e| e.to_string());
            fini.store(true, std::sync::atomic::Ordering::Relaxed);
            h.update(move |s, _| s.reg.modele = Installation { en_cours: None, fin: Some((m.name, r)) });
        });
    }
    fn desinstalle(&mut self, m: &'static Model, tx: &mut Tx) {
        match m.remove(&models::dir()) {
            Ok(n) => self.dire(t!("{size} freed.", size = octets(n)), tx),
            Err(e) => self.dire(e.to_string(), tx),
        }
    }
}

pub fn onglet(s: &Etat, t: &Theme) -> El {
    let b = s.reg.base.as_ref();
    let oui = |spec: &Spec| b.is_some_and(|b| b.bool(spec));
    let coche = |cle: &str, nom: &str, spec: &'static Spec, actif: bool| {
        let (v, libre) = (oui(spec), actif && !impose(s, spec));
        let k = case(cle, nom, v, libre, t);
        if libre { k.on_press(move |s: &mut Etat| s.regle_base(spec, (!v).to_string())) } else { k }
    };
    let medias = oui(&settings::EXTRACT_MEDIA);
    let mut c = col().w_full().gap(8.)
        .child(titre(t!("Images"), t))
        .child(coche("images", t!("Index images (photos, scans, camera RAW files)"), &settings::EXTRACT_IMAGES, true))
        .child(aide(t!("Every image has to be read one by one: on a large folder of photos, this can keep Fouine busy for hours."), t))
        .child(aide(t!("Fouine reads the text of photographed documents; shop signs, labels and decorative lettering often escape it."), t))
        .child(trait_(t)).child(titre(t!("Sound and video files"), t))
        .child(coche("medias", t!("Index audio and video files (titles, artists, chapters…)"), &settings::EXTRACT_MEDIA, true))
        .child(col().w_full().pl(28.).gap(6.)
            .child(coche("transcrire", t!("Also write down what is said in them"), &settings::EXTRACT_TRANSCRIBE, medias))
            .child(aide(t!("Fouine listens on this computer and writes down the words. Nothing is sent anywhere. Count roughly the length of the recording."), t))
            .child(pas_a_pas(s, "minutes", t!("Longest recording to write down (minutes)"), &settings::TRANSCRIBE_MAX_MINUTES, 10, medias, t)));
    for spec in [&settings::EXTRACT_IMAGES, &settings::EXTRACT_MEDIA, &settings::EXTRACT_TRANSCRIBE] {
        if impose(s, spec) { c = c.child(note_imposee(spec, t)); }
    }
    // Les paquets d'Anki, recopiés à côté de l'index pour être cherchés (le Swift : les sources).
    let anki = oui(&settings::SOURCES_ANKI);
    c = c.child(trait_(t)).child(titre(t!("Notes from other applications"), t))
        .child(case("anki", t!("Search my Anki decks"), anki, true, t).on_press(move |s: &mut Etat| s.ordonne(crate::dossiers::Ordre::Anki(!anki))))
        .child(aide(t!("Fouine copies each deck as text next to its index, one page per card, and never writes into Anki. Turned off, the copies are deleted."), t));
    c.child(trait_(t)).child(langues(s, t)).child(trait_(t)).child(modeles(s, t)).child(trait_(t))
        .child(titre(t!("How much Fouine does at once"), t))
        .child(pas_a_pas(s, "lecteurs", t!("Documents read at once by this window and the command"), &settings::EXTRACT_JOBS, 1, true, t))
        .child(pas_a_pas(s, "lecteurs-auto", t!("Documents read at once by automatic updates"), &settings::AGENT_EXTRACT_JOBS, 1, true, t))
        .child(aide(t!("Reading documents takes a lot of memory: beyond four at once, the computer slows down more than Fouine speeds up."), t))
}

/// Un nombre borné, avec ses deux boutons.
fn pas_a_pas(s: &Etat, cle: &str, nom: &str, spec: &'static Spec, pas: i64, actif: bool, t: &Theme) -> El {
    let v = s.reg.base.as_ref().map_or(0, |b| b.int(spec));
    let settings::Kind::Int { min, max } = spec.kind else { return el() };
    let libre = actif && !impose(s, spec);
    let bout = |signe: &str, vers: i64| {
        let b = bouton(&format!("{cle}{signe}"), signe, t).w(32.);
        if libre && vers != v { b.on_press(move |s: &mut Etat| s.regle_base(spec, vers.to_string())) } else { b }
    };
    row().key(cle.to_owned()).w_full().gap(10.).items_center()
        .child(mot(nom, theme::CORPS, if libre { t.encre } else { t.doux }).wrap().grow(1.).min_w(0.))
        .child(bout("−", (v - pas).max(min))).child(row().w(44.).justify_center().child(mot(nombre(v), theme::FORT, t.encre))).child(bout("+", (v + pas).min(max)))
}

fn langues(s: &Etat, t: &Theme) -> El {
    let spec = &settings::OCR_LANGUAGES;
    let choisies = s.reg.base.as_ref().map(|b| b.list(spec)).unwrap_or_default();
    let mut codes = proposees(&choisies);
    // L'ordre des noms, pas celui des codes.
    codes.sort_by_key(|c| nom_langue(c).to_lowercase());
    let libre = !impose(s, spec);
    let cases = codes.into_iter().map(|code| {
        let oui = choisies.contains(&code);
        let k = case(&format!("langue-{code}"), &nom_langue(&code), oui, libre, t).w(250.);
        if !libre { return k }
        let mut apres = choisies.clone();
        if oui { apres.retain(|c| *c != code) } else { apres.push(code.clone()) }
        k.on_press(move |s: &mut Etat, tx: &mut Tx| {
            // Aucune langue, c'est refusé : la parole ne saurait plus quoi écouter.
            if apres.is_empty() { return s.dire(t!("Keep at least one language.").into(), tx) }
            s.regle_base(spec, apres.join(","));
        })
    });
    let (nom, sens) = if cfg!(target_os = "macos") {
        (t!("Languages of your scans and recordings"), t!("macOS reads scanned pages in these languages only, the first ones first. What is said in a recording is recognised without them."))
    } else {
        (t!("Languages spoken in your recordings"), t!("Scanned pages are read in every language at once. These languages guide the writing down of what is said; ticking several makes it slower."))
    };
    col().w_full().gap(6.).child(titre(nom, t))
        .child(aide(sens, t))
        .child(row().w_full().flex_wrap().children(cases))
        .children((!libre).then(|| note_imposee(spec, t)))
}

fn modeles(s: &Etat, t: &Theme) -> El {
    let dir = models::dir();
    let i = &s.reg.modele;
    let lignes = models::ALL.iter().map(|m| {
        let m: &'static Model = m;
        let la = m.installed(&dir);
        let nom = match m.name { "ocr" => t!("Reading scanned pages"), "speech" => t!("Writing down speech, with a graphics card"), _ => t!("Writing down speech, without a graphics card") };
        let mut r = row().key(format!("modele-{}", m.name)).w_full().gap(10.).items_center()
            .child(col().grow(1.).min_w(0.).child(mot(nom, theme::CORPS, t.encre)).child(mot(if la { t!("Installed").into() } else { octets(m.bytes()) }, theme::PETIT, t.doux)));
        r = match i.en_cours {
            Some((n, fait, total)) if n == m.name => r.child(mot(pour_cent(fait as f64 / total.max(1) as f64), theme::PETIT, t.doux))
                .child(el().w(120.).h(4.).radius(2.).fill(t.trait_).child(el().absolute(0., 0.).w(120. * fait as f32 / total.max(1) as f32).h(4.).radius(2.).fill(t.encre))),
            _ if la => r.child(bouton(&format!("retire-{}", m.name), t!("Remove"), t).on_press(move |s: &mut Etat, tx: &mut Tx| s.desinstalle(m, tx))),
            Some(_) => r,
            None => r.child(bouton(&format!("installe-{}", m.name), t!("Install"), t).on_press(move |s: &mut Etat| s.installe(m))),
        };
        r
    });
    let fin = match &i.fin {
        Some((_, Ok(()))) => Some(t!("Installed. Fouine will use it at the next update.").to_owned()),
        Some((_, Err(e))) => Some(t!("The installation stopped: {error}", error = e)),
        None => None,
    };
    col().w_full().gap(8.).child(titre(t!("Recognition models"), t))
        .child(aide(if cfg!(target_os = "macos") {
            t!("macOS reads scans by itself; writing down speech needs a model. Installing one downloads it once from its publisher; its fingerprint is checked before use.")
        } else {
            t!("Reading scans and writing down speech need a model. Installing one downloads it once from its publisher; its fingerprint is checked before use.")
        }, t))
        .children(lignes)
        .children(fin.map(|f| mot(f, theme::PETIT_FORT, t.encre).wrap().w_full()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::textes::Langue;

    /// Le Swift : MediaSettings. La parole mise par écrit a ses mots, ni « transcription » ni
    /// « reconnaissance vocale », et n'est pas un scan ; les réglages des médias sont allumés
    /// d'office, la durée bornée, et chacun a sa case.
    #[test]
    fn la_parole_a_ses_mots_et_les_medias_leurs_cases() {
        let dite = crate::resultats::origine("transcript");
        assert_ne!(dite, crate::resultats::origine("ocr"));
        for jargon in ["transcri", "reconnaissance", "speech", "ocr"] { assert!(!dite.to_lowercase().contains(jargon), "{dite}"); }
        for spec in [&settings::EXTRACT_IMAGES, &settings::EXTRACT_MEDIA, &settings::EXTRACT_TRANSCRIBE] { assert_eq!(spec.default, "true", "{}", spec.key); }
        assert!(matches!(settings::TRANSCRIBE_MAX_MINUTES.kind, settings::Kind::Int { min: 1.., max } if max <= 600));
    }

    #[test]
    fn les_noms_des_langues() {
        // Ces essais tournent dans la langue du système : on compare à ce qu'il en dit.
        assert_eq!(nom_langue("fr-FR"), format!("{} ({})", texte("French"), texte("France")));
        // Une région inconnue laisse la langue seule ; un code inconnu reste tel quel.
        assert_eq!(nom_langue("vi-VT"), texte("Vietnamese"));
        assert_eq!(nom_langue("xx-YY"), "xx-YY");
        let p = super::proposees(&["fr-FR".into(), "xx".into()]);
        assert!(p.contains(&"fr-FR".to_owned()) && !p.contains(&"fr".to_owned()) && p.contains(&"de".to_owned()) && p.contains(&"xx".to_owned()));
        assert_eq!(p.len(), super::LANGUES.len() + 1);
        // Chaque langue que la parole connaît a un nom.
        assert!(super::LANGUES.iter().all(|c| langue(c).is_some()), "{:?}", super::LANGUES);
        assert_eq!(Langue::Francais.texte("German"), "Allemand");
        assert_eq!(Langue::Francais.texte("Simplified"), "simplifié");
    }

    #[test]
    fn l_arrivee_d_un_modele_se_compte_au_fichier_partiel() {
        let d = tempfile::tempdir().unwrap();
        let p = &models::OCR.pieces[1];
        std::fs::write(d.path().join(format!("{}.part", p.name)), vec![0u8; 1000]).unwrap();
        assert_eq!(arrives(&models::OCR, d.path()), 1000);
    }
}
