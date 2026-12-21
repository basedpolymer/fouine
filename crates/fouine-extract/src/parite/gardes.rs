//! `GuardTests.swift` : outils bornés, plafonds de décompression, texte ou binaire, environnement figé.
use super::*;
use crate::{archive::Archive, decode::decode, tool};
use fouine_core::{ExtractLimits, FouineError};
use std::time::{Duration, Instant};

fn message(r: Result<impl std::fmt::Debug>) -> String {
    match r { Err(FouineError::Extraction(m)) => m, other => panic!("attendu extraction, obtenu {other:?}") }
}

fn script(d: &Path, name: &str, body: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = write(d, name, format!("#!/bin/sh\n{body}\n").as_bytes());
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

#[test]
fn un_outil_qui_ne_revient_pas_est_tue() {
    let d = tmp();
    // Le second ignore SIGTERM : le Swift insistait après un délai de grâce, ici c'est SIGKILL d'emblée.
    for program in [PathBuf::from("/bin/sleep"), script(d.path(), "sourd.sh", "trap '' TERM\nwhile :; do :; done")] {
        let started = Instant::now();
        let m = message(tool::run_program(&program, "essai", ["120"], 1 << 20, Duration::from_secs(1)));
        assert!(m.contains("did not return within"), "{m}");
        assert!(started.elapsed() < Duration::from_secs(20));
    }
}

#[test]
fn un_outil_qui_inonde_sa_sortie_est_tue() {
    let started = Instant::now();
    let m = message(tool::run_program(Path::new("/bin/cat"), "essai", ["/dev/zero"], 1 << 20, Duration::from_secs(30)));
    assert!(m.contains("output too large"), "{m}");
    assert!(started.elapsed() < Duration::from_secs(20));
}

#[test]
fn une_sortie_qui_tient_juste_est_gardee() {
    let d = tmp();
    let payload = write(d.path(), "charge.bin", &[0x41; 4_096]);
    assert_eq!(tool::run_program(Path::new("/bin/cat"), "essai", [&payload], 4_096, Duration::from_secs(30)).unwrap().len(), 4_096);
}

fn bomb(d: &Path, name: &str, format: Option<&str>) -> Option<PathBuf> {
    let zeros = vec![0; 8 << 20];
    let entries: [(&str, &[u8]); 2] = [("charge.bin", &zeros), ("lisezmoi.txt", b"innocent")];
    match format { None => Some(zip(d, name, &entries)), Some(f) => bsdtar(d, name, f, &entries) }
}

#[test]
fn une_bombe_est_refusee_avant_d_etre_lue() {
    let d = tmp();
    let url = bomb(d.path(), "bombe.zip", None).unwrap();
    assert!(std::fs::metadata(&url).unwrap().len() < 64 << 10);
    let m = message(Archive::open(&url).unwrap().with_budget(1 << 20).read("charge.bin"));
    assert!(m.contains("uncompressed entry too large"), "{m}");
}

#[test]
fn une_seule_entree_est_plafonnee_aussi() {
    let d = tmp();
    // Par bsdtar, comme le Swift : la sortie de l'outil est coupée.
    if let Some(url) = bomb(d.path(), "bombe.cb7", Some("7zip")) {
        let m = message(Archive::open(&url).unwrap().with_budget(1 << 20).read("charge.bin"));
        assert!(m.contains("output too large"), "{m}");
    }
    let filler = "a".repeat(8 << 20);
    let document = xml(&format!("<w:document xmlns:w=\"x\"><w:body><w:p><w:r><w:t>{filler}</w:t></w:r></w:p></w:body></w:document>"));
    let url = zip(d.path(), "bombe.docx", &[("word/document.xml", document.as_bytes())]);
    let m = message(Archive::open(&url).unwrap().with_budget(1 << 20).read("word/document.xml"));
    assert!(m.contains("too large"), "{m}");
}

fn paragraphs() -> String {
    let body: String = (0..2_000).map(|i| format!("<w:p><w:r><w:t>paragraphe {i} chromatographie enthalpie</w:t></w:r></w:p>")).collect();
    xml(&format!("<w:document xmlns:w=\"x\"><w:body>{body}</w:body></w:document>"))
}

fn capped(bytes: usize) -> crate::ExtractOptions { crate::ExtractOptions { limits: ExtractLimits { max_text_bytes: bytes, ..Default::default() }, ..options() } }

#[test]
fn le_texte_xml_s_arrete_a_son_plafond() {
    let d = tmp();
    let url = zip(d.path(), "long.docx", &[("word/document.xml", paragraphs().as_bytes())]);
    let whole = joined(&read(&url).unwrap());
    let cut = joined(&read_with(&url, &capped(1_000)).unwrap());
    assert!(whole.len() > 60_000 && cut.len() < 1_200, "{} / {}", whole.len(), cut.len());
    assert!(whole.starts_with(&cut), "{cut}");
}

#[test]
fn le_texte_d_un_docx_ne_depasse_jamais_le_plafond() {
    let d = tmp();
    let url = zip(d.path(), "long.docx", &[("word/document.xml", paragraphs().as_bytes())]);
    let r = read_with(&url, &capped(5_000)).unwrap();
    let total = joined(&r).len();
    assert!(total <= 5_000 && total > 4_000, "{total}");
    // Sans image, les pages de texte sont toutes les pages.
    assert_eq!(r.page_count as usize, r.pages.len());
}

#[test]
fn le_decodage_refuse_le_binaire() {
    let mut png = png(1);
    png.extend([0; 64]);
    assert_eq!(decode(&png, None), None);
    let mut seed: u64 = 0x9E37_79B9_7F4A_7C15;
    let noise: Vec<u8> = (0..4_096).map(|_| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        match (seed >> 33) as u8 { 0 => 0x7F, b => b }
    }).collect();
    assert!(decode(&noise, None).is_none(), "du bruit passé pour du texte");
    // Le Swift refusait l'UTF-16 sans BOM faute d'attribut macOS qui le déclare ; ici ses zéros
    // alternés le trahissent (décision écrite dans docs/rust.md).
    let utf16: Vec<u8> = "Chimie organique".encode_utf16().flat_map(u16::to_le_bytes).collect();
    assert_eq!(decode(&utf16, None).as_deref(), Some("Chimie organique"));
}

#[test]
fn le_decodage_accepte_le_vrai_texte() {
    assert_eq!(decode("Chromatographie sur couche mince — 25 °C".as_bytes(), None).as_deref(), Some("Chromatographie sur couche mince — 25 °C"));
    let latin1: Vec<u8> = "Été 1998 : cinétique du premier ordre, à 25 °C".chars().map(|c| c as u32 as u8).collect();
    assert_eq!(decode(&latin1, None).as_deref(), Some("Été 1998 : cinétique du premier ordre, à 25 °C"));
    assert_eq!(decode(b"", None).as_deref(), Some(""));
}

#[test]
fn les_bom_au_decodage_et_a_la_lecture() {
    let d = tmp();
    let expected = "Synthèse d'un polymère à 25 °C — caractères accentués : été, fête, naïf.";
    let utf16 = |big: bool| -> Vec<u8> { expected.encode_utf16().flat_map(|u| if big { u.to_be_bytes() } else { u.to_le_bytes() }).collect() };
    let cases: [(&str, Vec<u8>); 4] = [
        ("texte_utf8.txt", expected.as_bytes().to_vec()),
        ("texte_utf8_bom.txt", [&[0xEF, 0xBB, 0xBF][..], expected.as_bytes()].concat()),
        ("texte_utf16_le.txt", [vec![0xFF, 0xFE], utf16(false)].concat()),
        ("texte_utf16_be.txt", [vec![0xFE, 0xFF], utf16(true)].concat()),
    ];
    for (name, data) in cases {
        let r = read(&write(d.path(), name, &data)).unwrap();
        assert_eq!(r.pages.iter().map(|p| p.text.as_str()).collect::<Vec<_>>().join("\n\n"), expected, "{name}");
        assert_eq!(decode(&data, None).as_deref(), Some(expected), "{name}");
    }
    let mut binary = png(1);
    binary.extend([0; 128]);
    assert_eq!(decode(&binary, None), None);
}

#[test]
fn un_binaire_renomme_echoue_en_le_disant() {
    let d = tmp();
    let mut payload = png(1);
    payload.extend([0; 4_096]);
    let mut html = b"<html>".to_vec();
    html.extend([0; 4_096]);
    for (name, data) in [("piege.txt", payload), ("piege.html", html)] {
        let m = message(read(&write(d.path(), name, &data)));
        assert!(m.contains("non-text content"), "{name}: {m}");
    }
}

fn mixed() -> Vec<(&'static str, Vec<u8>)> {
    vec![("dossier/premier.xml", xml("<a>premier</a>").into_bytes()), ("nom avec espaces.txt", b"espaces".to_vec()),
         ("img[1].png", png(7)), ("vide.txt", vec![]), ("dossier/second.xml", xml("<a>second</a>").into_bytes())]
}

#[test]
fn chaque_entree_rend_ses_octets_quel_que_soit_son_nom() {
    // Le Swift lisait plusieurs entrées d'un coup et vérifiait qu'elles valaient la lecture une à une,
    // tailles annoncées comprises : ici chaque entrée se lit seule, ZIP en mémoire ou bsdtar.
    let d = tmp();
    let owned = mixed();
    let entries: Vec<(&str, &[u8])> = owned.iter().map(|(n, b)| (*n, b.as_slice())).collect();
    for url in [Some(zip(d.path(), "melange.zip", &entries)), bsdtar(d.path(), "melange.cb7", "7zip", &entries)].into_iter().flatten() {
        let mut a = Archive::open(&url).unwrap();
        for (name, data) in &owned { assert_eq!(&a.read(name).unwrap(), data, "{url:?} {name}"); }
    }
}

#[test]
fn un_epub_de_trois_cents_entrees_se_lit_d_un_coup() {
    let d = tmp();
    let container = xml("<container xmlns=\"urn:oasis:names:tc:opendocument:xmlns:container\">\n<rootfiles><rootfile full-path=\"OEBPS/content.opf\"\n\
        media-type=\"application/oebps-package+xml\"/></rootfiles></container>");
    let pages: Vec<(String, String)> = (1..=300).map(|i| (format!("OEBPS/ch{i}.xhtml"), format!("<html><body><p>chapitre {i} enthalpie</p></body></html>"))).collect();
    let manifest: String = (1..=300).map(|i| format!("<item id=\"c{i}\" href=\"ch{i}.xhtml\" media-type=\"application/xhtml+xml\"/>")).collect();
    let spine: String = (1..=300).map(|i| format!("<itemref idref=\"c{i}\"/>")).collect();
    let opf = xml(&format!("<package xmlns=\"http://www.idpf.org/2007/opf\" version=\"3.0\">\n<metadata xmlns:dc=\"http://purl.org/dc/elements/1.1/\">\n\
        <dc:title>Recueil</dc:title></metadata>\n<manifest>{manifest}</manifest><spine>{spine}</spine></package>"));
    let mut entries: Vec<(&str, &[u8])> = vec![("mimetype", b"application/epub+zip"), ("META-INF/container.xml", container.as_bytes())];
    entries.extend(pages.iter().map(|(n, b)| (n.as_str(), b.as_bytes())));
    entries.push(("OEBPS/content.opf", opf.as_bytes()));
    let url = zip(d.path(), "gros.epub", &entries);
    let started = Instant::now();
    let r = read(&url).unwrap();
    assert_eq!((r.meta.title.as_deref(), r.page_count), (Some("Recueil"), 300));
    assert!(r.pages[0].text.contains("chapitre 1 enthalpie") && r.pages.last().unwrap().text.contains("chapitre 300"));
    // Le Swift tenait 1,5 s ; la borne est large pour une machine chargée, l'ordre de grandeur reste.
    assert!(started.elapsed() < Duration::from_secs(15), "{:?}", started.elapsed());
}

#[test]
fn un_nom_d_entree_piege_n_est_jamais_execute() {
    let d = tmp();
    let marker = d.path().join("MARQUEUR_JAMAIS_CREE");
    let trap = format!("--use-compress-program=/usr/bin/touch {}", marker.display());
    let comic_trap = format!("{trap}.jpg");
    let (one, three) = (png(1), png(3));
    let entries: [(&str, &[u8]); 3] = [("001.jpg", &one), (&trap, b"charge utile"), ("--exclude=001.jpg", b"exclusion")];
    for url in [Some(zip(d.path(), "piege.cbz", &entries)), bsdtar(d.path(), "piege.cb7", "7zip", &entries)].into_iter().flatten() {
        let mut a = Archive::open(&url).unwrap();
        assert!(a.names().contains(&trap) && a.names().iter().any(|n| n == "--exclude=001.jpg"), "{:?}", a.names());
        assert_eq!(a.names().len(), 3);
        assert_eq!(a.read(&trap).unwrap(), b"charge utile");
        assert_eq!(a.read("--exclude=001.jpg").unwrap(), b"exclusion");
        assert_eq!(a.read("001.jpg").unwrap(), png(1));
    }
    let comics: [(&str, &[u8]); 2] = [("002.png", &[0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 2]), (&comic_trap, &three)];
    for url in [Some(zip(d.path(), "bd.cbz", &comics)), bsdtar(d.path(), "bd.cb7", "7zip", &comics)].into_iter().flatten() {
        let mut a = Archive::open(&url).unwrap();
        let images = a.images(&[]);
        assert!(images.len() == 2 && images.contains(&comic_trap), "{images:?}");
        assert_eq!(a.read(&comic_trap).unwrap(), png(3));
    }
    assert!(!marker.exists(), "bsdtar a exécuté touch : l'injection d'options est de retour");
}

#[test]
fn l_environnement_des_outils_est_fige() {
    let out = String::from_utf8(tool::run("env", "essai", [""; 0], 1 << 20).unwrap()).unwrap();
    let seen: std::collections::BTreeMap<&str, &str> = out.lines().filter_map(|l| l.split_once('=')).collect();
    assert_eq!(seen, std::collections::BTreeMap::from(tool::ENVIRONMENT));
}

#[test]
fn les_noms_accentues_survivent_a_la_liste_et_a_la_lecture() {
    let d = tmp();
    let name = "café/élève-œuvre.txt";
    for url in [Some(zip(d.path(), "accents.zip", &[(name, b"accents")])), bsdtar(d.path(), "accents.cb7", "7zip", &[(name, b"accents")])].into_iter().flatten() {
        let mut a = Archive::open(&url).unwrap();
        let listed = a.names().iter().find(|n| !n.ends_with('/')).cloned().unwrap();
        assert!(!listed.contains("\\3"), "nom échappé en octal : {listed}");
        assert_eq!(a.read(&listed).unwrap(), b"accents");
    }
}

#[test]
fn un_djvu_accentue() {
    let d = tmp();
    let r = read(&write(d.path(), "accents.djvu", &super::lecteurs::djvu(&["Cinétique à 25 °C — œuvre", "Équilibre et enthalpie libre"]))).unwrap();
    assert_eq!(r.page_count, 2);
    assert!(r.pages[0].text.contains("Cinétique à 25 °C — œuvre") && r.pages[1].text.contains("Équilibre"), "{:?}", r.pages);
}

#[test]
fn un_outil_se_cherche_dans_l_ordre_et_jamais_dans_le_path() {
    use fouine_core::tool::find_in;
    let d = tmp();
    let (brew, ports, elsewhere) = (d.path().join("homebrew-bin"), d.path().join("macports-bin"), d.path().join("ailleurs"));
    let executable = |dir: &Path| script(dir, "djvused", "exit 0");
    let (in_ports, in_elsewhere) = (executable(&ports), executable(&elsewhere));
    let dirs = [brew.as_path(), ports.as_path()];
    assert_eq!(find_in("djvused", &dirs, None), Some(in_ports.clone()));
    let in_brew = executable(&brew);
    assert_eq!(find_in("djvused", &dirs, None), Some(in_brew.clone()));
    // La variable posée compte seule, même quand le système a l'outil.
    assert_eq!(find_in("djvused", &dirs, Some(in_elsewhere.as_os_str())), Some(in_elsewhere.clone()));
    assert_eq!(find_in("djvused", &dirs, Some(d.path().join("absent").as_os_str())), None);
    assert_eq!(find_in("djvused", &[], Some(in_elsewhere.as_os_str())), Some(in_elsewhere));
    assert_eq!(find_in("djvused", &[], None), None);
    let ordinary = write(d.path(), "pas-un-outil", b"texte");
    for path in [ordinary.as_path(), d.path()] { assert_eq!(find_in("djvused", &[], Some(path.as_os_str())), None, "{path:?}"); }
}

#[test]
fn la_taille_d_un_paquet_est_celle_de_son_contenu() {
    let d = tmp();
    let package = d.path().join("note.rtfd");
    write(&package, "TXT.rtf", br"{\rtf1 texte}");
    for i in 1..=3 { write(&package, &format!("image{i}.png"), &[0x42; 400_000]); }
    assert!(std::fs::metadata(&package).unwrap().len() < 4_096);
    let bytes = crate::guard::check(&package, u64::MAX).unwrap();
    assert!((1_200_000..1_300_000).contains(&bytes), "{bytes}");
    assert!(matches!(crate::guard::check(&package, 1 << 20), Err(FouineError::FileTooLarge { bytes }) if bytes > 1 << 20));
    assert!(crate::guard::check(&package, ExtractLimits::default().max_file_bytes).is_ok());
}

#[test]
fn le_plafond_vaut_pour_un_rtfd() {
    let d = tmp();
    let package = d.path().join("cours.rtfd");
    write(&package, "TXT.rtf", br"{\rtf1\ansi\ansicpg1252 Chromatographie sur couche mince \'e0 25 \'b0C.}");
    write(&package, "figure.png", &vec![0x42; 2 << 20]);
    assert!(read(&package).unwrap().pages[0].text.contains("Chromatographie sur couche mince"));
    let small = crate::ExtractOptions { limits: ExtractLimits { max_file_bytes: 1 << 20, ..Default::default() }, ..options() };
    assert!(matches!(read_with(&package, &small), Err(FouineError::FileTooLarge { .. })));
}

#[test]
fn un_fichier_ordinaire_se_mesure_toujours() {
    let d = tmp();
    let url = write(d.path(), "plat.txt", &[0x41; 12_345]);
    assert_eq!(crate::guard::check(&url, u64::MAX).unwrap(), 12_345);
    assert!(crate::guard::check(&url, 1_000).is_err());
}
