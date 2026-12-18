//! Les sources, d'une collection Anki FABRIQUÉE au schéma réel jusqu'aux fichiers recopiés.
use super::anki::{self, Card, Deck, documents, field_text, image_names, note_markup, note_text};
use super::write::{self, write_notes};
use super::*;
use rusqlite::Connection;
use std::fs;

/// Une collection tenue ouverte comme Anki la tient : WAL, verrou exclusif, aucun point de
/// contrôle. Les notes ne sont alors QUE dans le `-wal`.
struct Collection { db: Connection, path: PathBuf }

impl Collection {
    fn new(path: PathBuf, live: bool, legacy: bool) -> Self {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let db = Connection::open(&path).unwrap();
        db.create_collation("unicase", |a, b| a.to_lowercase().cmp(&b.to_lowercase())).unwrap();
        if live { db.execute_batch("PRAGMA locking_mode = EXCLUSIVE; PRAGMA journal_mode = WAL; PRAGMA wal_autocheckpoint = 0;").unwrap(); }
        db.execute_batch("CREATE TABLE col (id integer primary key, crt integer not null, mod integer not null, scm integer not null,
              ver integer not null, dty integer not null, usn integer not null, ls integer not null, conf text not null,
              models text not null, decks text not null, dconf text not null, tags text not null);
            CREATE TABLE notes (id integer primary key, guid text not null, mid integer not null, mod integer not null,
              usn integer not null, tags text not null, flds text not null, sfld integer not null, csum integer not null,
              flags integer not null, data text not null);
            CREATE TABLE cards (id integer primary key, nid integer not null, did integer not null, ord integer not null,
              mod integer not null, usn integer not null, type integer not null, queue integer not null, due integer not null,
              ivl integer not null, factor integer not null, reps integer not null, lapses integer not null, left integer not null,
              odue integer not null, odid integer not null, flags integer not null, data text not null);").unwrap();
        if !legacy {
            db.execute_batch("CREATE TABLE decks (id integer PRIMARY KEY NOT NULL, name text NOT NULL COLLATE unicase,
                mtime_secs integer NOT NULL, usn integer NOT NULL, common blob NOT NULL, kind blob NOT NULL);
                CREATE UNIQUE INDEX idx_decks_name ON decks (name);").unwrap();
        }
        Self { db, path }
    }
    fn deck(&self, id: i64, levels: &[&str]) {
        self.db.execute("INSERT INTO decks VALUES (?, ?, 0, 0, x'', x'')", (id, levels.join("\u{1F}"))).unwrap();
    }
    fn legacy_decks(&self, decks: &[(i64, &str)]) {
        let json: serde_json::Map<String, serde_json::Value> = decks.iter()
            .map(|(id, name)| (id.to_string(), serde_json::json!({"id": id, "name": name}))).collect();
        self.db.execute("INSERT INTO col VALUES (1, 0, 0, 0, 11, 0, 0, 0, '{}', '{}', ?, '{}', '{}')", [serde_json::Value::Object(json).to_string()]).unwrap();
    }
    fn note(&self, id: i64, modified: i64, fields: &[&str]) {
        self.db.execute("INSERT INTO notes VALUES (?, ?, 1, ?, 0, ' outil::lot ', ?, 0, 0, 0, '')",
                        (id, format!("g{id}"), modified, fields.join("\u{1F}"))).unwrap();
    }
    fn card(&self, id: i64, note: i64, deck: i64, ord: i64, original: i64) {
        self.db.execute("INSERT INTO cards VALUES (?, ?, ?, ?, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, ?, 0, '')", (id, note, deck, ord, original)).unwrap();
    }
}

struct Bench { dir: tempfile::TempDir }
impl Bench {
    fn new() -> Self { let b = Self { dir: tempfile::tempdir().unwrap() }; fs::create_dir_all(b.scratch()).unwrap(); b }
    fn anki2(&self) -> PathBuf { self.dir.path().join("Anki2") }
    fn scratch(&self) -> PathBuf { self.dir.path().join("tmp") }
    fn place(&self) -> Place { Place { source: Source::Anki, store: self.anki2(), scratch: self.scratch() } }
    fn live(&self, profile: &str) -> Collection {
        let c = Collection::new(self.anki2().join(profile).join("collection.anki2"), true, false);
        c.deck(1, &["Default"]);
        c.deck(10, &["Chimie", "Organique"]);
        c.deck(11, &[".📚", "Géographie"]);
        c.deck(12, &["Révision du jour"]);
        c.note(100, 1_789_000_000, &["L'{{c1::éthanol::alcool}} bout à 78 °C", ""]);
        c.note(101, 1_789_000_500, &["Nom du groupe –OH ?<br>[sound:oh.mp3]", "hydroxyle<img src=\"oh.png\">"]);
        c.note(102, 1_789_000_100, &["Capitale du Pérou", "Lima"]);
        c.note(103, 1_789_000_200, &["Capitale de la Bolivie", "Sucre"]);
        c.note(104, 1_789_000_300, &["<img src=\"drapeau.svg\">", ""]);
        c.note(105, 1_789_000_400, &["note orpheline, sans carte", ""]);
        c.card(1000, 100, 10, 0, 0);
        c.card(1010, 101, 10, 0, 0);
        // Deux cartes, deux paquets : la note va avec sa PREMIÈRE carte.
        c.card(1011, 101, 11, 1, 0);
        c.card(1020, 102, 11, 0, 0);
        // Prêtée au paquet filtré : elle reste dans son paquet d'origine.
        c.card(1030, 103, 12, 0, 11);
        c.card(1040, 104, 10, 0, 0);
        c
    }
}

#[test]
fn le_texte_d_une_carte() {
    assert_eq!(field_text("L'{{c1::éthanol::un alcool}} bout à {{c2::78 °C}}", false), "L'éthanol bout à 78 °C");
    assert_eq!(field_text("{{c1::le {{c2::benzène}} est aromatique}}", false), "le benzène est aromatique");
    assert_eq!(field_text("{{c1::sans fin", false), "{{c1::sans fin");
    assert_eq!(field_text("{{c1::image-occlusion:rect:left=.1:top=.2:width=.3:height=.4:oi=1}}", false), "");
    assert_eq!(field_text("Écoutez [sound:rec-123.mp3] bien", false), "Écoutez bien");
    assert_eq!(field_text("[latex]\\ce{H2O}[/latex] et [$]x^2[/$]", false), "\\ce{H2O} et x^2");
    let html = field_text("Réponse&nbsp;:<br><br>{{c1::0,001}}<div><img src=\"p139.png\"></div><span style=\"color:#888\">Source : Cours.pdf, p. 139</span>", false);
    assert!(!html.contains('<') && !html.contains("p139.png") && html.contains("0,001") && html.contains("Source : Cours.pdf, p. 139"), "{html}");

    let fields = "<img src=\"p139.png\"> et <IMG class=x src='oh &amp; ah.png'>\u{1F}<img src=p139.png><img src=\"https://exemple.org/a.png\">\
                  <img src=\"data:image/png;base64,AAAA\"><img src=\"../../etc/x.png\"><img src=\".cachée.png\"><img alt=\"sans source\">";
    assert_eq!(image_names(fields), ["p139.png", "oh & ah.png"]);
    assert!(image_names("pas d'image").is_empty());

    let fields = "L'{{c1::éthanol::alcool}} bout à {{c2::78 °C}}\u{1F}\u{1F}<b>Extra</b>";
    assert_eq!(note_markup(fields), "L'\u{E000}éthanol\u{E001} bout à \u{E000}78 °C\u{E001}\n<!-- fouine-field -->\nExtra");
    assert_eq!(fouine_extract::copied::without_cloze_bounds(&note_markup(fields)).replace("\n<!-- fouine-field -->\n", "\n\n"), note_text(fields));
    assert_eq!(note_markup("{{c1::image-occlusion:rect:left=1}}Schéma"), "Schéma");
    assert_eq!(note_text("Capitale du Pérou\u{1F}\u{1F}<b>Lima</b>"), "Capitale du Pérou\n\nLima");
    assert_eq!(note_text("<img src=\"drapeau.svg\">\u{1F}"), "");
}

#[test]
fn la_collection_ouverte_se_lit_dans_son_journal_sans_rien_ecrire_a_cote() {
    let b = Bench::new();
    let c = b.live("Matisse");
    let profile = c.path.parent().unwrap().to_path_buf();
    assert!(fs::metadata(format!("{}-wal", c.path.display())).unwrap().len() > 0, "les notes sont dans le WAL");
    let before: Vec<_> = fs::read_dir(&profile).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(b.place().presence(), Presence::Ready);
    let mut docs = b.place().notes().unwrap();
    docs.sort_by(|x, y| x.relative_path.cmp(&y.relative_path));
    assert_eq!(docs.iter().map(|d| d.relative_path.as_deref().unwrap()).collect::<Vec<_>>(), ["Chimie/Organique.md", "📚/Géographie.md"]);
    let organique = &docs[0];
    assert_eq!((organique.title.as_str(), organique.open_url.as_ref(), organique.modified), ("Organique", None, 1_789_000_500.0));
    assert_eq!(organique.text.split('\u{C}').collect::<Vec<_>>(),
               ["L'\u{E000}éthanol\u{E001} bout à 78 °C\n", "Nom du groupe –OH ?\n<!-- fouine-field -->\nhydroxyle\n<!-- fouine-image: oh.png -->\n"]);
    assert_eq!(docs[1].text.split('\u{C}').count(), 2, "la carte prêtée au paquet filtré reste chez elle");
    assert!(docs[1].text.contains("Sucre") && !docs.iter().any(|d| d.text.contains("orpheline")));
    let after: Vec<_> = fs::read_dir(&profile).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(after, before, "rien de créé à côté de la collection");
    assert_eq!(fs::read_dir(b.scratch()).unwrap().count(), 0, "la copie de travail est effacée");
}

#[test]
fn schema_ancien_profils_et_refus() {
    let b = Bench::new();
    assert_eq!(b.place().presence(), Presence::Absent);
    assert_eq!(b.place().notes(), Err(SourceError::Missing(Source::Anki)));
    let c = Collection::new(b.anki2().join("User 1/collection.anki2"), false, true);
    c.legacy_decks(&[(1, "Default"), (20, "Langues::Allemand")]);
    c.note(200, 1_600_000_000, &["der Hund", "le chien"]);
    c.card(2000, 200, 20, 0, 0);
    drop(c);
    let docs = b.place().notes().unwrap();
    assert_eq!((docs[0].relative_path.as_deref(), docs[0].text.as_str()), (Some("Langues/Allemand.md"), "der Hund\n<!-- fouine-field -->\nle chien\n"));

    // Plusieurs profils : un dossier chacun.
    for profile in ["Matisse", "Léa"] {
        let c = Collection::new(b.anki2().join(profile).join("collection.anki2"), false, false);
        c.deck(30, &["Anglais"]);
        c.note(300, 1, &["dog", "chien"]);
        c.card(3000, 300, 30, 0, 0);
    }
    fs::create_dir_all(b.anki2().join("addons21/1234")).unwrap();
    let mut paths: Vec<_> = b.place().notes().unwrap().into_iter().filter_map(|n| n.relative_path).collect();
    paths.sort();
    assert_eq!(paths, ["Léa/Anglais.md", "Matisse/Anglais.md", "User 1/Langues/Allemand.md"]);

    // Une base qui n'est pas une collection le dit.
    let other = b.anki2().join("User 1/collection.anki2");
    fs::remove_file(&other).unwrap();
    Connection::open(&other).unwrap().execute_batch("CREATE TABLE autre (x)").unwrap();
    assert!(matches!(b.place().notes(), Err(SourceError::Unreadable(_, m)) if m.contains("schema")));
    fs::write(&other, "pas une base").unwrap();
    assert!(b.place().notes().is_err());
}

#[test]
fn les_images_ne_sortent_pas_de_leur_profil() {
    let b = Bench::new();
    for profile in ["Matisse", "Léa"] {
        let media = b.anki2().join(profile).join("collection.media");
        fs::create_dir_all(&media).unwrap();
        fs::write(b.anki2().join(profile).join("collection.anki2"), "x").unwrap();
        fs::write(media.join(format!("p139 {profile}.png")), "png").unwrap();
    }
    fs::write(b.anki2().join("Matisse/collection.anki2-wal"), "secret").unwrap();
    let lea = media_folder(&b.anki2(), "Léa/Chimie/Organique.md").unwrap();
    assert!(lea.ends_with("Léa/collection.media"));
    assert_eq!(media_folder(&b.anki2(), "Inconnu/Organique.md"), None);
    assert!(media_file("p139 Léa.png", &lea).is_some());
    assert!(media_file("p139%20L%C3%A9a.png", &lea).is_some(), "un nom resté encodé est essayé décodé");
    for hostile in ["../collection.anki2", "../../Matisse/collection.anki2-wal", "/etc/hosts", ".DS_Store", "absent.png", ""] {
        assert_eq!(media_file(hostile, &lea), None, "{hostile}");
    }
    fs::remove_dir_all(b.anki2().join("Léa")).unwrap();
    assert!(media_folder(&b.anki2(), "Chimie/Organique.md").unwrap().ends_with("Matisse/collection.media"));
}

fn deck(id: i64, path: &[&str], count: usize) -> Deck {
    Deck { id, path: path.iter().map(|p| (*p).to_owned()).collect(),
           notes: (0..count).map(|n| Card { id: n as i64, modified: 10 + n as i64, text: format!("carte {n}"), images: vec![] }).collect() }
}

#[test]
fn volumes_et_homonymes() {
    let files = documents(vec![deck(1, &["AnKing", "Step 1"], NOTES_PER_FILE + 1)], None);
    assert_eq!(files.iter().map(|f| f.relative_path.as_deref().unwrap()).collect::<Vec<_>>(), ["AnKing/Step 1.md", "AnKing/Step 1 (2).md"]);
    assert_eq!(files.iter().map(|f| f.id.as_str()).collect::<Vec<_>>(), ["1", "1-2"]);
    assert_eq!(files[0].text.split('\u{C}').count(), NOTES_PER_FILE);
    assert_eq!((files[1].text.as_str(), files[1].modified), (format!("carte {NOTES_PER_FILE}\n").as_str(), (10 + NOTES_PER_FILE) as f64));
    let files = documents(vec![deck(5, &["Cours/TD"], 1), deck(7, &["cours:td"], 1), deck(9, &["Vide"], 0)], Some("Léa"));
    assert_eq!(files.iter().map(|f| f.relative_path.as_deref().unwrap()).collect::<Vec<_>>(), ["Léa/Cours TD.md", "Léa/cours td 7.md"]);
}

#[test]
fn les_copies_suivent_les_paquets() {
    let b = Bench::new();
    let folder = b.dir.path().join("sources/Anki");
    let both = documents(vec![deck(1, &["Chimie", "Organique"], 3), deck(2, &["Chimie", "Minérale", "TP"], 2)], None);
    let r = write_notes(&both, "anki", &folder);
    assert_eq!((r.written, r.errors.len()), (2, 0));
    let text = fs::read_to_string(folder.join("Chimie/Organique.md")).unwrap();
    assert!(text.starts_with("<!-- fouine-source: anki -->\ncarte 0\n\u{C}") && !text.contains("fouine-open"), "{text}");
    assert_eq!(b.place().copied(&folder), 5);
    assert_eq!(write_notes(&both, "anki", &folder), write::Written { unchanged: 2, ..Default::default() });
    let r = write_notes(&both[..1], "anki", &folder);
    assert_eq!(r.removed, 1);
    assert!(!folder.join("Chimie/Minérale").exists() && folder.exists());

    // Renommé à la casse près : un seul fichier reste, à jour. (Un disque qui distingue la casse
    // efface l'ancien ; celui d'un Mac garde le même.)
    let folder = b.dir.path().join("autre/Anki");
    write_notes(&documents(vec![deck(1, &["chimie"], 2)], None), "anki", &folder);
    write_notes(&documents(vec![deck(1, &["Chimie"], 3)], None), "anki", &folder);
    assert_eq!((markdown_files(&folder).len(), b.place().copied(&folder)), (1, 3));

    for path in ["../évadé.md", "/etc/évadé.md", "a//b.md", "a/.caché.md", "sans-extension"] {
        let note = Note { id: "1".into(), title: "x".into(), text: "y".into(), relative_path: Some(path.into()), ..Default::default() };
        let r = write_notes(&[note], "anki", &folder);
        assert_eq!((r.written, r.errors.len()), (0, 1), "{path}");
    }
    assert!(!b.dir.path().join("autre/évadé.md").exists());
}

#[test]
fn notes_titres_et_noms() {
    let folder = tempfile::tempdir().unwrap();
    assert_eq!(write::title(Some("  "), "\n  Première ligne\nsuite"), "Première ligne");
    assert_eq!(write::file_name("a/b: c", "x-Y_z123456789"), "a b  c-xYz12345.md");
    assert_eq!(clean_component(&format!("...{}", "é".repeat(100))).chars().count(), 80);
    let notes = [
        Note { id: "AB-1".into(), title: "Courses".into(), text: "lait".into(), modified: 1_700_000_000.0, title_in_text: true,
               open_url: Some("bear://x-callback-url/open-note?id=AB-1".into()), ..Default::default() },
        Note { id: "2".into(), title: "Fermée".into(), locked: true, ..Default::default() },
        Note { id: "3".into(), title: write::UNTITLED.into(), ..Default::default() },
        Note { id: "4".into(), title: "Géante".into(), problem: Some("note too large".into()), ..Default::default() },
    ];
    let r = write_notes(&notes, "bear", folder.path());
    assert_eq!((r.written, r.skipped, r.errors.as_slice()), (1, 3, ["“Géante”: note too large".to_owned()].as_slice()));
    assert_eq!(fs::read_to_string(folder.path().join("Courses-AB1.md")).unwrap(),
               "<!-- fouine-source: bear -->\n<!-- fouine-open: bear://x-callback-url/open-note?id=AB-1 -->\n# Courses\n\nlait\n");
    assert_eq!(Source::Bear.title("Courses-AB1"), "Courses");
    assert_eq!(Source::Anki.title("Step 1-2"), "Step 1-2");
}

#[test]
fn de_la_collection_aux_pages_cherchables() {
    let b = Bench::new();
    let _c = b.live("Matisse");
    let store = Store::open(&b.dir.path().join("fouine.db")).unwrap();
    let directory = b.dir.path().join("sources");
    let mut said = vec![];
    let report = sync(&store, &[b.place()], &directory, &mut |m| said.push(m.to_owned()));
    assert_eq!(report[0].summary(), "Anki: 2 deck(s) copied (2 written, 0 removed, 0 skipped)");
    assert!(said.contains(&"Anki: folder “Anki” is now indexed".to_owned()), "{said:?}");
    let roots = store.roots().unwrap();
    assert_eq!(roots.iter().map(|r| r.label.as_str()).collect::<Vec<_>>(), ["Anki"]);
    // Une seconde fois : rien n'est écrit, la racine n'est pas dédoublée.
    let report = sync(&store, &[b.place()], &directory, &mut |_| {});
    assert_eq!((report[0].written, report[0].unchanged, store.roots().unwrap().len()), (0, 2, 1));

    // Le fichier se lit une carte par page, sans marque ni nom de paquet.
    let deck = directory.join("Anki/Chimie/Organique.md");
    let out = fouine_extract::extract(&deck, "md", &Default::default()).unwrap();
    assert_eq!(out.pages.iter().map(|p| p.text.as_str()).collect::<Vec<_>>(), ["L'éthanol bout à 78 °C\n", "Nom du groupe –OH ?\n\nhydroxyle\n"]);

    // Le chemin rendu par la recherche se reconnaît comme une carte de son paquet.
    let sources = volumes::resolve(&directory).unwrap().rel_path;
    let root = &store.roots().unwrap()[0];
    assert_eq!(source_of_root(&sources, &root.rel_path), Some(Source::Anki));
    assert_eq!(copied(&sources, &format!("{sources}/Anki/Chimie/Organique.md")),
               Some(Copied { source: Source::Anki, title: "Organique".into(), folders: vec!["Chimie".into()] }));
    assert_eq!(copied(&sources, &format!("{sources}/Anki.md")), None);

    let gone = disable(&store, &b.place(), &directory, &mut |_| {});
    assert_eq!(gone.removed, 4, "quatre notes, deux paquets");
    assert!(store.roots().unwrap().is_empty() && !directory.join("Anki").exists());
    let _ = anki::profiles(&b.anki2());
}
