//! Les conditions d'un lot de reconnaissance, décidées de nouveau avant chaque lot :
//!
//!   secteur · pas d'économie d'énergie · vitesse permise ≥ 70 % · ni « serious » ni « critical »
//!   · verrou d'écriture libre · chaque racine branchée lisible · personne devant · machine pas pleine
//!
//! Les six premières sont celles du Swift. Les deux dernières n'y étaient pas : un ordinateur de
//! bureau sous Linux reste allumé, et la carte graphique se partage mal avec qui s'en sert.
use fouine_core::settings::{self, Settings};
use fouine_core::LockStatus;
use fouine_engine::machine::{CPU_SPEED_FLOOR, Machine, Thermal};

/// Celles que l'utilisateur peut désarmer. Le verrou et les racines lisibles ne sont pas des
/// préférences : sans eux, la reconnaissance ne ferait que des dégâts ou des échecs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Policy { pub require_ac: bool, pub pause_on_low_power: bool, pub pause_on_thermal: bool, pub pause_while_in_use: bool }

impl Policy {
    pub fn from(s: &Settings) -> Self {
        Self { require_ac: s.bool(&settings::AGENT_REQUIRE_AC), pause_on_low_power: s.bool(&settings::AGENT_PAUSE_LOW_POWER),
               pause_on_thermal: s.bool(&settings::AGENT_PAUSE_THERMAL), pause_while_in_use: s.bool(&settings::AGENT_PAUSE_IN_USE) }
    }

    /// On a demandé de lire maintenant : ni la présence, ni la charge, ni la batterie ne comptent. La
    /// chaleur, elle, garde la machine en vie.
    pub fn now(self) -> Self { Self { require_ac: false, pause_on_low_power: false, pause_while_in_use: false, ..self } }

    /// Pour le journal : un démon qui lit sur batterie parce qu'on le lui a demandé ne doit pas passer
    /// pour un démon qui ignore les règles.
    pub fn relaxed(&self) -> Vec<&'static str> {
        [(self.require_ac, "AC power not required"), (self.pause_on_low_power, "power saver mode ignored"),
         (self.pause_on_thermal, "thermal guard turned off"), (self.pause_while_in_use, "runs while the computer is in use")]
            .into_iter().filter(|(armed, _)| !armed).map(|(_, what)| what).collect()
    }
}

/// Ce que valent les sondes en ce moment. Rempli par [`Probe::read`], ou à la main dans les essais.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Probe {
    pub on_ac: bool,
    pub power_saver: Option<bool>,
    pub speed: Option<u32>,
    pub heat: Option<fouine_engine::machine::Heat>,
    pub in_use: Option<bool>,
    /// Charge de la dernière minute par processeur.
    pub load: Option<f64>,
    /// Le verrou d'écriture, tel que le voit un autre descripteur.
    pub lock: Option<String>,
    pub unreadable: Vec<String>,
}

impl Probe {
    /// Les sondes de la machine ne se paient que si la politique les demande.
    pub fn read(policy: &Policy, m: &Machine, in_use: impl FnOnce() -> Option<bool>, lock: LockStatus, unreadable: Vec<String>) -> Self {
        let me = std::process::id() as i32;
        Self {
            on_ac: !policy.require_ac || m.on_ac_power(),
            power_saver: if policy.pause_on_low_power { m.power_saver() } else { None },
            speed: if policy.pause_on_thermal { m.cpu_speed_limit() } else { None },
            heat: if policy.pause_on_thermal { m.heat() } else { None },
            in_use: if policy.pause_while_in_use { in_use() } else { None },
            load: if policy.pause_while_in_use { m.load() } else { None },
            lock: match lock { LockStatus::Held(h) if h.pid != me => Some(h.phrase()), _ => None },
            unreadable,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Verdict {
    /// Ce qui bloque, en clair, dans l'ordre. Vide : on peut.
    pub blockers: Vec<String>,
    /// Les mêmes, NATURE seule : le journal ne reparle que quand elle change, pas quand un
    /// pourcentage bouge d'un tour à l'autre.
    pub kinds: Vec<String>,
}

impl Verdict {
    pub fn ok(&self) -> bool { self.blockers.is_empty() }
    pub fn signature(&self) -> String { if self.ok() { "ok".into() } else { self.kinds.join(" · ") } }
    pub fn reason(&self) -> String { self.blockers.join("; ") }
}

pub(crate) fn evaluate(policy: &Policy, p: &Probe) -> Verdict {
    let mut v = Verdict::default();
    let mut block = |blocker: String, kind: &str| { v.blockers.push(blocker); v.kinds.push(kind.into()); };
    if policy.require_ac && !p.on_ac { block("no AC power".into(), "no AC power"); }
    if policy.pause_on_low_power && p.power_saver == Some(true) { block("power saver mode is on".into(), "power saver mode is on"); }
    if policy.pause_on_thermal {
        if let Some(s) = p.speed.filter(|s| *s < CPU_SPEED_FLOOR) {
            block(format!("CPU speed limit {s}% (< {CPU_SPEED_FLOOR}%)"), "CPU speed limit below floor");
        }
        // L'état, lui, reste dans la signature : passer de « serious » à « critical » change la nature.
        if let Some(h) = p.heat.as_ref().filter(|h| h.state >= Thermal::Serious) {
            let state = format!("thermal state {}", h.state.name());
            block(if h.celsius.is_some() { format!("{state} ({h})") } else { state.clone() }, &state);
        }
    }
    if let Some(who) = &p.lock { block(format!("fouine.lock is held by another process: {who}"), "fouine.lock is held by another process"); }
    if !p.unreadable.is_empty() {
        let list = format!("unreadable root(s): {}", p.unreadable.join(", "));
        block(list.clone(), &list);
    }
    if policy.pause_while_in_use {
        if p.in_use == Some(true) { block("the computer is in use".into(), "the computer is in use"); }
        if let Some(l) = p.load.filter(|l| *l >= 1.0) {
            let cpus = std::thread::available_parallelism().map_or(1, |n| n.get());
            block(format!("the computer is busy (load {:.1} on {cpus} processors)", l * cpus as f64), "the computer is busy");
        }
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use fouine_core::LockHolder;
    use fouine_engine::machine::Heat;

    const STRICT: Policy = Policy { require_ac: true, pause_on_low_power: true, pause_on_thermal: true, pause_while_in_use: true };
    const LOOSE: Policy = Policy { require_ac: false, pause_on_low_power: false, pause_on_thermal: false, pause_while_in_use: false };
    fn calm() -> Probe { Probe { on_ac: true, power_saver: Some(false), speed: Some(100), load: Some(0.1), in_use: Some(false), ..Default::default() } }

    #[test]
    fn une_sonde_illisible_ne_bloque_rien() {
        assert!(evaluate(&STRICT, &calm()).ok());
        let blind = Probe { on_ac: true, ..Default::default() };
        assert_eq!(evaluate(&STRICT, &blind).signature(), "ok");
    }

    #[test]
    fn dans_l_ordre_et_sans_les_nombres_qui_bougent() {
        let hot = Heat { state: Thermal::Serious, sensor: "k10temp Tctl".into(), celsius: Some(96.0) };
        let p = Probe { on_ac: false, power_saver: Some(true), speed: Some(33), heat: Some(hot), in_use: Some(true), load: Some(1.5),
                        lock: Some("the database is being written by the fouine command (pid 12) since 10:32".into()),
                        unreadable: vec!["Livres".into(), "Cours".into()] };
        let v = evaluate(&STRICT, &p);
        assert_eq!(v.kinds, ["no AC power", "power saver mode is on", "CPU speed limit below floor", "thermal state serious",
                             "fouine.lock is held by another process", "unreadable root(s): Livres, Cours", "the computer is in use", "the computer is busy"]);
        assert!(v.blockers[2].contains("33%") && !v.signature().contains("33") && v.blockers[3].contains("96 °C"));
        let cooler = evaluate(&STRICT, &Probe { speed: Some(28), ..p.clone() });
        assert_eq!(cooler.signature(), v.signature(), "le pourcentage bouge, la nature non");
    }

    #[test]
    fn desarmees_elles_se_taisent_sauf_verrou_et_racines() {
        let p = Probe { on_ac: false, power_saver: Some(true), speed: Some(10), in_use: Some(true), load: Some(9.0), unreadable: vec!["Livres".into()],
                        ..Default::default() };
        let v = evaluate(&LOOSE, &p);
        assert_eq!(v.kinds, ["unreadable root(s): Livres"]);
        assert_eq!(LOOSE.relaxed().len(), 4);
        assert!(STRICT.relaxed().is_empty());
        let s = Settings::load(None);
        assert_eq!(Policy::from(&s), STRICT, "tout est armé d'office");
        // Lire maintenant : ni présence, ni charge, ni batterie ; la chaleur et les racines comptent encore.
        assert_eq!(evaluate(&STRICT.now(), &p).kinds, ["CPU speed limit below floor", "unreadable root(s): Livres"]);
    }

    fn put(root: &std::path::Path, rel: &str, value: &str) {
        let p = root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, value).unwrap();
    }

    /// Une machine sur batterie, bridée et brûlante, lue pour de bon : désarmée, la politique ne
    /// demande rien à ses sondes et ne bloque sur rien.
    #[test]
    fn rien_de_la_machine_ne_bloque_une_politique_desarmee() {
        let d = tempfile::tempdir().unwrap();
        put(d.path(), "class/power_supply/BAT0/type", "Battery");
        put(d.path(), "class/power_supply/BAT0/status", "Discharging");
        put(d.path(), "devices/system/cpu/cpufreq/policy0/scaling_max_freq", "1000000");
        put(d.path(), "devices/system/cpu/cpufreq/policy0/cpuinfo_max_freq", "4000000");
        put(d.path(), "class/hwmon/hwmon0/name", "k10temp");
        put(d.path(), "class/hwmon/hwmon0/temp1_input", "99000");
        put(d.path(), "loadavg", "512.0 1.0 1.0 1/2 3");
        let m = Machine::at(d.path(), d.path());
        let asked = std::cell::Cell::new(false);
        let p = Probe::read(&LOOSE, &m, || { asked.set(true); Some(true) }, LockStatus::Free, vec![]);
        let v = evaluate(&LOOSE, &p);
        assert!(v.ok() && v.signature() == "ok" && !asked.get(), "{v:?}");
        let strict = evaluate(&STRICT, &Probe::read(&STRICT, &m, || Some(false), LockStatus::Free, vec![]));
        assert_eq!(strict.kinds[..3], ["no AC power", "CPU speed limit below floor", "thermal state serious"], "{strict:?}");
    }

    /// Les deux conditions qui ne se désarment pas : une racine illisible ne donnerait que des
    /// échecs, et chacune est nommée.
    #[test]
    fn des_racines_illisibles_bloquent_toujours_et_sont_nommees() {
        let v = evaluate(&LOOSE, &Probe { on_ac: true, unreadable: vec!["Livres".into(), "Cours".into()], ..Default::default() });
        assert_eq!(v.blockers, ["unreadable root(s): Livres, Cours"]);
    }

    /// Le verrou tenu par un autre bloque ; tenu par le démon lui-même, non.
    #[test]
    fn le_verrou_d_un_autre_bloque_le_sien_non() {
        let other = LockHolder { pid: 1, role: fouine_core::LockRole::Cli, since: jiff::Timestamp::now() };
        let p = Probe::read(&LOOSE, &Machine::default(), || None, LockStatus::Held(other.clone()), vec![]);
        let v = evaluate(&LOOSE, &p);
        assert_eq!(v.kinds, ["fouine.lock is held by another process"]);
        assert!(v.blockers[0].starts_with("fouine.lock is held by another process: ") && v.blockers[0].contains("pid 1"), "{v:?}");
        let mine = LockHolder { pid: std::process::id() as i32, ..other.clone() };
        assert!(evaluate(&LOOSE, &Probe::read(&LOOSE, &Machine::default(), || None, LockStatus::Held(mine), vec![])).ok());
        // Un nom laissé par un mort, ou rien : le verrou est libre.
        for free in [LockStatus::Free, LockStatus::Stale(other)] {
            assert!(evaluate(&LOOSE, &Probe::read(&LOOSE, &Machine::default(), || None, free, vec![])).ok());
        }
    }

    /// La politique vient des réglages en base ; ce qui est désarmé se dit.
    #[test]
    fn la_politique_vient_des_reglages() {
        let d = tempfile::tempdir().unwrap();
        let store = fouine_core::Store::open(&d.path().join("fouine.db")).unwrap();
        assert!(Policy::from(&Settings::load(Some(&store))).relaxed().is_empty());
        store.set_setting("agent.requireAC", "false").unwrap();
        store.set_setting("agent.pauseOnThermal", "false").unwrap();
        let loose = Policy::from(&Settings::load(Some(&store)));
        assert_eq!((loose.require_ac, loose.pause_on_low_power, loose.pause_on_thermal), (false, true, false));
        assert_eq!(loose.relaxed(), ["AC power not required", "thermal guard turned off"]);
    }

    /// La signature décide de reparler au journal : la même pour deux verdicts pareils, une autre
    /// dès que la nature change.
    #[test]
    fn la_signature_est_stable_et_discriminante() {
        let v = |roots: &[&str]| evaluate(&LOOSE, &Probe { on_ac: true, unreadable: roots.iter().map(|r| (*r).into()).collect(), ..Default::default() });
        assert_eq!(v(&["Livres"]).signature(), v(&["Livres"]).signature());
        assert_ne!(v(&["Livres"]).signature(), v(&["Cours"]).signature());
        assert_ne!(v(&["Livres"]).signature(), v(&[]).signature());
        assert_eq!(v(&[]).signature(), "ok");
    }

    /// Le plancher est une constante, pas un réglage ; un relevé à 70 % passe, à 69 % non.
    #[test]
    fn le_plancher_est_de_soixante_dix() {
        let at = |speed| evaluate(&STRICT, &Probe { speed: Some(speed), ..calm() });
        assert!(at(70).ok());
        assert_eq!(at(69).blockers, ["CPU speed limit 69% (< 70%)"]);
        let hot = |state| evaluate(&STRICT, &Probe { heat: Some(Heat { state, sensor: "x".into(), celsius: None }), ..calm() }).ok();
        assert_eq!([Thermal::Nominal, Thermal::Fair, Thermal::Serious, Thermal::Critical].map(hot), [true, true, false, false]);
    }
}
