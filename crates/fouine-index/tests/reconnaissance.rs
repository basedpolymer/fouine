//! La passe de reconnaissance avec un faux moteur : la file, l'arrêt, l'échéance, les échecs. Le
//! vrai moteur a son essai dans `fouine-cli` (`lire_et_ecouter_pour_de_vrai`), qui demande les modèles.
use fouine_core::{DocRow, LockRole, OcrState, Store};
use fouine_extract::{ExtractOptions, WorkerPool, supported_extensions};
use fouine_index::{Options, Pass, Recognition, RecognitionEvent, RecognitionOptions, RecognitionSummary};
use std::collections::BTreeSet;
use std::fs;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

/// Répond comme `fouine-ocr`, selon la largeur de l'image : 300, une ligne dont le mot dépend de la
/// hauteur ; 310, une erreur ; 320, une mort subite.
const ENGINE: &str = r"
import sys, struct, json, os
i, o = sys.stdin.buffer, sys.stdout.buffer
WORDS = ['orchidée', 'basalte', 'mangrove', 'quartz', 'lagune', 'toundra']
def get():
    a, b = struct.unpack('<QQ', i.read(16)); q = json.loads(i.read(a)); i.read(b); return q
def put(v):
    d = json.dumps(v).encode(); o.write(struct.pack('<QQ', len(d), 0) + d); o.flush()
get(); put({'Ok': 'processor (stand-in)'})
while True:
    q = get()
    if q['width'] == 310: put({'Err': 'unreadable image'}); continue
    if q['width'] == 320: os.kill(os.getpid(),9)
    text = 'Le polymère ' + WORDS[q['height'] - 300] + ' cristallise lentement dans la solution, et les chercheurs mesurent sa température avec patience.'
    put({'Ok': [{'text': text, 'x': 0.1, 'y': 0.8, 'w': 0.8, 'h': 0.05, 'confidence': 0.9}]})
";

const OK: u32 = 300;
const REFUSED: u32 = 310;
const DIES: u32 = 320;

struct Bench { dir: tempfile::TempDir, store: Store, pool: WorkerPool }

fn bench() -> Bench {
    fouine_engine::ocr_stand_in(vec!["/usr/bin/python3".into(), "-c".into(), ENGINE.into()]);
    let exe = std::env::current_exe().unwrap();
    let reader = exe.ancestors().map(|d| d.join("examples/lecteur")).find(|p| p.is_file()).expect("exemple construit");
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("base.db")).unwrap();
    for root in ["D", "E"] {
        fs::create_dir(dir.path().join(root)).unwrap();
        store.add_root(&dir.path().join(root), None).unwrap();
    }
    Bench { dir, store, pool: WorkerPool::new(&reader, 2, scans()).unwrap() }
}

fn scans() -> ExtractOptions { ExtractOptions { images: true, ..Default::default() } }

fn options() -> RecognitionOptions {
    RecognitionOptions { only: None, first: None, jobs: 2, threads: 1, deadline: None, languages: vec![], transcribe: false, role: LockRole::Cli }
}

impl Bench {
    /// Un TIFF d'une page par (largeur, hauteur), indexé : ses pages attendent en file.
    fn scan(&self, rel: &str, pages: &[(u32, u32)]) -> i64 {
        let mut out = std::io::Cursor::new(Vec::new());
        let mut tiff = tiff::encoder::TiffEncoder::new(&mut out).unwrap();
        for &(w, h) in pages { tiff.write_image::<tiff::encoder::colortype::Gray8>(w, h, &vec![200; (w * h) as usize]).unwrap(); }
        fs::write(self.dir.path().join(rel), out.into_inner()).unwrap();
        let options = Options { crawl: true, extract: true, only: None, jobs: 2, deadline: None, consolidate: false,
                                pinned_roots: BTreeSet::new(), role: LockRole::Cli };
        let exts = supported_extensions(&scans());
        Pass { store: &self.store, extensions: &exts, readers: &self.pool, stop: &|| false }
            .run(&self.store.roots().unwrap(), &options, &mut |_| {}).unwrap();
        let doc = self.doc(rel);
        assert_eq!(doc.record.ocr_state, OcrState::Queued, "{rel} attend la reconnaissance");
        doc.id
    }
    fn doc(&self, rel: &str) -> DocRow {
        let roots = self.store.roots().unwrap();
        roots.iter().flat_map(|r| self.store.docs_under_root(r.id).unwrap()).find(|d| d.record.rel_path.ends_with(rel)).unwrap()
    }
    fn run(&self, o: &RecognitionOptions) -> RecognitionSummary { self.run_with(o, &|| false, &mut |_| {}) }
    fn run_with(&self, o: &RecognitionOptions, stop: &(dyn Fn() -> bool + Sync), see: &mut dyn FnMut(RecognitionEvent)) -> RecognitionSummary {
        Recognition { store: &self.store, readers: &self.pool, stop }.run(o, see).unwrap()
    }
    fn count(&self, sql: &str) -> i64 {
        rusqlite::Connection::open(self.store.path()).unwrap().query_row(sql, [], |r| r.get(0)).unwrap()
    }
    fn text(&self, sql: &str) -> String {
        rusqlite::Connection::open(self.store.path()).unwrap().query_row(sql, [], |r| r.get(0)).unwrap()
    }
}

/// La file se vide, chaque page se trouve, et ses mots nouveaux entrent dans le vocabulaire de la
/// recherche tolérante.
#[test]
fn la_file_se_vide_et_les_mots_se_trouvent() {
    let b = bench();
    let a = b.scan("D/a.tif", &[(OK, 300), (OK, 301)]);
    b.scan("E/b.tif", &[(OK, 302)]);
    let s = b.run(&options());
    assert_eq!((s.counters.pages, s.counters.failed, s.left, s.cancelled, s.out_of_time), (3, 0, 0, false, false));
    assert_eq!(b.doc("D/a.tif").record.ocr_state, OcrState::Done);
    assert_eq!(b.count("SELECT count(*) FROM page_fts WHERE page_fts MATCH 'orchidee'"), 1, "sans accent aussi");
    assert_eq!(b.count(&format!("SELECT count(*) FROM page_fts WHERE page_fts MATCH 'basalte' AND doc_id = {a}")), 1);
    assert_eq!(b.count("SELECT count(*) FROM vocab_tri WHERE term = 'mangrove'"), 1);
    // Plus rien à faire : la passe suivante ne lance pas le moteur.
    let mut events = 0;
    let s = b.run_with(&options(), &|| false, &mut |_| events += 1);
    assert_eq!((s.counters.pages, events), (0, 0));
}

/// Une image que le moteur refuse, un moteur qui meurt, un fichier abîmé depuis l'indexation : les
/// autres pages passent, et chaque page en échec a trois essais, après les pages neuves de la même
/// passe, comme dans le Swift. Le motif reste sur le document, ses pages lues aussi.
#[test]
fn une_page_qui_echoue_n_arrete_pas_le_lot() {
    let b = bench();
    let a = b.scan("D/a.tif", &[(OK, 300), (REFUSED, 300), (DIES, 300), (OK, 301)]);
    b.scan("D/c.tif", &[(OK, 302)]);
    fs::write(b.dir.path().join("D/c.tif"), b"II*\0abime").unwrap();
    let mut why = vec![];
    let s = b.run_with(&options(), &|| false, &mut |e| if let RecognitionEvent::Failed { why: w, .. } = e { why.push(w.to_owned()) });
    assert_eq!((s.counters.pages, s.counters.failed, s.left), (2, 9, 0), "{why:?}");
    let times = |told: &dyn Fn(&str) -> bool| why.iter().filter(|w| told(w)).count();
    assert_eq!([times(&|w| w == "unreadable image"), times(&|w| w.contains("process died")), times(&|w| w.contains("whole buffer"))], [3; 3], "{why:?}");
    let doc = b.doc("D/a.tif");
    assert!(doc.record.err.as_deref().is_some_and(|e| e.starts_with("OCR gave up after 3 attempts")), "{:?}", doc.record.err);
    assert_eq!(b.count(&format!("SELECT count(*) FROM page_fts WHERE doc_id = {a}")), 2, "les pages lues restent");
}

/// L'échéance passée laisse la file entière ; une file vide finit, échéance ou pas.
#[test]
fn l_echeance_laisse_la_file() {
    let b = bench();
    let late = RecognitionOptions { deadline: Some(Instant::now()), ..options() };
    let s = b.run(&late);
    assert_eq!((s.counters.pages, s.out_of_time, s.cancelled), (0, false, false), "rien en file : rien à dire");
    b.scan("D/a.tif", &[(OK, 300), (OK, 301)]);
    let s = b.run(&late);
    assert_eq!((s.counters.pages, s.out_of_time, s.left), (0, true, 2));
    assert_eq!(b.doc("D/a.tif").record.ocr_state, OcrState::Queued);
}

/// L'arrêt avant la première page ne consomme rien ; en cours de lot, les pages lues sont rangées et
/// les autres attendent.
#[test]
fn arret_avant_puis_pendant() {
    let b = bench();
    b.scan("D/a.tif", &[(OK, 300), (OK, 301), (OK, 302)]);
    let s = b.run_with(&options(), &|| true, &mut |_| {});
    assert_eq!((s.counters.pages, s.cancelled, s.left), (0, true, 3));
    assert_eq!(b.doc("D/a.tif").record.ocr_state, OcrState::Queued);

    let done = AtomicUsize::new(0);
    let one = RecognitionOptions { jobs: 1, ..options() };
    let s = b.run_with(&one, &|| done.load(Ordering::Relaxed) >= 2,
                       &mut |e| if let RecognitionEvent::Done { .. } = e { done.fetch_add(1, Ordering::Relaxed); });
    assert_eq!((s.counters.pages, s.cancelled, s.left), (2, true, 1));
    assert_eq!(b.doc("D/a.tif").record.ocr_state, OcrState::Partial, "reprise possible");
    assert_eq!(b.run(&options()).counters.pages, 1);
}

/// Un seul document ; une racine d'abord, sans que les priorités de la file changent ; une racine
/// inconnue ne gêne rien.
#[test]
fn un_document_seul_et_une_racine_d_abord() {
    let b = bench();
    b.scan("D/a.tif", &[(OK, 300), (OK, 301)]);
    let e = b.scan("E/b.tif", &[(OK, 302)]);
    let s = b.run(&RecognitionOptions { only: Some(e), ..options() });
    assert_eq!((s.counters.pages, s.left), (1, 2));
    // Relue, mais derrière les autres pages.
    b.store.enqueue_ocr(e, &[1], 9).unwrap();
    let queue = || b.text("SELECT group_concat(doc_id || '/' || page || '/' || prio, ' ') FROM (SELECT * FROM ocr_queue ORDER BY doc_id, page)");
    let before = queue();
    let label = b.store.roots().unwrap().into_iter().find(|r| r.rel_path.ends_with('E')).unwrap().label;
    let order = std::sync::Mutex::new(vec![]);
    let one = RecognitionOptions { jobs: 1, first: Some(label), ..options() };
    let s = b.run_with(&one, &|| !order.lock().unwrap().is_empty(), &mut |ev| if let RecognitionEvent::Done { page, .. } = ev {
        order.lock().unwrap().push(page.doc_id);
    });
    assert_eq!((order.into_inner().unwrap(), s.left), (vec![e], 2), "la racine épinglée passe devant : {before}");
    assert_eq!(queue(), before.split(' ').filter(|p| !p.starts_with(&format!("{e}/"))).collect::<Vec<_>>().join(" "));
    let s = b.run(&RecognitionOptions { first: Some("nulle-part".into()), ..options() });
    assert_eq!((s.counters.pages, s.left), (2, 0));
}

/// Un scan sans langue (« und ») dont une page est lue attend la sienne ; elle se rattrape en fin de
/// passe, pas quand la passe est arrêtée.
#[test]
fn la_langue_d_un_scan_se_rattrape() {
    let b = bench();
    b.scan("D/a.tif", &[(OK, 300)]);
    b.scan("E/b.tif", &[(OK, 301)]);
    assert_eq!(b.doc("D/a.tif").record.lang.as_deref(), Some("und"));
    let stopped = AtomicUsize::new(0);
    let one = RecognitionOptions { jobs: 1, only: Some(b.doc("D/a.tif").id), ..options() };
    let s = b.run_with(&one, &|| stopped.load(Ordering::Relaxed) > 0, &mut |e| if let RecognitionEvent::Done { .. } = e { stopped.fetch_add(1, Ordering::Relaxed); });
    assert_eq!((s.counters.pages, s.left), (1, 1));
    assert_eq!(b.doc("D/a.tif").record.lang, None, "arrêtée : la langue attend");
    b.run(&options());
    assert_eq!([b.doc("D/a.tif").record.lang, b.doc("E/b.tif").record.lang], [Some("fr".into()), Some("fr".into())]);
}
