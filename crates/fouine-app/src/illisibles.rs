//! Pourquoi Fouine n'a pas lu un document, en une phrase (le Swift : UnreadableReason). `docs.err`
//! est un texte écrit par l'extracteur, sans colonne de cause : la reconnaissance se fait au mieux,
//! et un motif inconnu s'affiche tel quel plutôt qu'une phrase fausse.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Raison {
    FormatInconnu, OutilAbsent, TropGros, TropDePages, ImageTropPetite, ImageTropLegere, ScanSansTexte,
    TranscriptionVide, TranscriptionArretee, MotDePasse, Refuse, Disparu, TropLong, Abime, ScansIllisibles,
    RienAChercher, Donnees, PasUneBoite, EnregistrementNonEcrit, EnregistrementTropLong,
    // Propres au cœur Rust, ou que le Swift laissait en anglais.
    IWorkSansApercu, ProtegeCopie, PasCeQuIlDit, Incomplet, Maquette, IllustratorSansPdf,
}

#[cfg(test)]
pub const TOUTES: [Raison; 26] = [Raison::IWorkSansApercu, Raison::ProtegeCopie, Raison::PasCeQuIlDit, Raison::Incomplet, Raison::Maquette, Raison::IllustratorSansPdf,
    Raison::FormatInconnu, Raison::OutilAbsent, Raison::TropGros, Raison::TropDePages, Raison::ImageTropPetite,
    Raison::ImageTropLegere, Raison::ScanSansTexte, Raison::TranscriptionVide, Raison::TranscriptionArretee, Raison::MotDePasse, Raison::Refuse,
    Raison::Disparu, Raison::TropLong, Raison::Abime, Raison::ScansIllisibles, Raison::RienAChercher, Raison::Donnees, Raison::PasUneBoite,
    Raison::EnregistrementNonEcrit, Raison::EnregistrementTropLong];

/// L'ordre compte : le plus spécifique d'abord (« reading gave up after » est un délai, « OCR gave
/// up after » des scans qui résistent).
pub fn classe(brut: Option<&str>) -> Option<Raison> {
    let brut = brut.filter(|b| !b.is_empty())?;
    // Le jeton du cœur, seul repère structuré : il survivra à une réécriture des phrases.
    if brut.contains("missing-tool:") { return Some(Raison::OutilAbsent) }
    let t = brut.to_lowercase();
    let a = |m: &str| t.contains(m);
    Some(match () {
        _ if a("minified source") || t == "no text" => Raison::RienAChercher,
        // La fin de phrase : « indd: no readable text — export as PDF or IDML » commence pareil.
        _ if a("-character run without a space") || a("binary file?") => Raison::Donnees,
        _ if a("quicklook preview") => Raison::IWorkSansApercu,
        _ if a("djvu: no text layer") => Raison::ScanSansTexte,
        _ if t.starts_with("fig:") || t.starts_with("indd:") => Raison::Maquette,
        _ if t.starts_with("ai: no pdf layer") => Raison::IllustratorSansPdf,
        _ if a("drm-protected") || a("unsupported protection") => Raison::ProtegeCopie,
        _ if a("starts with empty blocks") => Raison::Incomplet,
        _ if a("unrecognised format") || a("unrecognized format") || t.starts_with("not an ") || t.starts_with("not a jupyter") || a("not a sketch file") => Raison::PasCeQuIlDit,
        _ if a("with no readable document") || a("no readable text in this") || a("with no image") || a("empty subtitle") => Raison::RienAChercher,
        _ if a("speech recognition returned nothing") => Raison::TranscriptionVide,
        _ if a("speech recognition stopped answering") => Raison::TranscriptionArretee,
        // Le texte exact : lu transcription éteinte. Une parenthèse : elle était allumée.
        _ if t == "no metadata" => Raison::EnregistrementNonEcrit,
        _ if t.starts_with("no metadata (longer than") => Raison::EnregistrementTropLong,
        _ if t.starts_with("no metadata (") => Raison::RienAChercher,
        _ if a("not a mailbox") => Raison::PasUneBoite,
        _ if a("container without") => Raison::Abime,
        _ if a("password-protected") || a("document is locked") => Raison::MotDePasse,
        _ if a("file too large") || a("entry too large") || a("output too large") || a("mib of output") => Raison::TropGros,
        _ if a("document too long") => Raison::TropDePages,
        _ if a("below the ocr weight floor") => Raison::ImageTropLegere,
        _ if a("below the ocr size floor") => Raison::ImageTropPetite,
        _ if a("reading gave up after") || a("deadline exceeded") || a("did not return within") => Raison::TropLong,
        _ if a("gave up after") => Raison::ScansIllisibles,
        _ if a("permission denied") || a("operation not permitted") || a("read denied") || a("unreadable root") => Raison::Refuse,
        _ if a("no such file or directory") => Raison::Disparu,
        _ if a("unsupported format") => Raison::FormatInconnu,
        // Le lecteur a rendu la main sans rien : après les refus et les disparitions, qui disent mieux.
        _ if t.starts_with("unreadable ") => Raison::Abime,
        _ if a("returned nil") || a("mojibake") || a("unrecognized encoding") || a("unrecognised encoding") => Raison::Abime,
        _ => return None,
    })
}

pub fn phrase(r: Raison) -> &'static str {
    match r {
        Raison::FormatInconnu => t!("Fouine does not know how to read this kind of file."),
        Raison::OutilAbsent => t!("A tool Fouine needs to read this file is not installed on this computer."),
        Raison::TropGros => t!("File too big to be read."),
        Raison::TropDePages => t!("Document with too many pages to be read."),
        Raison::ImageTropPetite => t!("Image too small to hold readable text."),
        Raison::ImageTropLegere => t!("Image file too small to hold a document."),
        Raison::ScanSansTexte => t!("This scanned document holds only pictures of its pages. Fouine cannot read DjVu pictures yet: export it as PDF."),
        Raison::TranscriptionVide => t!("Nothing could be written down from this recording. Fouine will try again if the file changes, or when an update improves speech recognition."),
        Raison::TranscriptionArretee => t!("Writing down this recording was interrupted: speech recognition stopped responding. Fouine will try again if the file changes, or when an update improves it."),
        Raison::MotDePasse => t!("Protected by a password."),
        Raison::Refuse => t!("The system did not allow Fouine to read this file."),
        Raison::Disparu => t!("The file was no longer there when Fouine tried to read it."),
        Raison::TropLong => t!("Reading it took too long and was stopped."),
        Raison::Abime => t!("The file looks damaged: nothing readable could be found in it."),
        Raison::ScansIllisibles => t!("The scanned pages of this document could not be read."),
        Raison::RienAChercher => t!("Nothing to search in this file: it holds no readable text."),
        Raison::Donnees => t!("This file is a stream of data, not a readable text."),
        Raison::PasUneBoite => t!("This file is named like a mailbox but holds no email message."),
        Raison::EnregistrementNonEcrit => t!("This recording has no title or description, and what is said in it is not written down. Tick “Also write down what is said in them” in the settings to search it."),
        Raison::IWorkSansApercu => t!("Pages, Numbers or Keynote file saved without a preview. Open it once in its application and save it again."),
        Raison::ProtegeCopie => t!("Protected against copying: Fouine cannot read it."),
        Raison::PasCeQuIlDit => t!("The content of this file does not match its type."),
        Raison::Incomplet => t!("The file looks incomplete: an unfinished download or copy?"),
        Raison::Maquette => t!("Fouine cannot read the text of this design file yet: export it as PDF."),
        Raison::IllustratorSansPdf => t!("Illustrator file saved without a PDF version: save it with “Create PDF Compatible File”."),
        Raison::EnregistrementTropLong => t!("This recording is longer than the longest one Fouine writes down, and has no title or description. Raise “Longest recording to write down (minutes)” in the settings."),
    }
}

/// La phrase d'un motif brut ; inconnu, le motif tel quel.
pub fn decrit(brut: Option<&str>) -> String {
    match classe(brut) {
        Some(r) => phrase(r).into(),
        None => brut.filter(|b| !b.is_empty()).map_or_else(|| t!("Fouine could not read this file, for an unknown reason.").into(), str::to_owned),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn c(s: &str) -> Option<Raison> { classe(Some(s)) }

    #[test]
    fn les_motifs_du_coeur() {
        assert_eq!(c("unsupported format: ppt"), Some(Raison::FormatInconnu));
        assert_eq!(c("file too large: 734003200 bytes"), Some(Raison::TropGros));
        assert_eq!(c("image below the OCR size floor: 100x100 px"), Some(Raison::ImageTropPetite));
        assert_eq!(c("image file below the OCR weight floor: 2048 bytes"), Some(Raison::ImageTropLegere));
        assert_eq!(c("djvu: no text layer"), Some(Raison::ScanSansTexte));
        assert_eq!(c("minified source"), Some(Raison::RienAChercher));
        assert_eq!(c("no text"), Some(Raison::RienAChercher));
        assert_eq!(c("not a mailbox"), Some(Raison::PasUneBoite));
        assert_eq!(c("no readable text: 48213-character run without a space — data dump?"), Some(Raison::Donnees));
        assert_ne!(c("indd: no readable text — export as PDF or IDML"), Some(Raison::Donnees));
        for p in ["password-protected workbook", "password-protected presentation", "password-protected PDF", "password-protected document"] {
            assert_eq!(c(p), Some(Raison::MotDePasse), "{p}");
        }
        assert_eq!(c("OLE container without a workbook stream"), Some(Raison::Abime));
        assert_eq!(c("implausible content (mojibake)"), Some(Raison::Abime));
        assert_eq!(c("document too long: 120000 pages, limit 65535"), Some(Raison::TropDePages));
        assert_eq!(c("djvused is missing (missing-tool:djvused)"), Some(Raison::OutilAbsent));
        assert_eq!(c("anything (missing-tool:pdftotext)"), Some(Raison::OutilAbsent), "la phrase peut changer, le jeton reste");
        assert_eq!(c("read denied (file permissions)"), Some(Raison::Refuse));
        assert_eq!(c("iWork document without a QuickLook preview — open it once in Pages to generate one"), Some(Raison::IWorkSansApercu));
        assert_eq!(c("unrecognised format: neither OLE, RTF nor OOXML"), Some(Raison::PasCeQuIlDit));
        assert_eq!(c("not a Jupyter notebook"), Some(Raison::PasCeQuIlDit));
        assert_eq!(c("fig: no text layer readable — export the frames as PDF or SVG"), Some(Raison::Maquette), "pas un scan DjVu");
        assert_eq!(c("unreadable PDF: format error"), Some(Raison::Abime));
        assert_eq!(c("unreadable root: /media/x — read denied"), Some(Raison::Refuse));
        assert_eq!(c("DRM-protected epub"), Some(Raison::ProtegeCopie));
        assert_eq!(c("pdftotext: more than 64 MiB of output"), Some(Raison::TropGros));
        assert_eq!(c("unreadable file: No such file or directory"), Some(Raison::Disparu));
    }

    #[test]
    fn un_delai_n_est_pas_un_scan_qui_resiste() {
        assert_eq!(c("reading gave up after 120 s"), Some(Raison::TropLong));
        assert_eq!(c("djvused did not return within 120 s (listing pages)"), Some(Raison::TropLong));
        assert_eq!(c("OCR gave up after 3 attempts (page 14)"), Some(Raison::ScansIllisibles));
    }

    #[test]
    fn les_enregistrements_disent_pourquoi() {
        assert_eq!(c("no metadata"), Some(Raison::EnregistrementNonEcrit));
        assert_eq!(c("no metadata (longer than 120 min)"), Some(Raison::EnregistrementTropLong));
        assert_eq!(c("no metadata (no speech)"), Some(Raison::RienAChercher));
        assert_ne!(decrit(Some("no metadata")), "no metadata");
    }

    #[test]
    fn l_inconnu_reste_tel_quel_et_chaque_raison_parle_simplement() {
        assert_eq!(classe(None), None);
        assert_eq!(c(""), None);
        assert_eq!(c("database: disk I/O error"), None);
        assert_eq!(decrit(Some("database: disk I/O error")), "database: disk I/O error");
        assert!(!decrit(None).is_empty());
        let interdits = ["OCR", "verrou", "racine", "pid", "agent", "rowid", "extraction", "metadata", "métadonnées", "piste", "track"];
        for r in TOUTES {
            let p = phrase(r);
            for m in interdits { assert!(!p.contains(m), "« {m} » dans {r:?} : {p}"); }
        }
    }
}
