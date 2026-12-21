//! `ExtractorTests.swift` : le registre, le texte brut et riche, DjVu, HTML, iWork, courriel, xlsx.
use super::*;
use fouine_core::{ExtractLimits, FouineError, PageSource};

fn plain() -> crate::ExtractOptions { crate::ExtractOptions::default() }

#[test]
fn le_registre_couvre_les_familles_de_la_section_5_3() {
    let known = crate::supported_extensions(&plain());
    for ext in ["pdf", "doc", "rtf", "rtfd", "docx", "odt", "ods", "odp", "xlsx", "pptx", "xls", "ppt", "html", "htm", "webarchive",
                "txt", "md", "csv", "tsv", "tex", "json", "log", "epub", "cbz", "cbr", "djvu", "pages", "numbers", "key",
                "srt", "vtt", "ipynb", "eml", "emlx", "olk15msgsource", "mbox", "xml", "xsd", "xsl", "xslt", "svg", "plist",
                "py", "js", "tsx", "swift", "yaml", "sql", "sh"] {
        assert!(known.contains(ext), "{ext}");
    }
    // Hors réglages `extract.media` et `extract.images`.
    assert!(!known.contains("mp4") && !known.contains("png"));
}

#[test]
fn chaque_extension_a_son_lecteur_quelle_que_soit_sa_casse() {
    let d = tmp();
    for ext in crate::supported_extensions(&plain()) {
        // L'extension vient de la base, déjà en minuscules : le nom du fichier n'y change rien.
        assert_eq!(crate::archive::extension(&format!("x.{}", ext.to_uppercase())), ext);
        let got = crate::extract(&write(d.path(), &format!("x.{ext}"), b""), ext, &plain());
        assert!(!matches!(got, Err(FouineError::Unsupported { .. })), "{ext}");
    }
    for ext in ["mp4", "hsc"] {
        assert_eq!(crate::extract(&write(d.path(), &format!("x.{ext}"), b"x"), ext, &plain()), Err(FouineError::Unsupported { ext: ext.into() }));
    }
}

#[test]
fn le_texte_brut_se_coupe_entre_les_paragraphes() {
    let d = tmp();
    let paragraph = "azote ".repeat(200);
    let text = vec![paragraph; 10].join("\n\n");
    let r = read(&write(d.path(), "notes.txt", text.as_bytes())).unwrap();
    assert!(r.page_count > 1);
    assert_eq!(r.pages.iter().map(|p| p.page).collect::<Vec<_>>(), (1..=r.page_count).collect::<Vec<_>>());
    assert!(r.ocr_candidates.is_empty());
    for p in &r.pages { assert!(p.text.chars().count() <= 4_000 && p.source == PageSource::Native); }
    assert_eq!(joined(&r), text);
}

#[test]
fn de_l_utf8_au_latin1() {
    let d = tmp();
    let latin1: Vec<u8> = "Équilibre à 25 °C".chars().map(|c| c as u32 as u8).collect();
    assert_eq!(read(&write(d.path(), "vieux.log", &latin1)).unwrap().pages[0].text, "Équilibre à 25 °C");
}

#[test]
fn un_fichier_tsv() {
    let d = tmp();
    let content = "temps\ttemperature\tpression\n0\t20.5\t1013\n10\t25.0\t1015";
    let r = read(&write(d.path(), "mesures.tsv", content.as_bytes())).unwrap();
    assert_eq!((r.page_count, r.pages[0].text.as_str()), (1, content));
}

#[test]
fn trop_gros_refuse() {
    let d = tmp();
    let o = crate::ExtractOptions { limits: ExtractLimits { max_file_bytes: 1_024, ..Default::default() }, ..plain() };
    assert_eq!(read_with(&write(d.path(), "gros.txt", &[b'x'; 4_096]), &o), Err(FouineError::FileTooLarge { bytes: 4_096 }));
}

#[test]
fn le_plafond_de_texte_borne_le_document() {
    let d = tmp();
    let o = crate::ExtractOptions { limits: ExtractLimits { max_text_bytes: 5_000, ..Default::default() }, ..plain() };
    let r = read_with(&write(d.path(), "enorme.txt", "yyyy ".repeat(10_000).as_bytes()), &o).unwrap();
    assert_eq!(r.pages.iter().map(|p| p.text.chars().count()).sum::<usize>(), 5_000);
}

#[test]
fn rtf_et_rtfd_avec_leurs_accents() {
    let d = tmp();
    let r = read(&write(d.path(), "lettre.rtf", br"{\rtf1\ansi\ansicpg1252 Bonjour \'e9quilibre chimique.}")).unwrap();
    assert!(joined(&r).contains("équilibre"), "{}", joined(&r));
    write(d.path(), "note.rtfd/TXT.rtf", br"{\rtf1\ansi Titrage acido-basique r\'e9ussi.}");
    assert!(joined(&read(&d.path().join("note.rtfd")).unwrap()).contains("Titrage"));
}

#[test]
fn un_binaire_deguise_en_rtf_est_refuse() {
    let d = tmp();
    let mut bytes = vec![0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
    bytes.extend((0..2_000).map(|v| (128 + v % 128) as u8));
    assert!(matches!(read(&write(d.path(), "piege.rtf", &bytes)), Err(FouineError::Extraction(_))));
}

#[test]
fn office_binaire_lu_et_non_refuse_d_emblee() {
    let d = tmp();
    for ext in ["xls", "ppt"] {
        match read(&write(d.path(), &format!("cours.{ext}"), &[0xD0, 0xCF, 0x11, 0xE0])) {
            Err(FouineError::Extraction(m)) => assert!(m.contains("unreadable OLE container") && !m.contains("unsupported binary OLE format"), "{m}"),
            other => panic!("{ext}: {other:?}"),
        }
    }
}

/// Un DjVu de plusieurs pages, couche texte en clair (TXTa) : le Swift passait par djvulibre.
pub fn djvu(pages: &[&str]) -> Vec<u8> {
    fn chunk(id: &[u8], body: &[u8]) -> Vec<u8> {
        let mut out = id.to_vec();
        out.extend((body.len() as u32).to_be_bytes());
        out.extend(body);
        if body.len() % 2 == 1 { out.push(0); }
        out
    }
    let mut forms = b"DJVM".to_vec();
    for text in pages {
        let mut page = b"DJVU".to_vec();
        page.extend(chunk(b"INFO", &[0, 64, 0, 64, 24, 0, 100, 0, 22, 1]));
        if !text.is_empty() {
            let mut layer = (text.len() as u32).to_be_bytes()[1..].to_vec();
            layer.extend(text.as_bytes());
            page.extend(chunk(b"TXTa", &layer));
        }
        forms.extend(chunk(b"FORM", &page));
    }
    [b"AT&T".to_vec(), chunk(b"FORM", &forms)].concat()
}

#[test]
fn djvu_numeros_de_page_malgre_les_pages_denses_et_les_trous() {
    let d = tmp();
    let dense = format!("PAGEDEUX {}", "x".repeat(5_000));
    let r = read(&write(d.path(), "livre.djvu", &djvu(&["PAGEUNE alpha", &dense, "", "PAGEQUATRE delta", "PAGECINQ eta"]))).unwrap();
    assert_eq!(r.page_count, 5);
    assert_eq!(r.pages.iter().map(|p| p.page).collect::<Vec<_>>(), [1, 2, 4, 5]);
    assert!(r.pages[0].text.contains("PAGEUNE") && r.pages[1].text.chars().count() > 4_000);
    assert!(r.pages[2].text.contains("PAGEQUATRE") && r.pages[3].text.contains("PAGECINQ"));
    // La page sans texte part aux scans si `ddjvu` sait la dessiner.
    assert_eq!(r.ocr_candidates, if crate::tool::find("ddjvu").is_some() { vec![3] } else { vec![] });
    assert!(!r.pages.iter().any(|p| p.text.contains('\0')));
}

#[test]
fn djvu_sans_couche_texte() {
    // Le Swift en faisait un échec ; ici les pages partent aux scans quand `ddjvu` sait les dessiner,
    // sinon un refus nomme l'outil (`tests/djvu.rs` essaie les deux).
    let d = tmp();
    let got = read(&write(d.path(), "scan-nu.djvu", &djvu(&["", ""])));
    match crate::tool::find("ddjvu") {
        None => assert_eq!(got, Err(FouineError::Skipped("djvu: no text layer, and ddjvu is missing (missing-tool:ddjvu)".into()))),
        Some(_) => assert_eq!(got.map(|r| r.ocr_candidates), Ok(vec![1, 2])),
    }
}

#[test]
fn une_page_html() {
    let d = tmp();
    let html = "<html><head><title>Cours</title><style>p{}</style></head>\n<body><p>Enthalpie &amp; entropie</p><script>alert(1)</script></body></html>";
    let r = read(&write(d.path(), "page.html", html.as_bytes())).unwrap();
    assert!(joined(&r).contains("Enthalpie & entropie") && !joined(&r).contains("alert"), "{}", joined(&r));
    assert_eq!(r.meta.title.as_deref(), Some("Cours"));
}

#[test]
fn une_archive_web() {
    let d = tmp();
    let html = "<html><body><p>Chromatographie sur couche mince</p></body></html>";
    let resource = plist::Dictionary::from_iter([
        ("WebResourceData".to_string(), plist::Value::Data(html.as_bytes().to_vec())),
        ("WebResourceMIMEType".to_string(), plist::Value::String("text/html".into())),
        ("WebResourceTextEncodingName".to_string(), plist::Value::String("UTF-8".into())),
        ("WebResourceURL".to_string(), plist::Value::String("https://example.invalid/".into())),
    ]);
    let root = plist::Value::Dictionary(plist::Dictionary::from_iter([("WebMainResource".to_string(), plist::Value::Dictionary(resource))]));
    let mut data = Vec::new();
    root.to_writer_binary(&mut data).unwrap();
    assert!(joined(&read(&write(d.path(), "page.webarchive", &data)).unwrap()).contains("Chromatographie"));
}


#[test]
fn pages_compresse_avec_son_apercu() {
    let d = tmp();
    let one: Vec<String> = std::iter::once("Rapport Pages Page 1 turbidite".into()).chain(filler("turbidite", 8)).collect();
    let two: Vec<String> = std::iter::once("Rapport Pages Page 2 barometrique".into()).chain(filler("barometrique", 8)).collect();
    let preview = pdf(&[one, two]);
    let r = read(&zip(d.path(), "Rapport.pages", &[("Index/Document.iwa", b"protobuf"), ("QuickLook/Preview.pdf", &preview)])).unwrap();
    assert_eq!((r.page_count, r.pages.len()), (2, 2));
    assert!(r.pages[0].text.contains("turbidite") && r.pages[1].text.contains("barometrique"));
    assert!(r.pages.iter().all(|p| p.source == PageSource::Native));
}

#[test]
fn numbers_en_paquet_avec_son_apercu() {
    let d = tmp();
    let lines: Vec<String> = std::iter::once("Tableau Numbers pyrometrie".into()).chain(filler("pyrometrie", 8)).collect();
    write(d.path(), "Bilan.numbers/QuickLook/Preview.pdf", &pdf(&[lines]));
    let r = read(&d.path().join("Bilan.numbers")).unwrap();
    assert_eq!((r.page_count, r.pages.len()), (1, 1));
    assert!(r.pages[0].text.contains("pyrometrie") && r.pages[0].source == PageSource::Native);
}

#[test]
fn iwork_sans_texte_le_dit() {
    let d = tmp();
    let unreadable = Err(FouineError::Extraction(crate::design::UNREADABLE.into()));
    assert_eq!(read(&zip(d.path(), "Presentation.key", &[("Index/Document.iwa", b"keynote protobuf")])), unreadable);
    std::fs::create_dir(d.path().join("Vide.pages")).unwrap();
    assert_eq!(read(&d.path().join("Vide.pages")), unreadable);
    // Des `.iwa` lisibles sans texte : un tableau Numbers, dont les cellules ne sont pas lues.
    let sheet = crate::iwa::tests::iwa(&[(1, 6000, vec![])]);
    assert_eq!(read(&zip(d.path(), "Bilan.numbers", &[("Index/Document.iwa", &sheet)])), Err(FouineError::Skipped(crate::design::NO_TEXT.into())));
}

/// Pages depuis 2013 : plus d'aperçu PDF, le texte est dans `Index/Document.iwa`.
#[test]
fn pages_recent_lu_dans_son_format() {
    use crate::iwa::tests::{iwa, text};
    let d = tmp();
    let document = iwa(&[(10, 2001, text(1, "")), (11, 2001, text(3, "Encadré : viscosimètre")), (12, 2001, text(0, "Lettre\u{2028}Objet : rhéologie des polymères\u{FFFC}\nFormule"))]);
    let r = read(&zip(d.path(), "Lettre.pages", &[("Index/Document.iwa", &document), ("preview.jpg", b"\xff\xd8\xff")])).unwrap();
    assert_eq!(r.pages.len(), 1);
    assert_eq!(r.pages[0].text, "Lettre\nObjet : rhéologie des polymères\nFormule\n\nEncadré : viscosimètre");
    // Un paquet (dossier) garde les mêmes fichiers dans `Index.zip`.
    let bundle = d.path().join("Paquet.pages");
    std::fs::create_dir(&bundle).unwrap();
    zip(&bundle, "Index.zip", &[("Index/Document.iwa", &document)]);
    assert!(read(&bundle).unwrap().pages[0].text.starts_with("Lettre"));
}

/// Keynote : une page par diapositive, dans l'ordre du diaporama et non dans celui des fichiers ;
/// les textes d'exemple des modèles ne sont pas lus.
#[test]
fn keynote_recent_dans_l_ordre_du_diaporama() {
    use crate::iwa::tests::{bytes, iwa, reference, text};
    let d = tmp();
    // Diaporama → arbre → nœuds 40 puis 41 ; le nœud 40 a un enfant, le nœud 42.
    let tree = [reference(2, 40), reference(2, 41)].concat();
    let document = iwa(&[(1, 2, bytes(3, &tree)), (40, 4, [reference(2, 300), reference(1, 42)].concat()), (41, 4, reference(2, 100)), (42, 4, reference(2, 200))]);
    let slide = |id, words: &str| iwa(&[(id, 5, vec![]), (id + 1, 2001, text(0, words))]);
    let (first, second, third) = (slide(300, "Titre : catalyse"), slide(200, "Sous-partie : zéolithes"), slide(100, "Conclusion : sélectivité"));
    let master = iwa(&[(500, 2001, text(0, "Texte du titre"))]);
    let r = read(&zip(d.path(), "Expose.key", &[
        ("Index/Document.iwa", &document), ("Index/Slide.iwa", &third), ("Index/Slide-200-2.iwa", &second),
        ("Index/Slide-300-2.iwa", &first), ("Index/TemplateSlide.iwa", &master),
    ])).unwrap();
    assert_eq!(r.pages.iter().map(|p| (p.page, p.text.as_str())).collect::<Vec<_>>(),
               [(1, "Titre : catalyse"), (2, "Sous-partie : zéolithes"), (3, "Conclusion : sélectivité")]);
}

fn eml(d: &Path, name: &str, text: &str) -> fouine_core::Extraction { read(&write(d, name, text.as_bytes())).unwrap() }

#[test]
fn un_courriel_simple() {
    let d = tmp();
    let r = eml(d.path(), "simple.eml", "From: alice@example.com\nTo: bob@example.com\nSubject: Test simple\nDate: Fri, 04 Sep 2026 10:00:00 +0200\n\nBonjour Bob, ceci est un test de courriel.");
    assert_eq!(r.page_count, 1);
    assert_eq!((r.meta.title.as_deref(), r.meta.author.as_deref()), (Some("Test simple"), Some("alice@example.com")));
    let text = &r.pages[0].text;
    assert!(text.contains("To: bob@example.com") && text.contains("Subject: Test simple") && text.contains("Bonjour Bob, ceci est un test de courriel."), "{text}");
}

#[test]
fn les_mots_encodes_des_en_tetes() {
    let d = tmp();
    let r = eml(d.path(), "mime_headers.eml", "From: =?UTF-8?B?QWxpY2UgRHVwb250?= <alice@example.com>\nTo: =?ISO-8859-1?Q?Beno=EEt_Martin?= <benoit@example.com>\n\
        Subject: =?UTF-8?B?UmXDp3UgZGUgY29tbWFuZGUg?= =?UTF-8?Q?d'=C3=A9t=C3=A9?=\nDate: Fri, 04 Sep 2026 10:00:00 +0200\n\nContenu du message.");
    assert_eq!((r.meta.title.as_deref(), r.meta.author.as_deref()), (Some("Reçu de commande d'été"), Some("Alice Dupont <alice@example.com>")));
    assert!(r.pages[0].text.contains("To: Benoît Martin <benoit@example.com>"), "{}", r.pages[0].text);
}

#[test]
fn quoted_printable_et_coupures_douces() {
    let d = tmp();
    let r = eml(d.path(), "qp.eml", "From: alice@example.com\nSubject: Quoted-Printable\nContent-Type: text/plain; charset=\"utf-8\"\nContent-Transfer-Encoding: quoted-printable\n\n\
        Voici un texte tr=C3=A8s long qui comporte une coupure=\n douce et des accents comme le caf=C3=A9.");
    assert!(r.pages[0].text.contains("Voici un texte très long qui comporte une coupure douce et des accents comme le café."), "{}", r.pages[0].text);
}

#[test]
fn le_texte_brut_avant_le_html() {
    let d = tmp();
    let r = eml(d.path(), "multi_alt.eml", "From: alice@example.com\nSubject: Multipart\nContent-Type: multipart/alternative; boundary=\"bound42\"\n\n--bound42\n\
        Content-Type: text/plain; charset=\"utf-8\"\n\nTexte brut prioritaire.\n\n--bound42\nContent-Type: text/html; charset=\"utf-8\"\n\n<p>Texte HTML alternatif.</p>\n\n--bound42--");
    assert!(r.pages[0].text.contains("Texte brut prioritaire.") && !r.pages[0].text.contains("Texte HTML alternatif."), "{}", r.pages[0].text);
}

#[test]
fn le_html_faute_de_texte_brut() {
    let d = tmp();
    let r = eml(d.path(), "html_only.eml", "From: alice@example.com\nSubject: HTML Only\nContent-Type: multipart/related; boundary=\"bound99\"\n\n--bound99\n\
        Content-Type: text/html; charset=\"utf-8\"\n\n<html><body><h1>Titre Important</h1><p>Paragraphe &amp; information.</p></body></html>\n\n--bound99--");
    let text = &r.pages[0].text;
    assert!(text.contains("Titre Important") && text.contains("Paragraphe & information.") && !text.contains("<html>"), "{text}");
}

#[test]
fn un_corps_en_base64() {
    let d = tmp();
    let raw = "Corps en base64 avec caractères accentués éèà.";
    let r = eml(d.path(), "base64.eml", &format!("From: alice@example.com\nSubject: Base64\nContent-Type: text/plain; charset=\"utf-8\"\nContent-Transfer-Encoding: base64\n\n{}", base64(raw.as_bytes())));
    assert!(r.pages[0].text.contains(raw), "{}", r.pages[0].text);
}

pub fn base64(data: &[u8]) -> String {
    const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    data.chunks(3).flat_map(|c| {
        let n = (u32::from(c[0]) << 16) | (u32::from(*c.get(1).unwrap_or(&0)) << 8) | u32::from(*c.get(2).unwrap_or(&0));
        (0..4).map(move |i| if i <= c.len() { A[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' })
    }).collect()
}

#[test]
fn xlsx_la_valeur_affichee_et_la_valeur_rangee() {
    let d = tmp();
    let styles = xml("<styleSheet xmlns=\"s\">\n  <numFmts count=\"1\">\n    <numFmt numFmtId=\"164\" formatCode=\"#,##0.00\\ &quot;€&quot;\"/>\n  </numFmts>\n\
        <cellXfs count=\"3\">\n    <xf numFmtId=\"0\"/><xf numFmtId=\"14\" applyNumberFormat=\"1\"/>\n    <xf numFmtId=\"164\" applyNumberFormat=\"1\"/>\n  </cellXfs>\n</styleSheet>");
    let sheet = xml("<worksheet xmlns=\"s\"><sheetData>\n<row r=\"1\"><c r=\"A1\" s=\"1\"><v>46027</v></c><c r=\"B1\" s=\"2\"><v>1512.5</v></c><c r=\"C1\"><v>775</v></c></row>\n\
        <row r=\"2\"><c r=\"A2\" s=\"1\"><v>46086</v></c><c r=\"B2\" s=\"2\"><v>775</v></c></row>\n</sheetData></worksheet>");
    let workbook = xml("<workbook xmlns=\"s\"><workbookPr/></workbook>");
    let r = read(&zip(d.path(), "echeancier.xlsx", &[("xl/workbook.xml", workbook.as_bytes()), ("xl/styles.xml", styles.as_bytes()), ("xl/worksheets/sheet1.xml", sheet.as_bytes())])).unwrap();
    let rows: Vec<&str> = r.pages[0].text.split('\n').collect();
    assert_eq!(rows[0], "05/01/2026 46027\t1 512,50 1512.5\t775");
    assert_eq!(rows.get(1).copied(), Some("05/03/2026 46086\t775,00 775"));
}

#[test]
fn xlsx_sans_styles_inchange() {
    let d = tmp();
    let sheet = xml("<worksheet xmlns=\"s\"><sheetData>\n<row r=\"1\"><c r=\"A1\"><v>46027</v></c></row>\n</sheetData></worksheet>");
    assert_eq!(read(&zip(d.path(), "brut.xlsx", &[("xl/worksheets/sheet1.xml", sheet.as_bytes())])).unwrap().pages[0].text, "46027");
}
