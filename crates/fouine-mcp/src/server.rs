//! Le serveur : une ligne lue, une réponse écrite, jusqu'à la fin de l'entrée.
//!
//! Deux révisions de MCP dans le même processus, et la première requête décide : `initialize`
//! ouvre l'époque legacy (2024-11-05 à 2025-11-25, avec `ping`), `server/discover` ou un
//! `_meta` moderne ouvre la révision 2026-07-28, sans état. Aucun des deux clients visés ne
//! parle la seconde par défaut aujourd'hui, et la première sera retirée un jour.
use crate::index::{Index, describe};
use crate::protocol::{self, Era, Parsed, Request, RpcError, ServerInfo, ToolResult};
use crate::tools;
use crate::wire::{self, Level, Line, Lines, Log};
use serde_json::{Map, Value};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub struct Options {
    pub database: PathBuf,
    pub log: Level,
    /// Délai des caches : version du schéma, nouvelle tentative d'ouverture, état de l'index,
    /// sonde du démon. Les essais le mettent à zéro pour voir une bascule sans attendre.
    pub ttl: Duration,
    /// Les racines servies, par étiquette ; vide = tout l'index.
    pub folders: Vec<String>,
    /// Un lien `fouine://` par document, pour un client qui l'affiche cliquable.
    pub links: bool,
    /// Le programme qui dessine une page (`fouine __read`) ; `None` : l'outil de l'image n'existe pas.
    pub page_images: Option<PathBuf>,
    /// Le fichier du service de `fouined` (unité systemd, LaunchAgent), s'il est installé là ; `None` : ne pas regarder.
    pub service_unit: Option<PathBuf>,
    pub version: String,
}

impl Options {
    pub fn new(database: PathBuf) -> Self {
        Self { database, log: Level::Info, ttl: Duration::from_secs(60), folders: vec![], links: false, page_images: None, service_unit: None,
               version: env!("CARGO_PKG_VERSION").into() }
    }
}

pub struct Server {
    pub(crate) opts: Options,
    pub(crate) log: Log,
    pub(crate) index: Index,
    info: ServerInfo,
    era: Option<Era>,
    schema: Option<(Option<String>, Instant)>,
    pub(crate) status: Option<(Map<String, Value>, Instant)>,
    pub(crate) agent: Option<(Value, Instant)>,
}

impl Server {
    pub fn new(opts: Options) -> Self {
        let index = Index::new(opts.database.clone(), opts.ttl, opts.folders.clone());
        let info = ServerInfo { name: "fouine".into(), title: "Fouine".into(), version: opts.version.clone() };
        Self { log: Log { level: opts.log }, index, info, era: None, schema: None, status: None, agent: None, opts }
    }

    /// Version, index, schéma : la ligne qu'on demandera quand « le serveur n'apparaît pas ».
    /// C'est aussi la première tentative d'ouverture ; son échec ne coûte rien au service.
    pub fn log_startup(&self) {
        let mut fields = vec!["start".to_owned(), format!("fouine/{}", self.opts.version), self.opts.database.to_string_lossy().into_owned()];
        if !self.opts.folders.is_empty() { fields.push(format!("folders={}", self.opts.folders.join(","))); }
        if self.opts.links { fields.push("links".into()); }
        if self.images() { fields.push("page-images".into()); }
        match self.index.store().and_then(|s| s.schema_version()) {
            Ok(v) => fields.push(format!("schema=v{}", v.map_or("?".into(), |v| v.to_string()))),
            Err(e) => { fields.push("schema=?".into()); fields.push(describe(&e)); }
        }
        self.log.note(Level::Info, &fields.iter().map(String::as_str).collect::<Vec<_>>());
    }

    /// Lit, répond, jusqu'à la fin de l'entrée.
    pub fn serve(&mut self, input: impl Read, mut output: impl Write) {
        let mut lines = Lines::new(input, wire::MAX_LINE_BYTES);
        loop {
            match lines.next_line() {
                Line::End => { self.log.note(Level::Info, &["stdin-closed", "-", "-", "0"]); return }
                Line::Oversized(n) => {
                    let e = RpcError::parse(&format!("message of {n} bytes exceeds the line limit"));
                    wire::send(&mut output, &protocol::encode(&protocol::failure(None, &e)));
                }
                Line::Data(line) => if let Some(r) = self.handle(&line) { wire::send(&mut output, &r) },
            }
        }
    }

    /// La réponse à une ligne, ou rien (notification, ligne blanche).
    pub fn handle(&mut self, line: &[u8]) -> Option<String> {
        let started = Instant::now();
        let ms = || started.elapsed().as_secs_f64() * 1000.0;
        match protocol::parse(line) {
            Parsed::Blank => None,
            Parsed::Malformed(id, e) => {
                let out = protocol::encode(&protocol::failure(id.as_ref(), &e));
                self.log.request("?", None, ms(), out.len());
                Some(out)
            }
            Parsed::Request(r) => {
                let Some(reply) = self.dispatch(&r) else {
                    self.log.note(Level::Debug, &["notification", &r.method, "0", "0"]);
                    return None;
                };
                let out = protocol::encode(&reply);
                self.log.request(&r.method, r.params.get("name").and_then(Value::as_str), ms(), out.len());
                Some(out)
            }
        }
    }

    fn era(&self, r: &Request) -> Era {
        if r.meta_version().is_some() || r.method == "server/discover" { return Era::Modern }
        self.era.clone().unwrap_or_else(|| Era::Legacy(protocol::PREFERRED_LEGACY.into()))
    }

    fn settle(&mut self, era: &Era, method: &str) {
        if self.era.is_some() { return }
        self.era = Some(era.clone());
        match era {
            Era::Legacy(v) => self.log.note(Level::Debug, &["era-legacy", method, v, "0"]),
            Era::Modern => self.log.note(Level::Debug, &["era-modern", method, protocol::MODERN, "0"]),
        }
    }

    fn dispatch(&mut self, r: &Request) -> Option<Value> {
        // La spec interdit de répondre à une notification, même par une erreur ;
        // `notifications/cancelled` n'a rien à annuler : une requête à la fois.
        if r.is_notification() { return None }
        let id = r.id.as_ref();
        let era = self.era(r);
        self.settle(&era, &r.method);
        // En 2026-07-28, `_meta` remplace la poignée de main : une requête qui l'omet est
        // malformée, et le dire vaut mieux que choisir une version à la place du client.
        if era == Era::Modern && r.method != "server/discover" {
            match r.meta_version() {
                None => return Some(protocol::failure(id, &RpcError::invalid_params(&format!(
                    "this connection is in the {} era (it opened with server/discover): every request must carry params._meta[\"{}\"]",
                    protocol::MODERN, protocol::VERSION_KEY)))),
                Some(v) if v != protocol::MODERN => return Some(protocol::failure(id, &RpcError::unsupported_version(v))),
                _ => {}
            }
        }
        let ok = |result| Some(protocol::success(id, result));
        match r.method.as_str() {
            "initialize" => {
                if era == Era::Modern {
                    return Some(protocol::failure(id, &RpcError::method_not_found("initialize",
                        Some(&format!("initialize was removed in {} — use server/discover", protocol::MODERN)))));
                }
                let asked = r.params.get("protocolVersion").and_then(Value::as_str).unwrap_or("");
                // Une révision inconnue retombe sur la préférée : refuser rendrait le serveur invisible.
                let served = if protocol::LEGACY.contains(&asked) { asked } else { protocol::PREFERRED_LEGACY };
                self.era = Some(Era::Legacy(served.into()));
                ok(protocol::initialize(served, &self.info, &tools::instructions(self.images())))
            }
            "server/discover" => ok(protocol::discover(&self.info, &tools::instructions(self.images()))),
            "ping" if era == Era::Modern => Some(protocol::failure(id, &RpcError::method_not_found("ping",
                Some(&format!("ping was removed in {}", protocol::MODERN))))),
            "ping" => ok(Value::Object(Map::new())),
            "tools/list" => ok(protocol::list("tools", tools::descriptors(self.opts.links, self.images()), &era, &self.info)),
            // Une liste vide plutôt que -32601 : des clients stricts avertiraient d'un protocole incomplet.
            "resources/list" => ok(protocol::list("resources", vec![], &era, &self.info)),
            "prompts/list" => ok(protocol::list("prompts", vec![], &era, &self.info)),
            "tools/call" => Some(match self.call(r) {
                Ok(result) => protocol::success(id, protocol::call_tool(&result, &era, &self.info)),
                Err(e) => protocol::failure(id, &e),
            }),
            m => Some(protocol::failure(id, &RpcError::method_not_found(m, None))),
        }
    }

    fn images(&self) -> bool { self.opts.page_images.is_some() }

    fn call(&mut self, r: &Request) -> Result<ToolResult, RpcError> {
        let Some(name) = r.params.get("name").and_then(Value::as_str).filter(|n| !n.is_empty()) else {
            return Err(RpcError::invalid_params("tools/call requires a tool name"));
        };
        let empty = Map::new();
        let args = match r.params.get("arguments") {
            None | Some(Value::Null) => &empty,
            Some(Value::Object(a)) => a,
            Some(_) => return Err(RpcError::invalid_params("tools/call arguments must be an object")),
        };
        let Some(schema) = tools::input_schema(name).filter(|_| tools::names(self.images()).contains(&name)) else {
            return Err(RpcError::invalid_params(&format!("unknown tool \"{name}\" — this server exposes: {}", tools::names(self.images()).join(", "))));
        };
        // Un index illisible, d'un autre schéma ou hors périmètre se dit par une erreur d'OUTIL :
        // `initialize` et `tools/list` continuent de répondre, et le modèle lit le geste à faire.
        if let Some(refusal) = self.preflight() { return Ok(ToolResult::failure(refusal)) }
        // Un argument refusé aussi (révision 2025-11-25) : le modèle le lit et se corrige, là où
        // plusieurs clients gardent une erreur JSON-RPC pour eux.
        let called = protocol::validate(args, &schema, name).and_then(|args| match name {
            tools::SEARCH => self.search(&args),
            tools::READ_PAGE => Ok(self.read_page(&args)),
            tools::CONTENTS => self.table_of_contents(&args),
            tools::READ_PAGES => self.read_pages(&args),
            tools::PAGE_IMAGE => Ok(self.page_image(&args)),
            tools::LIST_DOCUMENTS => self.list_documents(&args),
            _ => Ok(self.status_tool(&args)),
        });
        Ok(called.unwrap_or_else(|e| ToolResult::failure(e.reason())))
    }

    /// L'ouverture d'abord, puis le schéma, puis le périmètre : sans quoi « unknown folder »
    /// serait la seule phrase lue d'un index qu'on n'a même pas pu ouvrir.
    fn preflight(&mut self) -> Option<String> {
        if self.index.refresh() {
            self.log.note(Level::Info, &["reopen", "the index file was replaced", "-", "0"]);
            (self.schema, self.status, self.agent) = (None, None, None);
        }
        if let Err(e) = self.index.store() { return Some(describe(&e)) }
        self.schema_refusal().or_else(|| self.index.scope_refusal())
    }

    /// Le serveur vit des heures ; Fouine peut migrer l'index sous lui. Relu au plus une fois
    /// par délai de cache, et refusé avec la phrase de l'ouverture.
    fn schema_refusal(&mut self) -> Option<String> {
        if let Some((refusal, at)) = &self.schema && at.elapsed() < self.opts.ttl { return refusal.clone() }
        let refusal = match self.index.store().and_then(|s| s.schema_version()) {
            Ok(Some(_)) => None,
            Ok(None) => Some("this database is no longer a readable Fouine index (no schema_version in meta)".to_owned()),
            Err(e) => Some(describe(&e)),
        };
        self.schema = Some((refusal.clone(), Instant::now()));
        refusal
    }
}

/// Le serveur sur l'entrée et la sortie standard. Rend à la fin de l'entrée : le client a fermé.
pub fn run(opts: Options) -> std::io::Result<()> {
    // Avant tout le reste : à partir d'ici, rien d'autre que le protocole n'atteint stdout.
    let output = wire::guard_stdout()?;
    let mut server = Server::new(opts);
    let log = server.log;
    // Un client arrête son serveur par un signal : une ligne au journal, puis la sortie.
    let mut signals = signal_hook::iterator::Signals::new([signal_hook::consts::SIGTERM, signal_hook::consts::SIGINT])?;
    std::thread::spawn(move || {
        if let Some(s) = signals.forever().next() {
            log.note(Level::Info, &["signal", if s == signal_hook::consts::SIGTERM { "SIGTERM" } else { "SIGINT" }, "-", "0"]);
            std::process::exit(0);
        }
    });
    server.log_startup();
    server.serve(std::io::stdin().lock(), output);
    log.note(Level::Info, &["stop", "-", "-", "0"]);
    Ok(())
}
