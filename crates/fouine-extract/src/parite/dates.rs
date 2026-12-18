//! `MetadataReaderTests.swift` : la date que porte un fichier, format par format, et les entrées
//! hostiles. Le Swift avait un second chemin, le rattrapage des dates d'un index ancien ; un index
//! Rust les a dès la lecture, et celui du Mac les porte déjà : seul le chemin de la lecture reste.
use super::*;
use super::images::{encode, gray};

/// Le jour civil d'une date de document.
fn day(r: &Result<Extraction>) -> Option<String> {
    let seconds = r.as_ref().ok()?.meta.doc_date?;
    let (y, m, d) = crate::date::civil_from_days((seconds / 86_400.0).floor() as i64);
    Some(format!("{y:04}-{m:02}-{d:02}"))
}

/// Un PDF minimal écrit octet par octet, avec la `/CreationDate` voulue.
fn minimal_pdf(creation: Option<&str>) -> Vec<u8> {
    let mut objects = vec!["<</Type/Catalog/Pages 2 0 R>>".to_string(), "<</Type/Pages/Kids[3 0 R]/Count 1>>".into(), "<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 200]>>".into()];
    if let Some(c) = creation { objects.push(format!("<</CreationDate({c})>>")); }
    let (mut pdf, mut offsets) = (String::from("%PDF-1.4\n"), Vec::new());
    for (i, body) in objects.iter().enumerate() { offsets.push(pdf.len()); pdf += &format!("{} 0 obj\n{body}\nendobj\n", i + 1); }
    let xref = pdf.len();
    pdf += &format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1);
    for o in offsets { pdf += &format!("{o:010} 00000 n \n"); }
    let info = if creation.is_some() { format!("/Info {} 0 R", objects.len()) } else { String::new() };
    pdf += &format!("trailer\n<</Size {}/Root 1 0 R{info}>>\nstartxref\n{xref}\n%%EOF\n", objects.len() + 1);
    pdf.into_bytes()
}

fn docx(d: &Path, name: &str, core: Option<&str>) -> PathBuf {
    let body = b"<?xml version=\"1.0\"?>\n<w:document xmlns:w=\"x\"><w:body><w:p><w:t>cristallographie</w:t></w:p></w:body></w:document>";
    match core {
        Some(core) => zip(d, name, &[("word/document.xml", body), ("docProps/core.xml", core.as_bytes())]),
        None => zip(d, name, &[("word/document.xml", body)]),
    }
}
const CORE: &str = "<?xml version=\"1.0\"?>\n<cp:coreProperties xmlns:cp=\"c\" xmlns:dcterms=\"t\">\n  <dcterms:created>2003-04-12T10:30:00Z</dcterms:created>\n  <dcterms:modified>2024-08-01T09:00:00Z</dcterms:modified>\n</cp:coreProperties>";

#[test]
fn la_date_de_creation_d_un_pdf() {
    let d = tmp();
    assert_eq!(day(&read(&write(d.path(), "livre.pdf", &minimal_pdf(Some("D:20030412103000+02'00'"))))).as_deref(), Some("2003-04-12"));
    let none = read(&write(d.path(), "sans-date.pdf", &minimal_pdf(None)));
    assert!(none.is_ok());
    assert_eq!(day(&none), None);
}

#[test]
fn la_creation_d_un_docx_jamais_sa_modification() {
    let d = tmp();
    assert_eq!(day(&read(&docx(d.path(), "rapport.docx", Some(CORE)))).as_deref(), Some("2003-04-12"));
    let bare = read(&docx(d.path(), "nu.docx", None));
    assert!(bare.is_ok());
    assert_eq!(day(&bare), None);
}

#[test]
fn la_creation_d_un_opendocument() {
    let d = tmp();
    let path = zip(d.path(), "lettre.odt", &[
        ("content.xml", b"<?xml version=\"1.0\"?>\n<office xmlns:text=\"t\"><text:p>entropie libre</text:p></office>"),
        ("meta.xml", b"<?xml version=\"1.0\"?>\n<office xmlns:meta=\"m\" xmlns:dc=\"d\">\n  <meta:creation-date>1998-07-03T08:00:00</meta:creation-date>\n</office>")]);
    assert_eq!(day(&read(&path)).as_deref(), Some("1998-07-03"));
}

#[test]
fn la_premiere_date_d_un_epub_celle_de_la_publication() {
    let d = tmp();
    let path = zip(d.path(), "ouvrage.epub", &[
        ("META-INF/container.xml", b"<?xml version=\"1.0\"?>\n<container><rootfiles><rootfile full-path=\"OEBPS/content.opf\"/></rootfiles></container>"),
        ("OEBPS/content.opf", "<?xml version=\"1.0\"?>\n<package xmlns:dc=\"http://purl.org/dc/elements/1.1/\">\n<metadata><dc:title>Traité</dc:title><dc:date>1978-05-09</dc:date><dc:date>2019-01-01</dc:date></metadata>\n\
            <manifest><item id=\"c1\" href=\"c1.xhtml\"/></manifest><spine><itemref idref=\"c1\"/></spine></package>".as_bytes()),
        ("OEBPS/c1.xhtml", b"<html><body><p>cristallographie</p></body></html>")]);
    assert_eq!(day(&read(&path)).as_deref(), Some("1978-05-09"));
}

#[test]
fn la_prise_de_vue_d_une_photo() {
    use exif::{Field, In, Tag, Value, experimental::Writer};
    let field = Field { tag: Tag::DateTimeOriginal, ifd_num: In::PRIMARY, value: Value::Ascii(vec![b"2003:04:12 10:30:00".to_vec()]) };
    let mut writer = Writer::new();
    writer.push_field(&field);
    let mut tiff = std::io::Cursor::new(Vec::new());
    writer.write(&mut tiff, false).unwrap();
    let tiff = tiff.into_inner();
    // Le segment APP1 juste après le début de l'image.
    let jpeg = encode(&gray(400, 300, true, false), image::ImageFormat::Jpeg);
    let mut photo = jpeg[..2].to_vec();
    photo.extend([0xFF, 0xE1]);
    photo.extend(u16::try_from(tiff.len() + 8).unwrap().to_be_bytes());
    photo.extend(b"Exif\0\0");
    photo.extend(&tiff);
    photo.extend(&jpeg[2..]);
    let d = tmp();
    assert_eq!(day(&read(&write(d.path(), "photo.jpg", &photo))).as_deref(), Some("2003-04-12"));
}

#[test]
fn l_en_tete_date_d_un_courriel() {
    let d = tmp();
    let mail = "From: a@example.org\nTo: b@example.org\nSubject: Attestation\nDate: Sat, 12 Apr 2003 10:30:00 +0200\n\nLe corps du message, assez long pour être indexé sans mal.";
    assert_eq!(day(&read(&write(d.path(), "message.eml", mail.as_bytes()))).as_deref(), Some("2003-04-12"));
    let heavy = format!("From: a@example.org\nDate: Sat, 12 Apr 2003 10:30:00 +0200\nSubject: pièce jointe\n\n{}", "A ".repeat(64 << 10));
    assert_eq!(day(&read(&write(d.path(), "lourd.eml", heavy.as_bytes()))).as_deref(), Some("2003-04-12"));
}

#[test]
fn une_entree_hostile_ne_rend_pas_de_date_et_rien_n_explose() {
    let d = tmp();
    // Archive tronquée au milieu d'une structure.
    let truncated = docx(d.path(), "tronque.docx", Some("<?xml version=\"1.0\"?><cp><dcterms:created>2003-04-12</dcterms:created></cp>"));
    let bytes = std::fs::read(&truncated).unwrap();
    assert_eq!(day(&read(&write(d.path(), "tronque.docx", &bytes[..bytes.len() / 3]))), None);
    // Un PNG qui se fait passer pour un document Word ; un fichier vide ; un fichier absent.
    assert_eq!(day(&read(&write(d.path(), "menteur.docx", &encode(&gray(40, 40, false, false), image::ImageFormat::Png)))), None);
    assert!(read(&write(d.path(), "vide.pdf", b"")).is_err());
    assert!(read(&d.path().join("jamais-ecrit.epub")).is_err());
    // Entités récursives et externe : ni date, ni contenu du disque.
    let bomb = docx(d.path(), "bombe.docx", Some("<?xml version=\"1.0\"?>\n<!DOCTYPE cp [\n<!ENTITY a \"aaaaaaaaaa\">\n<!ENTITY b \"&a;&a;&a;&a;&a;&a;&a;&a;&a;&a;\">\n\
        <!ENTITY c \"&b;&b;&b;&b;&b;&b;&b;&b;&b;&b;\">\n<!ENTITY passwd SYSTEM \"file:///etc/passwd\">\n]>\n<cp:coreProperties xmlns:cp=\"c\" xmlns:dcterms=\"t\">\n\
        <dcterms:created>&c;&passwd;</dcterms:created>\n</cp:coreProperties>"));
    let r = read(&bomb);
    assert_eq!(day(&r), None);
    assert!(!r.map(|r| format!("{r:?}")).unwrap_or_default().contains("root:"));
    // Un nom qui commence par un tiret.
    assert_eq!(day(&read(&docx(d.path(), "-piege.docx", Some(CORE)))).as_deref(), Some("2003-04-12"));
    // Un format qui ne date rien.
    assert_eq!(day(&read(&write(d.path(), "notes.txt", b"entropie"))), None);
}
