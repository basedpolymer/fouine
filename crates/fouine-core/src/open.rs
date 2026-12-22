//! Ouvrir un document dans son application, à la bonne page quand elle sait le faire.
//!
//! L'application est celle que l'utilisateur a choisie pour ce type (`xdg-mime`), lancée comme son
//! fichier `.desktop` le dit : un lecteur installé par Flatpak reçoit la page aussi.
//!
//! Sur le Mac, c'est celle que donne LaunchServices, qui efface le `#page=` d'une adresse de fichier : la page
//! ne passe que par la ligne de commande du lecteur, ou son propre schéma d'adresse. Aperçu n'a ni l'une ni
//! l'autre : il ouvre le document à son début. Pas d'événements Apple : ils demandent une autorisation.
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

/// La commande qui ouvre ce document à cet endroit, ou simplement l'ouvre.
pub fn command(path: &Path, page: Option<u32>, time: Option<u32>) -> Vec<OsString> {
    let placed = page.is_some() || time.is_some();
    #[cfg(target_os = "macos")]
    if placed && let Some(app) = crate::macos::default_application(path) {
        let running = crate::macos::is_running(&app.program);
        return mac_at_place(&app, running, path, page, time).unwrap_or_else(|| plain(path));
    }
    placed.then(|| default_program(path)).flatten().and_then(|id| at_place(&id, path, page, time)).unwrap_or_else(|| plain(path))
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

/// Les navigateurs qui lisent un PDF à `#page=` et prennent une adresse en argument. Safari ne la prend pas.
#[cfg(target_os = "macos")]
const MAC_BROWSERS: &[&str] = &["com.google.Chrome", "com.google.Chrome.beta", "com.google.Chrome.dev", "com.google.Chrome.canary",
    "org.chromium.Chromium", "com.microsoft.edgemac", "com.microsoft.edgemac.Beta", "com.brave.Browser", "com.brave.Browser.beta",
    "com.vivaldi.Vivaldi", "com.operasoftware.Opera", "com.operasoftware.OperaGX", "company.thebrowser.Browser", "org.mozilla.firefox",
    "org.mozilla.firefoxdeveloperedition", "org.mozilla.nightly"];

/// La commande qui place le document dans cette application du Mac. `None` : elle ne sait pas.
#[cfg(target_os = "macos")]
fn mac_at_place(app: &crate::macos::Application, running: bool, path: &Path, page: Option<u32>, time: Option<u32>) -> Option<Vec<OsString>> {
    // Éteinte, elle se lance par LaunchServices : fille de Fouine, ses demandes d'accès porteraient son nom.
    // En route, elle n'écoute plus que son programme, qui lui passe la main.
    let with = |args: Vec<OsString>, another: bool| {
        if running && !another { return std::iter::once(app.program.clone().into()).chain(args).collect() }
        let open = if running { "-na" } else { "-a" };
        ["open".into(), open.into(), app.bundle.clone().into(), "--args".into()].into_iter().chain(args).collect::<Vec<OsString>>()
    };
    if let Some(t) = time {
        return match app.id.as_str() {
            // Son outil parle à la fenêtre ouverte, ou l'ouvre.
            "com.colliderli.iina" => {
                let cli = app.bundle.join("Contents/MacOS/iina-cli");
                cli.is_file().then(|| vec![cli.into(), "--no-stdin".into(), format!("--mpv-start={t}").into(), path.into()])
            }
            // Une fenêtre de plus : celle qui est ouverte ne lirait pas l'instant.
            "org.videolan.vlc" => Some(with(vec![format!("--start-time={t}").into(), path.into()], true)),
            "io.mpv" => Some(with(vec![format!("--start={t}").into(), path.into()], true)),
            _ => None,
        };
    }
    // Hors du PDF, la page de Fouine ne veut rien dire pour un autre.
    let page = page.filter(|_| path.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf")))?;
    let url = format!("{}#page={page}", file_url(path));
    match app.id.as_str() {
        // Son schéma à elle garde la page, que `open` efface d'une adresse `file:`.
        "net.sourceforge.skim-app.skim" => Some(vec!["open".into(), format!("skim{}", url.strip_prefix("file")?).into()]),
        id if MAC_BROWSERS.contains(&id) => Some(with(vec![url.into()], false)),
        _ => None,
    }
}

/// Le gestionnaire de fichiers, ce document choisi : `org.freedesktop.FileManager1.ShowItems`, que
/// Dolphin, Nautilus, Nemo, Thunar et les autres comprennent. Sinon, le dossier ouvert.
pub fn reveal(path: &Path) -> Vec<OsString> {
    if cfg!(target_os = "macos") { return vec!["open".into(), "-R".into(), path.into()] }
    if !path.is_dir() && file_manager() {
        let args = ["--user", "call", FILE_MANAGER, "/org/freedesktop/FileManager1", FILE_MANAGER, "ShowItems", "ass", "1"];
        let mut out: Vec<OsString> = std::iter::once("busctl").chain(args).map(OsString::from).collect();
        out.extend([file_url(path).into(), "".into()]);
        return out;
    }
    plain(if path.is_dir() { path } else { path.parent().unwrap_or(path) })
}

const FILE_MANAGER: &str = "org.freedesktop.FileManager1";

/// Quelqu'un répond-il, ou peut-il être lancé, sous ce nom ?
fn file_manager() -> bool {
    let ask = |method: &str, args: &[&str]| -> Option<String> {
        let o = Command::new("busctl").args(["--user", "call", "org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus", method])
            .args(args).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
        o.status.success().then(|| String::from_utf8_lossy(&o.stdout).into_owned())
    };
    ask("NameHasOwner", &["s", FILE_MANAGER]).is_some_and(|a| a.trim() == "b true")
        || ask("ListActivatableNames", &[]).is_some_and(|a| a.contains(&format!("\"{FILE_MANAGER}\"")))
}

/// L'identifiant du `.desktop` qui ouvre ce type (`org.kde.okular.desktop`).
fn default_program(path: &Path) -> Option<String> {
    let ask = |args: &[&std::ffi::OsStr]| -> Option<String> {
        let o = Command::new("xdg-mime").arg("query").args(args).stderr(Stdio::null()).output().ok()?;
        Some(String::from_utf8(o.stdout).ok()?.trim().to_owned()).filter(|s| !s.is_empty())
    };
    let kind = ask(&["filetype".as_ref(), path.as_os_str()])?;
    ask(&["default".as_ref(), kind.as_ref()])
}

/// Où chercher les `.desktop` : `XDG_DATA_HOME`, puis `XDG_DATA_DIRS`, comme le veut la norme.
fn applications() -> Vec<PathBuf> {
    let home = std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| crate::paths::home().join(".local/share"));
    let dirs = std::env::var("XDG_DATA_DIRS").ok().filter(|v| !v.is_empty()).unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    std::iter::once(home).chain(dirs.split(':').filter(|d| d.starts_with('/')).map(PathBuf::from)).map(|d| d.join("applications")).collect()
}

/// La ligne `Exec` du fichier : `org.kde.okular.desktop` se cherche aussi en `org/kde/okular.desktop`.
fn exec_line(id: &str) -> Option<String> {
    let nested = id.replace('-', "/");
    let file = applications().into_iter().flat_map(|d| [d.join(id), d.join(&nested)]).find(|p| p.is_file())?;
    let text = std::fs::read_to_string(file).ok()?;
    let mut in_entry = false;
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') { in_entry = line == "[Desktop Entry]"; continue }
        if in_entry && let Some(v) = line.strip_prefix("Exec=") { return Some(v.to_owned()) }
    }
    None
}

/// Les mots d'une ligne `Exec`, guillemets et échappements retirés.
fn words(exec: &str) -> Option<Vec<String>> {
    let (mut out, mut word, mut quoted, mut chars) = (vec![], None::<String>, false, exec.chars());
    while let Some(c) = chars.next() {
        match c {
            '"' => { quoted = !quoted; word.get_or_insert_default(); }
            '\\' if quoted => word.get_or_insert_default().push(chars.next()?),
            c if c.is_whitespace() && !quoted => { if let Some(w) = word.take() { out.push(w) } }
            c => word.get_or_insert_default().push(c),
        }
    }
    if quoted { return None }
    out.extend(word);
    Some(out)
}

/// Le lecteur derrière la ligne : le programme lancé, celui que Flatpak lance, ou le nom du fichier.
fn reader(id: &str, exec: &[String]) -> String {
    let base = |w: &str| w.rsplit('/').next().unwrap_or(w).to_lowercase();
    let program = exec.first().map(|w| base(w)).unwrap_or_default();
    if program == "flatpak" {
        if let Some(c) = exec.iter().find_map(|w| w.strip_prefix("--command=")) { return base(c) }
        return id.trim_end_matches(".desktop").rsplit('.').next().unwrap_or_default().to_lowercase();
    }
    if program.is_empty() { id.trim_end_matches(".desktop").rsplit('.').next().unwrap_or_default().to_lowercase() } else { program }
}

/// Les lecteurs qui savent s'ouvrir à un endroit. `None` : celui-ci ne sait pas, ou n'est pas connu.
fn at_place(id: &str, path: &Path, page: Option<u32>, time: Option<u32>) -> Option<Vec<OsString>> {
    let exec = exec_line(id).and_then(|e| words(&e)).filter(|w| !w.is_empty());
    let program = reader(id, exec.as_deref().unwrap_or_default());
    let extra: Vec<String> = if let Some(t) = time {
        match program.as_str() {
            "mpv" => vec![format!("--start={t}")],
            "vlc" => vec![format!("--start-time={t}")],
            // Une fenêtre à part : sinon le fichier remplace ce que Celluloid lit déjà.
            "celluloid" => vec!["--new-window".into(), format!("--mpv-start={t}")],
            _ => return None,
        }
    } else {
        let page = page?;
        match program.as_str() {
            "okular" | "sioyek" => vec!["--page".into(), page.to_string()],
            "evince" | "papers" | "xreader" | "atril" => vec![format!("--page-index={page}")],
            p if p.starts_with("zathura") => vec![format!("--page={page}")],
            // Un navigateur lit un PDF à la page demandée, pas un autre document.
            p if BROWSERS.contains(&p) && path.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf")) => {
                let url = file_url(path) + &format!("#page={page}");
                return Some(match exec { Some(e) => fill(&e, &[], &url), None => vec![p.into(), url.into()] });
            }
            _ => return None,
        }
    };
    let target = path.to_string_lossy();
    Some(match exec {
        Some(e) => fill(&e, &extra, &target),
        None => std::iter::once(program).chain(extra).map(OsString::from).chain([path.into()]).collect(),
    })
}

/// La ligne `Exec`, le document à la place de son code (`%f`, `%U`…), précédé de ce qui le place.
/// Chez Flatpak, le document est entre `@@u` et `@@`, et ce qui le place juste avant.
fn fill(exec: &[String], extra: &[String], target: &str) -> Vec<OsString> {
    let mut out: Vec<OsString> = vec![];
    let mut placed = false;
    for (i, w) in exec.iter().enumerate() {
        match w.as_str() {
            "@@u" | "@@f" | "@@" if !placed && exec.get(i + 1).is_some_and(|n| n.starts_with('%')) => { out.extend(extra.iter().map(OsString::from)); placed = true; out.push(w.into()); }
            "%f" | "%F" | "%u" | "%U" => {
                if !placed {
                    // Après un `--`, tout est un nom de fichier : ce qui place le document va devant.
                    let end = out.last().is_some_and(|l| l == "--").then(|| out.pop()).flatten();
                    out.extend(extra.iter().map(OsString::from).chain(end));
                    placed = true;
                }
                out.push(target.into());
            }
            "%i" | "%c" | "%k" => {}
            w => out.push(w.replace("%%", "%").into()),
        }
    }
    if !placed { out.extend(extra.iter().map(OsString::from)); out.push(target.into()); }
    out
}

const BROWSERS: &[&str] = &["google-chrome-stable", "google-chrome", "chromium", "chromium-browser", "brave", "brave-browser", "firefox", "firefox-esr",
    "librewolf", "microsoft-edge-stable", "vivaldi-stable", "chrome"];

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn a_la_page_dans_une_application_du_mac() {
        let app = |id: &str| crate::macos::Application { id: id.into(), bundle: "/Applications/L.app".into(), program: "/Applications/L.app/Contents/MacOS/L".into() };
        let said = |id: &str, running, path: &str, page, time| mac_at_place(&app(id), running, Path::new(path), page, time)
            .map(|c| c.into_iter().map(|w| w.into_string().unwrap()).collect::<Vec<_>>());
        let url = "file:///d/l%27%C3%A9t%C3%A9.pdf#page=3";
        assert_eq!(said("com.google.Chrome", false, "/d/l'été.pdf", Some(3), None).unwrap(), ["open", "-a", "/Applications/L.app", "--args", url]);
        assert_eq!(said("com.google.Chrome", true, "/d/l'été.pdf", Some(3), None).unwrap(), ["/Applications/L.app/Contents/MacOS/L", url]);
        assert_eq!(said("net.sourceforge.skim-app.skim", true, "/d/a.PDF", Some(3), None).unwrap(), ["open", "skim:///d/a.PDF#page=3"]);
        assert_eq!(said("org.videolan.vlc", true, "/d/a.mp3", None, Some(90)).unwrap(),
                   ["open", "-na", "/Applications/L.app", "--args", "--start-time=90", "/d/a.mp3"]);
        // Aperçu, Safari, un livre EPUB, un iina sans son outil : le document s'ouvre, sans plus.
        for (id, path) in [("com.apple.Preview", "/d/a.pdf"), ("com.apple.Safari", "/d/a.pdf"), ("com.google.Chrome", "/d/a.epub")] {
            assert_eq!(said(id, false, path, Some(3), None), None, "{id}");
        }
        assert_eq!(said("com.colliderli.iina", false, "/d/a.mp3", None, Some(90)), None);
        assert_eq!(reveal(Path::new("/d/a.pdf")), ["open", "-R", "/d/a.pdf"]);
        assert_eq!(command(Path::new("/d/a.pdf"), None, None), ["open", "/d/a.pdf"]);
    }

    #[test]
    fn la_ligne_exec_se_remplit() {
        let w = |s: &str| words(s).unwrap();
        assert_eq!(w(r#"okular %U"#), ["okular", "%U"]);
        assert_eq!(w(r#""/opt/My Reader/bin" --x "a\"b" %f"#), ["/opt/My Reader/bin", "--x", "a\"b", "%f"]);
        assert_eq!(words(r#"a "b"#), None);
        let e = w("/usr/bin/flatpak run --branch=stable --arch=x86_64 --command=evince --file-forwarding org.gnome.Evince @@u %U @@");
        assert_eq!(reader("org.gnome.Evince.desktop", &e), "evince");
        let filled: Vec<String> = fill(&e, &["--page-index=3".into()], "/d/x.pdf").into_iter().map(|o| o.into_string().unwrap()).collect();
        assert_eq!(filled[filled.len() - 5..], ["org.gnome.Evince", "--page-index=3", "@@u", "/d/x.pdf", "@@"]);
        let filled: Vec<String> = fill(&w("zathura --fork %U %i"), &["--page=7".into()], "/d/x.pdf").into_iter().map(|o| o.into_string().unwrap()).collect();
        assert_eq!(filled, ["zathura", "--fork", "--page=7", "/d/x.pdf"]);
        let filled: Vec<String> = fill(&w("mpv --player-operation-mode=pseudo-gui -- %U"), &["--start=90".into()], "/d/x.mp3").into_iter()
            .map(|o| o.into_string().unwrap()).collect();
        assert_eq!(filled, ["mpv", "--player-operation-mode=pseudo-gui", "--start=90", "--", "/d/x.mp3"]);
        assert_eq!(reader("okularApplication_pdf.desktop", &w("okular %U")), "okular");
        assert_eq!(reader("org.pwmt.zathura-pdf-mupdf.desktop", &[]), "zathura-pdf-mupdf");
        assert_eq!(reader("io.github.celluloid_player.Celluloid.desktop", &w("celluloid %U")), "celluloid");
        let filled: Vec<String> = fill(&w("celluloid %U"), &["--new-window".into(), "--mpv-start=641".into()], "/x/cours.m4a").into_iter()
            .map(|o| o.into_string().unwrap()).collect();
        assert_eq!(filled, ["celluloid", "--new-window", "--mpv-start=641", "/x/cours.m4a"]);
    }
}
