//! `MailFormatsTests.swift` : emlx, olk15MsgSource, mbox et paquets de Mail, puis les pièces jointes
//! d'un eml (`EMLAttachmentTests`). Le Swift comptait les pièces dans `meta["attachments"]` et les
//! écartées dans `meta["attachments_skipped"]` ; ici, un chapitre par pièce lue, et la note.
use super::*;
use fouine_core::FouineError;

fn message(subject: &str, body: &str) -> String {
    format!("From: Amelie <amelie@example.org>\nTo: Bruno <bruno@example.org>\nSubject: {subject}\nDate: Mon, 08 Sep 2026 09:00:00 +0200\nContent-Type: text/plain; charset=utf-8\n\n{body}")
}
fn joined_n(e: &Extraction) -> String { e.pages.iter().map(|p| p.text.as_str()).collect::<Vec<_>>().join("\n") }

#[test]
fn l_emlx_perd_son_compte_et_ses_drapeaux() {
    let d = tmp();
    let m = message("Convocation", "Actinométrie du jeudi.");
    let plist = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\"><dict><key>flags</key><integer>8623620</integer></dict></plist>";
    let text = joined_n(&read(&write(d.path(), "42.emlx", format!("{}\n{m}{plist}", m.len()).as_bytes())).unwrap());
    assert!(text.contains("Actinométrie") && text.contains("Subject: Convocation") && !text.contains("8623620"), "{text}");
}

#[test]
fn un_emlx_sans_compte_se_lit_comme_un_eml() {
    let d = tmp();
    assert!(joined(&read(&write(d.path(), "sans-compteur.emlx", message("Sans compteur", "Ellipsométrie.").as_bytes())).unwrap()).contains("Ellipsométrie"));
}

#[test]
fn la_source_outlook_par_son_extension_en_capitales() {
    let d = tmp();
    assert!(crate::supported_extensions(&Default::default()).contains("olk15msgsource"));
    let path = write(d.path(), "courriel.olk15MsgSource", message("Relevé", "Ellipsométrie du mois.").as_bytes());
    assert!(joined(&read(&path).unwrap()).contains("Ellipsométrie"));
}

#[test]
fn une_boite_une_page_par_message() {
    let d = tmp();
    let text = format!("From amelie@example.org Mon Sep  8 09:00:00 2026\n{}\n\nFrom amelie@example.org Mon Sep  8 10:00:00 2026\n{}\n\nFrom amelie@example.org Mon Sep  8 11:00:00 2026\n{}\n",
                       message("Premier", "Colorimétrie."), message("Deuxième", ">From une citation\nConductimétrie."), message("Troisième", "Gravimétrie."));
    let r = read(&write(d.path(), "archive.mbox", text.as_bytes())).unwrap();
    assert_eq!((r.page_count, r.pages.len()), (3, 3));
    assert!(r.pages[0].text.contains("Colorimétrie") && !r.pages[0].text.contains("Gravimétrie"));
    assert!(r.pages[1].text.contains("Conductimétrie") && r.pages[1].text.contains(">From une citation"));
    assert!(r.pages[2].text.contains("Gravimétrie"));
}

#[test]
fn une_boite_compte_ses_messages() {
    let d = tmp();
    let text = format!("From a@b Mon Sep  8 09:00:00 2026\n{}\n\nFrom a@b Mon Sep  8 10:00:00 2026\n{}", message("Un", "Colorimétrie."), message("Deux", "Gravimétrie."));
    assert_eq!(read(&write(d.path(), "deux.mbox", text.as_bytes())).unwrap().page_count, 2);
}

#[test]
fn ce_qui_n_est_pas_une_boite_est_refuse_par_son_nom() {
    let d = tmp();
    assert_eq!(read(&write(d.path(), "liste.mbox", b"courses\npain\nlait\n")), Err(FouineError::Skipped("not a mailbox".into())));
}

#[test]
fn un_message_seul_sans_enveloppe_se_lit() {
    let d = tmp();
    let r = read(&write(d.path(), "seul.mbox", message("Seul", "Colorimétrie.").as_bytes())).unwrap();
    assert_eq!(r.pages.len(), 1);
    assert!(r.pages[0].text.contains("Colorimétrie"));
}

#[test]
fn un_paquet_de_mail_lit_son_fichier_mbox() {
    let d = tmp();
    let package = d.path().join("Travail.mbox");
    write(&package, "mbox", format!("From a@b Mon Sep  8 09:00:00 2026\n{}", message("Un", "Colorimétrie.")).as_bytes());
    let r = read(&package).unwrap();
    assert_eq!(r.pages.len(), 1);
    assert!(r.pages[0].text.contains("Colorimétrie"));
}

#[test]
fn un_paquet_de_mail_lit_ses_messages_dans_l_ordre_naturel() {
    let d = tmp();
    let package = d.path().join("Archive.mbox");
    for (name, word) in [("5.emlx", "Colorimétrie"), ("10.emlx", "Gravimétrie")] {
        let body = message(name, &format!("{word}."));
        write(&package.join("Messages"), name, format!("{}\n{body}", body.len()).as_bytes());
    }
    let r = read(&package).unwrap();
    assert_eq!(r.pages.len(), 2);
    assert!(r.pages[0].text.contains("Colorimétrie") && r.pages[1].text.contains("Gravimétrie"), "{:?}", r.pages);
}

// ── Pièces jointes ───────────────────────────────────────────────────────────

const BOUNDARY: &str = "----=_EX1_9912";

fn mail_with(body: &str, parts: &[String], boundary: &str) -> String {
    let mut text = format!("From: Gérard <contact@example.fr>\nTo: Sonia <sonia@example.fr>\nSubject: Attestation\nDate: Wed, 21 Jan 2026 16:48:03 +0100\nMIME-Version: 1.0\n\
                            Content-Type: multipart/mixed; boundary=\"{boundary}\"\n\n--{boundary}\nContent-Type: text/plain; charset=\"UTF-8\"\n\n{body}\n");
    for part in parts { text += &format!("--{boundary}\n{part}\n"); }
    text + &format!("--{boundary}--\n")
}
fn mail(body: &str, parts: &[String]) -> String { mail_with(body, parts, BOUNDARY) }

/// `base64EncodedString(options: .lineLength76Characters)` : des lignes de 76, séparées par CRLF.
fn attached_part(kind: &str, name: &str, data: &[u8]) -> String {
    let encoded = super::lecteurs::base64(data);
    let lines: Vec<&str> = encoded.as_bytes().chunks(76).map(|c| std::str::from_utf8(c).unwrap()).collect();
    format!("Content-Type: {kind}; name=\"{name}\"\nContent-Transfer-Encoding: base64\nContent-Disposition: attachment; filename=\"{name}\"\n\n{}", lines.join("\r\n"))
}
fn attached_text(name: &str, content: &str) -> String {
    format!("Content-Type: text/plain; charset=\"UTF-8\"; name=\"{name}\"\nContent-Disposition: attachment; filename=\"{name}\"\n\n{content}")
}
fn pdf_bytes(lines: &[&str]) -> Vec<u8> { super::pdf(&[lines.iter().map(|l| l.to_string()).collect()]) }

fn eml(d: &Path, name: &str, text: &str) -> Extraction { read(&write(d, name, text.as_bytes())).unwrap() }
/// `meta["attachments"]` : les pièces lues, une par chapitre.
fn attachments(e: &Extraction) -> usize { e.meta.chapters.len() }
/// `meta["attachments_skipped"]`.
fn skipped(e: &Extraction) -> Option<&str> { e.meta.note.as_deref().and_then(|n| n.strip_prefix("attachments not read: ")) }

/// Rien n'est déposé sur le disque : la pièce passe par un fichier en mémoire.
/// Les essais voisins, qui tournent en même temps, en ont un le temps de leur lecture.
fn no_scratch() -> bool {
    let ours = format!("fouine-{}-", std::process::id());
    let count = || std::fs::read_dir(std::env::temp_dir()).map_or(0, |d| d.flatten().filter(|e| e.file_name().to_string_lossy().starts_with(&ours)).count());
    (0..500).any(|_| count() == 0 || { std::thread::sleep(std::time::Duration::from_millis(20)); false })
}

#[test]
fn une_piece_pdf_devient_une_page_apres_le_corps() {
    let d = tmp();
    let pdf = pdf_bytes(&["Attestation Malinot 2026", "Police DEC-2021-778213"]);
    let r = eml(d.path(), "facture.eml", &mail("Vous trouverez ci-joint l'attestation.", &[attached_part("application/pdf", "attestation-decennale-malinot.pdf", &pdf)]));
    assert_eq!((r.page_count, r.pages.len()), (2, 2), "corps + pièce");
    assert!(r.pages[0].text.contains("ci-joint") && !r.pages[0].text.contains("Attestation Malinot 2026"), "{}", r.pages[0].text);
    assert_eq!(r.pages[1].page, 2);
    assert!(r.pages[1].text.starts_with("attestation-decennale-malinot.pdf\n") && r.pages[1].text.contains("Attestation Malinot 2026"), "{}", r.pages[1].text);
    assert_eq!((attachments(&r), skipped(&r)), (1, None));
    assert!(r.ocr_candidates.is_empty());
}

#[test]
fn deux_pieces_gardent_leur_ordre() {
    let d = tmp();
    let pdf = pdf_bytes(&["Attestation Malinot 2026"]);
    let r = eml(d.path(), "deux-pieces.eml", &mail("Deux pièces.", &[attached_part("application/pdf", "attestation.pdf", &pdf), attached_text("releve.txt", "Relevé de conductimétrie du mois.")]));
    assert_eq!(r.page_count, 3);
    assert!(r.pages[1].text.starts_with("attestation.pdf\n") && r.pages[1].text.contains("Attestation Malinot 2026"), "{}", r.pages[1].text);
    assert!(r.pages[2].text.starts_with("releve.txt\n") && r.pages[2].text.contains("conductimétrie"), "{}", r.pages[2].text);
    assert_eq!(attachments(&r), 2);
}

#[test]
fn les_pieces_sans_lecteur_sont_nommees_dans_la_note() {
    let d = tmp();
    for (kind, name, data, note) in [("application/zip", "dossier.zip", &b"PK\x03\x04bidon"[..], "dossier.zip (archive)"),
                                     ("image/jpeg", "enseigne.jpg", &[0xFF, 0xD8, 0xFF, 0xE0][..], "enseigne.jpg (no reader)")] {
        let r = eml(d.path(), "piece.eml", &mail("Colorimétrie du jeudi.", &[attached_part(kind, name, data)]));
        assert_eq!(r.page_count, 1, "le corps seul");
        assert!(r.pages[0].text.contains("Colorimétrie"));
        assert_eq!((attachments(&r), skipped(&r)), (0, Some(note)));
    }
}

#[test]
fn un_nom_qui_remonte_ne_sort_pas_de_son_dossier() {
    let d = tmp();
    let target = d.path().join("evade.txt");
    let r = eml(d.path(), "evasion.eml", &mail("Ellipsométrie.", &[attached_text(&format!("../../../..{}", target.display()), "Contenu de la pièce.")]));
    assert_eq!(r.page_count, 2);
    assert!(r.pages[1].text.starts_with("evade.txt\n"), "{}", r.pages[1].text);
    assert!(!target.exists(), "la pièce a été écrite hors de son dossier");
}

#[test]
fn un_nom_assaini_n_est_jamais_un_chemin() {
    for (raw, want) in [("../../etc/passwd", "passwd"), ("..\\..\\Windows\\a.txt", "a.txt"), ("..", "attachment"), ("", "attachment"),
                        ("a\0b\nc.pdf", "a_b_c.pdf"), ("-o.txt", "_o.txt"), ("note:2026.txt", "note_2026.txt")] {
        assert_eq!(crate::mail::sanitized(raw), want, "{raw:?}");
    }
    let cut = crate::mail::sanitized(&format!("{}.pdf", "é".repeat(400)));
    assert!(cut.len() <= 120 && cut.ends_with(".pdf"), "{cut}");
}

#[test]
fn douze_pieces_plafonnees_a_dix() {
    let d = tmp();
    let parts: Vec<String> = (1..=12).map(|n| attached_text(&format!("piece-{n}.txt"), &format!("Enthalpie numéro {n}."))).collect();
    let r = eml(d.path(), "douze.eml", &mail("Douze pièces.", &parts));
    assert_eq!((attachments(&r), r.page_count), (10, 11), "le corps + dix pièces");
    assert_eq!(skipped(&r), Some("2 more attachment(s) ignored (limit 10)"));
    assert!(r.pages.last().unwrap().text.contains("numéro 10"));
}

#[test]
fn un_courriel_joint_se_lit_sur_un_niveau() {
    let d = tmp();
    let inner = mail_with("Corps du courriel joint : polarimétrie.", &[attached_part("application/pdf", "profondeur-deux.pdf", &pdf_bytes(&["Attestation Malinot 2026"]))], "----=_EX1_INTERIEUR");
    let part = format!("Content-Type: message/rfc822\nContent-Disposition: attachment; filename=\"transfert.eml\"\n\n{inner}");
    let r = eml(d.path(), "imbrique.eml", &mail("Je te transfère ce message.", &[part]));
    assert_eq!(attachments(&r), 1);
    let text = joined_n(&r);
    assert!(text.contains("polarimétrie") && text.contains("transfert.eml"), "{text}");
    assert!(!text.contains("Attestation Malinot 2026"), "la pièce de la pièce a été suivie : {text}");
}

#[test]
fn une_piece_illisible_laisse_le_corps_et_aucun_brouillon() {
    let d = tmp();
    let r = eml(d.path(), "pdf-casse.eml", &mail("Actinométrie du jeudi.", &[attached_part("application/pdf", "casse.pdf", "ceci n'est pas un PDF".as_bytes())]));
    assert_eq!(r.page_count, 1);
    assert!(r.pages[0].text.contains("Actinométrie"));
    assert_eq!(attachments(&r), 0);
    assert!(skipped(&r).is_some_and(|s| s.starts_with("casse.pdf (")), "{:?}", r.meta.note);
    assert!(no_scratch(), "dossier temporaire laissé derrière");
    let r = eml(d.path(), "propre.eml", &mail("Corps.", &[attached_text("note.txt", "Spectrométrie.")]));
    assert_eq!(attachments(&r), 1);
    assert!(no_scratch());
}

#[test]
fn les_pieces_tronquees_ou_anonymes_ne_cassent_pas_le_courriel() {
    let d = tmp();
    let parts = ["Content-Type: application/pdf; name=\"tronque.pdf\"\nContent-Transfer-Encoding: base64\nContent-Disposition: attachment; filename=\"tronque.pdf\"\n\nJVBERi0xLjQKMSAwIG9iag",
                 "Content-Type: application/pdf\nContent-Disposition: attachment\n\n(sans nom)",
                 "Content-Type: application/pdf; name=\"vide.pdf\"\nContent-Disposition: attachment; filename=\"vide.pdf\"\n"].map(String::from);
    let r = eml(d.path(), "hostile.eml", &mail("Le corps survit.", &parts));
    assert!(r.pages[0].text.contains("Le corps survit."));
    assert_eq!(attachments(&r), 0);
    assert!(skipped(&r).is_some());
}

#[test]
fn un_courriel_sans_piece_est_inchange() {
    let d = tmp();
    let text = "From: Amelie <amelie@example.org>\nTo: Bruno <bruno@example.org>\nSubject: Convocation\nDate: Mon, 08 Sep 2026 09:00:00 +0200\nContent-Type: multipart/alternative; boundary=\"ALT\"\n\n\
                --ALT\nContent-Type: text/plain; charset=utf-8\n\nActinométrie du jeudi.\n--ALT\nContent-Type: text/html; charset=utf-8\n\n<p>Actinométrie du jeudi.</p>\n--ALT--";
    let r = eml(d.path(), "sans-piece.eml", text);
    assert_eq!((r.page_count, r.pages.len()), (1, 1));
    assert!(r.pages[0].text.contains("Subject: Convocation") && r.pages[0].text.contains("Actinométrie du jeudi."), "{}", r.pages[0].text);
    assert_eq!((attachments(&r), r.meta.note.as_deref()), (0, None));
}

#[test]
fn une_boite_ignore_les_pieces_de_ses_messages() {
    let d = tmp();
    let m = mail("Colorimétrie.", &[attached_part("application/pdf", "piece.pdf", &pdf_bytes(&["Attestation Malinot 2026"]))]);
    let r = read(&write(d.path(), "boite.mbox", format!("From a@b Mon Sep  8 09:00:00 2026\n{m}").as_bytes())).unwrap();
    let text = joined(&r);
    assert_eq!(r.page_count, 1);
    assert!(text.contains("Colorimétrie") && !text.contains("Attestation Malinot 2026"), "{text}");
    assert!(!r.meta.chapters.iter().any(|c| c.title == "piece.pdf"));
}
