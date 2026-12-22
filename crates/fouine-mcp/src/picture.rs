//! `fouine_page_image` : la page telle qu'on la voit. Le seul outil qui ouvre un fichier de
//! l'utilisateur, d'où son absence sans `--page-images` ; le fichier s'ouvre dans un lecteur à
//! part, comme à l'indexation, et le serveur ne reçoit que des pixels.
use crate::budget::base64;
use crate::chapters::unknown;
use crate::index::describe;
use crate::int;
use crate::protocol::{Picture, ToolResult};
use crate::server::Server;
use fouine_core::volumes::Mounts;
use fouine_core::{FouineError, Result, schema};
use fouine_crawl::exclusions;
use fouine_extract::{ExtractOptions, WorkerPool};
use serde_json::{Map, Value, json};
use std::path::Path;
use std::time::Duration;

/// Au-delà, les modèles réduisent l'image eux-mêmes.
const SIDE: u32 = 1_568;
/// Une photo pleine page pèse plus d'un Mio sans perte : elle rapetisse jusqu'à tenir, en base64,
/// sous le Mo que certains clients acceptent d'un outil.
const BYTES: usize = 720 << 10;
/// Les clients abandonnent un outil au bout d'une minute.
const LIMIT: Duration = Duration::from_secs(45);

impl Server {
    pub(crate) fn page_image(&self, a: &Map<String, Value>) -> ToolResult {
        let id = int(a, "doc_id", 0);
        let page = int(a, "page", 1).clamp(1, i64::from(schema::MAX_PAGE)) as u32;
        self.picture(id, page).unwrap_or_else(|e| ToolResult::failure(match e {
            FouineError::Usage(m) => m,
            FouineError::Unsupported { ext } => format!("a .{ext} file has no picture of its pages — read the text with fouine_read_page"),
            e => format!("cannot draw this page: {} — its text may still be readable with fouine_read_page", describe(&e)),
        }))
    }

    fn picture(&self, id: i64, page: u32) -> Result<ToolResult> {
        // Le périmètre d'abord, et la même page que `fouine_read_page` : mêmes refus.
        let Some(reading) = self.index.read_page(id, page, 1, 0, 0)? else { return Ok(unknown(id)) };
        let (Some(doc), Some(program)) = (self.index.doc_row(id)?, &self.opts.page_images) else { return Ok(unknown(id)) };
        let d = &doc.record;
        let path = Mounts::now().absolute(&d.vol_uuid, &d.rel_path).ok_or_else(|| FouineError::VolumeNotMounted { uuid: d.vol_uuid.clone() })?;
        check(&path)?;
        let shot = WorkerPool::new(program, 1, ExtractOptions::default())?.with_timeout(LIMIT).render(&path, &d.ext, page, &|| false)?;
        let (mut shot, mut side) = (shot.within(SIDE)?, SIDE);
        let mut data = shot.webp()?;
        while data.len() > BYTES && side > 400 {
            side = side * 3 / 4;
            shot = shot.within(side)?;
            data = shot.webp()?;
        }
        let mut out = json!({"doc_id": id, "page": page, "page_count": reading.page_count, "width": shot.width, "height": shot.height});
        if let Some(l) = &reading.page.label { out["page_label"] = l.as_str().into(); }
        let name = Path::new(&d.rel_path).file_name().unwrap_or_default().to_string_lossy();
        let text = format!("[{id}] {name} · {} · picture {}×{}", reading.page.header(reading.page_count), shot.width, shot.height);
        Ok(ToolResult { image: Some(Picture { data: base64(&data), mime: "image/webp" }), ..ToolResult::ok(out, text) })
    }
}

/// Le fichier a pu changer depuis son indexation : un lien ou un secret mis à sa place ne sort pas.
fn check(path: &Path) -> Result<()> {
    let refuse = |why: &str| Err(FouineError::Skipped(why.into()));
    let Ok(kind) = path.symlink_metadata().map(|m| m.file_type()) else { return refuse("the file is no longer there") };
    if kind.is_symlink() { return refuse("the file is now a link") }
    if exclusions::is_secret_path(path, kind.is_dir()) { return refuse("private key or password file: never read") }
    Ok(())
}
