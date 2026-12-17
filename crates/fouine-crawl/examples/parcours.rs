//! Parcourt un dossier sans index ni écriture : des comptes et des temps, aucun nom.
//! `cargo run --release -p fouine-crawl --example parcours -- <dossier> [ext,ext…]`
use fouine_crawl::{IgnoreRules, Rule, Scan};
use std::collections::{BTreeSet, HashSet};
use std::path::PathBuf;

const USUAL: &str = "txt,md,csv,tsv,tex,json,log,pdf,doc,rtf,docx,odt,ods,odp,xlsx,pptx,xls,ppt,html,htm,xml,svg,epub,cbz,\
    cbr,djvu,eml,mbox,srt,vtt,ipynb,js,ts,c,cpp,h,py,rs,go,sh,css,yaml,yml,toml,ini,conf,rst,org";

fn main() {
    let mut args = std::env::args().skip(1);
    let root = PathBuf::from(args.next().expect("un dossier")).canonicalize().expect("dossier illisible");
    let list: &'static str = args.next().unwrap_or_else(|| USUAL.into()).leak();
    let extensions: BTreeSet<_> = list.split(',').collect();
    let home = fouine_core::paths::home();
    let scan = Scan { root: &root, home: &home, ignore: &IgnoreRules::default(), extensions: &extensions,
                      other_roots: HashSet::new(), mounts: fouine_crawl::mounts_below(&root) };
    for _ in 0..3 {
        let start = std::time::Instant::now();
        let w = scan.walk(&|| false);
        println!("{} entrées, {} dossiers, {} documents, {} illisibles en {:.3} s", w.entries, w.dirs, w.files.len(),
                 w.unreadable.len(), start.elapsed().as_secs_f64());
        let rules: Vec<_> = Rule::ALL.iter().map(|r| format!("{} {}", r.name(), w.counts.get(*r))).collect();
        println!("  {}", rules.join(" · "));
    }
}
