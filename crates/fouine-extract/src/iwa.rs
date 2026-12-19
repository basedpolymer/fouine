//! Le format propre d'iWork depuis 2013 (Pages, Keynote, Numbers) : des fichiers `Index/*.iwa`,
//! messages protobuf compressés en Snappy. Aucun schéma n'est publié : on n'en tire que le texte
//! des « StorageArchive » et, pour Keynote, l'ordre des diapositives.
use crate::{ExtractOptions, archive::{self, Archive, natural}, paginate::Pager};
use fouine_core::{DocMeta, Extraction};
use std::collections::{HashMap, HashSet};

/// TSWP.StorageArchive : un texte (corps, zone de texte, note, en-tête…).
const STORAGE: u32 = 2001;
/// KN.ShowArchive, KN.SlideNodeArchive, KN.SlideArchive.
const SHOW: u32 = 2;
const SLIDE_NODE: u32 = 4;
const SLIDE: u32 = 5;

struct Object<'a> { id: u64, kind: u32, body: &'a [u8] }

enum Wire<'a> { Int(u64), Bytes(&'a [u8]) }

fn varint(b: &[u8], at: &mut usize) -> Option<u64> {
    let mut value = 0;
    for shift in (0..64).step_by(7) {
        let byte = *b.get(*at)?;
        *at += 1;
        value |= u64::from(byte & 0x7f) << shift;
        if byte < 0x80 { return Some(value) }
    }
    None
}

fn le(b: &[u8]) -> usize { b.iter().rev().fold(0, |n, byte| n << 8 | usize::from(*byte)) }

/// Les champs d'un message ; s'arrête au premier octet incohérent.
fn fields(b: &[u8]) -> impl Iterator<Item = (u64, Wire<'_>)> {
    let mut at = 0;
    std::iter::from_fn(move || {
        if at >= b.len() { return None }
        let key = varint(b, &mut at)?;
        let value = match key & 7 {
            0 => Wire::Int(varint(b, &mut at)?),
            2 => {
                let len = usize::try_from(varint(b, &mut at)?).ok()?;
                let value = b.get(at..at.checked_add(len)?)?;
                at += len;
                Wire::Bytes(value)
            }
            wire @ (1 | 5) => {
                at += if wire == 1 { 8 } else { 4 };
                if at > b.len() { return None }
                Wire::Int(0)
            }
            _ => return None,
        };
        Some((key >> 3, value))
    })
}

/// Un bloc Snappy brut ajouté à `out`, qui ne dépassera pas `cap`.
fn snappy(src: &[u8], out: &mut Vec<u8>, cap: usize) -> Option<()> {
    let mut at = 0;
    let total = usize::try_from(varint(src, &mut at)?).ok()?;
    let start = out.len();
    if start.checked_add(total)? > cap { return None }
    out.reserve(total);
    while at < src.len() {
        let tag = src[at];
        at += 1;
        let (len, offset) = match tag & 3 {
            0 => {
                let mut len = usize::from(tag >> 2);
                if len >= 60 {
                    let extra = len - 59;
                    len = le(src.get(at..at + extra)?);
                    at += extra;
                }
                let literal = src.get(at..at.checked_add(len + 1)?)?;
                if out.len() - start + literal.len() > total { return None }
                out.extend_from_slice(literal);
                at += len + 1;
                continue;
            }
            1 => {
                let offset = usize::from(tag >> 5) << 8 | usize::from(*src.get(at)?);
                at += 1;
                (4 + usize::from(tag >> 2 & 7), offset)
            }
            kind => {
                let width = if kind == 2 { 2 } else { 4 };
                let offset = le(src.get(at..at + width)?);
                at += width;
                (usize::from(tag >> 2) + 1, offset)
            }
        };
        if offset == 0 || offset > out.len() - start || out.len() - start + len > total { return None }
        for _ in 0..len { out.push(out[out.len() - offset]); }
    }
    (out.len() - start == total).then_some(())
}

/// Le contenu d'un `.iwa` : des morceaux « 0, longueur sur trois octets, bloc Snappy ».
fn unpack(iwa: &[u8], cap: usize) -> Option<Vec<u8>> {
    let (mut out, mut at) = (Vec::new(), 0);
    while at < iwa.len() {
        let head = iwa.get(at..at + 4)?;
        if head[0] != 0 { return None }
        let len = le(&head[1..]);
        snappy(iwa.get(at + 4..at + 4 + len)?, &mut out, cap)?;
        at += 4 + len;
    }
    Some(out)
}

/// Les objets d'un `.iwa` décompressé : un ArchiveInfo (identifiant, puis type et longueur de
/// chaque message), suivi de ses messages.
fn objects(data: &[u8]) -> Vec<Object<'_>> {
    let (mut out, mut at) = (Vec::new(), 0);
    while at < data.len() {
        let Some(len) = varint(data, &mut at).and_then(|n| usize::try_from(n).ok()) else { break };
        let Some(info) = data.get(at..at.saturating_add(len)) else { break };
        at += len;
        let mut id = 0;
        for (field, value) in fields(info) {
            match (field, value) {
                (1, Wire::Int(v)) => id = v,
                (2, Wire::Bytes(message)) => {
                    let (mut kind, mut len) = (0, 0);
                    for (f, v) in fields(message) {
                        match (f, v) { (1, Wire::Int(v)) => kind = v, (3, Wire::Int(v)) => len = v, _ => {} }
                    }
                    let len = usize::try_from(len).unwrap_or(usize::MAX);
                    let Some(body) = data.get(at..at.saturating_add(len)) else { return out };
                    at += len;
                    out.push(Object { id, kind: u32::try_from(kind).unwrap_or(0), body });
                }
                _ => {}
            }
        }
    }
    out
}

/// Le texte d'un StorageArchive (champ 3) et son genre (champ 1 : 0 pour le corps).
fn storage(body: &[u8]) -> (u64, String) {
    let (mut kind, mut text) = (0, String::new());
    for (field, value) in fields(body) {
        match (field, value) {
            (1, Wire::Int(k)) => kind = k,
            (3, Wire::Bytes(s)) => text.push_str(&String::from_utf8_lossy(s)),
            _ => {}
        }
    }
    // Sauts de ligne, de page et de section en « \n » ; les ancres d'objets (U+FFFC) ôtées.
    let text = text.chars().filter(|c| *c != '\u{FFFC}')
        .map(|c| if c != '\t' && (c.is_control() || matches!(c, '\u{2028}' | '\u{2029}')) { '\n' } else { c }).collect();
    (kind, text)
}

/// Un TSP.Reference : l'identifiant de l'objet visé.
fn reference(b: &[u8]) -> Option<u64> {
    fields(b).find_map(|(field, value)| match (field, value) { (1, Wire::Int(id)) => Some(id), _ => None })
}

fn references(b: &[u8], wanted: u64) -> Vec<u64> {
    fields(b).filter_map(|(field, value)| match (field, value) { (f, Wire::Bytes(r)) if f == wanted => reference(r), _ => None }).collect()
}

/// L'ordre des diapositives : l'arbre du diaporama (champ 3) donne ses nœuds (champ 2), chaque
/// nœud sa diapositive (champ 2) puis ses enfants (champ 1).
fn slide_order(document: &[Object]) -> Vec<u64> {
    let nodes: HashMap<u64, &[u8]> = document.iter().filter(|o| o.kind == SLIDE_NODE).map(|o| (o.id, o.body)).collect();
    let Some(show) = document.iter().find(|o| o.kind == SHOW) else { return vec![] };
    let mut stack: Vec<u64> = fields(show.body)
        .filter_map(|(field, value)| match (field, value) { (3, Wire::Bytes(tree)) => Some(references(tree, 2)), _ => None })
        .flatten().collect();
    stack.reverse();
    let (mut out, mut seen) = (Vec::new(), HashSet::new());
    while let Some(node) = stack.pop() {
        let Some(body) = nodes.get(&node).filter(|_| seen.insert(node)) else { continue };
        out.extend(references(body, 2));
        stack.extend(references(body, 1).into_iter().rev());
    }
    out
}

/// Ce que donnent les `.iwa` d'un document iWork.
pub enum Read { Text(Box<Extraction>), NoText, Undecodable }

/// Le texte d'un document iWork lu dans ses `.iwa` (les cellules de Numbers ne sont pas lues).
pub fn read(a: &mut Archive, ext: &str, o: &ExtractOptions) -> Read {
    let mut names: Vec<String> = a.names().iter().filter(|n| n.ends_with(".iwa")).cloned().collect();
    names.sort_by(|x, y| natural(x, y));
    let (mut files, mut left) = (Vec::new(), usize::try_from(archive::MAX_BYTES).unwrap_or(usize::MAX));
    for name in names {
        let stem = name.rsplit('/').next().unwrap_or(&name).to_string();
        // Les modèles de diapositives ne portent que des textes d'exemple, les styles aucun.
        if stem.starts_with("TemplateSlide") || stem.contains("Stylesheet") { continue }
        let Some(data) = a.read(&name).ok().and_then(|raw| unpack(&raw, left)) else { continue };
        left -= data.len();
        files.push((stem, data));
    }
    if files.is_empty() { return Read::Undecodable }
    let parsed: Vec<(&str, Vec<Object>)> = files.iter().map(|(stem, data)| (stem.as_str(), objects(data))).collect();
    let texts = |list: &[Object]| -> Vec<(u64, String)> {
        list.iter().filter(|o| o.kind == STORAGE).map(|o| storage(o.body)).filter(|(_, t)| !t.trim().is_empty()).collect()
    };
    let mut pager = Pager::new(&o.limits, DocMeta::default());
    if ext == "key" {
        // Une page par diapositive, dans l'ordre du diaporama ; celles hors de l'arbre à la fin.
        let slides: Vec<(u64, usize)> = parsed.iter().enumerate()
            .flat_map(|(i, (_, list))| list.iter().filter(|o| o.kind == SLIDE).map(move |o| (o.id, i))).collect();
        let document = parsed.iter().find(|(stem, _)| *stem == "Document.iwa").map_or(&[][..], |(_, o)| o);
        let mut order: Vec<usize> = Vec::new();
        let in_tree = slide_order(document).into_iter().filter_map(|id| slides.iter().find(|(s, _)| *s == id).map(|(_, i)| *i));
        for i in in_tree.chain(slides.iter().map(|(_, i)| *i)) { if !order.contains(&i) { order.push(i); } }
        for i in order {
            let text: Vec<String> = texts(&parsed[i].1).into_iter().map(|(_, t)| t).collect();
            pager.section(text.join("\n"), true);
            if pager.full() { break }
        }
        if pager.out.pages.is_empty() { return Read::NoText }
    } else {
        // Le corps d'abord, puis les zones de texte, notes et en-têtes.
        let mut all: Vec<(u64, String)> = parsed.iter().flat_map(|(_, list)| texts(list)).collect();
        all.sort_by_key(|(kind, _)| *kind != 0);
        if all.is_empty() { return Read::NoText }
        pager.section(all.into_iter().map(|(_, t)| t).collect::<Vec<_>>().join("\n\n"), false);
    }
    Read::Text(Box::new(pager.finish()))
}

#[cfg(test)]
pub mod tests {
    use super::*;

    fn varint(mut n: u64, out: &mut Vec<u8>) {
        while n >= 0x80 { out.push(n as u8 | 0x80); n >>= 7; }
        out.push(n as u8);
    }
    pub fn int(field: u64, value: u64) -> Vec<u8> { let mut b = vec![]; varint(field << 3, &mut b); varint(value, &mut b); b }
    pub fn bytes(field: u64, value: &[u8]) -> Vec<u8> {
        let mut b = vec![];
        varint(field << 3 | 2, &mut b);
        varint(value.len() as u64, &mut b);
        b.extend_from_slice(value);
        b
    }
    pub fn reference(field: u64, id: u64) -> Vec<u8> { bytes(field, &int(1, id)) }
    pub fn text(kind: u64, text: &str) -> Vec<u8> { [int(1, kind), bytes(3, text.as_bytes())].concat() }

    /// Un `.iwa` : ses objets (identifiant, type, message) en un ArchiveInfo chacun, compressés
    /// en Snappy par de simples littéraux, en morceaux de 64 Ko.
    pub fn iwa(objects: &[(u64, u32, Vec<u8>)]) -> Vec<u8> {
        let mut plain = vec![];
        for (id, kind, body) in objects {
            let info = [int(1, *id), bytes(2, &[int(1, u64::from(*kind)), int(3, body.len() as u64)].concat())].concat();
            varint(info.len() as u64, &mut plain);
            plain.extend(info);
            plain.extend(body);
        }
        let mut out = vec![];
        for chunk in plain.chunks(65_536) {
            let mut block = vec![];
            varint(chunk.len() as u64, &mut block);
            let n = chunk.len() - 1;
            if n < 60 { block.push((n as u8) << 2); } else { block.push(62 << 2); block.extend_from_slice(&(n as u32).to_le_bytes()[..3]); }
            block.extend_from_slice(chunk);
            out.push(0);
            out.extend_from_slice(&(block.len() as u32).to_le_bytes()[..3]);
            out.extend(block);
        }
        out
    }

    #[test]
    fn snappy_avec_copies() {
        // « abc », puis une copie de 9 octets à 3 en arrière ; puis une copie trop lointaine.
        let mut out = vec![];
        assert!(snappy(&[12, 2 << 2, b'a', b'b', b'c', 5 << 2 | 1, 3], &mut out, 100).is_some());
        assert_eq!(out, b"abcabcabcabc");
        assert!(snappy(&[12, 2 << 2, b'a', b'b', b'c', 5 << 2 | 1, 9], &mut vec![], 100).is_none());
        assert!(snappy(&[200, 1, 0, b'a'], &mut vec![], 100).is_none(), "plus grand que le plafond");
        assert!(unpack(&[1, 3, 0, 0, 1, 0, b'a'], 100).is_none());
    }

    #[test]
    fn objets_et_textes() {
        let data = unpack(&iwa(&[(7, STORAGE, text(0, "Le réacteur\u{2028}à piston\u{FFFC}")), (8, 3, vec![1, 2, 3])]), 1 << 20).unwrap();
        let objects = objects(&data);
        assert_eq!(objects.iter().map(|o| (o.id, o.kind)).collect::<Vec<_>>(), [(7, STORAGE), (8, 3)]);
        assert_eq!(storage(objects[0].body), (0, "Le réacteur\nà piston".to_string()));
        // Un message tronqué s'arrête sans paniquer.
        assert!(fields(&[0x1a, 0x05, b'a']).next().is_none());
    }
}
