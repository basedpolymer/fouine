use super::*;
use std::os::unix::fs::PermissionsExt;

struct Home { dir: tempfile::TempDir }

impl Home {
    fn new() -> Self { Self { dir: tempfile::tempdir().unwrap() } }
    fn path(&self, rel: &str) -> PathBuf { self.dir.path().join(rel) }
    fn mkdir(&self, rel: &str) -> PathBuf { let p = self.path(rel); fs::create_dir_all(&p).unwrap(); p }
    fn put(&self, rel: &str, text: &str) { let p = self.path(rel); fs::create_dir_all(p.parent().unwrap()).unwrap(); fs::write(p, text).unwrap(); }
    fn read(&self, rel: &str) -> String { fs::read_to_string(self.path(rel)).unwrap() }
    fn places(&self) -> Places {
        Places { home: self.dir.path().into(), config: self.path(".config"), codex: self.path(".codex"), claude: None }
    }
    /// Une fausse commande `claude` : `mcp get` répond si une entrée a été ajoutée, et chaque
    /// appel est noté.
    fn claude(&self) -> PathBuf {
        let p = self.path("bin/claude");
        let log = self.path("claude.log");
        let state = self.path("claude.entry");
        self.put("bin/claude", &format!(r#"#!/bin/sh
echo "$*" >> '{log}'
case "$2" in
  get) [ -f '{state}' ] || {{ echo 'No MCP server named "fouine".' >&2; exit 1; }}
       echo 'fouine:'; echo '  Scope: User config (available in all your projects)'; echo '  Status: ✔ Connected'
       echo "  Command: $(head -1 '{state}')"; echo "  Args: $(tail -1 '{state}')";;
  add) shift 6; echo "$1" > '{state}'; shift; echo "$*" >> '{state}';;
  remove) rm -f '{state}';;
esac
"#, log = log.display(), state = state.display()));
        fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
        p
    }
}

fn only(folders: &[String]) -> Wanted<'_> { Wanted { folders, images: None } }

fn entry(home: &Home, rel: &str) -> Value { serde_json::from_str::<Value>(&home.read(rel)).unwrap()["mcpServers"]["fouine"].clone() }

#[test]
fn le_json_d_un_client_garde_le_reste() {
    let h = Home::new();
    h.put(".cursor/mcp.json", r#"{"theme": "sombre", "mcpServers": {"autre": {"command": "x", "env": {"TOKEN": "secret"}},
                                   "fouine": {"command": "/vieux/fouine", "args": ["mcp"], "env": {"FOUINE_DB": "/a.db"}}}}"#);
    let r = install(Some(Client::Cursor), &h.places(), "/bin/fouine", only(&[]), false);
    assert_eq!((r[0].outcome, r[0].reason.as_str()), (Outcome::Installed, format!("installed in {}", h.path(".cursor/mcp.json").display()).as_str()));
    let all: Value = serde_json::from_str(&h.read(".cursor/mcp.json")).unwrap();
    assert_eq!(all["theme"], "sombre");
    assert_eq!(all["mcpServers"]["autre"]["env"]["TOKEN"], "secret");
    assert_eq!(all["mcpServers"]["fouine"], json!({"command": "/bin/fouine", "args": ["mcp", "--stdio"], "env": {"FOUINE_DB": "/a.db"}}));
    assert!(h.read(".cursor/mcp.json.fouine-bak").contains("/vieux/fouine"));
    // La seule entrée écrite, jamais le fichier fusionné et ses jetons.
    let preview = r[0].preview.as_deref().unwrap();
    assert!(preview.contains("/bin/fouine") && !preview.contains("secret") && !r[0].json().to_string().contains("secret"));
    let written = fs::metadata(h.path(".cursor/mcp.json")).unwrap().modified().unwrap();
    let again = install(Some(Client::Cursor), &h.places(), "/bin/fouine", only(&[]), false);
    assert_eq!((again[0].outcome, again[0].reason.as_str()), (Outcome::Already, "already configured"));
    assert_eq!(fs::metadata(h.path(".cursor/mcp.json")).unwrap().modified().unwrap(), written, "déjà fait : le fichier n'est pas réécrit");
    assert_eq!(again[0].json().as_object().unwrap().keys().collect::<Vec<_>>(), ["client", "status", "path", "reason"]);
}

#[test]
fn un_fichier_vide_est_une_configuration_vide() {
    let h = Home::new();
    h.put(".gemini/config/mcp_config.json", "");
    let seen = || inspect(&h.places()).iter().find(|p| p.client == "antigravity").unwrap().describe();
    assert!(seen().starts_with("not configured"), "{}", seen());
    assert_eq!(install(Some(Client::Antigravity), &h.places(), "/bin/fouine", only(&[]), false)[0].outcome, Outcome::Installed);
    assert_eq!(seen(), "configured (/bin/fouine mcp --stdio)");
}

#[test]
fn json_invalide_dossier_absent_et_essai_a_blanc() {
    let h = Home::new();
    h.put(".cursor/mcp.json", "{ pas du json");
    let r = install(Some(Client::Cursor), &h.places(), "/bin/fouine", only(&[]), false);
    assert_eq!(r[0].outcome, Outcome::Failed);
    assert!(r[0].reason.starts_with("invalid JSON in "));
    assert_eq!(h.read(".cursor/mcp.json"), "{ pas du json");
    assert!(!h.path(".cursor/mcp.json.fouine-bak").exists(), "rien n'est sauvegardé d'un fichier qu'on ne touche pas");
    let skipped = install(Some(Client::Antigravity), &h.places(), "/bin/fouine", only(&[]), false);
    assert_eq!((skipped[0].outcome, skipped[0].reason.as_str()), (Outcome::Skipped, "Antigravity is not installed"));
    let desktop = install(Some(Client::ClaudeDesktop), &h.places(), "/bin/fouine", only(&[]), false);
    assert_eq!((desktop[0].outcome, desktop[0].reason.as_str()), (Outcome::Skipped, "Claude Desktop is not installed"));
    h.mkdir(".gemini/config");
    let dry = install(Some(Client::Antigravity), &h.places(), "/bin/fouine", only(&[]), true);
    assert_eq!(dry[0].outcome, Outcome::DryRun);
    assert!(!h.path(".gemini/config/mcp_config.json").exists());
    assert!(dry[0].preview.as_deref().unwrap().contains("\"fouine\""));
}

#[test]
fn le_perimetre_s_ecrit_et_se_garde() {
    assert_eq!(server_args(&[], false, false), ["mcp", "--stdio"]);
    assert_eq!(server_args(&["Livres".into(), "M2SU".into()], true, false), ["mcp", "--stdio", "--folders", "Livres,M2SU", "--links"]);
    let args = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert_eq!(folders_in_args(&args(&["mcp", "--stdio", "--folders", "Livres, M2SU"])), Some(vec!["Livres".into(), "M2SU".into()]));
    assert_eq!(folders_in_args(&args(&["mcp", "--stdio"])), None);
    assert_eq!(folders_in_args(&args(&["mcp", "--folders"])), None);
    let h = Home::new();
    h.mkdir(".config/Claude");
    install(Some(Client::ClaudeDesktop), &h.places(), "/bin/fouine", only(&["Livres".into()]), false);
    let rel = ".config/Claude/claude_desktop_config.json";
    assert_eq!(entry(&h, rel)["args"], json!(["mcp", "--stdio", "--folders", "Livres", "--links"]));
    // Une réinstallation sans `--folders`, ailleurs : le périmètre reste.
    let r = install(Some(Client::ClaudeDesktop), &h.places(), "/nouveau/fouine", only(&[]), false);
    assert_eq!(r[0].outcome, Outcome::Installed);
    assert_eq!(entry(&h, rel), json!({"command": "/nouveau/fouine", "args": ["mcp", "--stdio", "--folders", "Livres", "--links"]}));
    let same = install(Some(Client::ClaudeDesktop), &h.places(), "/nouveau/fouine", only(&[]), false);
    assert_eq!(same[0].reason, "already configured (serving Livres)");
}

#[test]
fn un_lien_symbolique_est_suivi_et_les_droits_gardes() {
    let h = Home::new();
    h.put("dotfiles/mcp.json", r#"{"mcpServers": {}}"#);
    fs::set_permissions(h.path("dotfiles/mcp.json"), fs::Permissions::from_mode(0o600)).unwrap();
    h.mkdir(".cursor");
    std::os::unix::fs::symlink(h.path("dotfiles/mcp.json"), h.path(".cursor/mcp.json")).unwrap();
    install(Some(Client::Cursor), &h.places(), "/bin/fouine", only(&[]), false);
    assert!(fs::symlink_metadata(h.path(".cursor/mcp.json")).unwrap().file_type().is_symlink());
    assert!(h.read("dotfiles/mcp.json").contains("/bin/fouine"));
    assert_eq!(fs::metadata(h.path("dotfiles/mcp.json")).unwrap().permissions().mode() & 0o777, 0o600);
}

#[test]
fn codex_ne_touche_que_sa_table() {
    let h = Home::new();
    assert_eq!(install(Some(Client::Codex), &h.places(), "/bin/fouine", only(&[]), false)[0].outcome, Outcome::Skipped);
    h.mkdir(".codex");
    let r = install(Some(Client::Codex), &h.places(), "/bin/fouine", only(&[]), false);
    assert_eq!((r[0].outcome, h.read(".codex/config.toml")), (Outcome::Installed, codex_block("/bin/fouine", &server_args(&[], false, false))));
    let before = "model = \"o4\"\n\n[mcp_servers.autre]\ncommand = \"x\"\n\n[mcp_servers.fouine]\ncommand = \"/vieux\"\nargs = [\"mcp\"]\n\n[mcp_servers.fouine.env]\nFOUINE_DB = \"/a.db\"\n\n[profils]\nx = 1\n";
    h.put(".codex/config.toml", before);
    install(Some(Client::Codex), &h.places(), "/bin/fouine", only(&["Livres".into()]), false);
    assert_eq!(h.read(".codex/config.toml"), before.replace("command = \"/vieux\"\nargs = [\"mcp\"]",
        "command = \"/bin/fouine\"\nargs = [\"mcp\", \"--stdio\", \"--folders\", \"Livres\"]"));
    let again = install(Some(Client::Codex), &h.places(), "/bin/fouine", only(&[]), true);
    assert_eq!((again[0].outcome, again[0].reason.as_str()), (Outcome::Already, "already configured (serving Livres)"));
    h.put(".codex/config.toml", "model = \"o4\"");
    let dry = install(Some(Client::Codex), &h.places(), "/bin/fouine", only(&[]), true);
    assert_eq!((dry[0].outcome, h.read(".codex/config.toml")), (Outcome::DryRun, "model = \"o4\"".into()));
    install(Some(Client::Codex), &h.places(), "/bin/fouine", only(&[]), false);
    assert!(h.read(".codex/config.toml").starts_with("model = \"o4\"\n\n[mcp_servers.fouine]\n"));
    h.put(".codex/config.toml", "mcp_servers = { autre = { command = \"x\" } }\n");
    let inline = install(Some(Client::Codex), &h.places(), "/bin/fouine", only(&[]), false);
    assert!(inline[0].outcome == Outcome::Failed && inline[0].reason.starts_with("mcp_servers is an inline table in "));
    assert_eq!(toml_string("a\"b\\c\nd"), r#""a\"b\\c\nd""#);
    assert_eq!(toml_unquote(r#""a\"b\\c""#).as_deref(), Some("a\"b\\c"));
}

#[test]
fn antigravity_prend_le_dossier_partage_puis_l_ancien() {
    let h = Home::new();
    assert_eq!(h.places().antigravity(), h.path(".gemini/config"));
    h.mkdir(".gemini/antigravity");
    assert_eq!(h.places().antigravity(), h.path(".gemini/antigravity"));
    h.mkdir(".gemini/config");
    assert_eq!(h.places().antigravity(), h.path(".gemini/config"));
    // L'entrée garde le `disabled` qu'Antigravity écrit lui-même.
    h.put(".gemini/config/mcp_config.json", r#"{"mcpServers": {"fouine": {"command": "/x", "args": [], "disabled": false}}}"#);
    let all = install(None, &h.places(), "/bin/fouine", only(&[]), false);
    assert_eq!(all.iter().map(|r| r.client).collect::<Vec<_>>(), ["claude-desktop", "claude-code", "cursor", "codex", "antigravity"]);
    assert_eq!(entry(&h, ".gemini/config/mcp_config.json")["disabled"], false);
    assert_eq!(all[1].outcome, Outcome::Skipped);
    assert!(all[1].reason.starts_with("claude CLI not found on PATH — run manually: claude mcp add --scope user fouine -- /bin/fouine mcp --stdio"));
}

#[test]
fn claude_code_par_sa_commande() {
    let h = Home::new();
    let places = Places { claude: Some(h.claude()), ..h.places() };
    let dry = install(Some(Client::ClaudeCode), &places, "/bin/fouine", only(&[]), true);
    assert_eq!((dry[0].outcome, dry[0].reason.as_str()), (Outcome::DryRun, "would run: claude mcp add --scope user fouine -- /bin/fouine mcp --stdio"));
    assert!(!h.path("claude.entry").exists());
    let r = install(Some(Client::ClaudeCode), &places, "/bin/fouine", only(&[]), false);
    assert_eq!((r[0].outcome, r[0].reason.as_str()), (Outcome::Installed, "configured via claude mcp add"));
    assert!(h.read("claude.log").contains("mcp add --scope user fouine -- /bin/fouine mcp --stdio\n"));
    assert_eq!(install(Some(Client::ClaudeCode), &places, "/bin/fouine", only(&[]), false)[0].outcome, Outcome::Already);
    // Un autre chemin : l'entrée est remplacée, et le périmètre déjà écrit reste.
    install(Some(Client::ClaudeCode), &places, "/bin/fouine", only(&["Livres".into()]), false);
    let moved = install(Some(Client::ClaudeCode), &places, "/autre/fouine", only(&[]), false);
    assert_eq!(moved[0].outcome, Outcome::Installed);
    assert!(h.read("claude.log").ends_with("mcp remove --scope user fouine\nmcp add --scope user fouine -- /autre/fouine mcp --stdio --folders Livres\n"));
    let status = inspect(&places);
    let code = status.iter().find(|p| p.client == "claude-code").unwrap();
    assert_eq!(code.describe(), "configured · Scope: User config (available in all your projects) · Command: /autre/fouine · Args: mcp --stdio --folders Livres");
}

#[test]
fn l_etat_de_chaque_client_sans_rien_ecrire() {
    let h = Home::new();
    h.mkdir(".config/Claude/Claude Extensions/ant.dir.fouine");
    h.put(".config/Claude/Claude Extensions/ant.dir.fouine/manifest.json", r#"{"version": "1.2.0"}"#);
    h.put(".config/Claude/Claude Extensions Settings/ant.dir.fouine.json", r#"{"isEnabled": false}"#);
    h.put(".cursor/mcp.json", "{ cassé");
    h.put(".codex/config.toml", "[mcp_servers.fouine]\ncommand = \"/bin/fouine\"\nargs = [\"mcp\", \"--stdio\"]\n");
    h.put(".gemini/config/mcp_config.json", r#"{"mcpServers": {"fouine": {"command": "/bin/fouine", "args": ["mcp", "--stdio"], "disabled": true}}}"#);
    let found: Vec<_> = inspect(&h.places()).iter().map(|p| format!("{}: {}", p.client, p.describe())).collect();
    assert_eq!(found, [
        "claude-desktop: not in claude_desktop_config.json",
        "claude-desktop-extension: installed · version 1.2.0, disabled in Claude Desktop",
        "claude-code: not installed",
        &format!("cursor: unreadable · invalid JSON in {}", h.path(".cursor/mcp.json").display()),
        "codex: configured (/bin/fouine mcp --stdio)",
        "antigravity: configured (/bin/fouine mcp --stdio) · disabled in mcp_config.json",
    ]);
    assert_eq!(inspect(&h.places())[4].json(), json!({"client": "codex", "state": "configured", "command": ["/bin/fouine", "mcp", "--stdio"]}));
}

#[test]
fn le_programme_du_path_quand_c_est_celui_ci() {
    let h = Home::new();
    let real = h.path("build/fouine");
    h.put("build/fouine", "");
    fs::set_permissions(&real, fs::Permissions::from_mode(0o755)).unwrap();
    h.mkdir("bin");
    std::os::unix::fs::symlink(&real, h.path("bin/fouine")).unwrap();
    let path = std::env::join_paths(["relatif".into(), h.path("bin")]).unwrap();
    assert_eq!(resolve_binary(&real, Some(&path)), Binary { path: h.path("bin/fouine").to_string_lossy().into(), reason: "on your PATH, survives updates".into() });
    let other = h.path("ailleurs/fouine");
    assert!(resolve_binary(&other, Some(&path)).reason.starts_with("the fouine on your PATH is a different binary: "));
    assert_eq!(resolve_binary(&other, None).reason, "fouine is not on your PATH");
}

/// Permise une fois, l'image d'une page le reste jusqu'à `--no-page-images`, chez chaque client.
#[test]
fn l_image_d_une_page_se_permet_et_se_retire() {
    let h = Home::new();
    for d in [".cursor", ".codex"] { h.mkdir(d); }
    let places = Places { claude: Some(h.claude()), ..h.places() };
    let written = || [h.read(".cursor/mcp.json"), h.read(".codex/config.toml"), h.read("claude.entry")].map(|t| t.contains("--page-images"));
    for (images, expected) in [(None, false), (Some(true), true), (None, true), (Some(false), false)] {
        install(None, &places, "/bin/fouine", Wanted { folders: &[], images }, false);
        assert_eq!(written(), [expected; 3], "{images:?}");
    }
}
