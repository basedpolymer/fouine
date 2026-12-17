//! `fouine open` : le document, à la bonne page. Les lanceurs n'ont pas à connaître les lecteurs.
use crate::{expand, open_reader, usage};
use clap::Args;
use fouine_core::{FouineError, Result, volumes::Mounts};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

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
    let command = if a.folder { reveal(&path) } else {
        let placed = a.page.is_some() || a.time.is_some();
        placed.then(|| default_program(&path)).flatten().and_then(|p| at_place(&p, &path, a.page, a.time)).unwrap_or_else(|| plain(&path))
    };
    if a.print {
        crate::say!("{}", command.iter().map(|w| w.to_string_lossy()).collect::<Vec<_>>().join("\n"));
        return Ok(());
    }
    // Détaché : le lecteur survit au terminal ou au lanceur.
    use std::os::unix::process::CommandExt;
    Command::new(&command[0]).args(&command[1..]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).process_group(0).spawn()
        .map(|_| ()).map_err(|e| FouineError::Usage(format!("cannot run {}: {e}", command[0].to_string_lossy())))
}

/// Un nombre est un document de l'index, tout le reste un chemin.
fn locate(asked: &str) -> Result<PathBuf> {
    let Ok(id) = asked.parse::<i64>() else {
        return std::path::absolute(expand(asked)).map_err(|e| FouineError::Usage(format!("{asked}: {e}")));
    };
    let Some(d) = open_reader()?.doc_row(id)? else { return usage(format!("unknown document id {id}")) };
    Mounts::now().absolute(&d.record.vol_uuid, &d.record.rel_path).ok_or(FouineError::VolumeNotMounted { uuid: d.record.vol_uuid })
}

fn plain(path: &Path) -> Vec<OsString> {
    vec![if cfg!(target_os = "macos") { "open" } else { "xdg-open" }.into(), path.into()]
}

fn reveal(path: &Path) -> Vec<OsString> {
    if cfg!(target_os = "macos") { return vec!["open".into(), "-R".into(), path.into()] }
    plain(if path.is_dir() { path } else { path.parent().unwrap_or(path) })
}

/// Le fichier `.desktop` qui ouvre ce type, sans son suffixe.
fn default_program(path: &Path) -> Option<String> {
    let ask = |args: &[&std::ffi::OsStr]| -> Option<String> {
        let o = Command::new("xdg-mime").arg("query").args(args).stderr(Stdio::null()).output().ok()?;
        Some(String::from_utf8(o.stdout).ok()?.trim().to_owned()).filter(|s| !s.is_empty())
    };
    let kind = ask(&["filetype".as_ref(), path.as_os_str()])?;
    ask(&["default".as_ref(), kind.as_ref()]).map(|d| d.trim_end_matches(".desktop").to_lowercase())
}

/// Les lecteurs qui savent s'ouvrir à un endroit. `None` : celui-ci ne sait pas, ou n'est pas connu.
fn at_place(desktop: &str, path: &Path, page: Option<u32>, time: Option<u32>) -> Option<Vec<OsString>> {
    let program = desktop.rsplit('.').next()?;
    let with = |name: &str, args: &[String]| {
        let mut out: Vec<OsString> = vec![name.into()];
        out.extend(args.iter().map(OsString::from));
        out.push(path.into());
        Some(out)
    };
    if let Some(t) = time {
        return match program { "mpv" => with("mpv", &[format!("--start={t}")]), "vlc" => with("vlc", &[format!("--start-time={t}")]), _ => None };
    }
    let page = page?;
    // Un navigateur lit un PDF à la page demandée, pas un autre document.
    let pdf = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf"));
    match program {
        "okular" => with("okular", &["--page".into(), page.to_string()]),
        "evince" | "papers" | "xreader" | "atril" => with(program, &[format!("--page-index={page}")]),
        "sioyek" => with("sioyek", &["--page".into(), page.to_string()]),
        p if p.contains("zathura") => with("zathura", &[format!("--page={page}")]),
        _ if pdf => {
            let browser = BROWSERS.iter().find(|b| desktop == b.0)?;
            let url = crate::out::file_url(path) + &format!("#page={page}");
            Some(vec![browser.1.into(), url.into()])
        }
        _ => None,
    }
}

const BROWSERS: &[(&str, &str)] = &[("com.google.chrome", "google-chrome-stable"), ("google-chrome", "google-chrome-stable"), ("chromium", "chromium"),
    ("org.chromium.chromium", "chromium"), ("brave-browser", "brave"), ("firefox", "firefox"), ("org.mozilla.firefox", "firefox"), ("microsoft-edge", "microsoft-edge-stable"),
    ("vivaldi-stable", "vivaldi-stable")];
