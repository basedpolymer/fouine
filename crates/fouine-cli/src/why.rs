//! `fouine why` : la réponse à « je sais que ce fichier existe, pourquoi ne sort-il pas ? ».
use crate::index::Reading;
use crate::search::state_word;
use crate::{expand, open_reader, out, say};
use clap::Args;
use fouine_core::{DocState, Result};
use fouine_crawl::{Crawler, Verdict, policy};
use serde_json::json;

#[derive(Args)]
pub struct WhyArgs { /// A file or a folder
    path: String, /// JSON output
    #[arg(long)] json: bool }

pub fn why(a: WhyArgs) -> Result<()> {
    let store = open_reader()?;
    let reading = Reading::load(&store)?;
    let verdict = fouine_crawl::why(&Crawler::new(&store, &reading.extensions), &expand(&a.path))?;
    let (status, text, mut out) = match &verdict {
        Verdict::NoRoot => ("no-root", "not indexed: it is in none of your indexed folders — `fouine root add <folder>`".to_owned(), json!({})),
        Verdict::Excluded { at, rule, detail } => {
            let detail = detail.as_ref().map(|d| format!(": {d}")).unwrap_or_default();
            (rule.name(), format!("not indexed: {}{detail}\n  decided at {}", rule.english(), out::plain(&policy::display(at))),
             json!({"reason": rule.english(), "at": at.to_string_lossy()}))
        }
        Verdict::Kept { root, is_dir: true, .. } =>
            ("folder", format!("this folder is walked, under “{}”", root.label), json!({"root": root.label})),
        Verdict::Kept { root, rel_path, .. } => {
            let doc = store.doc_id(&root.vol_uuid, rel_path)?.map(|id| store.doc_row(id)).transpose()?.flatten();
            let base = json!({"root": root.label, "doc_id": doc.as_ref().map(|d| d.id)});
            match doc {
                None => ("new", format!("not indexed yet: the next `fouine index` takes it, under “{}”", root.label), base),
                Some(d) => {
                    let r = d.record;
                    let because = r.err.as_ref().map(|e| format!(": {}", out::plain(e))).unwrap_or_default();
                    let text = match r.state {
                        DocState::Extracted => format!("indexed as [{}], {} page(s){because}", d.id, r.n_pages),
                        DocState::Discovered => format!("found as [{}], not read yet — run `fouine index`", d.id),
                        s => format!("found as [{}] but {}{because}", d.id, state_word(s)),
                    };
                    (state_word(r.state), text, base)
                }
            }
        }
    };
    if a.json { out["status"] = status.into(); out::json(&out); } else { say!("{text}"); }
    Ok(())
}
