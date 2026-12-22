//! Les modèles : où ils sont, ce qu'ils doivent être. Rien ne se télécharge sans qu'on l'ait demandé.
use fouine_core::{FouineError, Result, paths};
use sha2::{Digest, Sha256};
use std::{fs::{self, File}, io::{self, Read, Write}, path::{Path, PathBuf}, process::{Command, Stdio}};

#[derive(Debug, PartialEq, Eq)]
pub struct Piece { pub name: &'static str, pub bytes: u64, pub sha256: &'static str, pub url: &'static str }

#[derive(Debug, PartialEq, Eq)]
pub struct Model { /// Le mot de `fouine models install`.
    pub name: &'static str, pub about: &'static str, pub licence: &'static str, pub source: &'static str, pub pieces: &'static [Piece] }

pub static OCR: Model = Model {
    name: "ocr", about: "PP-OCRv6 small: reads scans and pictures", licence: "Apache-2.0", source: "https://github.com/PaddlePaddle/PaddleOCR",
    pieces: &[
        Piece { name: "pp-ocrv6_small_det.onnx", bytes: 9_880_512, sha256: "d73e0058b7a8086bbd57f3d10b8bcd4ff95363f67e06e2762b5e814fe9c9410e",
                url: "https://www.modelscope.cn/api/v1/models/greatv/oar-ocr/repo?Revision=master&FilePath=pp-ocrv6_small_det.onnx" },
        Piece { name: "pp-ocrv6_small_rec.onnx", bytes: 21_159_378, sha256: "5435fd747c9e0efe15a96d0b378d5bd157e9492ed8fd80edf08f30d02fa24634",
                url: "https://www.modelscope.cn/api/v1/models/greatv/oar-ocr/repo?Revision=master&FilePath=pp-ocrv6_small_rec.onnx" },
        Piece { name: "ppocrv6_dict.txt", bytes: 74_947, sha256: "b5f2bfe2bdd9448429e3e82b51c789775d9b42f2403d082b00662eb77e401c5d",
                url: "https://www.modelscope.cn/api/v1/models/greatv/oar-ocr/repo?Revision=master&FilePath=ppocrv6_dict.txt" },
    ],
};
pub static SPEECH: Model = Model {
    name: "speech", about: "Cohere Transcribe 2: writes down speech, best with a graphics card", licence: "Apache-2.0",
    source: "https://huggingface.co/CohereLabs/cohere-transcribe-2.0",
    pieces: &[Piece { name: "cohere-transcribe-2.0-Q4_K_M.gguf", bytes: 1_404_711_296, sha256: "27ce7f9d9a69bf00353e8d69a17a4a79f070fad993a3e836ab76514589da8890",
        url: "https://huggingface.co/handy-computer/cohere-transcribe-2.0-gguf/resolve/c5ee570b152bafdede71a08da15a10526d889209/cohere-transcribe-2.0-Q4_K_M.gguf" }],
};
pub static SPEECH_SMALL: Model = Model {
    name: "speech-small", about: "Cohere Transcribe 2 Nano: writes down speech, for computers without a graphics card", licence: "Apache-2.0",
    source: "https://huggingface.co/CohereLabs/cohere-transcribe-2.0",
    pieces: &[Piece { name: "cohere-transcribe-2.0-nano-Q8_0.gguf", bytes: 527_797_280, sha256: "2afb16bce03e75f2c25aefc3dbc0eaba8734a98a6ddb3bba50147d6b6fcbcd89",
        url: "https://huggingface.co/handy-computer/cohere-transcribe-2.0-nano-gguf/resolve/e964315c3683c5c767418452ccce0819f455ac11/cohere-transcribe-2.0-nano-Q8_0.gguf" }],
};
/// Ceux qui servent ici : macOS lit les scans lui-même.
#[cfg(not(target_os = "macos"))]
pub static ALL: &[&Model] = &[&OCR, &SPEECH, &SPEECH_SMALL];
#[cfg(target_os = "macos")]
pub static ALL: &[&Model] = &[&SPEECH, &SPEECH_SMALL];

/// `FOUINE_MODELS`, sinon `models` à côté de l'index.
pub fn dir() -> PathBuf {
    std::env::var_os("FOUINE_MODELS").filter(|v| !v.is_empty()).map_or_else(|| paths::data_dir().join("models"), PathBuf::from)
}

pub fn find(name: &str) -> Result<&'static Model> {
    if cfg!(target_os = "macos") && name == OCR.name {
        return Err(FouineError::Usage("macOS reads scans by itself: there is no model to install for them".into()))
    }
    ALL.iter().copied().find(|m| m.name == name).ok_or_else(|| {
        let names: Vec<_> = ALL.iter().map(|m| m.name).collect();
        FouineError::Usage(format!("no model named {name}: choose among {}", names.join(", ")))
    })
}

impl Model {
    pub fn bytes(&self) -> u64 { self.pieces.iter().map(|p| p.bytes).sum() }
    /// Tous les fichiers sont là, à la bonne taille. Instantané ; [`Self::verify`] lit tout.
    pub fn installed(&self, dir: &Path) -> bool { self.pieces.iter().all(|p| p.there(dir)) }

    /// À faire avant de charger : un fichier abîmé ou remplacé ne doit pas arriver jusqu'à la carte.
    pub fn verify(&self, dir: &Path) -> Result<()> {
        if !self.installed(dir) { return Err(self.missing()) }
        for p in self.pieces {
            let found = digest(&dir.join(p.name)).map_err(|e| FouineError::Ocr(format!("cannot read the model file {}: {e}", p.name)))?;
            if found != p.sha256 {
                return Err(FouineError::Ocr(format!("the model file {} is damaged: run `fouine models install {}` again", p.name, self.name)))
            }
        }
        Ok(())
    }

    pub fn missing(&self) -> FouineError {
        FouineError::Ocr(format!("the {0} model is not installed: run `fouine models install {0}` ({1} MB)", self.name, self.bytes().div_ceil(1_000_000)))
    }

    /// Prend les fichiers dans `from` s'il est donné, sur le réseau sinon. Rien n'est à sa place avant
    /// que son empreinte soit la bonne ; un téléchargement coupé reprend où il en était.
    pub fn install(&self, dir: &Path, from: Option<&Path>, say: &mut dyn FnMut(&str)) -> Result<()> {
        let fail = |what: &str, e: io::Error| FouineError::Ocr(format!("{what}: {e}"));
        fs::create_dir_all(dir).map_err(|e| fail(&format!("cannot create {}", dir.display()), e))?;
        for p in self.pieces {
            let target = dir.join(p.name);
            if p.there(dir) && digest(&target).is_ok_and(|d| d == p.sha256) { say(&format!("{}: already there", p.name)); continue }
            let part = dir.join(format!("{}.part", p.name));
            match from {
                Some(from) => {
                    let _ = fs::remove_file(&part);
                    say(&format!("{}: copying", p.name));
                    fs::copy(from.join(p.name), &part).map_err(|e| fail(&format!("cannot copy {}", from.join(p.name).display()), e))?;
                }
                None => {
                    say(&format!("{}: downloading {} MB from {}", p.name, p.bytes.div_ceil(1_000_000), host(p.url)));
                    download(p, &part)?;
                }
            }
            let found = digest(&part).map_err(|e| fail("cannot read the new file", e))?;
            if found != p.sha256 {
                let _ = fs::remove_file(&part);
                return Err(FouineError::Ocr(format!("{}: not the expected file (SHA-256 {found}); nothing was installed", p.name)))
            }
            File::open(&part).and_then(|f| f.sync_all()).and_then(|()| fs::rename(&part, &target)).map_err(|e| fail("cannot put the file in place", e))?;
        }
        Ok(())
    }

    /// Rend le nombre d'octets libérés.
    pub fn remove(&self, dir: &Path) -> Result<u64> {
        let mut freed = 0;
        for p in self.pieces {
            for name in [p.name.to_owned(), format!("{}.part", p.name)] {
                let path = dir.join(name);
                let Ok(meta) = path.symlink_metadata() else { continue };
                fs::remove_file(&path).map_err(|e| FouineError::Ocr(format!("cannot remove {}: {e}", path.display())))?;
                freed += meta.len();
            }
        }
        Ok(freed)
    }
}

impl Piece {
    fn there(&self, dir: &Path) -> bool { fs::metadata(dir.join(self.name)).is_ok_and(|m| m.is_file() && m.len() == self.bytes) }
}

/// Le modèle de parole à employer : le grand s'il est là, sauf sans carte graphique où le petit passe devant.
pub fn speech(dir: &Path, gpu: bool) -> Option<&'static Model> {
    let order = if gpu { [&SPEECH, &SPEECH_SMALL] } else { [&SPEECH_SMALL, &SPEECH] };
    order.into_iter().find(|m| m.installed(dir))
}

pub fn digest(path: &Path) -> io::Result<String> {
    let (mut file, mut sha, mut chunk) = (File::open(path)?, Sha256::new(), vec![0; 1 << 20]);
    loop {
        let n = file.read(&mut chunk)?;
        if n == 0 { break }
        sha.update(&chunk[..n]);
    }
    Ok(sha.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

fn host(url: &str) -> &str { url.split('/').nth(2).unwrap_or(url) }

/// Par `curl` : Fouine elle-même ne contient aucun code réseau.
fn download(p: &Piece, part: &Path) -> Result<()> {
    if fs::metadata(part).is_ok_and(|m| m.len() >= p.bytes) { let _ = fs::remove_file(part); }
    let program = ["/usr/bin/curl", "/usr/local/bin/curl", "/bin/curl"].iter().find(|c| Path::new(c).is_file())
        .ok_or_else(|| FouineError::Ocr(format!("curl is missing: download {} yourself, then use --from <folder>", p.url)))?;
    let _ = io::stderr().flush();
    let status = Command::new(program)
        .args(["--fail", "--location", "--proto", "=https", "--proto-redir", "=https", "--retry", "3", "--continue-at", "-", "--progress-bar",
               "--user-agent", "fouine", "--max-filesize", &p.bytes.to_string(), "--output"]).arg(part).arg("--").arg(p.url)
        .stdin(Stdio::null()).status().map_err(|e| FouineError::Ocr(format!("cannot run curl: {e}")))?;
    if status.success() { return Ok(()) }
    Err(FouineError::Ocr(format!("{}: the download failed ({status}); run the same command to resume it", p.name)))
}

#[cfg(test)]
mod tests {
    use super::*;

    static TOY: Model = Model { name: "toy", about: "", licence: "", source: "", pieces: &[
        Piece { name: "a.bin", bytes: 3, sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad", url: "" }] };

    #[test]
    fn une_empreinte_fausse_n_installe_rien() {
        let (from, to) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let install = || TOY.install(to.path(), Some(from.path()), &mut |_| {});
        assert!(install().is_err() && !TOY.installed(to.path()));
        fs::write(from.path().join("a.bin"), "abd").unwrap();
        assert!(install().unwrap_err().to_string().contains("not the expected file"));
        assert_eq!(fs::read_dir(to.path()).unwrap().count(), 0);
        assert!(TOY.verify(to.path()).unwrap_err().to_string().contains("fouine models install toy"));
        fs::write(from.path().join("a.bin"), "abc").unwrap();
        install().unwrap();
        TOY.verify(to.path()).unwrap();
        // Même taille, autre contenu : vu avant de charger, réparé par une nouvelle installation.
        fs::write(to.path().join("a.bin"), "abd").unwrap();
        assert!(TOY.installed(to.path()) && TOY.verify(to.path()).unwrap_err().to_string().contains("damaged"));
        install().unwrap();
        assert_eq!((TOY.verify(to.path()), TOY.remove(to.path())), (Ok(()), Ok(3)));
    }

    #[test]
    fn le_petit_modele_sans_carte() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(speech(d.path(), true), None);
        for m in [&SPEECH, &SPEECH_SMALL] { File::create(d.path().join(m.pieces[0].name)).unwrap().set_len(m.bytes()).unwrap(); }
        assert_eq!([true, false].map(|gpu| speech(d.path(), gpu).unwrap().name), ["speech", "speech-small"]);
    }
}
