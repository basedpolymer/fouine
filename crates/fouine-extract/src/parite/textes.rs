//! `TextTests.swift` : pagination, budget, plausibilité, HTML, plafond de pages, refus, ordre des entrées.
use super::*;
use crate::{archive, decode, html, paginate};
use fouine_core::{DocMeta, ExtractLimits, FouineError, PageSource, PageText};

fn paginate(text: &str) -> Vec<String> { paginate::split(text, 4_000) }
fn count(s: &str) -> usize { s.chars().count() }

#[test]
fn la_coupe_tombe_entre_deux_paragraphes() {
    let text = vec!["a".repeat(1_000); 10].join("\n\n");
    let pages = paginate(&text);
    assert!(pages.len() > 1);
    assert!(pages.iter().all(|p| count(p) <= 4_000));
    for p in &pages[..pages.len() - 1] { assert!(p.ends_with("\n\n"), "{:?}", &p[p.len() - 8..]); }
    assert_eq!(pages.concat(), text);
}

#[test]
fn a_defaut_une_ligne_puis_une_coupe_franche() {
    let lines = vec!["b".repeat(100); 100].join("\n");
    let on_lines = paginate(&lines);
    for p in &on_lines[..on_lines.len() - 1] { assert!(p.ends_with('\n')); }
    assert_eq!(on_lines.concat(), lines);
    let solid = "c".repeat(9_000);
    let hard = paginate(&solid);
    assert_eq!(hard.iter().map(|p| count(p)).collect::<Vec<_>>(), [4_000, 4_000, 1_000]);
    assert_eq!(hard.concat(), solid);
}

#[test]
fn un_texte_crlf_se_coupe_sur_une_ligne_et_jamais_dans_un_mot() {
    let text = vec!["mot ".repeat(750); 3].join("\r\n");
    let pages = paginate(&text);
    assert!(pages.len() > 1);
    assert_eq!(pages.concat(), text);
    for p in &pages[1..] { assert!(p.starts_with("mot") || p.starts_with("\r\n"), "{:?}", &p[..12]); }
    for p in &pages[..pages.len() - 1] { assert!(p.ends_with("\r\n") || p.ends_with(' ') || p.ends_with('\n')); }
    // Et dans un vrai fichier : les fins de ligne y sortent en « \n », aucune page ne commence dans un mot.
    let d = tmp();
    let r = read(&write(d.path(), "guerre.txt", text.as_bytes())).unwrap();
    for p in &r.pages[1..] { assert!(p.text.starts_with("mot"), "{:?}", &p.text[..12]); }
}

#[test]
fn sans_retour_a_la_ligne_la_coupe_tombe_sur_un_blanc() {
    let text = "azote ".repeat(2_000);
    let pages = paginate(&text);
    assert_eq!(pages.concat(), text);
    for p in &pages[..pages.len() - 1] { assert!(p.ends_with(' ') && count(p) <= 4_000); }
    for p in &pages[1..] { assert!(p.starts_with("azote")); }
}

#[test]
fn la_coupe_est_deterministe() {
    let text = (0..50).map(|i| format!("paragraphe {i} {}", "x".repeat(300))).collect::<Vec<_>>().join("\n\n");
    assert_eq!(paginate(&text), paginate(&text));
}

#[test]
fn textes_vides_et_courts() {
    assert!(paginate("").is_empty());
    assert_eq!(paginate("court"), ["court"]);
}

fn budget(bytes: usize) -> paginate::Budget { paginate::Budget::new(&ExtractLimits { max_text_bytes: bytes, ..Default::default() }) }

#[test]
fn le_budget_coupe_sur_un_caractere_entier() {
    let mut b = budget(5);
    assert_eq!(b.take("ééé".into()), "éé");
    assert_eq!(b.left, 1);
    assert_eq!(b.take("é".into()), "");
}

#[test]
fn le_budget_est_epuise_des_qu_il_tronque() {
    let mut b = budget(3);
    assert_eq!(b.take("éé".into()), "é");
    assert_eq!(b.left, 1);
    assert!(b.cut);
    assert_eq!(b.take("🙂".into()), "");
    assert!(b.cut);
}

#[test]
fn un_budget_jamais_depasse_reste_ouvert() {
    let mut b = budget(10);
    assert_eq!(b.take("abc".into()), "abc");
    assert!(!b.cut);
    assert_eq!(b.take("def".into()), "def");
    assert!(!b.cut);
}

#[test]
fn le_charabia_est_refuse() {
    let mojibake = "–œ‡°±· ˛ˇ ˛ˇˇˇ ^ _ a";
    assert!(!decode::plausible(mojibake), "{}", decode::suspicious_ratio(mojibake));
    // Ce que fait un lecteur qui le reçoit (le Swift : `Plausibility.check`).
    assert_eq!(crate::word::plausible(mojibake), Err(FouineError::Extraction("implausible content (mojibake)".into())));
}

#[test]
fn un_vrai_texte_francais_passe() {
    let text = "L'enthalpie libre G = H − TS gouverne l'équilibre chimique à 25 °C.\n\
                La chromatographie sur papier sépare les colorants ; voir § 3.2, p. 47.\n\
                Rendement : 92 % (± 3), coût 12 € — « très correct », d'après Arnaud.";
    assert!(decode::plausible(text), "{}", decode::suspicious_ratio(text));
    assert_eq!(crate::word::plausible(text), Ok(()));
}

#[test]
fn les_caracteres_de_remplacement_sont_suspects() {
    assert!(!decode::plausible("\u{FFFD}\u{FFFD}\u{FFFD}ab"));
}

#[test]
fn un_texte_vide_n_est_pas_refuse() {
    assert_eq!(decode::suspicious_ratio(""), 0.0);
    assert_eq!(crate::word::plausible(""), Ok(()));
}

#[test]
fn html_sans_script_ni_style_et_entites_decodees() {
    let text = html::to_text("<!DOCTYPE html><html><head><title>Ma page</title>\n<style>body { color: red; }</style>\n\
        <script>var x = 1 < 2 && 3 > 2;</script>\n</head><body><!-- commentaire -->\n<h1>Chimie &amp; Physique</h1>\n\
        <p>L'enthalpie &eacute;quilibre &#233; &#xE9; &nbsp;fin.</p>\n</body></html>");
    assert!(text.contains("Chimie & Physique"), "{text}");
    assert!(text.contains("L'enthalpie équilibre é é"), "{text}");
    for absent in ["color: red", "var x", "commentaire", "DOCTYPE", "<h1", "<p"] { assert!(!text.contains(absent), "{absent} : {text}"); }
}

#[test]
fn une_entite_numerique_ne_donne_jamais_un_caractere_de_commande() {
    let text = html::to_text("<p>avant&#0;apr&egrave;s&#x1;&#8;fin</p>");
    assert!(!text.chars().any(|c| matches!(c, '\0' | '\u{1}' | '\u{8}')), "{text:?}");
    assert!(text.contains("avant\u{FFFD}après") && text.contains("fin"), "{text:?}");
    assert_eq!(html::unescape("a&#9;b&#10;c"), "a\tb\nc");
}

#[test]
fn un_chevron_dans_un_attribut_ne_fuit_pas() {
    assert_eq!(html::to_text("<p title=\"a > b\">visible</p>").trim(), "visible");
}

#[test]
fn un_inferieur_a_garde_le_texte_qui_suit() {
    let text = html::to_text("<p>si a < b alors c</p><p>SUITE</p>");
    assert!(text.contains("si a < b alors c") && text.contains("SUITE"), "{text}");
    assert_eq!(html::to_text("<body>Pour tout x, x < 10 et y > 3. Fin.</body>").trim(), "Pour tout x, x < 10 et y > 3. Fin.");
    assert_eq!(html::to_text("<p>seuil <").trim(), "seuil <");
}

#[test]
fn le_contenu_cdata_est_du_texte() {
    assert_eq!(html::to_text("<p><![CDATA[texte protégé]]></p>").trim(), "texte protégé");
}

#[test]
fn la_declaration_xml_disparait() {
    let text = html::to_text("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<!DOCTYPE html><html xmlns=\"http://www.w3.org/1999/xhtml\">\n\
        <body><p>ΔG < 0 donc la réaction est spontanée.</p></body></html>");
    assert!(!text.contains("xml version") && !text.contains("DOCTYPE"), "{text}");
    assert!(text.contains("ΔG < 0 donc la réaction est spontanée."), "{text}");
}

fn pages(n: u32) -> fouine_core::Extraction {
    fouine_core::Extraction {
        pages: (1..=n).map(|page| PageText { page, text: format!("page {page}"), source: PageSource::Native }).collect(),
        page_count: n, ocr_candidates: vec![1, n], meta: DocMeta { title: Some("essai".into()), ..Default::default() },
    }
}

#[test]
fn six_mille_pages_tombent_a_cinq_mille_avec_une_note() {
    let mut r = pages(6_000);
    paginate::cap_pages(&mut r, 5_000);
    assert_eq!((r.page_count, r.pages.len(), r.pages.last().unwrap().page), (5_000, 5_000, 5_000));
    assert_eq!(r.meta.note.as_deref(), Some("pages beyond 5000 dropped (6000 pages)"));
    assert_eq!(r.meta.title.as_deref(), Some("essai"));
    assert_eq!(r.ocr_candidates, [1]);
}

#[test]
fn un_document_de_dix_pages_reste_intact() {
    let mut r = pages(10);
    paginate::cap_pages(&mut r, 5_000);
    assert_eq!((r.page_count, r.pages.len(), r.meta.note), (10, 10, None));
}

#[test]
fn le_plafond_vaut_sur_le_chemin_de_la_passe() {
    // Le Swift avait deux chemins dans le registre ; ici un seul, `extract`, que le processus lecteur appelle aussi.
    let d = tmp();
    let path = write(d.path(), "gros.txt", "a".repeat(1_200).as_bytes());
    let mut o = crate::ExtractOptions::default();
    (o.limits.page_split_chars, o.limits.max_split_pages) = (100, 5);
    let direct = read_with(&path, &o).unwrap();
    assert_eq!((direct.page_count, direct.pages.len(), direct.meta.note.as_deref()), (5, 5, Some("pages beyond 5 dropped (12 pages)")));
}

#[test]
fn les_formats_deja_pagines_ne_sont_pas_plafonnes() {
    let split = |ext: &str| crate::FORMATS.iter().find(|f| f.exts.contains(&ext)).unwrap().split;
    for ext in ["pdf", "djvu", "cbz", "cbr", "pages", "ai", "png"] { assert!(!split(ext), "{ext}"); }
    for ext in ["txt", "docx", "epub", "html", "rtf", "xls", "eml", "mbox", "sketch"] { assert!(split(ext), "{ext}"); }
}

#[test]
fn un_fichier_trop_gros_est_un_refus() {
    // DjVu se lit sans djvulibre : son ancien motif « djvulibre is missing » n'a plus lieu d'être.
    let d = tmp();
    let path = write(d.path(), "gros.txt", &[b'a'; 4_096]);
    let mut o = crate::ExtractOptions::default();
    o.limits.max_file_bytes = 4_000;
    assert_eq!(read_with(&path, &o), Err(FouineError::FileTooLarge { bytes: 4_096 }));
    assert_eq!(crate::extract(&path, "mp4", &crate::ExtractOptions::default()), Err(FouineError::Unsupported { ext: "mp4".into() }));
}

fn sorted(names: &[&str]) -> Vec<String> {
    let mut v: Vec<String> = names.iter().map(|s| s.to_string()).collect();
    v.sort_by(|a, b| archive::natural(a, b));
    v
}

#[test]
fn ordre_naturel() {
    assert_eq!(sorted(&["img10.png", "img2.png", "img1.png", "img20.png", "img3.png"]), ["img1.png", "img2.png", "img3.png", "img10.png", "img20.png"]);
    assert_eq!(sorted(&["p-010.jpg", "p-9.jpg", "p-100.jpg"]), ["p-9.jpg", "p-010.jpg", "p-100.jpg"]);
}

#[test]
fn le_departage_porte_sur_le_reste_et_l_ordre_est_strict() {
    use std::cmp::Ordering::*;
    assert_eq!(archive::natural("page007", "page7x"), Less);
    assert_eq!(archive::natural("page7x", "page007"), Greater);
    assert_eq!(sorted(&["page7x", "page007"]), ["page007", "page7x"]);
    let names = ["p007a", "p7ab", "p7", "p007", "p0007b", "p7b", "img10", "img2"];
    for a in names {
        assert_eq!(archive::natural(a, a), Equal);
        for b in names.iter().filter(|b| **b != a) { assert_eq!(archive::natural(a, b), archive::natural(b, a).reverse(), "{a} / {b}"); }
    }
}

#[test]
fn les_images_d_une_archive_sans_dossiers_ni_doubles_apple() {
    let d = tmp();
    let entries: [(&str, &[u8]); 10] = [("dossier/x.txt", b"x"), ("__MACOSX/._img1.png", b"x"), ("._img1.png", b"x"), (".DS_Store", b"x"),
        ("img1.png", b"x"), ("notes.txt", b"x"), ("img2.JPG", b"x"), ("word/media/image1.webp", b"x"), ("word/media/image2.emf", b"x"), ("word/media/image3.svg", b"x")];
    let a = archive::Archive::open(&zip(d.path(), "a.zip", &entries)).unwrap();
    assert_eq!(a.images(&[]), ["img1.png", "img2.JPG", "word/media/image1.webp"]);
    // Le webp passe, les formats vectoriels non.
    assert_eq!(a.images(&["word/media/"]), ["word/media/image1.webp"]);
}
