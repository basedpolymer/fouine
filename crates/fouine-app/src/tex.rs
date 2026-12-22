//! Le TeX d'une formule en signes ordinaires, là où on ne la dessine pas : un extrait dans la liste, un titre dans
//! le plan. « ⟨r²⟩₀ = nl² » se lit d'un coup d'œil ; la formule exacte est sur la page.
use crate::surligne::{Formes, Marque};

/// Les marques d'un mot trouvé, dans un extrait : elles passent telles quelles.
fn marque(c: char) -> bool { matches!(c, '\u{1}' | '\u{2}') }

/// Où sont les formules d'un texte, marques comprises, et si chacune a sa ligne à elle (`\[…\]`).
pub fn formules(texte: &str) -> Vec<(std::ops::Range<usize>, bool)> {
    let (mut out, mut i) = (vec![], 0);
    while let Some(d) = texte[i..].find('\\').map(|n| i + n) {
        let (ferme, seule) = match texte.as_bytes().get(d + 1) {
            Some(b'(') => ("\\)", false),
            Some(b'[') => ("\\]", true),
            // `\\` n'ouvre rien : le signe suivant est déjà pris.
            Some(b'\\') => { i = d + 2; continue }
            _ => { i = d + 1; continue }
        };
        let Some(f) = texte[d + 2..].find(ferme) else { break };
        i = d + 2 + f + 2;
        out.push((d..i, seule));
    }
    out
}

/// Les mots trouvés d'un texte. Dans une formule, dessinée d'un bloc, c'est elle qui est surlignée ; le nom d'une
/// commande (`\sum`) n'est pas un mot.
pub fn marques(formes: &Formes, texte: &str) -> Vec<Marque> {
    let mut v = formes.marques(texte);
    if v.is_empty() || !texte.contains('\\') { return v }
    let f = formules(texte);
    v.retain_mut(|(r, _)| {
        let Some((x, _)) = f.iter().find(|x| x.0.start < r.end && r.start < x.0.end) else { return true };
        if texte[..r.start].ends_with('\\') { return false }
        *r = r.start.min(x.start)..r.end.max(x.end);
        true
    });
    v.dedup_by(|b, a| b.0.start < a.0.end);
    v
}

/// Un extrait sans TeX. Coupé dans une formule, il en garde un bout : ce qui précède un `\)` seul, ce qui suit un `\(`.
pub fn sans_tex(texte: &str) -> String {
    if !texte.contains('\\') { return texte.to_owned() }
    let place = |s: &str, marques: [&str; 2]| marques.iter().filter_map(|m| s.find(m)).min();
    let (mut out, mut reste) = (String::with_capacity(texte.len()), texte);
    let (ouvre, ferme) = (["\\(", "\\["], ["\\)", "\\]"]);
    if let Some(f) = place(reste, ferme) && place(reste, ouvre).is_none_or(|o| f < o) {
        // Le début est tronqué : la formule commence au plus tard au mot de son premier signe de TeX.
        let tete = &reste[..f];
        let tex = tete.find(['\\', '^', '_', '{']).unwrap_or(tete.len());
        let mot = tete[..tex].rfind(char::is_whitespace).map_or(0, |i| i + 1);
        out.push_str(&tete[..mot]);
        out.push_str(&clair(&tete[mot..]));
        reste = &reste[f + 2..];
    }
    while let Some(o) = place(reste, ouvre) {
        out.push_str(&reste[..o]);
        let dedans = &reste[o + 2..];
        let f = place(dedans, ferme);
        out.push_str(&clair(&dedans[..f.unwrap_or(dedans.len())]));
        reste = f.map_or("", |f| &dedans[f + 2..]);
    }
    out + reste
}

/// Le contenu d'une formule en signes ordinaires.
pub fn clair(tex: &str) -> String {
    let c: Vec<char> = tex.chars().collect();
    let s = Lecture { c: &c, i: 0, fond: 0 }.suite(false);
    let mut out = String::with_capacity(s.len());
    // Une espace au plus, et aucune au bord ni après une parenthèse ouvrante.
    for x in s.chars() { if x != ' ' || !out.is_empty() && !out.ends_with([' ', '(', '⟨', '[']) { out.push(x); } }
    out.trim_end().to_owned()
}

struct Lecture<'a> { c: &'a [char], i: usize, fond: usize }

impl Lecture<'_> {
    fn voit(&self) -> Option<char> { self.c.get(self.i).copied() }
    fn saute_blancs(&mut self) { while self.voit().is_some_and(char::is_whitespace) { self.i += 1; } }

    /// Jusqu'à l'accolade qui ferme, ou la fin.
    fn suite(&mut self, groupe: bool) -> String {
        let mut out = String::new();
        self.fond += 1;
        while let Some(x) = self.voit() {
            if x == '}' && groupe { self.i += 1; break }
            out.push_str(&self.atome());
        }
        self.fond -= 1;
        out
    }

    fn atome(&mut self) -> String {
        let Some(x) = self.voit() else { return String::new() };
        self.i += 1;
        match x {
            // Un TeX absurde ne vide pas la pile.
            '{' if self.fond < 60 => self.suite(true),
            '{' | '}' | '$' => String::new(),
            '\\' => self.commande(),
            '^' | '_' => { let a = self.argument(); indice(&a, x == '^') }
            '~' | '&' => " ".into(),
            '\'' => "′".into(),
            '-' => "−".into(),
            x if x.is_whitespace() => " ".into(),
            x => x.into(),
        }
    }

    fn argument(&mut self) -> String { self.saute_blancs(); self.atome() }
    /// `[…]`, s'il y est.
    fn option(&mut self) -> Option<String> {
        self.saute_blancs();
        if self.voit() != Some('[') { return None }
        let f = self.c[self.i..].iter().position(|x| *x == ']')?;
        let s = self.c[self.i + 1..self.i + f].iter().collect::<String>();
        self.i += f + 1;
        Some(s)
    }

    fn commande(&mut self) -> String {
        // Le nom d'une commande n'est pas un mot : s'il est marqué, ses marques tombent.
        let marquee = self.voit().is_some_and(marque);
        self.i += usize::from(marquee);
        let debut = self.i;
        while self.voit().is_some_and(|c| c.is_ascii_alphabetic()) { self.i += 1; }
        let nom: String = self.c[debut..self.i].iter().collect();
        self.i += usize::from(marquee && self.voit().is_some_and(marque));
        if nom.is_empty() {
            let Some(x) = self.voit() else { return String::new() };
            self.i += 1;
            return match x { ',' | ';' | ':' | ' ' | '\\' | '>' => " ".into(), '!' | '(' | ')' | '[' | ']' => String::new(), '|' => "‖".into(), x => x.into() };
        }
        self.nommee(&nom)
    }

    fn nommee(&mut self, nom: &str) -> String {
        match nom {
            "frac" | "dfrac" | "tfrac" | "cfrac" => { let (a, b) = (self.argument(), self.argument()); format!("{}/{}", serre(&a), serre(&b)) }
            "binom" | "dbinom" | "tbinom" => { let (a, b) = (self.argument(), self.argument()); format!("({a} {b})") }
            "sqrt" => { let n = self.option(); let a = self.argument(); format!("{}√{}", n.map_or_else(String::new, |n| indice(&n, true)), serre(&a)) }
            "text" | "textrm" | "textbf" | "textit" | "mbox" | "mathrm" | "mathbf" | "mathit" | "mathsf" | "mathtt" | "mathcal" | "mathscr" | "mathfrak" | "mathbb" | "boldsymbol" | "bm"
                | "operatorname" | "overline" | "underline" | "bar" | "hat" | "widehat" | "vec" | "tilde" | "widetilde" | "dot" | "ddot" | "acute" | "grave" | "breve" | "check" | "mathring"
                | "overrightarrow" | "overleftarrow" | "boxed" | "substack" | "mathbin" | "mathrel" | "mathop" | "mathord" | "phantom" | "ce" => {
                if nom == "operatorname" && self.voit() == Some('*') { self.i += 1; }
                let a = self.argument();
                if nom == "phantom" { String::new() } else { a }
            }
            // La légende d'une accolade n'est pas dans la formule.
            "underbrace" | "overbrace" => {
                let a = self.argument();
                self.saute_blancs();
                if matches!(self.voit(), Some('_' | '^')) { self.i += 1; self.argument(); }
                a
            }
            "overset" | "underset" | "stackrel" => { self.argument(); self.argument() }
            "xrightarrow" => { self.option(); self.argument(); " → ".into() }
            "xleftarrow" => { self.option(); self.argument(); " ← ".into() }
            "tag" => format!(" ({})", self.argument()),
            "color" | "textcolor" => { self.argument(); String::new() }
            "begin" => { let e = self.argument(); if e == "array" { self.argument(); } " ".into() }
            "end" => { self.argument(); " ".into() }
            "left" | "right" | "middle" | "big" | "Big" | "bigg" | "Bigg" | "bigl" | "bigr" | "Bigl" | "Bigr" | "biggl" | "biggr" | "Biggl" | "Biggr" => {
                self.saute_blancs();
                if self.voit() == Some('.') { self.i += 1; }
                String::new()
            }
            "displaystyle" | "textstyle" | "scriptstyle" | "limits" | "nolimits" | "nonumber" => String::new(),
            "quad" | "qquad" => " ".into(),
            _ => match SIGNES.iter().find(|s| s.0 == nom) {
                Some((_, s)) => { if self.voit().is_some_and(char::is_whitespace) && s.chars().all(char::is_alphabetic) { self.saute_blancs(); } (*s).into() }
                // Une fonction (sin, ln, exp) se détache de ce qu'elle prend ; un nom inconnu aussi.
                None => format!("{nom}{}", if self.voit().is_some_and(|c| c.is_alphanumeric() || c == '\\' || c.is_whitespace()) { " " } else { "" }),
            },
        }
    }
}

/// Entre parenthèses, si le morceau est une expression à plusieurs termes.
fn serre(s: &str) -> String {
    let s = s.trim();
    if s.chars().count() > 1 && s.contains([' ', '+', '−', '/', '=', '·', '×', '±']) && !(s.starts_with('(') && s.ends_with(')') && !s[1..s.len() - 1].contains(['(', ')'])) { format!("({s})") } else { s.into() }
}

/// En exposant ou en indice : les petits signes d'Unicode s'ils y sont tous, sinon « ^ » ou « _ ».
fn indice(s: &str, haut: bool) -> String {
    let s = s.trim();
    if s.is_empty() { return String::new() }
    if haut && matches!(s, "∘" | "°") { return "°".into() }
    if haut && s.chars().all(|c| c == '′') { return s.into() }
    let (grands, petits) = if haut { ("0123456789+−=()ni", "⁰¹²³⁴⁵⁶⁷⁸⁹⁺⁻⁼⁽⁾ⁿⁱ") } else { ("0123456789+−=()", "₀₁₂₃₄₅₆₇₈₉₊₋₌₍₎") };
    let petit = |c: char| if marque(c) { Some(c) } else { grands.chars().position(|g| g == c).and_then(|i| petits.chars().nth(i)) };
    if let Some(p) = s.chars().map(petit).collect::<Option<String>>() { return p }
    format!("{}{}", if haut { '^' } else { '_' }, serre(s))
}

const SIGNES: &[(&str, &str)] = &[
    ("alpha", "α"), ("beta", "β"), ("gamma", "γ"), ("delta", "δ"), ("epsilon", "ε"), ("varepsilon", "ε"), ("zeta", "ζ"), ("eta", "η"), ("theta", "θ"), ("vartheta", "θ"),
    ("iota", "ι"), ("kappa", "κ"), ("lambda", "λ"), ("mu", "μ"), ("nu", "ν"), ("xi", "ξ"), ("pi", "π"), ("rho", "ρ"), ("varrho", "ρ"), ("sigma", "σ"), ("tau", "τ"), ("upsilon", "υ"),
    ("phi", "φ"), ("varphi", "φ"), ("chi", "χ"), ("psi", "ψ"), ("omega", "ω"), ("Gamma", "Γ"), ("Delta", "Δ"), ("Theta", "Θ"), ("Lambda", "Λ"), ("Xi", "Ξ"), ("Pi", "Π"),
    ("Sigma", "Σ"), ("Phi", "Φ"), ("Psi", "Ψ"), ("Omega", "Ω"), ("cdot", "·"), ("times", "×"), ("div", "÷"), ("pm", "±"), ("mp", "∓"), ("ast", "*"), ("star", "⋆"), ("circ", "∘"),
    ("bullet", "•"), ("oplus", "⊕"), ("otimes", "⊗"), ("approx", "≈"), ("sim", "∼"), ("simeq", "≃"), ("cong", "≅"), ("equiv", "≡"), ("propto", "∝"), ("ne", "≠"), ("neq", "≠"),
    ("le", "≤"), ("leq", "≤"), ("ge", "≥"), ("geq", "≥"), ("ll", "≪"), ("gg", "≫"), ("lt", "<"), ("gt", ">"), ("lesssim", "≲"), ("gtrsim", "≳"), ("sum", "∑"), ("prod", "∏"), ("int", "∫"),
    ("iint", "∬"), ("iiint", "∭"), ("oint", "∮"), ("partial", "∂"), ("nabla", "∇"), ("infty", "∞"), ("to", "→"), ("rightarrow", "→"), ("longrightarrow", "→"), ("leftarrow", "←"),
    ("leftrightarrow", "↔"), ("Rightarrow", "⇒"), ("Longrightarrow", "⇒"), ("implies", "⇒"), ("Leftrightarrow", "⇔"), ("Longleftrightarrow", "⇔"), ("iff", "⇔"), ("mapsto", "↦"),
    ("rightleftharpoons", "⇌"), ("rightleftarrows", "⇄"), ("leftrightarrows", "⇆"), ("uparrow", "↑"), ("downarrow", "↓"), ("langle", "⟨"), ("rangle", "⟩"), ("lvert", "|"), ("rvert", "|"),
    ("vert", "|"), ("mid", "|"), ("lVert", "‖"), ("rVert", "‖"), ("Vert", "‖"), ("lbrace", "{"), ("rbrace", "}"), ("backslash", "\\"), ("in", "∈"), ("notin", "∉"), ("subset", "⊂"), ("cup", "∪"), ("cap", "∩"),
    ("wedge", "∧"), ("vee", "∨"), ("forall", "∀"), ("exists", "∃"), ("varnothing", "∅"), ("emptyset", "∅"), ("perp", "⊥"), ("parallel", "∥"), ("angle", "∠"), ("degree", "°"), ("prime", "′"), ("ell", "ℓ"), ("hbar", "ℏ"),
    ("square", "□"), ("dots", "…"), ("ldots", "…"), ("cdots", "⋯"), ("vdots", "⋮"), ("ddots", "⋱"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn une_formule_en_signes_ordinaires() {
        for (tex, dit) in [(r"\langle r^2\rangle_0 = nl^2C_\infty\alpha^2", "⟨r²⟩₀ = nl²C_∞α²"), (r"\frac{a+b}{2}", "(a+b)/2"), (r"\dfrac{n l^2}{6}", "(n l²)/6"),
            (r"l = 1{,}54\cdot 10^{-8}\ \text{cm}", "l = 1,54· 10⁻⁸ cm"), (r"\sqrt{\rho}", "√ρ"), (r"\sqrt[3]{V}", "³√V"), (r"R_{\mathrm{et}}", "R_et"), (r"90^\circ", "90°"), (r"\left(\frac{x}{y}\right)", "(x/y)"),
            (r"\underbrace{nl^2}_{\text{chaîne libre}}\;x", "nl² x"), (r"\sin\theta", "sin θ"), (r"\ln x", "ln x"), (r"\begin{pmatrix} a & b \\ c & d \end{pmatrix}", "a b c d"), (r"f'", "f′"), ("", "")] {
            assert_eq!(clair(tex), dit, "{tex}");
        }
        for t in [r"\", r"\frac", r"\frac{", "^", "}", "}{", r"\sqrt[", r"\begin", "é^é_"] { clair(t); }
        clair(&"{".repeat(100_000));
    }

    #[test]
    fn un_extrait_sans_tex() {
        assert_eq!(sans_tex(r"La taille \(\langle r^2\rangle\), en \[x\] puis C:\dossier"), r"La taille ⟨r²⟩, en x puis C:\dossier");
        // Coupé dans une formule, par un bout ou par l'autre.
        assert_eq!(sans_tex(r"\alpha^2\) croît quand \(\bet"), "α² croît quand bet");
        // Un mot trouvé dans la formule garde sa marque, pas le nom d'une commande.
        assert_eq!(sans_tex("\\(\u{1}gravier\u{2} = \\\u{1}sum\u{2}_i l_i\\)"), "\u{1}gravier\u{2} = ∑_i l_i");
        assert_eq!(sans_tex("rien à changer"), "rien à changer");
        assert_eq!(sans_tex(r"l'aire - soit nl^2\) donc"), "l'aire - soit nl² donc");
    }

    #[test]
    fn les_formules_d_un_texte() {
        let t = r"a \(x\) b \[y \text{(z)}\] c \\(d\) \(seul";
        assert_eq!(formules(t).into_iter().map(|(r, s)| (&t[r], s)).collect::<Vec<_>>(), [(r"\(x\)", false), (r"\[y \text{(z)}\]", true)]);
    }
}
