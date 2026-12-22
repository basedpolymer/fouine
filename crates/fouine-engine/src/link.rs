//! Le lien avec un processus de reconnaissance : la carte graphique d'abord, le processeur sinon.
use fouine_core::{FouineError, Result};
use fouine_extract::process::{Failure, Process};
use serde::{Serialize, de::DeserializeOwned};
use std::{path::PathBuf, time::Duration};

const LOAD: Duration = Duration::from_secs(180);
/// Après tant de demandes que seul le processeur a su traiter, la carte est laissée tranquille.
const MAX_LOST: u32 = 3;

/// `FOUINE_ENGINES` (un dossier), à côté de l'exécutable, puis `../lib/fouine`, ou `../Helpers` dans
/// une application du Mac.
pub fn program(name: &str) -> Result<PathBuf> {
    let exe = std::env::current_exe().and_then(std::fs::canonicalize).unwrap_or_default();
    let here = exe.parent().map(PathBuf::from).unwrap_or_default();
    let forced = std::env::var_os("FOUINE_ENGINES").map(PathBuf::from);
    let places = match forced { Some(dir) => vec![dir], None => vec![here.clone(), here.join(if cfg!(target_os = "macos") { "../Helpers" } else { "../lib/fouine" })] };
    places.into_iter().map(|d| d.join(name)).find(|p| p.is_file())
        .ok_or_else(|| FouineError::Ocr(format!("the {name} program is missing from this installation of Fouine")))
}

/// Une erreur au dehors : le moteur ne sert plus à rien, ou l'on a demandé l'arrêt. Au dedans : cette
/// demande-là n'a pas de réponse, les suivantes en auront peut-être une.
pub type Answered<T> = Result<std::result::Result<T, String>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Device { Gpu, Cpu }

/// Les arguments du processus selon l'appareil : (carte graphique, processeur).
pub(crate) struct Link { program: PathBuf, gpu: Option<Vec<String>>, cpu: Vec<String>, device: Device, answered: Device, lost: u32,
                         /// La carte a déjà servi ; le processeur ne la remplace que pour une demande.
                         worked: bool, rescue: bool,
                         running: Option<Process>, name: Option<String>, notices: Vec<String> }

impl Link {
    /// `gpu` : `None` quand il n'y a pas de quoi s'en servir.
    pub fn new(program: PathBuf, gpu: Option<Vec<String>>, cpu: Vec<String>) -> Self {
        let device = if gpu.is_some() && !no_gpu() { Device::Gpu } else { Device::Cpu };
        Self { program, gpu, cpu, device, answered: device, lost: 0, worked: false, rescue: false, running: None, name: None, notices: vec![] }
    }

    /// Sur quoi tourne le processus, une fois chargé.
    pub fn name(&self) -> Option<&str> { self.name.as_deref() }
    /// La dernière réponse vient-elle de la carte ?
    pub fn on_gpu(&self) -> bool { self.answered == Device::Gpu }
    pub fn pid(&self) -> Option<u32> { self.running.as_ref().map(Process::id) }
    /// Ce qu'il faut dire à l'utilisateur, une fois.
    pub fn notices(&mut self) -> Vec<String> { std::mem::take(&mut self.notices) }
    pub fn load(&mut self, stop: &(dyn Fn() -> bool + Sync)) -> Result<()> { self.loaded(stop).map(|_| ()) }

    fn loaded(&mut self, stop: &(dyn Fn() -> bool + Sync)) -> Result<&mut Process> {
        while self.running.is_none() {
            let args = match (self.device, &self.gpu) { (Device::Gpu, Some(a)) => a, _ => &self.cpu };
            let mut process = Process::start(&self.program, args)
                .map_err(|e| FouineError::Ocr(format!("cannot start {}: {e}", self.program.display())))?;
            let why = match process.ask::<Result<String, String>>(&(), &[], LOAD, stop) {
                Ok((Ok(name), _)) => {
                    self.worked |= self.device == Device::Gpu;
                    (self.name, self.running) = (Some(name), Some(process));
                    break
                }
                Ok((Err(why), _)) => why,
                Err(Failure::Cancelled) => return Err(FouineError::Cancelled),
                Err(e) => told(&e),
            };
            if self.device == Device::Cpu { return Err(FouineError::Ocr(format!("the recognition engine does not start: {why}"))) }
            self.device = Device::Cpu;
            self.rescue = self.worked;
            if !self.rescue { self.notices.push(format!("the graphics card cannot be used ({why}): running on the processor, more slowly")); }
        }
        Ok(self.running.as_mut().expect("lancé"))
    }

    /// Deux essais sur la carte, chacun dans un processus neuf, puis un sur le processeur : une panne
    /// du pilote ne coûte ni la demande ni la passe. Une carte qui ne répond pas n'a qu'un essai.
    pub fn ask<A: DeserializeOwned>(&mut self, request: &impl Serialize, bytes: &[u8], limit: Duration, stop: &(dyn Fn() -> bool + Sync)) -> Answered<A> {
        let mut tries = 0;
        loop {
            let process = self.loaded(stop)?;
            let why = match process.ask::<Result<A, String>>(request, bytes, limit, stop) {
                Ok((Ok(answer), _)) => {
                    self.answered = self.device;
                    if self.rescue { self.back_to_gpu(); }
                    return Ok(Ok(answer))
                }
                Ok((Err(why), _)) => why,
                Err(Failure::Cancelled) => { self.running = None; return Err(FouineError::Cancelled) }
                Err(e) => { if matches!(e, Failure::Late(_)) { tries = 1; } told(&e) }
            };
            self.running = None;
            tries += 1;
            if self.device == Device::Cpu {
                if self.rescue { self.back_to_gpu(); }
                return Ok(Err(why))
            }
            if tries == 2 { (self.device, self.rescue) = (Device::Cpu, true); }
        }
    }

    fn back_to_gpu(&mut self) {
        self.rescue = false;
        self.lost += 1;
        if self.lost >= MAX_LOST {
            self.notices.push(format!("the graphics card failed on {MAX_LOST} items: running on the processor for the rest of this pass"));
        } else {
            (self.device, self.running) = (Device::Gpu, None);
        }
    }
}

fn told(e: &Failure) -> String {
    match e {
        Failure::Died(how) => format!("the recognition process died ({how})"),
        Failure::Late(d) => format!("the recognition process did not answer within {} s", d.as_secs()),
        Failure::Cancelled => "stopped".into(),
    }
}

/// `FOUINE_GPU=0`, ou aucune carte : sans nœud de rendu, seul un émulateur répondrait, bien plus
/// lent que le processeur employé directement. Sur un Mac, la carte est Metal, donc une puce d'Apple.
pub(crate) fn no_gpu() -> bool {
    std::env::var("FOUINE_GPU").is_ok_and(|v| fouine_core::settings::parse_bool(&v) == Some(false))
        || cfg!(all(target_os = "macos", not(target_arch = "aarch64")))
        || cfg!(target_os = "linux") && !std::fs::read_dir("/dev/dri").into_iter().flatten().flatten()
            .any(|e| e.file_name().to_string_lossy().starts_with("renderD"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: Duration = Duration::from_secs(10);

    /// Un faux moteur : répond au chargement, puis suit `body` (en Python) à chaque demande.
    fn fake(dir: &std::path::Path, body: &str) -> Link {
        let path = dir.join("moteur");
        std::fs::write(&path, format!("import sys,struct,json,os\non=sys.argv[1]\ni,o=sys.stdin.buffer,sys.stdout.buffer\n\
            def get():\n a,b=struct.unpack('<QQ',i.read(16)); q=json.loads(i.read(a)); i.read(b); return q\n\
            def put(v):\n d=json.dumps(v).encode(); o.write(struct.pack('<QQ',len(d),0)+d); o.flush()\n\
            {body}\n")).unwrap();
        // Par l'interpréteur : lancer un fichier à peine écrit échoue quand un autre essai bifurque.
        let args = |on: &str| vec![path.to_string_lossy().into_owned(), on.to_owned()];
        let mut link = Link::new("/usr/bin/python3".into(), Some(args("gpu")), args("cpu"));
        link.device = Device::Gpu;
        link
    }

    #[test]
    fn la_carte_refuse_le_processeur_prend_le_relais() {
        let d = tempfile::tempdir().unwrap();
        let mut link = fake(d.path(), "get(); put({'Err':'no adapter'} if on=='gpu' else {'Ok':on})\nwhile True: put({'Ok':get()+1})");
        assert_eq!(link.ask::<u32>(&4, &[0; 100_000], NOW, &|| false), Ok(Ok(5)));
        assert_eq!(link.name(), Some("cpu"));
        assert!(link.notices()[0].contains("no adapter") && link.notices().is_empty());
    }

    #[test]
    fn une_panne_du_pilote_ne_coute_que_du_temps() {
        let d = tempfile::tempdir().unwrap();
        // La demande 0 tue le processus de la carte ; les autres passent.
        let mut link = fake(d.path(), "get(); put({'Ok':on})\nwhile True:\n q=get()\n if q==0 and on=='gpu': os.kill(os.getpid(),9)\n put({'Ok':on})");
        let mut ask = |n: u32| link.ask::<String>(&n, &[], NOW, &|| false).unwrap().unwrap();
        assert_eq!([ask(1), ask(0), ask(1), ask(0), ask(1), ask(0), ask(1)], ["gpu", "cpu", "gpu", "cpu", "gpu", "cpu", "cpu"]);
        assert_eq!(link.notices().len(), 1);
    }

    /// La carte répond, mais par une erreur pour cette page (WebGPU perd son appareil) : deux essais
    /// sur elle, puis le processeur la lit ; la page suivante retourne sur la carte.
    #[test]
    fn une_page_que_la_carte_refuse_est_relue_par_le_processeur() {
        let d = tempfile::tempdir().unwrap();
        let tries = d.path().join("essais");
        let mut link = fake(d.path(), &format!("get(); put({{'Ok':on}})\nwhile True:\n q=get()\n open({tries:?},'a').write(on[0])\n \
            put({{'Err':'WebGPU: device lost'}} if q==0 and on=='gpu' else {{'Ok':on}})"));
        let mut ask = |n: u32| link.ask::<String>(&n, &[], NOW, &|| false).unwrap().unwrap();
        assert_eq!([ask(0), ask(1)], ["cpu", "gpu"]);
        assert_eq!(std::fs::read_to_string(&tries).unwrap(), "ggcg");
        assert!(link.on_gpu());
        // Et quand le processeur échoue aussi, la page a sa réponse : l'erreur, sans arrêter la passe.
        let mut both = fake(d.path(), "get(); put({'Ok':on})\nwhile True: get(); put({'Err':'unreadable image'})");
        assert_eq!(both.ask::<String>(&0, &[], NOW, &|| false), Ok(Err("unreadable image".into())));
    }

    #[test]
    fn une_carte_qui_a_servi_a_droit_a_un_autre_essai() {
        let d = tempfile::tempdir().unwrap();
        // Le deuxième lancement sur la carte échoue, les autres réussissent.
        let count = d.path().join("lancements");
        let mut link = fake(d.path(), &format!("get(); n=os.path.exists({count:?}) and len(open({count:?}).read())\nif on=='gpu': open({count:?},'a').write('x')\n\
            put({{'Err':'busy'}} if on=='gpu' and n==1 else {{'Ok':on}})\nwhile True:\n if get()==0 and n==0: os.kill(os.getpid(),9)\n put({{'Ok':on}})"));
        let mut ask = |n: u32| link.ask::<String>(&n, &[], NOW, &|| false).unwrap().unwrap();
        assert_eq!([ask(1), ask(0), ask(1)], ["gpu", "cpu", "gpu"]);
        assert!(link.notices().is_empty() && link.on_gpu());
    }

    #[test]
    fn un_arret_et_un_silence() {
        let d = tempfile::tempdir().unwrap();
        let mut link = fake(d.path(), "get(); put({'Ok':on})\nget()\nimport time; time.sleep(60)");
        link.device = Device::Cpu;
        link.load(&|| false).unwrap();
        let stopping = |n: &std::sync::atomic::AtomicU32| n.fetch_add(1, std::sync::atomic::Ordering::Relaxed) > 2;
        let n = Default::default();
        assert_eq!(link.ask::<u32>(&1, &[], NOW, &|| stopping(&n)), Err(FouineError::Cancelled));
        assert!(matches!(link.ask::<u32>(&1, &[], Duration::from_millis(200), &|| false), Ok(Err(m)) if m.contains("did not answer")));
    }
}
