//! Ce que la machine peut donner en ce moment (secteur, économie d'énergie, chaleur, charge), et le
//! garde-fou qui ralentit puis suspend la reconnaissance quand elle chauffe.
//!
//! Lu dans `/sys` et `/proc` ; le profil d'énergie, que seul D-Bus connaît, par `busctl`, borné. Sur le
//! Mac, demandé au système (module `mac`). Une sonde illisible ne bloque jamais : refuser de travailler faute de thermomètre serait un plus grand mal.
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// Sous cette vitesse permise au processeur, pas de nouveau lot (et le garde-fou réduit la cadence).
pub const CPU_SPEED_FLOOR: u32 = 70;

/// Comme `ProcessInfo.ThermalState` : seuls `Serious` et `Critical` arrêtent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Thermal { Nominal, Fair, Serious, Critical }

impl Thermal {
    pub fn name(self) -> &'static str {
        match self { Self::Nominal => "nominal", Self::Fair => "fair", Self::Serious => "serious", Self::Critical => "critical" }
    }
}

/// Le capteur le plus près de sa limite.
#[derive(Debug, Clone, PartialEq)]
pub struct Heat { pub state: Thermal, pub sensor: String, /// Le Mac ne dit que l'état.
    pub celsius: Option<f64> }

impl std::fmt::Display for Heat {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.celsius {
            Some(c) => write!(f, "{} {c:.0} °C ({})", self.sensor, self.state.name()),
            None => write!(f, "{} {}", self.sensor, self.state.name()),
        }
    }
}

/// La reconnaissance chauffe le processeur et la carte graphique : un disque chaud n'est pas son affaire.
const CHIPS: &[&str] = &["k10temp", "zenpower", "coretemp", "cpu_thermal", "soc_thermal", "amdgpu", "radeon", "nouveau", "i915", "xe"];
/// Ces processeurs ne disent pas leur limite : AMD les bride vers 95 °C.
const UNSPOKEN_LIMIT: f64 = 95.0;
/// « fair » : à moins de dix degrés de la limite.
const FAIR_MARGIN: f64 = 10.0;

/// Où lire. Les essais en posent un faux ; sur le Mac, `real` demande au système et non à ces dossiers.
#[derive(Debug, Clone)]
pub struct Machine { sys: PathBuf, proc: PathBuf, #[cfg(target_os = "macos")] real: bool }

impl Default for Machine {
    fn default() -> Self {
        #[allow(unused_mut)]
        let mut m = Self::at("/sys", "/proc");
        #[cfg(target_os = "macos")]
        { m.real = true; }
        m
    }
}

fn read(p: &Path) -> Option<String> { std::fs::read_to_string(p).ok().map(|s| s.trim().to_owned()) }
fn number(p: &Path) -> Option<f64> { read(p)?.parse().ok() }
fn entries(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir).map(|d| d.flatten().map(|e| e.path()).collect()).unwrap_or_default();
    v.sort();
    v
}

impl Machine {
    pub fn at(sys: impl Into<PathBuf>, proc: impl Into<PathBuf>) -> Self {
        Self { sys: sys.into(), proc: proc.into(), #[cfg(target_os = "macos")] real: false }
    }

    /// Une alimentation extérieure branchée, ou aucune batterie de la machine qui se vide. Une batterie
    /// de souris (`scope` = `Device`) ne compte pas ; un ordinateur sans batterie est sur secteur.
    pub fn on_ac_power(&self) -> bool {
        #[cfg(target_os = "macos")]
        if self.real { return mac::on_ac_power() }
        let mut discharging = false;
        for s in entries(&self.sys.join("class/power_supply")) {
            if read(&s.join("type")).as_deref() == Some("Battery") {
                if read(&s.join("scope")).as_deref() == Some("Device") { continue }
                discharging |= read(&s.join("status")).as_deref() == Some("Discharging");
            } else if read(&s.join("online")).as_deref() == Some("1") {
                return true;
            }
        }
        !discharging
    }

    /// Le profil « économie d'énergie » de power-profiles-daemon (ou de tuned), sinon celui du
    /// micrologiciel. `None` : rien ne le dit.
    pub fn power_saver(&self) -> Option<bool> {
        #[cfg(target_os = "macos")]
        if self.real { return mac::low_power_mode() }
        let asked = [("org.freedesktop.UPower.PowerProfiles", "/org/freedesktop/UPower/PowerProfiles"), ("net.hadess.PowerProfiles", "/net/hadess/PowerProfiles")]
            .into_iter().find_map(|(name, path)| busctl(&["--system", "get-property", name, path, name, "ActiveProfile"]).and_then(|o| dbus_string(&o)));
        if let Some(p) = asked { return Some(p == "power-saver") }
        read(&self.sys.join("firmware/acpi/platform_profile")).map(|p| p == "low-power")
    }

    /// La vitesse permise au processeur, en pour cent de son maximum : le plafond que le noyau lui
    /// pose (bridage thermique, limite de puissance) et l'état de ses dispositifs de refroidissement.
    /// `None` : rien de lisible, ou `FOUINE_DISABLE_THERMAL_GOVERNOR`.
    pub fn cpu_speed_limit(&self) -> Option<u32> {
        if std::env::var_os("FOUINE_DISABLE_THERMAL_GOVERNOR").is_some() { return None }
        #[cfg(target_os = "macos")]
        if self.real { return mac::cpu_speed_limit() }
        let caps = entries(&self.sys.join("devices/system/cpu/cpufreq")).into_iter().filter_map(|p| {
            let (now, max) = (number(&p.join("scaling_max_freq"))?, number(&p.join("cpuinfo_max_freq"))?);
            (max > 0.0).then(|| now / max)
        });
        let cooling = entries(&self.sys.join("class/thermal")).into_iter()
            .filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("cooling_device")) && read(&p.join("type")).as_deref() == Some("Processor"))
            .filter_map(|p| {
                let (cur, max) = (number(&p.join("cur_state"))?, number(&p.join("max_state"))?);
                (max > 0.0).then(|| 1.0 - cur / max)
            });
        caps.chain(cooling).map(|r| (r.clamp(0.0, 1.0) * 100.0).round() as u32).min()
    }

    /// L'état du capteur le plus chaud, rapporté à ses limites : celles des zones thermiques (points
    /// `passive`, `hot`, `critical`), et celles des puces du processeur et de la carte graphique.
    pub fn heat(&self) -> Option<Heat> {
        #[cfg(target_os = "macos")]
        if self.real { return mac::heat() }
        let mut found: Vec<(Heat, f64)> = vec![];
        let mut judge = |sensor: String, celsius: f64, serious: Option<f64>, critical: Option<f64>| {
            let Some(serious) = serious.or(critical.map(|c| c - FAIR_MARGIN)) else { return };
            let state = if critical.is_some_and(|c| celsius >= c) { Thermal::Critical } else if celsius >= serious { Thermal::Serious }
                        else if celsius >= serious - FAIR_MARGIN { Thermal::Fair } else { Thermal::Nominal };
            found.push((Heat { state, sensor, celsius: Some(celsius) }, celsius - serious));
        };
        let sane = |t: f64| (1.0..=150.0).contains(&t);
        for z in entries(&self.sys.join("class/thermal")).into_iter().filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("thermal_zone"))) {
            let Some(t) = number(&z.join("temp")).map(|t| t / 1000.0).filter(|t| sane(*t)) else { continue };
            let (mut serious, mut critical) = (None::<f64>, None::<f64>);
            for n in 0.. {
                let Some(kind) = read(&z.join(format!("trip_point_{n}_type"))) else { break };
                let Some(at) = number(&z.join(format!("trip_point_{n}_temp"))).map(|t| t / 1000.0).filter(|t| sane(*t)) else { continue };
                let slot = match kind.as_str() { "passive" => &mut serious, "hot" | "critical" => &mut critical, _ => continue };
                *slot = Some(slot.map_or(at, |s| s.min(at)));
            }
            judge(read(&z.join("type")).unwrap_or_else(|| "thermal zone".into()), t, serious, critical);
        }
        for h in entries(&self.sys.join("class/hwmon")) {
            let Some(chip) = read(&h.join("name")).filter(|c| CHIPS.contains(&c.as_str())) else { continue };
            for n in 1..=32 {
                let at = |what: &str| number(&h.join(format!("temp{n}_{what}"))).map(|t| t / 1000.0).filter(|t| sane(*t));
                let Some(t) = at("input") else { continue };
                let (max, crit) = (at("max"), at("crit"));
                let unspoken = max.is_none() && crit.is_none() && matches!(chip.as_str(), "k10temp" | "zenpower");
                judge(read(&h.join(format!("temp{n}_label"))).map_or(chip.clone(), |l| format!("{chip} {l}")), t,
                      max.filter(|m| crit.is_none_or(|c| *m < c)).or(unspoken.then_some(UNSPOKEN_LIMIT)), crit);
            }
        }
        found.into_iter().max_by(|a, b| (a.0.state, a.1).partial_cmp(&(b.0.state, b.1)).unwrap_or(std::cmp::Ordering::Equal)).map(|f| f.0)
    }

    /// La charge moyenne de la dernière minute, rapportée au nombre de processeurs : 1, tout est pris.
    pub fn load(&self) -> Option<f64> {
        #[cfg(target_os = "macos")]
        if self.real { return mac::load().map(per_processor) }
        let one: f64 = read(&self.proc.join("loadavg"))?.split_whitespace().next()?.parse().ok()?;
        Some(per_processor(one))
    }
}

fn per_processor(load: f64) -> f64 { load / std::thread::available_parallelism().map_or(1, |n| n.get()) as f64 }

/// Les mêmes questions posées à macOS, en C direct : IOKit et CoreFoundation pour l'énergie,
/// `NSProcessInfo` pour ce que lui seul dit. Aucune ne fait paraître de demande d'autorisation.
#[cfg(target_os = "macos")]
pub mod mac {
    use super::{Heat, Thermal};
    use std::ffi::{CStr, c_char, c_double, c_int, c_void};
    use std::time::Duration;

    type Ref = *const c_void;
    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFRelease(o: Ref);
        fn CFStringCreateWithCString(alloc: Ref, text: *const c_char, encoding: u32) -> Ref;
        fn CFDictionaryGetValue(dict: Ref, key: Ref) -> Ref;
        fn CFNumberGetValue(number: Ref, kind: isize, out: *mut c_void) -> u8;
        fn CFGetTypeID(o: Ref) -> usize;
        fn CFNumberGetTypeID() -> usize;
    }
    #[link(name = "IOKit", kind = "framework")]
    unsafe extern "C" {
        fn IOPSGetTimeRemainingEstimate() -> c_double;
        fn IOPMCopyCPUPowerStatus(out: *mut Ref) -> c_int;
        fn IOPMCopyAssertionsStatus(out: *mut Ref) -> c_int;
        fn IOServiceMatching(name: *const c_char) -> Ref;
        fn IOServiceGetMatchingService(port: u32, matching: Ref) -> u32;
        fn IORegistryEntryCreateCFProperty(entry: u32, key: Ref, alloc: Ref, options: u32) -> Ref;
        fn IOObjectRelease(o: u32) -> c_int;
    }
    #[link(name = "Foundation", kind = "framework")]
    unsafe extern "C" {}
    #[link(name = "objc")]
    unsafe extern "C" {
        fn objc_getClass(name: *const c_char) -> Ref;
        fn sel_registerName(name: *const c_char) -> Ref;
        fn objc_msgSend();
    }
    unsafe extern "C" { fn getloadavg(out: *mut c_double, n: c_int) -> c_int; }

    /// Un objet CoreFoundation qu'on nous a donné (`Copy`, `Create`) : à rendre.
    struct Owned(Ref);
    impl Drop for Owned {
        // SAFETY: jamais nul (`Owned::new`), et rendu une seule fois.
        fn drop(&mut self) { unsafe { CFRelease(self.0) } }
    }
    impl Owned {
        fn new(o: Ref) -> Option<Self> { (!o.is_null()).then_some(Self(o)) }
        fn text(s: &CStr) -> Option<Self> {
            const UTF8: u32 = 0x0800_0100;
            // SAFETY: une chaîne C finie, copiée.
            Self::new(unsafe { CFStringCreateWithCString(std::ptr::null(), s.as_ptr(), UTF8) })
        }
        fn number(&self) -> Option<i64> { number(self.0) }
        /// Le nombre rangé sous cette clé d'un dictionnaire.
        fn entry(&self, key: &CStr) -> Option<i64> {
            let key = Self::text(key)?;
            // SAFETY: `self` est un dictionnaire (seuls appelants) ; la valeur lui appartient.
            number(unsafe { CFDictionaryGetValue(self.0, key.0) })
        }
    }

    fn number(o: Ref) -> Option<i64> {
        const SINT64: isize = 4;
        let mut n = 0i64;
        // SAFETY: un objet vivant, dont le type est vérifié ; `n` a la taille annoncée.
        (!o.is_null() && unsafe { CFGetTypeID(o) == CFNumberGetTypeID() && CFNumberGetValue(o, SINT64, (&raw mut n).cast()) != 0 }).then_some(n)
    }

    /// Un dictionnaire qu'IOKit remplit ; `None` s'il refuse ou n'a rien à dire.
    fn asked(ask: unsafe extern "C" fn(*mut Ref) -> c_int) -> Option<Owned> {
        let mut out: Ref = std::ptr::null();
        // SAFETY: un pointeur à remplir.
        let code = unsafe { ask(&raw mut out) };
        Owned::new(out).filter(|_| code == 0)
    }

    /// Un onduleur ou une batterie se vident : une durée. Le secteur, avec ou sans batterie : sans limite.
    pub(super) fn on_ac_power() -> bool {
        const UNLIMITED: f64 = -2.0;
        // SAFETY: aucun argument.
        unsafe { IOPSGetTimeRemainingEstimate() == UNLIMITED }
    }

    fn process_info<T>(question: &CStr) -> Option<T> {
        // SAFETY: `NSProcessInfo.processInfo` est un objet unique qu'on ne rend pas ; `question` est une
        // propriété sans argument dont l'appelant donne le type.
        unsafe {
            let class = objc_getClass(c"NSProcessInfo".as_ptr());
            if class.is_null() { return None }
            let shared: unsafe extern "C" fn(Ref, Ref) -> Ref = std::mem::transmute(objc_msgSend as *const ());
            let ask: unsafe extern "C" fn(Ref, Ref) -> T = std::mem::transmute(objc_msgSend as *const ());
            let info = shared(class, sel_registerName(c"processInfo".as_ptr()));
            (!info.is_null()).then(|| ask(info, sel_registerName(question.as_ptr())))
        }
    }

    pub(super) fn low_power_mode() -> Option<bool> { process_info::<i8>(c"isLowPowerModeEnabled").map(|b| b != 0) }

    /// `CPU_Speed_Limit`, ce que montre `pmset -g therm`. Un Mac à puce Apple n'en a pas.
    pub(super) fn cpu_speed_limit() -> Option<u32> {
        let limit = asked(IOPMCopyCPUPowerStatus)?.entry(c"CPU_Speed_Limit")?;
        u32::try_from(limit).ok().map(|n| n.min(100))
    }

    /// Le système juge lui-même : quatre états, pas de degrés. Pas `com.apple.system.thermalpressurelevel`, plus
    /// sévère : il reste à 2 (« heavy ») sur un portable qui travaille à pleine vitesse.
    pub(super) fn heat() -> Option<Heat> {
        let state = match process_info::<isize>(c"thermalState")? { 0 => Thermal::Nominal, 1 => Thermal::Fair, 2 => Thermal::Serious, _ => Thermal::Critical };
        Some(Heat { state, sensor: "thermal pressure".into(), celsius: None })
    }

    pub(super) fn load() -> Option<f64> {
        let mut one = 0f64;
        // SAFETY: un seul nombre demandé, un seul à remplir.
        (unsafe { getloadavg(&raw mut one, 1) } == 1).then_some(one)
    }

    /// Depuis combien de temps ni clavier, ni souris, ni pavé tactile.
    pub fn since_last_input() -> Option<Duration> {
        let key = Owned::text(c"HIDIdleTime")?;
        // SAFETY: `IOServiceGetMatchingService` prend le dictionnaire à son compte ; le service trouvé est
        // rendu après la lecture.
        let idle = unsafe {
            let service = IOServiceGetMatchingService(0, IOServiceMatching(c"IOHIDSystem".as_ptr()));
            if service == 0 { return None }
            let idle = Owned::new(IORegistryEntryCreateCFProperty(service, key.0, std::ptr::null(), 0));
            IOObjectRelease(service);
            idle
        };
        idle?.number().and_then(|n| u64::try_from(n).ok()).map(Duration::from_nanos)
    }

    /// Un programme retient l'extinction de l'écran : une vidéo, une présentation.
    pub fn display_kept_on() -> Option<bool> {
        asked(IOPMCopyAssertionsStatus)?.entry(c"PreventUserIdleDisplaySleep").map(|n| n != 0)
    }
}

/// `busctl`, cinq secondes au plus : un bus qui ne répond pas ne fige pas qui le demande.
pub fn busctl(args: &[&str]) -> Option<String> {
    let mut child = Command::new("busctl").args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let end = Instant::now() + Duration::from_secs(5);
    loop {
        match child.try_wait() {
            Ok(Some(s)) if s.success() => break,
            Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(5)),
            _ => { let _ = child.kill(); let _ = child.wait(); return None }
        }
    }
    let mut out = String::new();
    std::io::Read::read_to_string(&mut child.stdout.take()?, &mut out).ok()?;
    Some(out)
}

/// `s "balanced"` → `balanced`.
pub fn dbus_string(answer: &str) -> Option<String> {
    let rest = answer.trim().strip_prefix("s ")?.trim();
    Some(rest.strip_prefix('"')?.strip_suffix('"')?.replace("\\\"", "\""))
}

/// Un relevé du garde-fou.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Sample { pub speed: Option<u32>, pub heat: Option<Heat> }

impl Sample {
    pub fn read(m: &Machine) -> Self { Self { speed: m.cpu_speed_limit(), heat: m.heat() } }
    fn blind(&self) -> bool { self.speed.is_none() && self.heat.is_none() }
    fn state(&self) -> Thermal { self.heat.as_ref().map_or(Thermal::Nominal, |h| h.state) }
    fn reduced(&self) -> bool { self.speed.is_some_and(|s| s < Governor::REDUCE_BELOW) || self.state() >= Thermal::Serious }
    fn low(&self) -> bool { self.speed.is_some_and(|s| s < Governor::SUSPEND_BELOW) || self.state() == Thermal::Critical }
    fn describe(&self) -> String {
        let mut parts = vec![];
        if let Some(s) = self.speed { parts.push(format!("CPU speed limit {s}%")); }
        if let Some(h) = &self.heat { parts.push(h.to_string()); }
        parts.join(" · ")
    }
}

/// Le garde-fou thermique de la reconnaissance, relevé toutes les 30 s :
/// - vitesse permise sous 70 %, ou une puce « serious » : deux pages préparées à la fois au plus ;
/// - sous 50 %, ou une puce « critical », DEUX relevés de suite : tout s'arrête jusqu'au retour ;
/// - rien de lisible : on continue sans lui, en le disant une fois.
pub struct Governor { nominal: usize, probe: Box<dyn Fn() -> Sample + Send + Sync>, state: Mutex<State> }

#[derive(Default)]
struct State { last: Option<Instant>, sample: Sample, low: u32, suspended: bool, blind: bool, told: Option<String>, notes: Vec<String>,
               waited: Duration }

impl Governor {
    pub const SAMPLE_EVERY: Duration = Duration::from_secs(30);
    pub const REDUCE_BELOW: u32 = 70;
    pub const SUSPEND_BELOW: u32 = 50;
    pub const THROTTLED: usize = 2;
    const WAIT_STEP: Duration = Duration::from_millis(500);

    pub fn new(nominal: usize, probe: impl Fn() -> Sample + Send + Sync + 'static) -> Self {
        Self { nominal: nominal.max(1), probe: Box::new(probe), state: Mutex::default() }
    }
    pub fn of_this_machine(nominal: usize) -> Self { let m = Machine::default(); Self::new(nominal, move || Sample::read(&m)) }

    fn lock(&self) -> MutexGuard<'_, State> { self.state.lock().unwrap_or_else(PoisonError::into_inner) }

    /// Attend que la machine puisse accueillir le préparateur `worker`. Faux : arrêt demandé, ou
    /// échéance passée pendant l'attente (sinon une suspension doublée d'un budget ne finirait jamais).
    pub fn admit(&self, worker: usize, deadline: Option<Instant>, halt: &dyn Fn() -> bool) -> bool {
        let mut since = None;
        let admitted = loop {
            if halt() { break false }
            let (concurrency, suspended) = self.current();
            if !suspended && worker < concurrency { break true }
            if deadline.is_some_and(|d| Instant::now() >= d) { break false }
            since.get_or_insert_with(Instant::now);
            std::thread::sleep(Self::WAIT_STEP);
        };
        if let Some(t) = since { self.lock().waited += t.elapsed(); }
        admitted
    }

    /// Ce qu'il y a à dire depuis la dernière fois : un message par changement d'état, jamais par page.
    pub fn notes(&self) -> Vec<String> { std::mem::take(&mut self.lock().notes) }
    /// Le temps passé à attendre que la machine refroidisse.
    pub fn waited(&self) -> Duration { self.lock().waited }

    fn current(&self) -> (usize, bool) {
        // Un seul fil relève : l'échéance est réservée sous le verrou, le relevé se fait hors de lui.
        let due = {
            let mut s = self.lock();
            if s.blind { return (self.nominal, false) }
            let due = s.last.is_none_or(|t| t.elapsed() >= Self::SAMPLE_EVERY);
            if due { s.last = Some(Instant::now()); }
            due
        };
        let sample = due.then(|| (self.probe)());
        let mut s = self.lock();
        if let Some(sample) = sample {
            if sample.blind() {
                s.blind = true;
                s.notes.push("thermal guard off: neither the speed limit of the processor nor a temperature can be read — the run continues without it".into());
                return (self.nominal, false);
            }
            s.low = if sample.low() { s.low + 1 } else { 0 };
            // « Durablement » : deux relevés de suite ; et l'on repart dès qu'un relevé remonte.
            s.suspended = s.low >= 2;
            s.sample = sample;
        }
        let concurrency = if s.sample.reduced() { self.nominal.min(Self::THROTTLED) } else { self.nominal };
        // Le premier relevé est en route dans un autre fil : rien à dire encore.
        if s.sample.blind() { return (concurrency, s.suspended) }
        let label = if s.suspended { "suspended".to_owned() } else if concurrency < self.nominal { format!("reduced to {concurrency}") } else { "nominal".into() };
        if s.told.as_deref() != Some(label.as_str()) {
            let what = s.sample.describe();
            let note = match label.as_str() {
                "suspended" => format!("thermal: {what} on two samples — OCR SUSPENDED until it is back at {}%", Self::SUSPEND_BELOW),
                "nominal" => format!("thermal: {what}, nominal concurrency ({concurrency})"),
                _ => format!("thermal: {what} — concurrency {label}"),
            };
            s.notes.push(note);
            s.told = Some(label);
        }
        (concurrency, s.suspended)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn put(root: &Path, rel: &str, value: &str) {
        let p = root.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, format!("{value}\n")).unwrap();
    }

    #[test]
    fn secteur_ou_batterie() {
        let d = tempfile::tempdir().unwrap();
        let m = Machine::at(d.path(), d.path());
        assert!(m.on_ac_power(), "sans batterie : secteur");
        put(d.path(), "class/power_supply/hidpp_battery_0/type", "Battery");
        put(d.path(), "class/power_supply/hidpp_battery_0/scope", "Device");
        put(d.path(), "class/power_supply/hidpp_battery_0/status", "Discharging");
        assert!(m.on_ac_power(), "une souris qui se vide ne compte pas");
        put(d.path(), "class/power_supply/BAT0/type", "Battery");
        put(d.path(), "class/power_supply/BAT0/status", "Discharging");
        put(d.path(), "class/power_supply/AC/type", "Mains");
        put(d.path(), "class/power_supply/AC/online", "0");
        assert!(!m.on_ac_power());
        put(d.path(), "class/power_supply/ucsi-source-psy-USBC000:001/type", "USB");
        put(d.path(), "class/power_supply/ucsi-source-psy-USBC000:001/online", "1");
        assert!(m.on_ac_power(), "un chargeur USB-C");
        fs::remove_dir_all(d.path().join("class/power_supply/ucsi-source-psy-USBC000:001")).unwrap();
        put(d.path(), "class/power_supply/BAT0/status", "Full");
        assert!(m.on_ac_power());
    }

    #[test]
    fn vitesse_permise() {
        let d = tempfile::tempdir().unwrap();
        let m = Machine::at(d.path(), d.path());
        assert_eq!(m.cpu_speed_limit(), None);
        for (n, now) in [(0, "3850000"), (1, "1950000")] {
            put(d.path(), &format!("devices/system/cpu/cpufreq/policy{n}/scaling_max_freq"), now);
            put(d.path(), &format!("devices/system/cpu/cpufreq/policy{n}/cpuinfo_max_freq"), "3900000");
        }
        assert_eq!(m.cpu_speed_limit(), Some(50), "le cœur le plus bridé");
        put(d.path(), "class/thermal/cooling_device0/type", "Processor");
        put(d.path(), "class/thermal/cooling_device0/cur_state", "7");
        put(d.path(), "class/thermal/cooling_device0/max_state", "10");
        put(d.path(), "class/thermal/cooling_device1/type", "Fan");
        put(d.path(), "class/thermal/cooling_device1/cur_state", "10");
        put(d.path(), "class/thermal/cooling_device1/max_state", "10");
        assert_eq!(m.cpu_speed_limit(), Some(30));
    }

    #[test]
    fn chaleur_rapportee_aux_limites() {
        let d = tempfile::tempdir().unwrap();
        let m = Machine::at(d.path(), d.path());
        assert_eq!(m.heat(), None);
        // Un disque chaud n'est pas l'affaire de la reconnaissance.
        put(d.path(), "class/hwmon/hwmon3/name", "nvme");
        put(d.path(), "class/hwmon/hwmon3/temp1_input", "84000");
        put(d.path(), "class/hwmon/hwmon3/temp1_crit", "85000");
        assert_eq!(m.heat(), None);
        put(d.path(), "class/hwmon/hwmon0/name", "k10temp");
        put(d.path(), "class/hwmon/hwmon0/temp1_input", "61000");
        put(d.path(), "class/hwmon/hwmon0/temp1_label", "Tctl");
        assert_eq!(m.heat().unwrap().state, Thermal::Nominal);
        put(d.path(), "class/hwmon/hwmon0/temp1_input", "96000");
        assert_eq!(m.heat().unwrap().to_string(), "k10temp Tctl 96 °C (serious)");
        put(d.path(), "class/thermal/thermal_zone0/type", "acpitz");
        put(d.path(), "class/thermal/thermal_zone0/temp", "99000");
        put(d.path(), "class/thermal/thermal_zone0/trip_point_0_type", "critical");
        put(d.path(), "class/thermal/thermal_zone0/trip_point_0_temp", "98000");
        put(d.path(), "class/thermal/thermal_zone0/trip_point_1_type", "passive");
        put(d.path(), "class/thermal/thermal_zone0/trip_point_1_temp", "0");
        assert_eq!(m.heat().unwrap().state, Thermal::Critical, "un point de déclenchement nul est ignoré");
        put(d.path(), "class/thermal/thermal_zone0/temp", "80000");
        put(d.path(), "class/hwmon/hwmon0/temp1_input", "70000");
        assert_eq!(m.heat().unwrap().state, Thermal::Fair, "dix degrés sous la limite");
    }

    #[test]
    fn charge_et_profil() {
        let d = tempfile::tempdir().unwrap();
        let m = Machine::at(d.path(), d.path());
        assert_eq!(m.load(), None);
        put(d.path(), "loadavg", "0.00 0.01 0.05 1/835 15188");
        assert_eq!(m.load(), Some(0.0));
        assert_eq!(dbus_string("s \"power-saver\"\n").as_deref(), Some("power-saver"));
        assert_eq!(dbus_string("b true"), None);
    }

    #[test]
    fn le_garde_fou_ralentit_puis_suspend() {
        let speeds = Mutex::new(vec![100, 65, 45, 45, 55, 80]);
        let g = Governor::new(4, move || {
            let mut v = speeds.lock().unwrap();
            Sample { speed: Some(if v.len() > 1 { v.remove(0) } else { v[0] }), heat: None }
        });
        let state = |g: &Governor| { g.lock().last = None; g.current() };
        assert_eq!(state(&g), (4, false));
        assert_eq!(state(&g), (2, false), "sous 70 % : deux à la fois");
        assert!(!g.admit(3, None, &|| true), "l'arrêt l'emporte");
        assert_eq!(state(&g), (2, false), "un seul relevé sous 50 % ne suspend pas");
        assert_eq!(state(&g), (2, true));
        assert!(!g.admit(0, Some(Instant::now()), &|| false), "l'échéance passe pendant la suspension");
        assert_eq!(state(&g), (2, false), "on repart dès 50 %");
        assert_eq!(state(&g), (4, false));
        let notes = g.notes();
        assert_eq!(notes.len(), 5, "{notes:?}");
        assert!(notes[2].contains("CPU speed limit 45% on two samples — OCR SUSPENDED"), "{notes:?}");
        assert!(g.notes().is_empty());

        let blind = Governor::new(3, Sample::default);
        assert!(blind.admit(2, None, &|| false));
        assert!(blind.notes()[0].starts_with("thermal guard off"));
    }

    #[test]
    fn les_seuils_du_garde_fou() {
        assert_eq!((Governor::REDUCE_BELOW, Governor::SUSPEND_BELOW, Governor::THROTTLED), (70, 50, 2));
        assert_eq!((Governor::SAMPLE_EVERY, CPU_SPEED_FLOOR), (Duration::from_secs(30), 70));
        let names: Vec<_> = [Thermal::Nominal, Thermal::Fair, Thermal::Serious, Thermal::Critical].map(Thermal::name).into();
        assert_eq!(names, ["nominal", "fair", "serious", "critical"]);
    }

    /// Un préparateur hors quota attend comme pendant une suspension : l'échéance le libère.
    #[test]
    fn l_echeance_rend_la_main() {
        let g = Governor::new(1, || Sample { speed: Some(100), heat: None });
        let started = Instant::now();
        assert!(!g.admit(3, Some(Instant::now() + Duration::from_millis(600)), &|| false));
        assert!(started.elapsed() < Duration::from_secs(5) && g.waited() >= Duration::from_millis(500));
    }

    /// Les mêmes transitions, lues dans un `/sys` qui change entre deux relevés : bridage, puis
    /// chaleur d'une puce.
    #[test]
    fn le_garde_fou_suit_la_machine() {
        let d = tempfile::tempdir().unwrap();
        let m = Machine::at(d.path(), d.path());
        let speed = |pct: u32| for n in 0..2 {
            put(d.path(), &format!("devices/system/cpu/cpufreq/policy{n}/scaling_max_freq"), &(40_000 * pct).to_string());
            put(d.path(), &format!("devices/system/cpu/cpufreq/policy{n}/cpuinfo_max_freq"), "4000000");
        };
        let probe = m.clone();
        let g = Governor::new(4, move || Sample::read(&probe));
        let step = |g: &Governor| { g.lock().last = None; g.current() };
        speed(100);
        assert_eq!(step(&g), (4, false));
        speed(65);
        assert_eq!(step(&g), (2, false));
        speed(45);
        assert_eq!(step(&g), (2, false), "un relevé sous 50 % ne suffit pas");
        assert_eq!(step(&g), (2, true), "deux de suite : suspendu");
        speed(55);
        assert_eq!(step(&g), (2, false), "repart dès 50 %");
        speed(100);
        assert_eq!(step(&g), (4, false));
        // La chaleur seule : « serious » réduit, « critical » deux fois suspend.
        put(d.path(), "class/hwmon/hwmon0/name", "coretemp");
        put(d.path(), "class/hwmon/hwmon0/temp1_max", "90000");
        put(d.path(), "class/hwmon/hwmon0/temp1_crit", "100000");
        put(d.path(), "class/hwmon/hwmon0/temp1_input", "92000");
        assert_eq!(step(&g), (2, false));
        put(d.path(), "class/hwmon/hwmon0/temp1_input", "101000");
        assert_eq!(step(&g), (2, false));
        assert_eq!(step(&g), (2, true));
        put(d.path(), "class/hwmon/hwmon0/temp1_input", "60000");
        assert_eq!(step(&g), (4, false));
        let notes = g.notes();
        assert!(notes.iter().any(|n| n.contains("coretemp 101 °C (critical)") && n.contains("OCR SUSPENDED")), "{notes:?}");
        assert_eq!(notes.iter().filter(|n| n.contains("SUSPENDED")).count(), 2, "{notes:?}");
    }

    /// La machine elle-même : un pourcentage plausible, ou rien (et le garde-fou se désarme).
    #[test]
    fn cette_machine() {
        let m = Machine::default();
        assert!(m.cpu_speed_limit().is_none_or(|s| (1..=100).contains(&s)));
        assert!(m.load().is_some_and(|l| l >= 0.0));
        let _ = (m.on_ac_power(), m.heat());
    }

    /// Ce que disent les commandes du système au même moment.
    #[cfg(target_os = "macos")]
    #[test]
    fn ce_mac_comme_ses_commandes_le_disent() {
        let run = |program: &str, args: &[&str]| String::from_utf8(Command::new(program).args(args).output().unwrap().stdout).unwrap();
        let after = |text: &str, key: &str| text.lines().find_map(|l| l.trim().strip_prefix(key)?.trim_start_matches([' ', '\t', '=']).split_whitespace().next()?.parse::<i64>().ok());
        let m = Machine::default();
        assert_eq!(m.on_ac_power(), run("/usr/bin/pmset", &["-g", "ps"]).contains("'AC Power'"));
        if let Some(low) = after(&run("/usr/bin/pmset", &["-g"]), "lowpowermode") { assert_eq!(m.power_saver(), Some(low != 0)); }
        // La limite bouge d'une seconde à l'autre quand la machine chauffe.
        if let Some(limit) = after(&run("/usr/bin/pmset", &["-g", "therm"]), "CPU_Speed_Limit") {
            let read = m.cpu_speed_limit().expect("une limite");
            assert!((i64::from(read) - limit).abs() <= 30, "{read} contre {limit}");
        }
        let pressure = after(&run("/usr/bin/notifyutil", &["-g", "com.apple.system.thermalpressurelevel"]), "com.apple.system.thermalpressurelevel").unwrap();
        // Pas la même échelle : « 2 » pour `notifyd` est encore « fair » ici (vu sur ce Mac).
        assert_eq!(m.heat().unwrap().state > Thermal::Nominal, pressure > 0, "{:?}", m.heat());
        assert!(mac::since_last_input().is_some_and(|d| d < Duration::from_secs(365 * 86_400)));
        let assertions = run("/usr/bin/pmset", &["-g", "assertions"]);
        assert_eq!(mac::display_kept_on(), after(&assertions, "PreventUserIdleDisplaySleep").map(|n| n != 0));
    }
}
