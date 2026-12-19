//! Outil d'atelier : remet en texte les lignes déjà lues d'un scan, sans le relire.
//!
//! `relire <base.db> <document> <page>` écrit le texte que `assemble` en tire aujourd'hui ;
//! `relire <base.db>` dit, parmi les pages données sur l'entrée, celles dont le texte changerait.
use fouine_core::Store;
use fouine_engine::assemble;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let store = Store::open_read_only(args[0].as_ref()).expect("la base");
    if let [_, doc, page] = &args[..] {
        let lines = store.ocr_layout(doc.parse().unwrap(), page.parse().unwrap()).expect("la base").expect("une page lue");
        println!("{}", assemble(lines).text);
        return
    }
    // Sur l'entrée : « document page » par ligne (`sqlite3 … "select doc_id, page from page_src where src = 2"`).
    let (mut pages, mut changed) = (0, 0);
    for line in std::io::stdin().lines().map_while(Result::ok) {
        let mut fields = line.split(['|', '\t', ' ']).filter_map(|f| f.parse::<i64>().ok());
        let (Some(doc), Some(page)) = (fields.next(), fields.next()) else { continue };
        let Ok(Some(lines)) = store.ocr_layout(doc, page as u32) else { continue };
        let plain: Vec<&str> = lines.iter().filter(|l| l.confidence >= fouine_engine::MIN_CONFIDENCE && !l.text.trim().is_empty()).map(|l| l.text.trim()).collect();
        let mut before = fouine_extract::rejoin(&plain.join("\n"));
        fouine_extract::fold_typography(&mut before);
        pages += 1;
        if assemble(lines).text != before { changed += 1; println!("{doc}\t{page}"); }
    }
    eprintln!("{changed} pages sur {pages} changent");
}
