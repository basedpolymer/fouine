//! Un DjVu sans couche texte : ses pages partent aux scans par `ddjvu`, programme de djvulibre lancé
//! à part, ou un refus nomme l'outil. `FOUINE_DDJVU` désigne ici un faux `ddjvu` qui note ses
//! arguments ; seuls les essais de ce fichier touchent l'environnement, sous un même verrou.
use fouine_core::FouineError;
use fouine_extract::{ExtractOptions, extract, render};
use std::{path::Path, sync::Mutex};

mod aide;
use aide::script;

static ENV: Mutex<()> = Mutex::new(());

fn chunk(id: &[u8], body: &[u8]) -> Vec<u8> {
    let mut out = id.to_vec();
    out.extend((body.len() as u32).to_be_bytes());
    out.extend(body);
    if body.len() % 2 == 1 { out.push(0); }
    out
}

/// Des pages de 2480 × 3508 pixels à 300 points par pouce (A4), texte en clair quand il y en a.
fn djvu(pages: &[&str]) -> Vec<u8> {
    let mut forms = b"DJVM".to_vec();
    for text in pages {
        let mut page = b"DJVU".to_vec();
        page.extend(chunk(b"INFO", &[0x09, 0xB0, 0x0D, 0xB4, 24, 0, 0x2C, 0x01, 22, 1]));
        if !text.is_empty() {
            let mut layer = (text.len() as u32).to_be_bytes()[1..].to_vec();
            layer.extend(text.as_bytes());
            page.extend(chunk(b"TXTa", &layer));
        }
        forms.extend(chunk(b"FORM", &page));
    }
    [b"AT&T".to_vec(), chunk(b"FORM", &forms)].concat()
}

fn with_ddjvu<T>(program: Option<&Path>, body: impl FnOnce() -> T) -> T {
    let _lock = ENV.lock().unwrap_or_else(|e| e.into_inner());
    if fouine_core::tool::SEARCH_PATHS.iter().any(|d| Path::new(d).join("ddjvu").exists()) { panic!("ddjvu est installé : ces essais demandent de le remplacer") }
    // SAFETY : les seuls essais qui lisent cette variable prennent le même verrou.
    match program { Some(p) => unsafe { std::env::set_var("FOUINE_DDJVU", p) }, None => unsafe { std::env::remove_var("FOUINE_DDJVU") } }
    let out = body();
    unsafe { std::env::remove_var("FOUINE_DDJVU") };
    out
}

#[test]
fn sans_ddjvu_le_refus_nomme_l_outil() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("scan.djvu");
    std::fs::write(&path, djvu(&["", ""])).unwrap();
    let got = with_ddjvu(None, || extract(&path, "djvu", &ExtractOptions::default()));
    assert_eq!(got, Err(FouineError::Skipped("djvu: no text layer, and ddjvu is missing (missing-tool:ddjvu)".into())));
    assert_eq!(fouine_core::tool::missing_in("djvu: no text layer, and ddjvu is missing (missing-tool:ddjvu)"), Some("ddjvu"));
    // Un document en partie tapé garde son texte, et dit ce qu'il n'a pas lu.
    std::fs::write(&path, djvu(&["La page tapée", ""])).unwrap();
    let r = with_ddjvu(None, || extract(&path, "djvu", &ExtractOptions::default())).unwrap();
    assert_eq!((r.pages.len(), r.ocr_candidates.len()), (1, 0));
    assert_eq!(r.meta.note.as_deref(), Some("1 page(s) without text not read: ddjvu is missing (missing-tool:ddjvu)"));
}

#[test]
fn avec_ddjvu_les_pages_nues_partent_aux_scans_et_se_dessinent() {
    let d = tempfile::tempdir().unwrap();
    let said = d.path().join("arguments");
    // Une image de 4 × 2 pixels gris moyen.
    let fake = script(d.path(), "ddjvu", &format!("echo \"$@\" > {}\nprintf 'P6\\n4 2\\n255\\n'\nhead -c 24 /dev/zero | tr '\\000' '\\200'", said.display()));
    let path = d.path().join("-livre.djvu");
    std::fs::write(&path, djvu(&["La page tapée", "", ""])).unwrap();
    let r = with_ddjvu(Some(&fake), || extract(&path, "djvu", &ExtractOptions::default())).unwrap();
    assert_eq!((r.page_count, r.pages.len(), r.ocr_candidates.clone(), r.meta.note), (3, 1, vec![2, 3], None));
    let image = with_ddjvu(Some(&fake), || render(&path, "djvu", 3, &ExtractOptions::default())).unwrap();
    assert_eq!((image.width, image.height, image.pixels[0]), (4, 2, 128));
    // A4 à 300 points par pouce : rendu à 150, comme une page de PDF ; le nom qui commence par un tiret reste un chemin.
    let args = std::fs::read_to_string(&said).unwrap();
    assert_eq!(args.trim(), format!("-format=ppm -page=3 -scale=150 {} -", path.display()));
    assert!(matches!(with_ddjvu(Some(&fake), || render(&path, "djvu", 4, &ExtractOptions::default())), Err(FouineError::Ocr(_))));
    // Un outil qui échoue rend une erreur, pas une image vide.
    let broken = script(d.path(), "casse", "exit 3");
    assert!(with_ddjvu(Some(&broken), || render(&path, "djvu", 2, &ExtractOptions::default())).is_err());
}

#[test]
fn une_tres_grande_page_se_plafonne_a_quatre_megapixels() {
    let d = tempfile::tempdir().unwrap();
    let said = d.path().join("arguments");
    let fake = script(d.path(), "ddjvu", &format!("echo \"$@\" > {}\nprintf 'P6\\n1 1\\n255\\n\\000\\000\\000'", said.display()));
    // Un plan A0 à 600 points par pouce : 19 866 × 28 087 pixels annoncés (plafonnés à 65 535 par le format).
    let mut data = djvu(&[""]);
    let at = data.windows(4).position(|w| w == b"INFO").unwrap() + 8;
    data[at..at + 8].copy_from_slice(&[0x4D, 0x9A, 0x6D, 0xB7, 24, 0, 0x58, 0x02]);
    let path = d.path().join("plan.djvu");
    std::fs::write(&path, data).unwrap();
    with_ddjvu(Some(&fake), || render(&path, "djvu", 1, &ExtractOptions::default())).unwrap();
    let scale: f64 = std::fs::read_to_string(&said).unwrap().split_whitespace().find_map(|a| a.strip_prefix("-scale=")?.parse().ok()).unwrap();
    let pixels = 19_866.0 * 28_087.0 * (scale / 600.0) * (scale / 600.0);
    // La définition est un nombre entier de points par pouce : un peu sous le plafond.
    assert!(pixels <= 4e6 && pixels > 3.6e6, "{scale} : {pixels}");
}
