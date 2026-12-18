//! `ArchiveTests.swift` : OOXML, OpenDocument, EPUB, bandes dessinées, plafonds de `bsdtar`.
use super::*;
use crate::archive::Archive;
use fouine_core::{ExtractLimits, FouineError};

fn docx(dir: &Path, paragraphs: &[&str], media: &[&str]) -> PathBuf {
    let body: String = paragraphs.iter().map(|p| format!("<w:p><w:r><w:t>{p}</w:t></w:r></w:p>")).collect();
    let document = xml(&format!("<w:document xmlns:w=\"x\"><w:body>{body}</w:body></w:document>"));
    let pictures: Vec<Vec<u8>> = (0..media.len()).map(|i| png(i as u8 + 1)).collect();
    let mut entries: Vec<(&str, &[u8])> = vec![("word/document.xml", document.as_bytes())];
    entries.extend(media.iter().zip(&pictures).map(|(n, d)| (*n, d.as_slice())));
    zip(dir, "cours.docx", &entries)
}

fn extraction_message(r: Result<impl std::fmt::Debug>) -> String {
    match r { Err(FouineError::Extraction(m)) => m, other => panic!("attendu extraction, obtenu {other:?}") }
}

#[test]
fn docx_texte_et_images_embarquees() {
    let d = tmp();
    let url = docx(d.path(), &["Enthalpie libre", "Chromatographie sur papier"],
                   &["word/media/image10.png", "word/media/image2.png", "word/media/image1.png", "word/media/notes.txt"]);
    let r = read(&url).unwrap();
    assert_eq!(r.pages.len(), 1);
    assert!(r.pages[0].text.contains("Enthalpie libre") && r.pages[0].text.contains("Chromatographie sur papier"), "{}", r.pages[0].text);
    assert_eq!((r.page_count, r.ocr_candidates.clone()), (4, vec![2, 3, 4]));
}

#[test]
fn images_ooxml_dans_un_ordre_stable() {
    let d = tmp();
    let url = docx(d.path(), &["Texte"], &["word/media/image10.png", "word/media/image2.png", "word/media/image1.png"]);
    let names = |_| crate::ooxml::pictures(&Archive::open(&url).unwrap());
    let (first, second) = (names(1), names(2));
    assert_eq!(first, second);
    assert_eq!(first, ["word/media/image1.png", "word/media/image2.png", "word/media/image10.png"]);
    assert_eq!(read(&url).unwrap().ocr_candidates, [2, 3, 4]);
    // image1.png, troisième entrée écrite.
    assert_eq!(Archive::open(&url).unwrap().read(&first[0]).unwrap(), png(3));
}

#[test]
fn docx_sans_document_xml() {
    let d = tmp();
    let url = zip(d.path(), "vide.docx", &[("[Content_Types].xml", xml("<t/>").as_bytes())]);
    extraction_message(read(&url));
}

#[test]
fn docx_notes_de_bas_de_page_et_de_fin() {
    let d = tmp();
    let doc = xml("<w:document xmlns:w=\"x\"><w:body>\n<w:p><w:r><w:t>Corps du texte principal</w:t></w:r></w:p>\n</w:body></w:document>");
    let foot = xml("<w:footnotes xmlns:w=\"x\">\n<w:footnote w:type=\"separator\"><w:p><w:r><w:separator/></w:r></w:p></w:footnote>\n\
        <w:footnote w:id=\"1\"><w:p><w:r><w:t>Première note de bas de page</w:t></w:r></w:p></w:footnote>\n\
        <w:footnote w:id=\"2\"><w:p><w:r><w:t>Deuxième note de bas de page</w:t></w:r></w:p></w:footnote>\n</w:footnotes>");
    let end = xml("<w:endnotes xmlns:w=\"x\">\n<w:endnote w:type=\"continuationSeparator\"><w:p><w:r><w:continuationSeparator/></w:r></w:p></w:endnote>\n\
        <w:endnote w:id=\"1\"><w:p><w:r><w:t>Note de fin de document</w:t></w:r></w:p></w:endnote>\n</w:endnotes>");
    let url = zip(d.path(), "notes.docx", &[("word/document.xml", doc.as_bytes()), ("word/footnotes.xml", foot.as_bytes()), ("word/endnotes.xml", end.as_bytes())]);
    let r = read(&url).unwrap();
    assert_eq!(r.pages.len(), 1);
    let text = &r.pages[0].text;
    let at = |s| text.find(s).unwrap_or_else(|| panic!("{s} manque : {text}"));
    let (body, fn1, fn2, en) = (at("Corps du texte principal"), at("Première note de bas de page"), at("Deuxième note de bas de page"), at("Note de fin de document"));
    assert!(body < fn1 && fn1 < fn2 && fn2 < en, "{text}");
    assert!(text[body + "Corps du texte principal".len()..fn1].contains("\n\n"), "{text:?}");
}

#[test]
fn docx_sans_notes() {
    let d = tmp();
    let r = read(&docx(d.path(), &["Seul le corps existe"], &[])).unwrap();
    assert_eq!(r.pages.len(), 1);
    assert_eq!(r.pages[0].text.trim(), "Seul le corps existe");
}

#[test]
fn le_budget_coupe_les_notes_avant_le_corps() {
    let d = tmp();
    let doc = xml("<w:document xmlns:w=\"x\"><w:body>\n<w:p><w:r><w:t>Corps conserve</w:t></w:r></w:p>\n</w:body></w:document>");
    let foot = xml("<w:footnotes xmlns:w=\"x\">\n<w:footnote w:id=\"1\"><w:p><w:r><w:t>Note rejetee car hors budget</w:t></w:r></w:p></w:footnote>\n</w:footnotes>");
    let url = zip(d.path(), "budget.docx", &[("word/document.xml", doc.as_bytes()), ("word/footnotes.xml", foot.as_bytes())]);
    let o = crate::ExtractOptions { limits: ExtractLimits { max_text_bytes: 15, ..Default::default() }, ..options() };
    let text = joined(&read_with(&url, &o).unwrap());
    assert!(text.contains("Corps conserve") && !text.contains("Note rejetee"), "{text}");
}

#[test]
fn opendocument_texte_classeur_presentation() {
    let d = tmp();
    let cases = [
        ("memo.odt", "<office:document-content xmlns:office=\"o\" xmlns:text=\"t\">\n<office:body><office:text>\n<text:h>Titre du mémo</text:h>\n\
          <text:p>Cinétique du <text:span>premier</text:span> ordre</text:p>\n</office:text></office:body></office:document-content>",
         &["Titre du mémo", "Cinétique du premier ordre"][..]),
        ("classeur.ods", "<office:document-content xmlns:office=\"o\" xmlns:text=\"t\" xmlns:table=\"tab\">\n<office:body><office:spreadsheet>\n\
          <table:table><table:table-row><table:table-cell>\n<text:p>Cellule A1 chlore</text:p>\n</table:table-cell></table:table-row></table:table>\n\
          </office:spreadsheet></office:body></office:document-content>", &["Cellule A1 chlore"][..]),
        ("presentation.odp", "<office:document-content xmlns:office=\"o\" xmlns:text=\"t\" xmlns:draw=\"d\">\n<office:body><office:presentation>\n\
          <draw:page>\n<text:p>Diapositive ODF phosphore</text:p>\n</draw:page>\n</office:presentation></office:body></office:document-content>",
         &["Diapositive ODF phosphore"][..]),
    ];
    for (name, content, wanted) in cases {
        let r = read(&zip(d.path(), name, &[("content.xml", xml(content).as_bytes())])).unwrap();
        let text = joined(&r);
        for w in wanted { assert!(text.contains(w), "{name}: {text}"); }
        assert!(r.ocr_candidates.is_empty(), "{name}");
    }
}

#[test]
fn xlsx_chaines_partagees_et_une_page_par_feuille() {
    let d = tmp();
    let shared = xml("<sst xmlns=\"s\" count=\"3\" uniqueCount=\"3\">\n<si><t>Échantillon</t></si><si><t>Rendement</t></si><si><t>Titrage</t></si>\n</sst>");
    let sheet1 = xml("<worksheet xmlns=\"s\"><sheetData>\n<row r=\"1\"><c r=\"A1\" t=\"s\"><v>0</v></c><c r=\"B1\" t=\"s\"><v>1</v></c></row>\n\
        <row r=\"2\"><c r=\"A2\"><v>42</v></c><c r=\"B2\" t=\"inlineStr\"><is><t>libre</t></is></c></row>\n</sheetData></worksheet>");
    let sheet2 = xml("<worksheet xmlns=\"s\"><sheetData>\n<row r=\"1\"><c r=\"A1\" t=\"s\"><v>2</v></c></row>\n</sheetData></worksheet>");
    let picture = png(9);
    let url = zip(d.path(), "suivi.xlsx", &[("xl/sharedStrings.xml", shared.as_bytes()), ("xl/worksheets/sheet1.xml", sheet1.as_bytes()),
                                           ("xl/worksheets/sheet2.xml", sheet2.as_bytes()), ("xl/media/image1.png", &picture)]);
    let r = read(&url).unwrap();
    assert_eq!((r.page_count, r.pages.len()), (3, 2));
    assert!(r.pages[0].text.contains("Échantillon\tRendement") && r.pages[0].text.contains("42\tlibre"), "{:?}", r.pages[0].text);
    assert_eq!(r.pages[1].text, "Titrage");
    assert_eq!(r.ocr_candidates, [3]);
}

#[test]
fn pptx_une_diapositive_par_page_dans_l_ordre_des_numeros() {
    let d = tmp();
    let slide = |t: &str| xml(&format!("<p:sld xmlns:p=\"p\" xmlns:a=\"a\"><p:cSld><p:spTree>\n<p:sp><p:txBody><a:p><a:r><a:t>{t}</a:t></a:r></a:p></p:txBody></p:sp>\n</p:spTree></p:cSld></p:sld>"));
    let (s10, s2, s1, rels) = (slide("Dixième diapositive"), slide("Deuxième diapositive"), slide("Première diapositive"), xml("<Relationships/>"));
    let (p1, p2) = (png(1), png(2));
    let url = zip(d.path(), "soutenance.pptx", &[("ppt/slides/slide10.xml", s10.as_bytes()), ("ppt/slides/slide2.xml", s2.as_bytes()),
        ("ppt/slides/slide1.xml", s1.as_bytes()), ("ppt/slides/_rels/slide1.xml.rels", rels.as_bytes()), ("ppt/media/image1.png", &p1), ("ppt/media/image2.png", &p2)]);
    let r = read(&url).unwrap();
    assert_eq!(r.pages.iter().map(|p| p.page).collect::<Vec<_>>(), [1, 2, 3]);
    for (page, word) in r.pages.iter().zip(["Première", "Deuxième", "Dixième"]) { assert!(page.text.contains(word), "{}", page.text); }
    assert_eq!((r.page_count, r.ocr_candidates.clone()), (5, vec![4, 5]));
}

#[test]
fn epub_suit_le_spine_et_coupe_dans_chaque_fichier() {
    let d = tmp();
    let long = "chapitre premier ".repeat(400);
    let container = xml("<container xmlns=\"urn:oasis:names:tc:opendocument:xmlns:container\">\n<rootfiles><rootfile full-path=\"OEBPS/content.opf\"\n\
        media-type=\"application/oebps-package+xml\"/></rootfiles></container>");
    let opf = xml("<package xmlns=\"http://www.idpf.org/2007/opf\" version=\"3.0\">\n<metadata xmlns:dc=\"http://purl.org/dc/elements/1.1/\">\n\
        <dc:title>Chimie organique</dc:title><dc:creator>Arnaud</dc:creator>\n<dc:language>fr</dc:language></metadata>\n<manifest>\n\
        <item id=\"c1\" href=\"ch1.xhtml\" media-type=\"application/xhtml+xml\"/>\n<item id=\"c2\" href=\"ch2.xhtml\" media-type=\"application/xhtml+xml\"/>\n\
        </manifest>\n<spine><itemref idref=\"c2\"/><itemref idref=\"c1\"/></spine>\n</package>");
    let ch2 = format!("<html><body><p>{long}</p></body></html>");
    let url = zip(d.path(), "livre.epub", &[("mimetype", b"application/epub+zip"), ("META-INF/container.xml", container.as_bytes()),
        ("OEBPS/content.opf", opf.as_bytes()), ("OEBPS/ch1.xhtml", b"<html><body><p>Fin du livre</p></body></html>"), ("OEBPS/ch2.xhtml", ch2.as_bytes())]);
    // La langue annoncée est celle du lecteur ; la passe garde la langue détectée, comme le Swift.
    let declared = crate::epub::read(&url, "epub", &options()).unwrap().meta;
    assert_eq!((declared.title.as_deref(), declared.author.as_deref(), declared.lang.as_deref()), (Some("Chimie organique"), Some("Arnaud"), Some("fr")));
    let r = read(&url).unwrap();
    assert!(r.page_count >= 3);
    assert!(r.pages[0].text.contains("chapitre premier") && r.pages[0].text.chars().count() <= 4_000);
    assert!(r.pages.last().unwrap().text.contains("Fin du livre"));
    assert!(r.ocr_candidates.is_empty());
}

fn comic_entries() -> Vec<(&'static str, Vec<u8>)> {
    vec![("bd/img10.jpg", png(10)), ("bd/img2.jpg", png(2)), ("bd/img1.jpg", png(1)), ("bd/lisezmoi.txt", b"pas une image".to_vec()), ("__MACOSX/bd/._img1.jpg", png(99))]
}

#[test]
fn bande_dessinee_toute_en_images() {
    let d = tmp();
    let owned = comic_entries();
    let entries: Vec<(&str, &[u8])> = owned.iter().map(|(n, b)| (*n, b.as_slice())).collect();
    let mut archives = vec![zip(d.path(), "bd.cbz", &entries)];
    archives.extend(bsdtar(d.path(), "bd.cb7", "7zip", &entries));
    for url in archives {
        let mut a = Archive::open(&url).unwrap();
        let images = a.images(&[]);
        assert_eq!(images, ["bd/img1.jpg", "bd/img2.jpg", "bd/img10.jpg"], "{url:?}");
        let r = read(&url).unwrap();
        assert!(r.pages.is_empty());
        assert_eq!((r.page_count, r.ocr_candidates), (3, vec![1, 2, 3]));
        assert_eq!(a.read(&images[1]).unwrap(), png(2));
    }
}

#[test]
fn noms_d_entree_a_caracteres_de_motif() {
    let d = tmp();
    let (a, b) = (png(7), png(8));
    let entries: [(&str, &[u8]); 2] = [("img[1].png", &a), ("img1.png", &b)];
    let mut archives = vec![zip(d.path(), "bd2.cbz", &entries)];
    archives.extend(bsdtar(d.path(), "bd2.cb7", "7zip", &entries));
    for url in archives { assert_eq!(Archive::open(&url).unwrap().read("img[1].png").unwrap(), png(7), "{url:?}"); }
}

#[test]
fn une_entree_absente_le_dit() {
    let d = tmp();
    let one = png(1);
    let mut archives = vec![zip(d.path(), "bd3.cbz", &[("img1.png", &one)])];
    archives.extend(bsdtar(d.path(), "bd3.cb7", "7zip", &[("img1.png", &one)]));
    for url in archives {
        let m = extraction_message(Archive::open(&url).unwrap().read("absent.png"));
        assert!(m.contains("Not found in archive"), "{m}");
    }
}

fn many(d: &Path, name: &str, format: Option<&str>) -> Option<PathBuf> {
    let names: Vec<String> = (0..300).map(|i| format!("p/{i:05}.png")).collect();
    let entries: Vec<(&str, &[u8])> = names.iter().map(|n| (n.as_str(), &[][..])).collect();
    match format { None => Some(zip(d, name, &entries)), Some(f) => bsdtar(d, name, f, &entries) }
}

#[test]
fn liste_refusee_au_dela_du_plafond_d_entrees() {
    let d = tmp();
    for url in [many(d.path(), "bombe.cbz", None), many(d.path(), "bombe.cb7", Some("7zip"))].into_iter().flatten() {
        assert!(Archive::open_with(&url, 400, 16 << 20).unwrap().names().len() >= 300);
        let m = extraction_message(Archive::open_with(&url, 100, 16 << 20).map(|_| ()));
        assert!(m.contains("archive refused") && m.contains("cap 100") && m.contains("bombe.cb"), "{m}");
    }
}

#[test]
fn liste_refusee_au_dela_du_plafond_d_octets() {
    let d = tmp();
    for url in [many(d.path(), "longue.cbz", None), many(d.path(), "longue.cb7", Some("7zip"))].into_iter().flatten() {
        let m = extraction_message(Archive::open_with(&url, 10_000, 512).map(|_| ()));
        assert!(m.contains("output too large"), "{m}");
    }
}

#[test]
fn plafonds_de_service() {
    assert_eq!((crate::archive::MAX_ENTRIES, crate::archive::MAX_LISTING), (100_000, 16 << 20));
    assert!((crate::archive::MAX_LISTING as u64) < crate::archive::MAX_BYTES);
}
