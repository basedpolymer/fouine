//! Ouvrir un document dans son application, à la bonne page quand elle sait le faire.
use std::ffi::OsString;
use std::path::Path;
use std::process::{Child, Command, Stdio};

/// La commande qui ouvre ce document à cet endroit, ou simplement l'ouvre.
pub fn command(path: &Path, page: Option<u32>, time: Option<u32>) -> Vec<OsString> {
    let placed = page.is_some() || time.is_some();
    placed.then(|| default_program(path)).flatten().and_then(|p| at_place(&p, path, page, time)).unwrap_or_else(|| plain(path))
}

/// Détaché : le lecteur survit au terminal, au lanceur ou à la fenêtre.
pub fn launch(command: &[OsString]) -> std::io::Result<Child> {
    use std::os::unix::process::CommandExt;
    Command::new(&command[0]).args(&command[1..]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).process_group(0).spawn()
}

pub fn file_url(path: &Path) -> String {
    let mut url = String::from("file://");
    for b in path.as_os_str().as_encoded_bytes() {
        if b.is_ascii_alphanumeric() || b"/-_.~".contains(b) { url.push(*b as char) } else { url += &format!("%{b:02X}") }
    }
    url
}

fn plain(path: &Path) -> Vec<OsString> {
    vec![if cfg!(target_os = "macos") { "open" } else { "xdg-open" }.into(), path.into()]
}

/// Le gestionnaire de fichiers, sur ce document.
pub fn reveal(path: &Path) -> Vec<OsString> {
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
        return match program {
            "mpv" => with("mpv", &[format!("--start={t}")]),
            "vlc" => with("vlc", &[format!("--start-time={t}")]),
            // Une fenêtre à part : sinon le fichier remplace ce que Celluloid lit déjà.
            "celluloid" => with("celluloid", &["--new-window".into(), format!("--mpv-start={t}")]),
            _ => None,
        };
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
            let url = file_url(path) + &format!("#page={page}");
            Some(vec![browser.1.into(), url.into()])
        }
        _ => None,
    }
}

const BROWSERS: &[(&str, &str)] = &[("com.google.chrome", "google-chrome-stable"), ("google-chrome", "google-chrome-stable"), ("chromium", "chromium"),
    ("org.chromium.chromium", "chromium"), ("brave-browser", "brave"), ("firefox", "firefox"), ("org.mozilla.firefox", "firefox"), ("microsoft-edge", "microsoft-edge-stable"),
    ("vivaldi-stable", "vivaldi-stable")];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn un_lecteur_s_ouvre_au_moment_demande() {
        let p = Path::new("/x/cours.m4a");
        let dit = |d: &str| at_place(d, p, None, Some(641)).map(|v| v.iter().map(|a| a.to_string_lossy().into_owned()).collect::<Vec<_>>().join(" "));
        assert_eq!(dit("mpv").as_deref(), Some("mpv --start=641 /x/cours.m4a"));
        assert_eq!(dit("io.github.celluloid_player.celluloid").as_deref(), Some("celluloid --new-window --mpv-start=641 /x/cours.m4a"));
        assert_eq!(dit("org.gnome.Totem"), None);
    }
}
