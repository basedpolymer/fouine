//! `fouine open` : le document, à la bonne page. Les lanceurs n'ont pas à connaître les lecteurs.
//! C'est aussi lui qui reçoit les liens `fouine://` (fichier `.desktop` du paquet).
use crate::{expand, open_reader, usage};
use clap::Args;
use fouine_core::deeplink::Target;
use fouine_core::{DeepLink, FouineError, Result, open, volumes::Mounts};
use std::ffi::OsString;
use std::path::PathBuf;

#[derive(Args)]
pub struct OpenArgs {
    /// The number in brackets in `fouine search`, a path, or a fouine:// link
    document: String,
    /// Open at this page, when the default viewer can
    #[arg(long, value_parser = clap::value_parser!(u32).range(1..))] page: Option<u32>,
    /// Open a recording at this second
    #[arg(long)] time: Option<u32>,
    /// Show the document in the file manager instead
    #[arg(long, conflicts_with_all = ["page", "time"])] folder: bool,
    /// Show the command that would be run; open nothing
    #[arg(long)] print: bool,
}

pub fn open(a: OpenArgs) -> Result<()> {
    let command = match DeepLink::parse(&a.document) {
        Some(DeepLink::Search { query }) => search(&query, &a.document)?,
        Some(DeepLink::Open { target, page, time, .. }) => {
            let path = match target { Target::Path(p) => PathBuf::from(p), Target::Doc(id) => document(id)? };
            place(&path, a.folder, a.page.or(page), a.time.or(time))?
        }
        None if a.document.contains("://") => return usage(format!("not a fouine:// link: {}", a.document)),
        None => place(&locate(&a.document)?, a.folder, a.page, a.time)?,
    };
    if a.print {
        crate::say!("{}", command.iter().map(|w| w.to_string_lossy()).collect::<Vec<_>>().join("\n"));
        return Ok(());
    }
    open::launch(&command).map(|_| ()).map_err(|e| FouineError::Usage(format!("cannot run {}: {e}", command[0].to_string_lossy())))
}

fn place(path: &std::path::Path, folder: bool, page: Option<u32>, time: Option<u32>) -> Result<Vec<OsString>> {
    if !path.exists() { return usage(format!("{} does not exist any more", path.display())) }
    Ok(if folder { open::reveal(path) } else { open::command(path, page, time) })
}

/// Une recherche s'ouvre dans l'application, installée à côté de la commande.
fn search(query: &str, link: &str) -> Result<Vec<OsString>> {
    let here = std::env::current_exe().and_then(|p| p.canonicalize()).map_err(|e| FouineError::Usage(format!("cannot find the fouine program: {e}")))?;
    // Dans le paquet du Mac, c'est lui qui reçoit le lien : une fenêtre déjà ouverte y répond.
    if cfg!(target_os = "macos") && let Some(bundle) = here.ancestors().find(|p| p.extension().is_some_and(|e| e == "app")) {
        return Ok(vec!["open".into(), "-a".into(), bundle.into(), link.into()])
    }
    let app = here.with_file_name("fouine-app");
    if !app.is_file() { return usage(format!("the Fouine application is not installed next to {}", here.display())) }
    Ok(vec![app.into(), query.into()])
}

/// Un nombre est un document de l'index, tout le reste un chemin.
fn locate(asked: &str) -> Result<PathBuf> {
    match asked.parse::<i64>() {
        Ok(id) => document(id),
        Err(_) => std::path::absolute(expand(asked)).map_err(|e| FouineError::Usage(format!("{asked}: {e}"))),
    }
}

fn document(id: i64) -> Result<PathBuf> {
    let Some(d) = open_reader()?.doc_row(id)? else { return usage(format!("unknown document id {id}")) };
    Mounts::now().absolute(&d.record.vol_uuid, &d.record.rel_path).ok_or(FouineError::VolumeNotMounted { uuid: d.record.vol_uuid })
}
