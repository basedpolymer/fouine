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
        Raison::FormatInconnu => "Fouine ne sait pas lire ce type de fichier.",
        Raison::OutilAbsent => "Un outil dont Fouine a besoin pour lire ce fichier n’est pas installé sur cet ordinateur.",
        Raison::TropGros => "Fichier trop volumineux pour être lu.",
        Raison::TropDePages => "Document comportant trop de pages pour être lu.",
        Raison::ImageTropPetite => "Image trop petite pour contenir du texte lisible.",
        Raison::ImageTropLegere => "Fichier image trop petit pour contenir un document.",
        Raison::ScanSansTexte => "Ce document scanné ne contient que des images de ses pages. Fouine ne sait pas encore lire les images DjVu : exporte-le en PDF.",
        Raison::TranscriptionVide => "Rien n’a pu être mis par écrit depuis cet enregistrement. Fouine réessaiera si le fichier change, ou quand une mise à jour améliorera la reconnaissance de la parole.",
        Raison::TranscriptionArretee => "La mise par écrit de cet enregistrement s’est interrompue : la reconnaissance de la parole ne répondait plus. Fouine réessaiera si le fichier change, ou quand une mise à jour l’améliorera.",
        Raison::MotDePasse => "Protégé par un mot de passe.",
        Raison::Refuse => "Le système n’a pas autorisé Fouine à lire ce fichier.",
        Raison::Disparu => "Le fichier n’était plus là quand Fouine a voulu le lire.",
        Raison::TropLong => "La lecture a pris trop de temps et a été interrompue.",
        Raison::Abime => "Le fichier semble abîmé : rien de lisible n’a pu y être trouvé.",
        Raison::ScansIllisibles => "Les pages scannées de ce document n’ont pas pu être lues.",
        Raison::RienAChercher => "Rien à chercher dans ce fichier : il ne contient pas de texte lisible.",
        Raison::Donnees => "Ce fichier est une suite de données, pas un texte lisible.",
        Raison::PasUneBoite => "Ce fichier porte le nom d’une boîte aux lettres mais ne contient aucun courriel.",
        Raison::EnregistrementNonEcrit => "Cet enregistrement n’a ni titre ni description, et ce qui s’y dit n’est pas mis par écrit. Coche « Écrire aussi ce qui s’y dit » dans les réglages pour y chercher.",
        Raison::IWorkSansApercu => "Fichier Pages, Numbers ou Keynote enregistré sans aperçu. Ouvre-le une fois dans son application et enregistre-le à nouveau.",
        Raison::ProtegeCopie => "Protégé contre la copie : Fouine ne peut pas le lire.",
        Raison::PasCeQuIlDit => "Le contenu de ce fichier ne correspond pas à son type.",
        Raison::Incomplet => "Le fichier semble incomplet : un téléchargement ou une copie inachevé ?",
        Raison::Maquette => "Fouine ne sait pas encore lire le texte de ce fichier de maquette : exporte-le en PDF.",
        Raison::IllustratorSansPdf => "Fichier Illustrator enregistré sans version PDF : enregistre-le avec « Créer un fichier compatible PDF ».",
        Raison::EnregistrementTropLong => "Cet enregistrement dure plus longtemps que ce que Fouine met par écrit, et n’a ni titre ni description. Augmente « Plus long enregistrement à écrire (minutes) » dans les réglages.",
    }
}

/// La phrase d'un motif brut ; inconnu, le motif tel quel.
pub fn decrit(brut: Option<&str>) -> String {
    match classe(brut) {
        Some(r) => phrase(r).into(),
        None => brut.filter(|b| !b.is_empty()).map_or_else(|| "Fouine n’a pas pu lire ce fichier, pour une raison inconnue.".into(), str::to_owned),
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
