//! Quelqu'un se sert-il de l'ordinateur ? Le compositeur le dit (protocole Wayland
//! `ext-idle-notify-v1`, quelques messages écrits à la main) ; sinon logind, quand le bureau tient
//! l'`IdleHint` de sa session. Ni l'un ni l'autre : on ne sait pas, et l'on ne bloque rien.
use crate::journal;
use fouine_engine::machine::busctl;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// Sans clavier ni souris depuis ce temps, l'ordinateur est au repos. Une vidéo qui retient la
/// mise en veille le garde occupé : c'est voulu.
pub(crate) const AWAY_AFTER: Duration = Duration::from_secs(120);
/// Un compositeur absent (session pas encore ouverte, relancée) se recherche à ce rythme.
const RETRY: Duration = Duration::from_secs(60);
/// logind se demande par `busctl` : pas à chaque page.
const ASK_EVERY: Duration = Duration::from_secs(10);

const UNKNOWN: u8 = 0;
const ACTIVE: u8 = 1;
const AWAY: u8 = 2;

pub(crate) struct Presence { wayland: Arc<AtomicU8>, logind: Mutex<Option<(Instant, Option<bool>)>> }

impl Presence {
    /// Écoute le compositeur dans un fil à lui, tant que le démon vit.
    pub fn start() -> Self {
        let wayland = Arc::new(AtomicU8::new(UNKNOWN));
        let state = wayland.clone();
        let _ = std::thread::Builder::new().name("présence".into()).spawn(move || {
            let mut said = None;
            loop {
                let Some(path) = socket() else { std::thread::sleep(RETRY); continue };
                let end = listen(&path, &state);
                state.store(UNKNOWN, Ordering::Relaxed);
                let why = end.err().map(|e| e.to_string()).unwrap_or_default();
                if said.as_ref() != Some(&why) {
                    journal::info(&format!("the compositor does not say when the computer is in use ({why}): logind is asked instead"));
                    said = Some(why);
                }
                std::thread::sleep(RETRY);
            }
        });
        Self { wayland, logind: Mutex::default() }
    }

    /// `Some(true)` : quelqu'un est là. `None` : rien ne le dit.
    pub fn in_use(&self) -> Option<bool> {
        match self.wayland.load(Ordering::Relaxed) {
            ACTIVE => return Some(true),
            AWAY => return Some(false),
            _ => {}
        }
        let mut cached = self.logind.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((at, answer)) = *cached && at.elapsed() < ASK_EVERY { return answer }
        let answer = logind();
        *cached = Some((Instant::now(), answer));
        answer
    }

    /// D'où vient la réponse, pour le journal.
    pub fn source(&self) -> &'static str { if self.wayland.load(Ordering::Relaxed) == UNKNOWN { "logind" } else { "compositor" } }
}

/// `WAYLAND_DISPLAY`, comme la bibliothèque Wayland : `wayland-0` par défaut, sous `XDG_RUNTIME_DIR`.
fn socket() -> Option<PathBuf> {
    let name = std::env::var_os("WAYLAND_DISPLAY").filter(|v| !v.is_empty()).unwrap_or_else(|| "wayland-0".into());
    let name = PathBuf::from(name);
    if name.is_absolute() { return Some(name) }
    Some(PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").filter(|v| !v.is_empty())?).join(name))
}

/// La session graphique de l'utilisateur dit-elle qu'il est là ? `None` quand le bureau ne tient pas
/// l'indice : il vaut alors « pas au repos » depuis toujours, ce qui ne veut rien dire.
fn logind() -> Option<bool> {
    let login = "org.freedesktop.login1";
    let display = busctl(&["--system", "get-property", login, "/org/freedesktop/login1/user/self", "org.freedesktop.login1.User", "Display"])?;
    // (so) "5" "/org/freedesktop/login1/session/_35"
    let session = display.split('"').nth(3).filter(|p| p.starts_with('/'))?.to_owned();
    let answer = busctl(&["--system", "get-property", login, &session, "org.freedesktop.login1.Session", "IdleHint", "IdleSinceHint"])?;
    let mut lines = answer.lines().map(str::trim);
    let (hint, since) = (lines.next()?, lines.next()?);
    if since == "t 0" { return None }
    Some(hint == "b false")
}

/// Le dialogue avec le compositeur, jusqu'à ce qu'il raccroche.
pub(crate) fn listen(path: &std::path::Path, state: &AtomicU8) -> std::io::Result<()> {
    let mut w = Wire(UnixStream::connect(path)?);
    let (registry, done, seat, notifier, notification) = (2, 3, 4, 5, 6);
    w.send(1, 1, &[Arg::Id(registry)])?;
    w.send(1, 0, &[Arg::Id(done)])?;
    let (mut seat_name, mut notifier_name) = (None, None);
    loop {
        let (object, opcode, body) = w.next()?;
        match (object, opcode) {
            (o, 0) if o == registry => {
                let mut at = 0;
                let (Some(name), Some(interface)) = (word(&body, &mut at), text(&body, &mut at)) else { continue };
                match interface.as_str() {
                    "wl_seat" if seat_name.is_none() => seat_name = Some(name),
                    "ext_idle_notifier_v1" => notifier_name = Some(name),
                    _ => {}
                }
            }
            (o, 0) if o == done => break,
            (1, 0) => return Err(refused(&body)),
            _ => {}
        }
    }
    let (Some(seat_name), Some(notifier_name)) = (seat_name, notifier_name) else {
        return Err(std::io::Error::other("no ext-idle-notify-v1"));
    };
    w.send(registry, 0, &[Arg::Uint(seat_name), Arg::Text("wl_seat"), Arg::Uint(1), Arg::Id(seat)])?;
    w.send(registry, 0, &[Arg::Uint(notifier_name), Arg::Text("ext_idle_notifier_v1"), Arg::Uint(1), Arg::Id(notifier)])?;
    w.send(notifier, 1, &[Arg::Id(notification), Arg::Uint(AWAY_AFTER.as_millis() as u32), Arg::Id(seat)])?;
    // Le compte à rebours part maintenant : d'ici là, quelqu'un est peut-être là.
    state.store(ACTIVE, Ordering::Relaxed);
    loop {
        match w.next()? {
            (o, 0, _) if o == notification => state.store(AWAY, Ordering::Relaxed),
            (o, 1, _) if o == notification => state.store(ACTIVE, Ordering::Relaxed),
            (1, 0, body) => return Err(refused(&body)),
            _ => {}
        }
    }
}

fn refused(body: &[u8]) -> std::io::Error {
    let mut at = 8;
    std::io::Error::other(format!("the compositor refused: {}", text(body, &mut at).unwrap_or_default()))
}

enum Arg<'a> { Uint(u32), Id(u32), Text(&'a str) }

/// Un message : l'objet, puis la taille et le numéro de la demande, puis les arguments alignés sur 4.
struct Wire(UnixStream);

impl Wire {
    fn send(&mut self, object: u32, opcode: u16, args: &[Arg]) -> std::io::Result<()> {
        let mut body = vec![];
        for a in args {
            match a {
                Arg::Uint(n) | Arg::Id(n) => body.extend(n.to_ne_bytes()),
                Arg::Text(t) => {
                    body.extend((t.len() as u32 + 1).to_ne_bytes());
                    body.extend(t.as_bytes());
                    body.push(0);
                    body.resize(body.len().next_multiple_of(4), 0);
                }
            }
        }
        let mut message = object.to_ne_bytes().to_vec();
        message.extend((((8 + body.len()) as u32) << 16 | u32::from(opcode)).to_ne_bytes());
        message.extend(body);
        self.0.write_all(&message)
    }

    fn next(&mut self) -> std::io::Result<(u32, u16, Vec<u8>)> {
        let mut head = [0u8; 8];
        self.0.read_exact(&mut head)?;
        let object = u32::from_ne_bytes(head[..4].try_into().expect("4 octets"));
        let second = u32::from_ne_bytes(head[4..].try_into().expect("4 octets"));
        let size = (second >> 16) as usize;
        if size < 8 { return Err(std::io::Error::other("a malformed message")) }
        let mut body = vec![0; size - 8];
        self.0.read_exact(&mut body)?;
        Ok((object, (second & 0xffff) as u16, body))
    }
}

fn word(body: &[u8], at: &mut usize) -> Option<u32> {
    let n = u32::from_ne_bytes(body.get(*at..*at + 4)?.try_into().ok()?);
    *at += 4;
    Some(n)
}

fn text(body: &[u8], at: &mut usize) -> Option<String> {
    let len = word(body, at)? as usize;
    let bytes = body.get(*at..*at + len)?;
    *at += len.next_multiple_of(4);
    Some(String::from_utf8_lossy(bytes.strip_suffix(&[0]).unwrap_or(bytes)).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixListener;

    /// Un faux compositeur : il annonce un siège et le protocole, puis dit « au repos » et « de retour ».
    #[test]
    fn le_compositeur_dit_quand_on_s_en_va() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("wayland-9");
        let listener = UnixListener::bind(&path).unwrap();
        let state = Arc::new(AtomicU8::new(UNKNOWN));
        let heard = state.clone();
        let client = std::thread::spawn(move || listen(&path, &heard));
        let mut c = Wire(listener.accept().unwrap().0);
        assert_eq!(c.next().unwrap(), (1, 1, 2u32.to_ne_bytes().to_vec()));
        assert_eq!(c.next().unwrap().0, 1);
        for (name, interface) in [(7, "wl_output"), (8, "wl_seat"), (9, "ext_idle_notifier_v1")] {
            c.send(2, 0, &[Arg::Uint(name), Arg::Text(interface), Arg::Uint(2)]).unwrap();
        }
        c.send(3, 0, &[Arg::Uint(0)]).unwrap();
        let (object, opcode, body) = c.next().unwrap();
        let mut at = 0;
        assert_eq!((object, opcode, word(&body, &mut at), text(&body, &mut at).as_deref()), (2, 0, Some(8), Some("wl_seat")));
        assert_eq!(c.next().unwrap().0, 2);
        let (object, opcode, body) = c.next().unwrap();
        assert_eq!((object, opcode), (5, 1));
        assert_eq!(body.chunks(4).map(|b| u32::from_ne_bytes(b.try_into().unwrap())).collect::<Vec<_>>(), [6, 120_000, 4]);
        let wait = |want: u8| {
            let end = Instant::now() + Duration::from_secs(5);
            while state.load(Ordering::Relaxed) != want { assert!(Instant::now() < end); std::thread::sleep(Duration::from_millis(5)); }
        };
        wait(ACTIVE);
        c.send(6, 0, &[]).unwrap();
        wait(AWAY);
        c.send(6, 1, &[]).unwrap();
        wait(ACTIVE);
        drop(c);
        assert!(client.join().unwrap().is_err(), "le compositeur a raccroché");
    }

    #[test]
    fn sans_le_protocole_on_ne_sait_pas() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("wayland-9");
        let listener = UnixListener::bind(&path).unwrap();
        let state = Arc::new(AtomicU8::new(UNKNOWN));
        let heard = state.clone();
        let client = std::thread::spawn(move || listen(&path, &heard));
        let mut c = Wire(listener.accept().unwrap().0);
        c.next().unwrap();
        c.next().unwrap();
        c.send(2, 0, &[Arg::Uint(8), Arg::Text("wl_seat"), Arg::Uint(9)]).unwrap();
        c.send(3, 0, &[Arg::Uint(0)]).unwrap();
        assert!(client.join().unwrap().unwrap_err().to_string().contains("ext-idle-notify"));
        assert_eq!(state.load(Ordering::Relaxed), UNKNOWN);
    }
}
