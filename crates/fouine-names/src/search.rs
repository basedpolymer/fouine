//! Chercher un nom : tout relire, mot par mot, puis classer.
use crate::Class;
use crate::index::{Index, NO_PARENT, View, is_letter};
use crate::key;
use fouine_core::text;
use aho_corasick::{AhoCorasick, AhoCorasickKind};
use memchr::memmem;

/// Les mots au-delà n'apportent plus rien.
const MAX_WORDS: usize = 8;
/// En dessous de ce nombre de réponses, on tolère les fautes.
const FEW: usize = 3;
/// Mots voisins essayés à la place d'un mot mal tapé.
const MAX_FORMS: usize = 16;
const DAY: f32 = 86_400.0;

pub(crate) struct Query { words: Vec<String>, /// Les mots, séparés par une espace.
    whole: String, now: u32 }

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Found { pub entry: u32, pub score: f32, pub approximate: bool }

impl Query {
    /// `None` : rien à chercher.
    pub fn new(text: &str, now: u64) -> Option<Self> {
        let folded = key(text);
        let mut words: Vec<String> = vec![];
        for w in text::words(&folded) { if words.len() < MAX_WORDS && !words.iter().any(|x| x == w) { words.push(w.into()); } }
        if words.is_empty() { return None }
        Some(Self { whole: words.join(" "), words, now: now as u32 })
    }

    /// Les `limit` meilleures réponses, la meilleure d'abord.
    pub fn run(&self, index: &Index, limit: usize) -> Vec<Found> {
        let v = index.view();
        if v.parent.is_empty() || limit == 0 { return vec![] }
        let exact: Vec<Vec<&[u8]>> = self.words.iter().map(|w| vec![w.as_bytes()]).collect();
        let (mut best, total, seen) = self.rank(v, limit, &exact, false);
        if total >= FEW { return best }
        // Un mot qui existe est cru tel quel ; si tous existent sans jamais se croiser, on doute de tous.
        let mut doubt = u8::MAX & !seen;
        if total == 0 && (0..self.words.len()).all(|w| seen >> w & 1 != 0 || tolerance(&self.words[w]) == 0) { doubt = u8::MAX; }
        let mut close = exact.clone();
        let parts = pieces(v.vocab, if v.vocab.len() < 200_000 { 1 } else { threads() });
        for (w, word) in self.words.iter().enumerate() {
            if doubt >> w & 1 != 0 { close[w].extend(neighbours(&parts, word)); }
        }
        if close != exact {
            let (near, ..) = self.rank(v, limit, &close, true);
            best.extend(near.into_iter().filter(|n| !best.iter().any(|b| b.entry == n.entry)).collect::<Vec<_>>());
            best.truncate(limit);
        }
        best
    }

    /// `forms` : pour chaque mot, ce qu'on accepte de lire à sa place. Rend aussi le nombre de
    /// réponses et les mots (en bits) qu'au moins un nom porte.
    fn rank(&self, v: View, limit: usize, forms: &[Vec<&[u8]>], approximate: bool) -> (Vec<Found>, usize, u8) {
        let (n, names) = (v.parent.len(), v.fold_at.len() - 1);
        let all = ((1u16 << self.words.len()) - 1) as u8;
        let threads = if n < 20_000 { 1 } else { threads() };
        // D'abord les noms différents : quels mots chacun porte, et ce qu'il vaut.
        let mut own = vec![(0u8, 0f32); names];
        let step = names.div_ceil(threads);
        let seen = std::thread::scope(|s| {
            let work = |first: usize, part: &mut [(u8, f32)]| {
                for (w, f) in forms.iter().enumerate() { mark(v, first, part, 1 << w, f); }
                let mut seen = 0;
                for (k, o) in part.iter_mut().enumerate().filter(|x| x.1.0 != 0) {
                    seen |= o.0;
                    o.1 = self.name_score(v.folded(first + k), o.0, forms);
                }
                seen
            };
            let mut parts = own.chunks_mut(step).enumerate();
            let first = parts.next().expect("au moins un nom").1;
            let others: Vec<_> = parts.map(|(k, p)| s.spawn(move || work(k * step, p))).collect();
            others.into_iter().fold(work(0, first), |m, h| m | h.join().expect("lecture des noms"))
        });
        // Les autres mots peuvent venir d'un dossier qui contient l'entrée.
        let full: Vec<u8> = if all == 1 { vec![] } else {
            let mut full = vec![0u8; n];
            for i in 0..n {
                let p = v.parent[i];
                full[i] = own[v.name[i] as usize].0 | if p == NO_PARENT { 0 } else { full[p as usize] };
            }
            full
        };
        let (own, full) = (&own, &full);
        let part = move |from: usize, to: usize| {
            let (mut best, mut total, mut floor) = (Vec::with_capacity(2 * limit), 0, f32::MIN);
            for i in from..to {
                let (words, score) = own[v.name[i] as usize];
                if words == 0 || !full.is_empty() && full[i] != all { continue }
                total += 1;
                // Aucune place n'ajoute plus de 2 points : inutile de regarder de plus près.
                if score + 2.0 <= floor { continue }
                best.push(Found { entry: i as u32, score: score + self.place_score(v, i), approximate });
                if best.len() == 2 * limit { keep(&mut best, limit); floor = best.iter().map(|f| f.score).fold(f32::MAX, f32::min); }
            }
            (best, total)
        };
        let step = n.div_ceil(threads);
        let parts: Vec<_> = std::thread::scope(|s| {
            let h: Vec<_> = (1..threads).map(|k| s.spawn(move || part((k * step).min(n), ((k + 1) * step).min(n)))).collect();
            std::iter::once(part(0, step.min(n))).chain(h.into_iter().map(|h| h.join().expect("classement"))).collect()
        });
        let (mut best, mut total) = (vec![], 0);
        for (b, t) in parts { best.extend(b); total += t; }
        keep(&mut best, limit);
        best.sort_unstable_by(order);
        (best, total, seen)
    }

    fn name_score(&self, name: &[u8], own: u8, forms: &[Vec<&[u8]>]) -> f32 {
        let stem = match memchr::memrchr(b'.', name) { Some(d) if d > 0 => &name[..d], _ => name };
        let (mut score, mut covered) = (0.0, 0);
        for (w, forms) in forms.iter().enumerate() {
            if own >> w & 1 == 0 { score += 0.5; continue }
            let (mut best, mut len) = (0.6, forms[0].len());
            // La première forme est le mot tapé, les suivantes sont de plus en plus loin.
            for (rank, f) in forms.iter().enumerate() {
                if best >= 2.0 { break }
                for p in memmem::find_iter(name, f) {
                    let starts = p == 0 || !is_letter(name[p - 1]);
                    let ends = name.get(p + f.len()).is_none_or(|c| !is_letter(*c));
                    let value = match (starts, ends) { (true, true) => 3.0, (true, false) => 2.0, _ => 0.6 } - rank as f32 * 0.02;
                    if value > best { (best, len) = (value, f.len()); }
                    if best >= 2.5 { break }
                }
            }
            covered += len;
            score += best;
        }
        score += 2.5 * (covered as f32 / stem.len().max(1) as f32).min(1.0);
        if same_words(stem, &self.whole) || same_words(name, &self.whole) { score + 5.0 }
        else if name.starts_with(self.words[0].as_bytes()) { score + 0.7 } else { score }
    }

    /// Au plus 1,8.
    fn place_score(&self, v: View, i: usize) -> f32 {
        let flags = v.flags[i];
        let class = match Class::from_bits(flags >> 1) { Class::User => 0.0, Class::System => 2.0, Class::Hidden => 3.0, Class::Cache => 7.0 };
        let age = self.now.saturating_sub(v.mtime[i]) as f32 / DAY;
        1.5 / (1.0 + age / 30.0) - class - 0.06 * (flags >> 3) as f32 + if flags & 1 != 0 { 0.3 } else { 0.0 }
    }
}

/// Pose `bit` sur chaque nom qui contient une de ces formes. `out` commence au nom `first`.
fn mark(v: View, first: usize, out: &mut [(u8, f32)], bit: u8, forms: &[&[u8]]) {
    let starts = &v.fold_at[first..=first + out.len()];
    let lo = starts[0] as usize;
    let blob = &v.fold[lo..starts[out.len()] as usize];
    let mut at = 0;
    let mut see = |pos: usize| {
        let pos = (pos + lo) as u32;
        // Les occurrences se suivent : le prochain nom est presque toujours tout près.
        let mut steps = 0;
        while starts[at + 1] <= pos {
            at += 1;
            steps += 1;
            if steps == 16 { at += starts[at..].partition_point(|s| *s <= pos) - 1; break }
        }
        out[at].0 |= bit;
    };
    match forms {
        // Une lettre seule ne vaut qu'en tête de mot.
        [[c]] => for p in memchr::memchr_iter(*c, blob) { if p == 0 || !is_letter(blob[p - 1]) { see(p) } },
        [word] => for p in memmem::find_iter(blob, word) { see(p) },
        many => if let Ok(all) = AhoCorasick::builder().kind(Some(AhoCorasickKind::DFA)).build(many) { for m in all.find_iter(blob) { see(m.start()) } },
    }
}

fn threads() -> usize { std::thread::available_parallelism().map_or(2, |n| n.get()).min(6) }

/// Coupe le vocabulaire entre deux mots.
fn pieces(vocab: &[u8], count: usize) -> Vec<&[u8]> {
    let (mut out, mut rest) = (vec![], vocab);
    for left in (1..=count).rev() {
        let cut = if left == 1 { rest.len() } else {
            let near = rest.len() / left;
            memchr::memchr(0, &rest[near..]).map_or(rest.len(), |z| near + z + 1)
        };
        out.push(&rest[..cut]);
        rest = &rest[cut..];
    }
    out
}

/// Les mots qui existent à une faute près de celui-ci, puis à deux ; le plus proche d'abord.
fn neighbours<'a>(vocab: &[&'a [u8]], word: &str) -> Vec<&'a [u8]> {
    let look = |part: &'a [u8], errors| {
        let mut out: Vec<&'a [u8]> = vec![];
        near(part, word.as_bytes(), errors, |p| {
            let from = memchr::memrchr(0, &part[..p]).map_or(0, |z| z + 1);
            let to = p + memchr::memchr(0, &part[p..]).unwrap_or(part.len() - p);
            out.push(&part[from..to]);
        });
        out
    };
    let mut out: Vec<&[u8]> = vec![];
    for errors in 1..=tolerance(word) {
        out = std::thread::scope(|s| {
            let others: Vec<_> = vocab[1..].iter().map(|p| s.spawn(move || look(p, errors))).collect();
            let mut out = look(vocab[0], errors);
            for h in others { out.extend(h.join().expect("vocabulaire")); }
            out
        });
        if !out.is_empty() { break }
    }
    out.sort_by_key(|w| (w.len().abs_diff(word.len()), *w));
    out.truncate(MAX_FORMS);
    out
}

/// À égalité, les parents et les premiers venus : l'ordre ne saute pas d'une frappe à l'autre.
fn order(a: &Found, b: &Found) -> std::cmp::Ordering { b.score.total_cmp(&a.score).then(a.entry.cmp(&b.entry)) }
fn keep(v: &mut Vec<Found>, limit: usize) {
    if v.len() > limit { v.select_nth_unstable_by(limit - 1, order); v.truncate(limit); }
}

/// « foo_bar » et « foo bar » sont le même nom.
fn same_words(name: &[u8], whole: &str) -> bool {
    name.len() == whole.len() && name.iter().zip(whole.as_bytes()).all(|(a, b)| a == b || *b == b' ' && !is_letter(*a))
}

/// Fautes admises. Un mot court en est déjà un autre à une lettre près, un nombre n'est pas une faute.
fn tolerance(word: &str) -> usize {
    if word.bytes().any(|b| b.is_ascii_digit()) { return 0 }
    match word.len() { 5..9 => 1, 9..32 => 2, _ => 0 }
}

/// Toutes les places où un mot commence par `word` à `errors` fautes près : lettre changée, ajoutée,
/// oubliée, ou deux voisines échangées. Automate en bits (Wu et Manber) : le bit `i` dit que les
/// `i` premières lettres sont reconnues, et le bit 0 qu'un mot commence ici.
fn near(blob: &[u8], word: &[u8], errors: usize, mut see: impl FnMut(usize)) {
    let mut mask = [0u64; 256];
    for (i, b) in word.iter().enumerate() { mask[*b as usize] |= 2 << i; }
    let goal = 1u64 << word.len();
    let (mut now, mut before) = ([0u64; 3], [0u64; 3]);
    let (mut previous, mut start) = (0u64, true);
    let mut done = false;
    for (p, b) in blob.iter().enumerate() {
        if *b == 0 {
            (now, before, previous, start, done) = ([0; 3], [0; 3], 0, true, false);
            continue;
        }
        if start { for (k, r) in now.iter_mut().enumerate().take(errors + 1) { *r |= (1 << (k + 1)) - 1; } }
        let m = mask[*b as usize];
        let old = now;
        now[0] = (old[0] << 1) & m;
        for k in 1..=errors {
            let swapped = (before[k - 1] << 2) & (m << 1) & previous;
            now[k] = (old[k] << 1) & m | old[k - 1] | old[k - 1] << 1 | now[k - 1] << 1 | swapped;
        }
        (before, previous) = (old, m);
        start = !is_letter(*b);
        if !done && now[errors] & goal != 0 { see(p); done = true; }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn le_vocabulaire_se_coupe_entre_deux_mots() {
        let vocab = b"\0facture\0lecture\0fracture\0manufacture\0";
        for n in 1..9 {
            let parts = pieces(vocab, n);
            assert_eq!(parts.concat(), vocab);
            assert!(parts.iter().all(|p| p.is_empty() || p.ends_with(b"\0")), "{n}");
            assert_eq!(neighbours(&parts, "factrue"), [b"facture"], "{n}");
        }
    }

    #[test]
    fn fautes_admises() {
        let hit = |name: &str, w: &str| { let mut n = 0; near(name.as_bytes(), w.as_bytes(), tolerance(w), |_| n += 1); n > 0 };
        for (name, w) in [("facture 2025.pdf", "factrue"), ("ma facture", "fcture"), ("la-facture", "facturre"), ("facture", "factyre"),
                          ("thermodynamique", "termodinamique"), ("facture", "factures")] { assert!(hit(name, w), "{name} {w}"); }
        for (name, w) in [("fracture", "facturier"), ("manufacture", "factrue"), ("lecture", "facture"), ("thermos", "termodinamique")] {
            assert!(!hit(name, w), "{name} {w}");
        }
    }
}
