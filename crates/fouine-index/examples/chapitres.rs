//! Mesure de la reconstitution des tables des matières sur un index : `chapitres <base> [--detail] [--montre <doc>] [--titres] [--pages N]`.
//! Les livres qui ont une vraie table servent de vérité. N'écrit rien ; `--montre` affiche des titres (privés).
use fouine_core::{Chapter, Store};
use fouine_index::contents::{Contents, rebuild};
use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

fn key(s: &str) -> String {
    let s = fouine_core::text::fold(s);
    let s = s.trim_start_matches(|c: char| !c.is_alphabetic());
    let mut k: String = s.chars().filter(|c| c.is_alphanumeric()).collect();
    for w in ["chapter", "chapitre", "part", "appendix"] { if let Some(r) = k.strip_prefix(w) { k = r.trim_start_matches(|c: char| c.is_ascii_digit()).to_owned(); } }
    k
}
fn alike(a: &str, b: &str) -> bool {
    if a.len() < 3 || b.len() < 3 { return a == b }
    let g = |s: &str| { let c: Vec<char> = s.chars().collect(); c.windows(2).map(|w| (w[0], w[1])).collect::<std::collections::HashSet<_>>() };
    let (x, y) = (g(a), g(b));
    a.contains(b) && b.len() * 2 > a.len() || b.contains(a) && a.len() * 2 > b.len() || 2 * x.intersection(&y).count() * 100 >= 75 * (x.len() + y.len())
}

struct Done { id: i64, count: u32, truth: Vec<Chapter>, found: Option<Contents>, ms: f64 }

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let flag = |f: &str| args.iter().position(|a| a == f).and_then(|i| args.get(i + 1)).and_then(|v| v.parse::<i64>().ok());
    let (path, show) = (std::path::PathBuf::from(&args[0]), flag("--montre"));
    let least = flag("--pages").unwrap_or(80);
    let c = rusqlite::Connection::open(&path).unwrap();
    let docs: Vec<(i64, u32)> = c.prepare("SELECT id, n_pages FROM docs WHERE ext IN ('pdf','djvu') AND n_pages >= ? AND state = 1").unwrap()
        .query_map([least], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).filter(|d| show.is_none_or(|s| s == d.0)).collect();
    let labels: Vec<HashMap<String, u32>> = docs.iter().map(|d| c.prepare_cached("SELECT label, page FROM page_labels WHERE doc_id = ?").unwrap()
        .query_map([d.0], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect()).collect();
    let (next, out) = (AtomicUsize::new(0), Mutex::new(vec![]));
    let start = std::time::Instant::now();
    std::thread::scope(|s| for _ in 0..6 {
        s.spawn(|| {
            let store = Store::open_read_only(&path).unwrap();
            while let Some(&(id, count)) = docs.get(next.load(Ordering::Relaxed)) {
                let n = next.fetch_add(1, Ordering::Relaxed);
                let Some(&(id2, count2)) = docs.get(n) else { break };
                let _ = (id, count);
                let t = std::time::Instant::now();
                let pages = store.page_texts(id2, 1, 100_000).unwrap();
                let found = rebuild(&pages, count2, &labels[n]);
                out.lock().unwrap().push(Done { id: id2, count: count2, truth: store.chapters(id2).unwrap(), found, ms: t.elapsed().as_secs_f64() * 1e3 });
            }
        });
    });
    let mut out = out.into_inner().unwrap();
    out.sort_by_key(|d| d.id);
    let wall = start.elapsed();
    // `--titres` : les tables gagnées, en entier (privé).
    let titles = args.iter().any(|a| a == "--titres");
    if show.is_some() || titles {
        for d in out.iter().filter(|d| !titles || d.truth.is_empty() && d.found.is_some()) {
            println!("== {} ({} p.) {:?}", d.id, d.count, d.found.as_ref().map(|f| (f.seen, f.listed, f.page, f.numbered)));
            for c in d.found.iter().flat_map(|f| &f.chapters) {
                let t = d.truth.iter().filter(|t| alike(&key(&t.title), &key(&c.title))).min_by_key(|t| t.page.abs_diff(c.page));
                println!("{}{:5} {} {}", if t.is_some_and(|t| t.page.abs_diff(c.page) > 1) { "!" } else if t.is_none() { "?" } else { " " }, c.page, "  ".repeat(c.level as usize), c.title);
            }
        }
        return;
    }
    let verbose = args.iter().any(|a| a == "--detail");
    let (mut books, mut rebuilt, mut made, mut good, mut wrong, mut unknown, mut wanted, mut met, mut level) = (0, 0, 0, 0, 0, 0, 0, 0, (0, 0, 0, 0));
    let mut bad_books = 0;
    let mut computed = (0, 0);
    for d in out.iter().filter(|d| d.truth.len() >= 5) {
        books += 1;
        let Some(f) = &d.found else { continue };
        rebuilt += 1;
        let truth: Vec<(String, &Chapter)> = d.truth.iter().map(|c| (key(&c.title), c)).collect();
        let (mut g, mut w, mut u) = (0, 0, 0);
        // Un titre de la vérité déjà retrouvé à sa page ne dit rien d'un homonyme (« Introduction »).
        let mut last: Option<(u8, u8)> = None;
        let near = |c: &Chapter, k: &str| truth.iter().position(|(t, v)| v.page.abs_diff(c.page) <= 1 && alike(t, k));
        let done: std::collections::HashSet<usize> = f.chapters.iter().filter_map(|c| near(c, &key(&c.title))).collect();
        for (c, proven) in f.chapters.iter().zip(&f.proven) {
            let k = key(&c.title);
            if near(c, &k).is_none() && truth.iter().enumerate().filter(|(_, (t, _))| alike(t, &k)).all(|(i, _)| done.contains(&i)) { u += 1; continue }
            match truth.iter().filter(|(t, _)| alike(t, &k)).min_by_key(|(_, t)| t.page.abs_diff(c.page)) {
                Some((_, t)) if t.page.abs_diff(c.page) <= 1 => { g += 1; computed.0 += usize::from(!proven); level.2 += usize::from(t.level == c.level); level.3 += 1;
                    if let Some((a, b)) = last { level.1 += 1; level.0 += usize::from(a.cmp(&c.level) == b.cmp(&t.level)); }
                    last = Some((c.level, t.level)); }
                Some(_) => { w += 1; computed.1 += usize::from(!proven); }
                None => u += 1,
            }
        }
        let depth = f.chapters.iter().map(|c| c.level).max().unwrap_or(1);
        let ours: Vec<(String, u32)> = f.chapters.iter().map(|c| (key(&c.title), c.page)).collect();
        let _ = depth;
        let m = truth.iter().filter(|(k, t)| ours.iter().any(|(o, p)| p.abs_diff(t.page) <= 1 && alike(o, k))).count();
        if verbose { println!("doc {} pages {} vrai {} fait {} bon {g} faux {w} inconnu {u} rappel {m} vus {}/{} num {}", d.id, d.count, truth.len(), f.chapters.len(), f.seen, f.listed, f.numbered); }
        if w * 10 > g + w { bad_books += 1; }
        made += f.chapters.len(); good += g; wrong += w; unknown += u; wanted += truth.len(); met += m;
    }
    println!("vérité : {books} livres, {rebuilt} reconstitués ({:.0} %)", 100.0 * rebuilt as f64 / books as f64);
    println!("titres faits {made} : page juste {good}, page fausse {wrong}, absents de la vérité {unknown} -> justesse {:.2} % (page, titre connu)", 100.0 * good as f64 / (good + wrong) as f64);
    println!("rappel dans les livres reconstitués {met}/{wanted} = {:.1} % ; même niveau {:.1} %, même pas d'un titre au suivant {:.1} % ; livres à plus de 10 % de pages fausses {bad_books}", 100.0 * met as f64 / wanted as f64, 100.0 * level.2 as f64 / level.3 as f64, 100.0 * level.0 as f64 / level.1 as f64);
    println!("dont calculés sans être retrouvés : {} justes, {} faux", computed.0, computed.1);
    let none: Vec<_> = out.iter().filter(|d| d.truth.is_empty()).collect();
    let won: Vec<_> = none.iter().filter(|d| d.found.is_some()).collect();
    println!("sans table : {} ; gagnés {} ; laissés {}", none.len(), won.len(), none.len() - won.len());
    if verbose {
        println!("gagnés : {:?}", won.iter().map(|d| d.id).collect::<Vec<_>>());
        println!("laissés : {:?}", none.iter().filter(|d| d.found.is_none()).map(|d| d.id).collect::<Vec<_>>());
        println!("vérité manquée : {:?}", out.iter().filter(|d| d.truth.len() >= 5 && d.found.is_none()).map(|d| d.id).collect::<Vec<_>>());
    }
    let mut ms: Vec<f64> = out.iter().map(|d| d.ms).collect();
    ms.sort_by(f64::total_cmp);
    if verbose { let mut slow: Vec<_> = out.iter().map(|d| (d.ms as u64, d.id)).collect(); slow.sort(); println!("lents : {:?}", slow.iter().rev().take(8).collect::<Vec<_>>()); }
    println!("temps : {:.1} s à 6 fils, {:.1} s cumulées, pire livre {:.0} ms", wall.as_secs_f64(), ms.iter().sum::<f64>() / 1e3, ms.last().unwrap_or(&0.0));
}
