//! `fouine open` : le document, à la bonne page. Les lanceurs n'ont pas à connaître les lecteurs.
use crate::{expand, open_reader, usage};
use clap::Args;
use fouine_core::{FouineError, Result, open, volumes::Mounts};
use std::path::PathBuf;

#[derive(Args)]
pub struct OpenArgs {
    /// The number in brackets in `fouine search`, or a path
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
    let path = locate(&a.document)?;
    if !path.exists() { return usage(format!("{} does not exist any more", path.display())) }
    let command = if a.folder { open::reveal(&path) } else { open::command(&path, a.page, a.time) };
    if a.print {
        crate::say!("{}", command.iter().map(|w| w.to_string_lossy()).collect::<Vec<_>>().join("\n"));
        return Ok(());
    }
    open::launch(&command).map(|_| ()).map_err(|e| FouineError::Usage(format!("cannot run {}: {e}", command[0].to_string_lossy())))
}

/// Un nombre est un document de l'index, tout le reste un chemin.
fn locate(asked: &str) -> Result<PathBuf> {
    let Ok(id) = asked.parse::<i64>() else {
        return std::path::absolute(expand(asked)).map_err(|e| FouineError::Usage(format!("{asked}: {e}")));
    };
    let Some(d) = open_reader()?.doc_row(id)? else { return usage(format!("unknown document id {id}")) };
    Mounts::now().absolute(&d.record.vol_uuid, &d.record.rel_path).ok_or(FouineError::VolumeNotMounted { uuid: d.record.vol_uuid })
}
