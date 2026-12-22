//! Fichiers piégés, lus par de vrais processus lecteurs : aucune connexion, aucune panique,
//! aucune attente sans fin, rien de démesuré en mémoire.
use fouine_core::{Extraction, FouineError, Result};
use fouine_extract::{ExtractOptions, WorkerPool};
use std::io::Write;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn reader() -> PathBuf {
    let exe = std::env::current_exe().unwrap();
    exe.ancestors().map(|d| d.join("examples/lire")).find(|p| p.is_file()).expect("exemple `lire` construit")
}

/// Un écouteur local qui note chaque connexion acceptée : une balise a fonctionné dès que la
/// connexion est établie, que la réponse arrive ou non.
struct Listener { port: u16, seen: Arc<Mutex<usize>> }

impl Listener {
    fn new() -> Self {
        let socket = TcpListener::bind("127.0.0.1:0").unwrap();
        let (port, seen) = (socket.local_addr().unwrap().port(), Arc::new(Mutex::new(0)));
        let count = seen.clone();
        std::thread::spawn(move || for c in socket.incoming() { if c.is_ok() { *count.lock().unwrap() += 1; } });
        Self { port, seen }
    }
    fn url(&self, path: &str) -> String { format!("http://127.0.0.1:{}/{path}", self.port) }
    /// Laisse au réseau le temps de se manifester.
    fn connections(&self) -> usize { std::thread::sleep(Duration::from_millis(300)); *self.seen.lock().unwrap() }
}

fn zipped(files: &[(&str, &str)]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, text) in files {
        zip.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(text.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

/// Un PDF minimal mais valide (table des positions calculée).
fn pdf(objects: &[String]) -> Vec<u8> {
    let (mut out, mut offsets) = (String::from("%PDF-1.4\n"), Vec::new());
    for (i, o) in objects.iter().enumerate() { offsets.push(out.len()); out.push_str(&format!("{} 0 obj{o}endobj\n", i + 1)); }
    let start = out.len();
    out.push_str(&format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1));
    for o in offsets { out.push_str(&format!("{o:010} 00000 n \n")); }
    out.push_str(&format!("trailer<</Size {}/Root 1 0 R>>\nstartxref\n{start}\n%%EOF\n", objects.len() + 1));
    out.into_bytes()
}

struct Bench { dir: tempfile::TempDir, pool: WorkerPool }

impl Bench {
    fn new() -> Self {
        let options = ExtractOptions { images: true, media: true, transcribe_minutes: 120, ..Default::default() };
        Self { dir: tempfile::tempdir().unwrap(), pool: WorkerPool::new(&reader(), 4, options).unwrap() }
    }
    fn put(&self, name: &str, data: &[u8]) -> PathBuf {
        let path = self.dir.path().join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, data).unwrap();
        path
    }
    fn read(&self, path: &Path) -> Result<Extraction> {
        let ext = path.extension().unwrap().to_string_lossy().to_lowercase();
        self.pool.extract(path, &ext, &|| false)
    }
    /// Lu en un temps borné, sans que le lecteur panique ni meure.
    fn survives(&self, name: &str, data: &[u8]) -> Result<Extraction> {
        let start = Instant::now();
        let got = self.read(&self.put(name, data));
        assert!(start.elapsed() < Duration::from_secs(30), "{name}: {:?}", start.elapsed());
        if let Err(FouineError::Extraction(m)) = &got {
            assert!(!m.contains("internal error") && !m.contains("reader died"), "{name}: {m}");
        }
        got
    }
}

#[test]
fn l_ecouteur_voit_le_vrai_trafic() {
    let l = Listener::new();
    drop(std::net::TcpStream::connect(("127.0.0.1", l.port)).unwrap());
    assert_eq!(l.connections(), 1, "sans cela, tous les silences seraient vides");
}

#[test]
fn aucun_document_n_ouvre_de_connexion() {
    let (l, b) = (Listener::new(), Bench::new());
    let u = |p: &str| l.url(p);
    let html = format!("<html><head><link rel=stylesheet href='{}'><script src='{}'></script></head><body>\
        <p>Le rapport de stage est arrivé, avec ses annexes et une photo.</p><img src='{}'><iframe src='{}'></iframe>\
        <img src='https://127.0.0.1:{}/b.png'><object data='{}'></object></body></html>", u("a.css"), u("a.js"), u("a.png"), u("f"), l.port, u("o"));
    assert!(b.read(&b.put("page.html", html.as_bytes())).unwrap().pages[0].text.contains("rapport de stage"));
    // Du HTML sous un nom de Word : refusé, et muet.
    assert!(matches!(b.read(&b.put("piege.doc", html.as_bytes())), Err(FouineError::Extraction(m)) if m.starts_with("unrecognised format")));
    let rtf = format!("{{\\rtf1 Texte du memo. {{\\field{{\\*\\fldinst INCLUDEPICTURE \"{}\" \\\\d}}{{\\fldrslt image}}}}}}", u("i.png"));
    assert!(b.read(&b.put("memo.rtf", rtf.as_bytes())).unwrap().pages[0].text.contains("Texte du memo"));

    let xxe = format!("<?xml version='1.0'?><!DOCTYPE html [<!ENTITY x SYSTEM '{}'>]>", u("xxe"));
    let chapter = format!("{xxe}<html xmlns='http://www.w3.org/1999/xhtml'><head><link rel='stylesheet' href='{}'/></head>\
        <body><p>Chapitre premier, la cristallisation du sel.&x;</p><img src='{}'/></body></html>", u("s.css"), u("c.png"));
    let epub = zipped(&[("mimetype", "application/epub+zip"),
        ("META-INF/container.xml", "<container><rootfiles><rootfile full-path='o.opf'/></rootfiles></container>"),
        ("o.opf", "<package><manifest><item id='c' href='c.xhtml'/></manifest><spine><itemref idref='c'/></spine></package>"),
        ("c.xhtml", &chapter)]);
    assert!(b.read(&b.put("livre.epub", &epub)).unwrap().pages[0].text.contains("cristallisation"));

    let rels = format!("<Relationships><Relationship Id='r9' TargetMode='External' Target='{}'/><Relationship Id='r8' TargetMode='External' Target='{}'/></Relationships>", u("lie.png"), u("lien"));
    let body = "<w:document xmlns:w='w' xmlns:a='a' xmlns:r='r'><w:body><w:p><w:hyperlink r:id='r8'><w:r><w:t>Lettre au syndic</w:t></w:r></w:hyperlink></w:p>\
        <w:p><w:r><a:blip r:link='r9'/></w:r></w:p></w:body></w:document>";
    let docx = zipped(&[("word/document.xml", body), ("word/_rels/document.xml.rels", &rels)]);
    assert!(b.read(&b.put("lettre.docx", &docx)).unwrap().pages[0].text.contains("Lettre au syndic"));

    // Plus de cent caractères : la page garde son texte au lieu de partir à la reconnaissance.
    let text = "BT /F1 9 Tf 20 700 Td (Facture du plombier pour la reparation du chauffe-eau, a regler avant la fin du mois, merci de votre confiance.) Tj ET";
    let traps = pdf(&[
        format!("<</Type/Catalog/Pages 2 0 R/OpenAction<</S/URI/URI({})>>>>", u("ouvert")), "<</Type/Pages/Kids[3 0 R]/Count 1>>".into(),
        format!("<</Type/Page/Parent 2 0 R/MediaBox[0 0 612 792]/Contents 4 0 R/Resources<</Font<</F1 5 0 R>>>>/AA<</O<</S/GoToR/F({})/D[0/Fit]>>>>/Annots[6 0 R]>>", u("distant.pdf")),
        format!("<</Length {}>>stream\n{text}\nendstream", text.len()), "<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>".into(),
        "<</Type/Annot/Subtype/Link/Rect[0 0 612 792]/A<</S/Launch/F(/usr/bin/xterm)>>>>".into()]);
    assert!(b.read(&b.put("facture.pdf", &traps)).unwrap().pages[0].text.contains("Facture du plombier"));

    let svg = format!("<?xml version='1.0'?><!DOCTYPE svg [<!ENTITY e SYSTEM '{}'>]><svg xmlns='http://www.w3.org/2000/svg' xmlns:xlink='http://www.w3.org/1999/xlink'>\
        <image xlink:href='{}'/><text>Plan du rez-de-chaussée &e;</text></svg>", u("svg-xxe"), u("svg.png"));
    assert!(b.read(&b.put("plan.svg", svg.as_bytes())).unwrap().pages[0].text.contains("Plan du rez-de-chaussée"));
    let md = format!("# Compte rendu\n\n![photo]({})\n\nLa réunion a eu lieu mardi.\n", u("photo.jpg"));
    assert!(b.read(&b.put("cr.md", md.as_bytes())).is_ok());

    // Deux conteneurs qui n'en sont pas : une liste de lecture HLS et un script ffconcat.
    if fouine_extract::MEDIA_EXTENSIONS.contains(&"mkv") && fouine_core::tool::is_installed("ffprobe") {
        let hls = format!("#EXTM3U\n#EXT-X-TARGETDURATION:10\n#EXTINF:10,\n{}\n#EXT-X-ENDLIST\n", u("seg.ts"));
        let _ = b.read(&b.put("film.mkv", hls.as_bytes()));
        let concat = format!("ffconcat version 1.0\nfile {}\n", u("a.mp4"));
        let _ = b.read(&b.put("serie.mkv", concat.as_bytes()));
        let _ = b.pool.sound(&b.dir.path().join("film.mkv"), 0, 5, &|| false);
    }
    assert_eq!(l.connections(), 0, "un document a ouvert une connexion");
}

#[test]
fn les_structures_piegees_ne_font_ni_paniquer_ni_attendre() {
    let b = Bench::new();
    let deep = 200_000;
    let nested = |open: &str, close: &str, inner: &str| format!("{}{inner}{}", open.repeat(deep), close.repeat(deep));
    b.survives("profond.rtf", format!("{{\\rtf1 {}}}", nested("{", "}", "au fond")).as_bytes()).ok();
    b.survives("profond.html", nested("<div>", "</div>", "au fond").as_bytes()).ok();
    b.survives("profond.xml", nested("<a>", "</a>", "au fond").as_bytes()).ok();
    b.survives("profond.svg", nested("<g>", "</g>", "<text>au fond</text>").as_bytes()).ok();
    b.survives("profond.json", nested("[", "]", "1").as_bytes()).ok();
    b.survives("profond.ipynb", nested("{\"a\":", "}", "1").as_bytes()).ok();
    b.survives("profond.plist", nested("<array>", "</array>", "<string>x</string>").as_bytes()).ok();
    assert!(matches!(b.survives("profond.webarchive", format!("<plist>{}</plist>", nested("<array>", "</array>", "")).as_bytes()),
                     Err(FouineError::Extraction(m)) if m.contains("too deeply nested")));
    // Un message qui s'emboîte sans fin.
    let mut mail = String::from("Subject: emboîté\n");
    for n in 0..5_000 { mail += &format!("Content-Type: multipart/mixed; boundary=b{n}\n\n--b{n}\n"); }
    mail += "Content-Type: text/plain\n\nau fond\n";
    b.survives("emboite.eml", mail.as_bytes()).unwrap();
    // Un arbre de pages qui tourne en rond.
    let looped = pdf(&["<</Type/Catalog/Pages 2 0 R>>".into(), "<</Type/Pages/Kids[2 0 R 3 0 R]/Count 2>>".into(),
                       "<</Type/Pages/Parent 2 0 R/Kids[2 0 R]/Count 1>>".into()]);
    b.survives("boucle.pdf", &looped).ok();
    // Une bombe : 300 Mio de « A » dans un livre de quelques kilo-octets.
    let bomb = zipped(&[("mimetype", "application/epub+zip"),
        ("META-INF/container.xml", "<container><rootfiles><rootfile full-path='o.opf'/></rootfiles></container>"),
        ("o.opf", "<package><manifest><item id='c' href='c.xhtml'/></manifest><spine><itemref idref='c'/><itemref idref='c'/></spine></package>"),
        ("c.xhtml", &format!("<html><body><p>{}</p></body></html>", "A".repeat(300 << 20)))]);
    assert!(bomb.len() < 2 << 20);
    b.survives("bombe.epub", &bomb).ok();
    // Une image qui se dit immense : elle se compte sans se décoder, et son dessin est refusé.
    let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
    png.extend(60_000u32.to_be_bytes());
    png.extend(60_000u32.to_be_bytes());
    png.extend([8, 2, 0, 0, 0, 0, 0, 0, 0]);
    png.resize(16 << 10, 0);
    let path = b.put("immense.png", &png);
    b.survives("immense.png", &png).ok();
    let drawn = b.pool.render(&path, "png", 1, &|| false);
    assert!(!matches!(&drawn, Err(FouineError::Extraction(m) | FouineError::Ocr(m)) if m.contains("died") || m.contains("internal")), "{drawn:?}");
    // Des octets quelconques sous chaque nom.
    let noise: Vec<u8> = (0..1u32 << 16).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
    for ext in ["pdf", "docx", "xlsx", "pptx", "odt", "epub", "doc", "xls", "ppt", "rtf", "djvu", "cbz", "sketch", "ai", "pages", "msg",
                "mbox", "eml", "png", "tiff", "heic", "psd", "webarchive", "plist", "ipynb", "srt", "fig", "indd", "mp3"] {
        b.survives(&format!("bruit.{ext}"), &noise).ok();
    }
}
