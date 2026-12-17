//! XML au fil de l'eau. Les entités externes ne sont jamais résolues.
use crate::decode;
use quick_xml::{Reader, events::{BytesStart, Event}};
use std::ops::ControlFlow;

pub enum Node<'a> { Start(&'a str, &'a BytesStart<'a>), End(&'a str), Text(&'a str) }

pub type Flow = ControlFlow<()>;
pub const GO: Flow = ControlFlow::Continue(());
pub const STOP: Flow = ControlFlow::Break(());

/// Les noms sont LOCAUX (sans préfixe). `visit` peut arrêter la lecture. Une erreur n'annule pas ce
/// qui a déjà été visité : à l'appelant de juger.
pub fn walk(data: &[u8], mut visit: impl FnMut(Node) -> Flow) -> Result<(), String> {
    let head = String::from_utf8_lossy(&data[..data.len().min(200)]).into_owned();
    let declared = head.split_once("encoding=").map(|(_, r)| r.trim_start_matches(['"', '\'']).split(['"', '\'']).next().unwrap_or("").to_string());
    let source = decode::decode(data, declared.as_deref()).ok_or("not text")?;
    let mut reader = Reader::from_str(&source);
    reader.config_mut().allow_dangling_amp = true;
    let mut seen = false;
    loop {
        let flow = match reader.read_event().map_err(|e| e.to_string())? {
            Event::Start(e) => { seen = true; visit(Node::Start(local(e.name().as_ref()), &e)) }
            Event::Empty(e) => { seen = true; match visit(Node::Start(local(e.name().as_ref()), &e)) { GO => visit(Node::End(local(e.name().as_ref()))), stop => stop } }
            Event::End(e) => visit(Node::End(local(e.name().as_ref()))),
            Event::Text(t) => visit(Node::Text(&t)),
            Event::CData(t) => visit(Node::Text(&t)),
            Event::GeneralRef(r) => visit(Node::Text(&crate::html::unescape(&format!("&{};", &*r)))),
            Event::Eof => return if seen { Ok(()) } else { Err("no element".into()) },
            _ => GO,
        };
        if flow.is_break() { return Ok(()); }
    }
}

fn local(name: &str) -> &str { name.rsplit(':').next().unwrap_or(name) }

/// L'attribut de ce nom local.
pub fn attr(e: &BytesStart, name: &str) -> Option<String> {
    e.attributes().with_checks(false).flatten().find(|a| local(a.key.as_ref()) == name).map(|a| crate::html::unescape(&a.value))
}

pub fn number(e: &BytesStart, name: &str) -> Option<usize> { attr(e, name)?.trim().parse().ok() }

/// Le contenu du premier élément de ce nom local, sans blancs autour.
pub fn first(data: &[u8], name: &str) -> Option<String> {
    let (mut inside, mut out) = (false, String::new());
    let _ = walk(data, |n| {
        match n {
            Node::Start(n, _) if n == name => inside = true,
            Node::Text(t) if inside => out.push_str(t),
            Node::End(n) if n == name => return if out.trim().is_empty() { inside = false; GO } else { STOP },
            _ => {}
        }
        GO
    });
    Some(out.trim().to_string()).filter(|t| !t.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn entites_et_encodage() {
        assert_eq!(first(b"<a><dc:title>R&amp;D &#233;t&#xE9; &eacute;</dc:title></a>", "title").unwrap(), "R&D été é");
        assert_eq!(first(b"<?xml version='1.0' encoding='iso-8859-1'?><t>\xE9t\xE9 \xA4</t>", "t").unwrap(), "été ¤");
        let bomb = b"<!DOCTYPE l [<!ENTITY a \"aaaa\"><!ENTITY b \"&a;&a;\"><!ENTITY x SYSTEM \"file:///etc/passwd\">]><l>&b;&x;</l>";
        assert_eq!(first(bomb, "l").unwrap(), "&b;&x;");
        assert!(walk(b"pas du xml", |_| GO).is_err());
    }
}
