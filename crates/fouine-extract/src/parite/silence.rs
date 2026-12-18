//! `NetworkSilenceTests.swift` : un écouteur local, des documents qui le visent, aucune connexion.
//! L'essai complet, par de vrais processus lecteurs, est `tests/hostiles.rs` ; ici les cas qu'il ne
//! couvre pas, lus dans ce processus.
use super::*;
use fouine_core::FouineError;
use std::{net::TcpListener, sync::{Arc, Mutex}, time::{Duration, Instant}};

struct Listener { port: u16, seen: Arc<Mutex<usize>> }

impl Listener {
    fn new() -> Self {
        let socket = TcpListener::bind("127.0.0.1:0").unwrap();
        let (port, seen) = (socket.local_addr().unwrap().port(), Arc::new(Mutex::new(0)));
        let count = seen.clone();
        std::thread::spawn(move || for c in socket.incoming() { if c.is_ok() { *count.lock().unwrap() += 1; } });
        Self { port, seen }
    }
    fn silent(&self) -> bool { std::thread::sleep(Duration::from_millis(300)); *self.seen.lock().unwrap() == 0 }
}

fn corpus(name: &str) -> PathBuf { Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Tests/Fixtures/corpus").join(name) }

fn trapped_html(port: u16) -> String {
    format!("<html><head><link rel=stylesheet href='http://127.0.0.1:{port}/BALISE_CSS'></head><body><p>Compte rendu de reunion du 2 septembre.</p>\
             <img src='http://127.0.0.1:{port}/BALISE_IMG'><img src='https://127.0.0.1:{port}/BALISE_TLS'></body></html>")
}

#[test]
fn une_archive_web_piegee_se_lit_sans_requete() {
    let (l, d) = (Listener::new(), tmp());
    let mut main = plist::Dictionary::new();
    main.insert("WebResourceData".into(), plist::Value::Data(trapped_html(l.port).into_bytes()));
    main.insert("WebResourceMIMEType".into(), "text/html".into());
    main.insert("WebResourceTextEncodingName".into(), "UTF-8".into());
    main.insert("WebResourceURL".into(), "file:///balise.html".into());
    let mut root = plist::Dictionary::new();
    root.insert("WebMainResource".into(), plist::Value::Dictionary(main));
    let mut data = Vec::new();
    plist::Value::Dictionary(root).to_writer_binary(&mut data).unwrap();
    assert!(joined(&read(&write(d.path(), "balise.webarchive", &data)).unwrap()).contains("Compte rendu de reunion"));
    assert!(l.silent(), "une archive web a ouvert une connexion");
}

#[test]
fn un_paquet_rtfd_piege_n_ouvre_rien() {
    let (l, d) = (Listener::new(), tmp());
    let rtf = format!("{{\\rtf1\\ansi\\deff0{{\\fonttbl{{\\f0 Helvetica;}}}}\n\\f0\\fs24 Compte rendu de reunion du 2 septembre, assez long pour \
        depasser le seuil de cent caracteres natifs.\\par\n{{\\field{{\\*\\fldinst{{INCLUDEPICTURE \"http://127.0.0.1:{0}/BALISE_RTFD\"}}}}}}\\par\n\
        {{\\field{{\\*\\fldinst{{HYPERLINK \"https://127.0.0.1:{0}/BALISE_RTFD_TLS\"}}}}}}\n}}", l.port);
    write(d.path(), "balise.rtfd/TXT.rtf", rtf.as_bytes());
    let r = crate::extract(&d.path().join("balise.rtfd"), "rtfd", &options());
    assert!(joined(&r.unwrap()).contains("Compte rendu"));
    assert!(l.silent(), "un paquet rtfd a ouvert une connexion");
}

#[test]
fn le_doc_piege_du_corpus_rend_la_main_aussitot() {
    let start = Instant::now();
    assert!(matches!(read(&corpus("pieges/balise-reseau.doc")), Err(FouineError::Extraction(m)) if m.contains("unrecognised format")));
    assert!(start.elapsed() < Duration::from_secs(10));
}

#[test]
fn les_documents_mal_nommes_se_lisent_quand_meme() {
    let l = Listener::new();
    let ooxml = joined(&read(&corpus("faux-nom.doc")).unwrap());
    assert!(ooxml.contains("QUINQUENNAT") && ooxml.contains("éàçûî"), "{ooxml}");
    assert!(joined(&read(&corpus("rtf-nomme-doc.doc")).unwrap()).to_lowercase().contains("coulometrie"));
    assert!(joined(&read(&corpus("vrai-word97.doc")).unwrap()).to_lowercase().contains("spectrophotometrie"));
    assert!(l.silent());
}
