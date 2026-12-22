//! L'onglet « Assistant » (la demande à coller à un assistant), l'onglet « À propos » (version,
//! licences, ce que Fouine contient), et l'auto-diagnostic `fouine-app --self-test`.
use crate::etat::Etat;
use crate::reglages::{aide, titre, trait_};
use crate::planche;
use crate::theme::{self, Theme};
use crate::vue::{bouton, mot};
use fouine_core::{SearchQuery, Store, paths};
use rune::{El, Span, Tx, col, rich, row};
use std::path::Path;

const PAGE_MCP: &str = "https://basedpolymer.eu/fouine/mcp";
pub const SOURCE: &str = "https://github.com/basedpolymer/fouine";

/// La commande `fouine` rangée à côté de ce programme : son nom seul si le `PATH` y mène (un paquet),
/// son chemin sinon ; à défaut, celle du `PATH`.
fn commande() -> String {
    let Some(voisine) = crate::service::programme("fouine") else { return "fouine".into() };
    let dans_le_path = std::env::var_os("PATH").is_some_and(|v| std::env::split_paths(&v).any(|d| meme_fichier(&d.join("fouine"), &voisine)));
    if dans_le_path { "fouine".into() } else { cite(&voisine.to_string_lossy()) }
}
fn meme_fichier(a: &Path, b: &Path) -> bool { a.canonicalize().ok().is_some_and(|a| b.canonicalize().is_ok_and(|b| a == b)) }

/// Un chemin tel qu'un terminal le lit : entre apostrophes s'il le faut.
pub fn cite(chemin: &str) -> String {
    if chemin.chars().all(|c| c.is_alphanumeric() || "/._-+@:".contains(c)) { return chemin.into() }
    format!("'{}'", chemin.replace('\'', "'\\''"))
}

/// Comme `AssistantRequest` : la demande à coller à un assistant pour qu'il installe le serveur MCP.
pub fn demande(cli: &str) -> String {
    t!("Please install the Fouine MCP server so you can search my documents. Run this command (it needs no administrator password):\n\n{command}\n\nIt configures Claude Desktop, Claude Code, Cursor, Codex and Antigravity in one go and skips the clients that are not installed; other servers and settings are kept. Add `--client <name>` to configure a single client (claude-desktop, claude-code, cursor, codex, antigravity), `--dry-run` to preview what would be written, and `--folders <labels>` to serve only some of my folders. If your client is not in that list, `--print` gives the server entry to add to its configuration by hand. Add `--help` for the details.\n\nThe server is read-only: it never changes the index and never hands over my files. Once configured, restart the client so it picks up the server. The full guide, written for assistants: {guide}",
        command = format!("{cli} mcp install"), guide = PAGE_MCP)
}

impl Etat {
    /// Le dossier de l'index, dans le gestionnaire de fichiers.
    pub fn montre_index(&mut self) {
        let _ = rune::reveal_path(paths::database());
    }
}

pub fn assistant(_s: &Etat, t: &Theme) -> El {
    let texte = demande(&commande());
    col().w_full().gap(10.).child(titre(t!("Your AI assistant"), t))
        .child(aide(t!("To use Fouine with your AI assistant (Claude, Codex, Antigravity…), copy this request and paste it to the assistant."), t))
        .child(col().w_full().padding(12.).radius(6.).fill(t.bureau).child(mot(texte.clone(), theme::PETIT, t.encre).wrap_anywhere().w_full().selectable(true)))
        .child(row().gap(8.).child(bouton("copie-demande", t!("Copy the request"), t).on_press(move |s: &mut Etat, tx: &mut Tx| s.copie(texte.clone(), t!("Request copied."), tx))))
        .child(aide(t!("The assistant only reads: it never changes the index. It receives the text of the passages it finds, never your files; an online assistant sends that text to its provider."), t))
        .child(aide(t!("It cannot see your pages, unless you add `--page-images` to the command: the picture of a page it asks for then goes to its provider too."), t))
}

/// Ce que contient Fouine et qu'il faut nommer. Un Mac lit les scans avec ce qu'il a.
const COMPOSANTS: &[(&str, &str)] = &[
    ("Rune", "MIT"), ("SQLite", "public domain"), ("PDFium", "BSD-3-Clause / Apache-2.0"),
    ("New Computer Modern", "GUST Font License"),
    #[cfg(not(target_os = "macos"))] ("ONNX Runtime, Dawn", "MIT / BSD-3-Clause"),
    #[cfg(not(target_os = "macos"))] ("oar-ocr, PP-OCRv6", "Apache-2.0"),
    ("transcribe.cpp, ggml", "MIT"), ("Cohere Transcribe 2", "Apache-2.0"),
];

/// Le pseudonyme : ce que Fouine livre ne porte pas de nom réel.
pub const COPYRIGHT: &str = "Copyright © 2026 basedpolymer";

pub fn onglet(s: &Etat, t: &Theme) -> El {
    let lignes = COMPOSANTS.iter().map(|(n, l)| row().w_full().gap(10.).child(mot(*n, theme::PETIT, t.encre).grow(1.)).child(mot(*l, theme::PETIT, t.doux)));
    // Le colophon de la Planche : filet, nom, filet fin, la figure à l'encre pleine, trois lignes, filet.
    let ligne = |texte: String| { let latin = texte.find(planche::LATIN).map(|i| Span::new(i, i + planche::LATIN.len()).italic()).into_iter().collect(); rich(texte, latin).font(theme::LEGENDE).color(t.doux) };
    let colophon = col().key("colophon").w_full().max_w(460.).self_center().items_center().gap(12.).py(6.)
        .child(planche::filet(true, t)).child(planche::nom(26., t)).child(planche::filet(false, t))
        .child(planche::BONDIT_APLAT.vue(400., t).py(6.))
        .child(col().items_center().gap(1.).child(ligne(t!("Martes foina, version {version}", version = env!("CARGO_PKG_VERSION"))).key("version"))
            .child(ligne(t!("Set in New Computer Modern, printed in one ink.").into())).child(ligne(COPYRIGHT.into())))
        .child(planche::filet(true, t));
    let mut c = col().w_full().gap(10.)
        .child(colophon)
        .child(aide(t!("Fouine reads your documents on this computer and nothing leaves it."), t))
        .child(aide(t!("Source-available licence: you may read, build and modify Fouine for your own use, or to propose a contribution. You may not redistribute it."), t))
        .child(row().gap(8.).flex_wrap()
            .child(bouton("ouvre-guide", t!("Fouine Guide"), t).on_press(|s: &mut Etat, tx: &mut Tx| s.guide(tx)))
            .child(bouton("licence", if s.reg.licence { t!("Hide the licence") } else { t!("Read the licence") }, t).on_press(|s: &mut Etat| s.reg.licence ^= true))
            .child(bouton("source", t!("Source code"), t).on_press(|s: &mut Etat, tx: &mut Tx| s.copie(SOURCE.into(), t!("Address copied."), tx))));
    if s.reg.licence {
        c = c.child(col().w_full().padding(12.).radius(6.).fill(t.bureau).child(mot(include_str!("../../../LICENSE"), theme::PETIT_CODE, t.encre).wrap().w_full().selectable(true)));
    }
    c.child(trait_(t)).child(titre(t!("Third-party components"), t)).children(lignes)
        .child(aide(t!("The command “fouine licenses --full” prints every text."), t))
        .child(trait_(t)).child(titre(t!("Updates"), t))
        .child(aide(if cfg!(target_os = "macos") { t!("A new version is installed by replacing the application. Fouine never checks anything on the network by itself.") } else { t!("On Linux, Fouine is updated with the rest of your system, by the package that installed it. It never checks anything on the network by itself.") }, t))
        .child(trait_(t)).child(titre(t!("Checking the installation"), t))
        .child(aide(t!("“{command} --self-test” checks, from a terminal, that the index opens, that a search answers and that every program Fouine needs is in place.", command = moi()), t))
}

/// Ce programme, tel qu'on le tape : un Mac n'en met pas dans le `PATH`.
fn moi() -> String {
    if cfg!(target_os = "macos") { std::env::current_exe().map_or_else(|_| "Fouine".into(), |p| cite(&p.to_string_lossy())) } else { "fouine-app".into() }
}

// L'auto-diagnostic

#[cfg(not(target_os = "macos"))]
fn services_du_bureau() {
    let gdbus = |nom: &str| std::process::Command::new("gdbus").args(["call", "--session", "--dest", "org.freedesktop.DBus", "--object-path", "/org/freedesktop/DBus",
        "--method", "org.freedesktop.DBus.NameHasOwner", nom]).output().ok().is_some_and(|o| String::from_utf8_lossy(&o.stdout).contains("true"));
    println!("note  — notification service: {}", if gdbus("org.freedesktop.Notifications") { "answers" } else { "absent" });
    println!("note  — system tray host: {}", if gdbus("org.kde.StatusNotifierWatcher") { "answers" } else { "absent" });
}

/// `fouine-app --self-test [requête]` : sans fenêtre, en anglais, pour un rapport d'anomalie.
/// Rend le nombre d'échecs.
pub fn diagnostic(requete: &str) -> usize {
    let mut echecs = 0;
    let mut verifie = |ok: bool, quoi: &str, detail: String| {
        println!("{}  — {quoi}{}", if ok { "ok  " } else { "FAIL" }, if detail.is_empty() { String::new() } else { format!(" ({detail})") });
        if !ok { echecs += 1; }
    };
    let base = paths::database();
    println!("fouine-app {} — self-test · database: {}", env!("CARGO_PKG_VERSION"), base.display());
    for (nom, utile) in [("fouine", "the command"), ("fouined", "automatic index updates"), ("fouine-ocr", "reading scanned pages"), ("fouine-speech", "writing down speech")] {
        let p = crate::service::programme(nom);
        verifie(p.is_some(), &format!("{nom}, for {utile}"), p.map(|p| p.display().to_string()).unwrap_or_default());
    }
    let pdfium = fouine_extract::pdfium();
    verifie(pdfium.is_ok(), "PDFium loads, to draw PDF pages", pdfium.err().map(|e| e.to_string()).unwrap_or_default());
    let dir = fouine_engine::models::dir();
    for m in fouine_engine::models::ALL { println!("note  — model {}: {}", m.name, if m.installed(&dir) { "installed" } else { "not installed" }); }
    #[cfg(target_os = "macos")]
    println!("note  — notifications: {}", if rune_notify::available() { "available" } else { "need the application bundle" });
    #[cfg(not(target_os = "macos"))]
    services_du_bureau();
    if !base.exists() { println!("FAIL  — no index at {}", base.display()); return echecs + 1 }
    let store = match Store::open(&base) {
        Ok(s) => s,
        Err(e) => { println!("FAIL  — opening the database: {e}"); return echecs + 1 }
    };
    let st = store.stats();
    verifie(st.as_ref().is_ok_and(|s| s.pages_indexed > 0), "index is not empty", st.map(|s| format!("{} docs, {} pages", s.docs_total, s.pages_indexed)).unwrap_or_else(|e| e.to_string()));
    let r = fouine_core::query(requete).map_err(|e| e.to_string()).and_then(|q: SearchQuery| store.search(&SearchQuery { limit: 10, ..q }).map_err(|e| e.to_string()));
    match r {
        Ok(r) => {
            verifie(!r.hits.is_empty(), &format!("search “{requete}”"), format!("{} pages / {} docs", r.total_pages, r.total_docs));
            for h in r.hits.iter().take(3) { println!("        · {} p.{}", h.path.rsplit('/').next().unwrap_or(""), h.page); }
        }
        Err(e) => verifie(false, &format!("search “{requete}”"), e),
    }
    println!("{}", if echecs == 0 { "SELF-TEST: everything passes.".to_owned() } else { format!("SELF-TEST: {echecs} failure(s).") });
    echecs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn la_demande_porte_la_commande_et_les_clients() {
        let d = demande("/usr/bin/fouine");
        assert!(d.contains("\n\n/usr/bin/fouine mcp install\n\n"), "{d}");
        for x in ["Claude Desktop", "Claude Code", "Cursor", "Codex", "Antigravity", "--client", "--dry-run", "--folders", "--print", "--help", PAGE_MCP] {
            assert!(d.contains(x), "manque « {x} »");
        }
    }

    #[test]
    fn un_chemin_se_cite_s_il_le_faut() {
        assert_eq!(cite("/usr/bin/fouine"), "/usr/bin/fouine");
        assert_eq!(cite("/home/m/Mes applis/fouine"), "'/home/m/Mes applis/fouine'");
        assert_eq!(cite("/tmp/l'app/fouine"), "'/tmp/l'\\''app/fouine'");
    }
}
