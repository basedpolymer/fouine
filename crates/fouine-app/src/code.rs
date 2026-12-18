//! Les pages de code : mots-clés, chaînes, commentaires, nombres, balises, clés, variables,
//! reconnus sans analyseur, en une passe linéaire. La page reste en nuances d'encre : la seule
//! couleur de Fouine est celle du surligneur.
use std::ops::Range;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Genre { MotCle, Chaine, Commentaire, Nombre, Balise, Cle, Variable }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cles { Json, Yaml, Ini, Css }

#[derive(Debug, Clone, Default)]
pub struct Langage {
    id: &'static str,
    lignes: &'static [&'static str],
    blocs: &'static [(&'static str, &'static str)],
    guillemets: &'static str,
    multilignes: &'static str,
    /// `'a'` est un caractère, `'a` une durée de vie : seul le premier est une chaîne.
    caractere: bool,
    triples: bool,
    echappements: bool,
    mots: &'static str,
    casse_libre: bool,
    directives: bool,
    annotations: bool,
    attributs_diese: bool,
    dollars: bool,
    pourcents: bool,
    balisage: bool,
    latex: bool,
    cles: Option<Cles>,
    extras: &'static str,
}

const C: &[(&str, &str)] = &[("/*", "*/")];
const BASE: Langage = Langage { id: "", lignes: &[], blocs: &[], guillemets: "\"'", multilignes: "", caractere: false, triples: false, echappements: true,
    mots: "", casse_libre: false, directives: false, annotations: false, attributs_diese: false, dollars: false, pourcents: false, balisage: false,
    latex: false, cles: None, extras: "" };

impl Langage {
    /// `None` pour la prose et les données (texte, Markdown, CSV, HTML, XML) : rien à colorer.
    pub fn de(ext: &str) -> Option<Self> {
        let l = match ext.to_lowercase().as_str() {
            "swift" => Langage { id: "swift", lignes: &["//"], blocs: C, guillemets: "\"", triples: true, directives: true, annotations: true,
                mots: "associatedtype class deinit enum extension fileprivate func import init inout internal let open operator private precedencegroup protocol public rethrows static struct subscript typealias var break case catch continue default defer do else fallthrough for guard if in repeat return throw switch where while as false is nil self Self super throws true try await async actor some any lazy weak unowned mutating nonmutating override final required convenience dynamic indirect optional get set willSet didSet consuming borrowing macro", ..BASE },
            "c" | "h" | "cc" | "cpp" | "cxx" | "hh" | "hpp" | "m" | "mm" => Langage { id: "c", lignes: &["//"], blocs: C, caractere: true, directives: true, annotations: matches!(ext, "m" | "mm"),
                mots: "auto break case char const continue default do double else enum extern float for goto if inline int long register restrict return short signed sizeof static struct switch typedef union unsigned void volatile while bool true false NULL nullptr alignas alignof asm catch class constexpr const_cast decltype delete dynamic_cast explicit export friend mutable namespace new noexcept operator private protected public reinterpret_cast static_assert static_cast template this thread_local throw try typeid typename using virtual override final concept requires self super id nil YES NO instancetype BOOL", ..BASE },
            "js" | "mjs" | "cjs" | "jsx" => Langage { id: "js", lignes: &["//"], blocs: C, multilignes: "`", annotations: true, extras: "$", mots: JS, ..BASE },
            "ts" | "tsx" => Langage { id: "ts", lignes: &["//"], blocs: C, multilignes: "`", annotations: true, extras: "$",
                mots: concat!("break case catch class const continue debugger default delete do else export extends finally for function if import in instanceof let new return super switch this throw try typeof var void while with yield async await of static get set null undefined true false NaN Infinity from as",
                    " interface type enum implements private protected public readonly abstract declare namespace module keyof infer is any unknown never string number boolean symbol bigint object satisfies override"), ..BASE },
            "java" | "kt" | "kts" | "scala" | "groovy" | "gradle" => Langage { id: "jvm", lignes: &["//"], blocs: C, caractere: true, triples: true, annotations: true,
                mots: "abstract assert boolean break byte case catch char class const continue default do double else enum extends final finally float for goto if implements import instanceof int interface long native new package private protected public return short static strictfp super switch synchronized this throw throws transient try void volatile while var record sealed permits yield true false null fun val when is in object companion data inline internal lateinit open override suspend typealias by init def trait with match lazy implicit type given using then as", ..BASE },
            "cs" => Langage { id: "cs", lignes: &["//"], blocs: C, caractere: true, directives: true,
                mots: "abstract as base bool break byte case catch char checked class const continue decimal default delegate do double else enum event explicit extern false finally fixed float for foreach goto if implicit in int interface internal is lock long namespace new null object operator out override params private protected public readonly ref return sbyte sealed short sizeof stackalloc static string struct switch this throw true try typeof uint ulong unchecked unsafe ushort using virtual void volatile while var async await dynamic get set value yield record init where nameof when", ..BASE },
            "go" => Langage { id: "go", lignes: &["//"], blocs: C, guillemets: "\"", multilignes: "`", caractere: true,
                mots: "break case chan const continue default defer else fallthrough for func go goto if import interface map package range return select struct switch type var true false nil iota", ..BASE },
            "rs" => Langage { id: "rust", lignes: &["//"], blocs: C, caractere: true, attributs_diese: true,
                mots: "as async await break const continue crate dyn else enum extern false fn for if impl in let loop match mod move mut pub ref return self Self static struct super trait true type unsafe use where while union macro_rules", ..BASE },
            "py" | "pyi" => Langage { id: "python", lignes: &["#"], triples: true, annotations: true,
                mots: "False None True and as assert async await break class continue def del elif else except finally for from global if import in is lambda nonlocal not or pass raise return try while with yield match case self", ..BASE },
            "rb" => Langage { id: "ruby", lignes: &["#"], annotations: true, extras: "?!",
                mots: "BEGIN END alias and begin break case class def defined? do else elsif end ensure false for if in module next nil not or redo rescue retry return self super then true undef unless until when while yield require attr_accessor attr_reader attr_writer private protected public", ..BASE },
            "php" => Langage { id: "php", lignes: &["//", "#"], blocs: C, casse_libre: true, dollars: true,
                mots: "abstract and array as break callable case catch class clone const continue declare default do echo else elseif empty extends final finally fn for foreach function global goto if implements include include_once instanceof insteadof interface isset list match namespace new or print private protected public readonly require require_once return static switch throw trait try unset use var while xor yield true false null self parent", ..BASE },
            "pl" | "pm" => Langage { id: "perl", lignes: &["#"], dollars: true, mots: "my our local sub if elsif else unless while until for foreach do last next redo return use require package no and or not eq ne lt gt le ge cmp qw print undef", ..BASE },
            "lua" => Langage { id: "lua", lignes: &["--"], blocs: &[("--[[", "]]")], mots: "and break do else elseif end false for function goto if in local nil not or repeat return then true until while", ..BASE },
            "r" => Langage { id: "r", lignes: &["#"], mots: "if else repeat while function for in next break TRUE FALSE NULL Inf NaN NA library return", ..BASE },
            "sql" => Langage { id: "sql", lignes: &["--"], blocs: C, casse_libre: true,
                mots: "select from where and or not insert into values update set delete create table drop alter add column index view join inner left right outer full on as group by order having limit offset union all distinct case when then else end is null like in between exists primary key foreign references default unique check constraint begin commit rollback transaction with returning asc desc count sum avg min max cast if replace trigger procedure function returns declare database schema grant revoke true false integer int text varchar char real float double boolean date timestamp", ..BASE },
            "sh" | "bash" | "zsh" | "fish" => Langage { id: "shell", lignes: &["#"], dollars: true,
                mots: "if then else elif fi case esac for select while until do done in function time return exit break continue local export readonly declare unset shift source alias set eval exec trap echo printf read cd test true false end not and or begin switch", ..BASE },
            "css" => Langage { id: "css", blocs: C, annotations: true, cles: Some(Cles::Css), extras: "-", mots: "important inherit initial unset none auto", ..BASE },
            "scss" | "sass" | "less" => Langage { id: "scss", lignes: &["//"], blocs: C, annotations: true, dollars: true, cles: Some(Cles::Css), extras: "-", mots: "important inherit initial unset none auto", ..BASE },
            "json" => Langage { id: "json", lignes: &["//"], blocs: C, guillemets: "\"", mots: "true false null", cles: Some(Cles::Json), ..BASE },
            "yaml" | "yml" => Langage { id: "yaml", lignes: &["#"], mots: "true false null yes no on off True False Null", cles: Some(Cles::Yaml), ..BASE },
            "toml" => Langage { id: "toml", lignes: &["#"], triples: true, mots: "true false", cles: Some(Cles::Ini), extras: "-", ..BASE },
            "ini" | "cfg" | "conf" => Langage { id: "ini", lignes: &["#", ";"], casse_libre: true, mots: "true false yes no on off", cles: Some(Cles::Ini), extras: "-.", ..BASE },
            "properties" => Langage { id: "properties", lignes: &["#", "!"], guillemets: "", cles: Some(Cles::Ini), extras: "-.", ..BASE },
            "vue" | "svelte" => Langage { id: "markup", balisage: true, ..BASE },
            "tex" => Langage { id: "latex", guillemets: "", echappements: false, latex: true, ..BASE },
            _ => return None,
        };
        Some(l)
    }
    fn mot_cle(&self, m: &str) -> bool {
        if self.casse_libre { let m = m.to_lowercase(); self.mots.split(' ').any(|k| k.to_lowercase() == m) } else { self.mots.split(' ').any(|k| k == m) }
    }
}
const JS: &str = "break case catch class const continue debugger default delete do else export extends finally for function if import in instanceof let new return super switch this throw try typeof var void while with yield async await of static get set null undefined true false NaN Infinity from as";

/// Les morceaux reconnus, en octets, dans l'ordre et sans chevauchement.
pub fn morceaux(texte: &str, l: &Langage) -> Vec<(Range<usize>, Genre)> {
    let mut s = Lecteur { c: texte.chars().collect(), o: texte.char_indices().map(|x| x.0).chain([texte.len()]).collect(), l, vus: vec![], i: 0, debut: true, accolades: 0 };
    s.tourne();
    s.vus.into_iter().map(|(a, b, g)| (s.o[a]..s.o[b], g)).collect()
}

struct Lecteur<'a> { c: Vec<char>, o: Vec<usize>, l: &'a Langage, vus: Vec<(usize, usize, Genre)>, i: usize, debut: bool, accolades: usize }

impl Lecteur<'_> {
    fn n(&self) -> usize { self.c.len() }
    fn tourne(&mut self) {
        while self.i < self.n() {
            let c = self.c[self.i];
            if c == '\n' { self.debut = true; self.i += 1; continue }
            if c.is_whitespace() { self.i += 1; continue }
            let debut = std::mem::replace(&mut self.debut, false);
            if !self.pas(c, debut) { self.i += 1; }
        }
    }
    fn ajoute(&mut self, a: usize, b: usize, g: Genre) { if b > a { self.vus.push((a, b, g)); } }
    fn saute(&mut self, fin: usize, g: Genre) -> bool { let a = self.i; self.ajoute(a, fin, g); self.i = fin; true }
    fn est(&self, m: &str, k: usize) -> bool { m.chars().enumerate().all(|(j, x)| self.c.get(k + j) == Some(&x)) }
    fn cherche(&self, m: &str, depuis: usize, meme_ligne: bool) -> Option<usize> {
        (depuis..self.n()).take_while(|k| !(meme_ligne && self.c[*k] == '\n')).find(|k| self.est(m, *k))
    }
    fn fin_ligne(&self, k: usize) -> usize { (k..self.n()).find(|j| self.c[*j] == '\n').unwrap_or(self.n()) }
    fn debut_mot(&self, c: char) -> bool { c.is_alphabetic() || c == '_' || (c == '$' && self.l.extras.contains('$')) }
    fn de_mot(&self, c: char) -> bool { c.is_alphanumeric() || c == '_' || self.l.extras.contains(c) }
    fn fin_mot(&self, k: usize) -> usize { (k..self.n()).find(|j| !self.de_mot(self.c[*j])).unwrap_or(self.n()) }
    fn suivant(&self, k: usize) -> Option<char> { self.c[k.min(self.n())..].iter().find(|c| **c != ' ' && **c != '\t').copied() }

    fn pas(&mut self, c: char, debut: bool) -> bool {
        let (l, i, n) = (self.l, self.i, self.n());
        if l.balisage { return self.balise(c) }
        if l.latex { return self.latex(c) }
        for (o, f) in l.blocs {
            if self.est(o, i) { let fin = self.cherche(f, i + o.chars().count(), false).map_or(n, |k| k + f.chars().count()); return self.saute(fin, Genre::Commentaire) }
        }
        for m in l.lignes {
            let peut = match *m { "#" => i == 0 || self.c[i - 1].is_whitespace(), ";" | "!" | "::" => debut, _ => true };
            if self.est(m, i) && peut { let fin = self.fin_ligne(i); return self.saute(fin, Genre::Commentaire) }
        }
        if debut && let Some(k) = l.cles && self.cle(k) { return true }
        if l.guillemets.contains(c) || l.multilignes.contains(c) { return self.chaine(c) }
        if c.is_ascii_digit() && (i == 0 || !self.de_mot(self.c[i - 1])) { let fin = self.fin_nombre(i); return self.saute(fin, Genre::Nombre) }
        if c == '#' {
            if l.directives && debut && self.c.get(i + 1).is_some_and(|c| c.is_alphabetic()) { let fin = self.fin_mot(i + 1); return self.saute(fin, Genre::MotCle) }
            if l.attributs_diese && matches!(self.c.get(i + 1), Some('[' | '!')) {
                let fin = self.cherche("]", i, true).map_or_else(|| self.fin_ligne(i), |k| k + 1);
                return self.saute(fin, Genre::Cle)
            }
            if l.cles == Some(Cles::Css) { let fin = self.fin_mot(i + 1); return self.saute(fin, if self.accolades > 0 { Genre::Nombre } else { Genre::Balise }) }
        }
        if c == '@' && l.annotations && self.c.get(i + 1).is_some_and(|c| self.debut_mot(*c)) {
            let fin = self.fin_mot(i + 1);
            return self.saute(fin, if l.cles == Some(Cles::Css) { Genre::MotCle } else { Genre::Cle })
        }
        if c == '$' && l.dollars && let Some(&d) = self.c.get(i + 1) {
            if d == '{' { let fin = self.cherche("}", i, true).map_or(i + 2, |k| k + 1); return self.saute(fin, Genre::Variable) }
            if self.debut_mot(d) || d.is_numeric() || "@#?*!".contains(d) {
                let fin = if self.debut_mot(d) { self.fin_mot(i + 1) } else { i + 2 };
                return self.saute(fin, Genre::Variable)
            }
        }
        if c == '%' && l.pourcents && let Some(f) = self.cherche("%", i + 1, true) && f > i + 1 { return self.saute(f + 1, Genre::Variable) }
        if l.cles == Some(Cles::Css) {
            if c == '{' { self.accolades += 1; }
            if c == '}' { self.accolades = self.accolades.saturating_sub(1); }
        }
        if self.debut_mot(c) {
            let fin = self.fin_mot(i);
            let m: String = self.c[i..fin].iter().collect();
            if l.cles == Some(Cles::Css) {
                if self.accolades == 0 { self.ajoute(i, fin, Genre::Balise) }
                else if self.suivant(fin) == Some(':') { self.ajoute(i, fin, Genre::Cle) }
                else if l.mot_cle(&m) { self.ajoute(i, fin, Genre::MotCle) }
            } else if l.mot_cle(&m) { self.ajoute(i, fin, Genre::MotCle) }
            self.i = fin;
            return true
        }
        false
    }

    fn fin_nombre(&self, a: usize) -> usize {
        let mut e = a;
        while e < self.n() {
            let c = self.c[e];
            let chiffre = |k: usize| self.c.get(k).is_some_and(|c| c.is_ascii_digit());
            let exposant = (c == '+' || c == '-') && e > a && matches!(self.c[e - 1], 'e' | 'E') && chiffre(e + 1);
            if !(c.is_ascii_alphanumeric() || c == '_' || (c == '.' && chiffre(e + 1)) || exposant) { break }
            e += 1;
        }
        e
    }

    fn chaine(&mut self, q: char) -> bool {
        let (l, i, n) = (self.l, self.i, self.n());
        if l.triples && self.c.get(i + 1) == Some(&q) && self.c.get(i + 2) == Some(&q) {
            let trois: String = [q; 3].iter().collect();
            let fin = self.cherche(&trois, i + 3, false).map_or(n, |k| k + 3);
            return self.saute(fin, Genre::Chaine)
        }
        let multi = l.multilignes.contains(q);
        let mut j = i + 1;
        while j < n {
            let c = self.c[j];
            if c == '\\' && l.echappements { j += 2; continue }
            if c == q { break }
            // Un guillemet jamais fermé ne colore rien : « it's » n'ouvre pas une chaîne.
            if c == '\n' && !multi { return false }
            j += 1;
        }
        if j >= n && !multi { return false }
        let fin = (j + 1).min(n);
        if q == '\'' && l.caractere {
            let dedans = &self.c[i + 1..j.max(i + 1).min(n)];
            if !(dedans.len() == 1 || dedans.first() == Some(&'\\') && dedans.len() <= 10) { return false }
        }
        let g = if l.cles == Some(Cles::Json) && self.suivant(fin) == Some(':') { Genre::Cle } else { Genre::Chaine };
        self.saute(fin, g)
    }

    fn cle(&mut self, k: Cles) -> bool {
        let (i, n) = (self.i, self.n());
        match k {
            Cles::Json | Cles::Css => false,
            Cles::Yaml => {
                let mut a = i;
                if self.c[a] == '-' && self.c.get(a + 1) == Some(&' ') { a += 2; while a < n && self.c[a] == ' ' { a += 1 } }
                if a >= n || matches!(self.c[a], '#' | '"' | '\'') { return false }
                let j = (a..n).find(|j| matches!(self.c[*j], ':' | '\n' | '#')).unwrap_or(n);
                if j >= n || self.c[j] != ':' || j == a || !(j + 1 == n || self.c[j + 1].is_whitespace()) { return false }
                self.ajoute(a, j, Genre::Cle);
                self.i = j;
                true
            }
            Cles::Ini => {
                if self.c[i] == '[' {
                    let mut fin = self.cherche("]", i, true).map_or_else(|| self.fin_ligne(i), |k| k + 1);
                    if self.c.get(fin) == Some(&']') { fin += 1 }
                    return self.saute(fin, Genre::Balise)
                }
                if self.l.lignes.iter().any(|m| self.est(m, i)) { return false }
                let j = (i..n).find(|j| matches!(self.c[*j], '=' | ':' | '\n')).unwrap_or(n);
                if j >= n || !(self.c[j] == '=' || self.c[j] == ':' && self.l.id == "properties") { return false }
                let mut fin = j;
                while fin > i && matches!(self.c[fin - 1], ' ' | '\t') { fin -= 1 }
                if fin == i { return false }
                self.ajoute(i, fin, Genre::Cle);
                self.i = j;
                true
            }
        }
    }

    fn balise(&mut self, c: char) -> bool {
        let (i, n) = (self.i, self.n());
        if self.est("<!--", i) { let fin = self.cherche("-->", i + 4, false).map_or(n, |k| k + 3); return self.saute(fin, Genre::Commentaire) }
        if c != '<' || !self.c.get(i + 1).is_some_and(|d| d.is_alphabetic() || *d == '/') { return false }
        let mut j = i + 1 + usize::from(self.c[i + 1] == '/');
        let nom = (j..n).find(|e| !(self.c[*e].is_alphanumeric() || "-:.".contains(self.c[*e]))).unwrap_or(n);
        self.ajoute(i, nom, Genre::Balise);
        j = nom;
        while j < n && self.c[j] != '>' {
            let d = self.c[j];
            if d == '"' || d == '\'' {
                let f = self.cherche(&d.to_string(), j + 1, false).map_or(n, |k| k + 1);
                self.ajoute(j, f, Genre::Chaine);
                j = f;
            } else if d.is_alphabetic() || ":@-".contains(d) {
                let f = (j..n).find(|e| self.c[*e].is_whitespace() || "=>/".contains(self.c[*e])).unwrap_or(n);
                self.ajoute(j, f, Genre::Cle);
                j = f;
            } else { j += 1 }
        }
        let fin = (j + 1).min(n);
        self.ajoute(j.max(i), fin, Genre::Balise);
        self.i = fin;
        true
    }

    fn latex(&mut self, c: char) -> bool {
        let (i, n) = (self.i, self.n());
        if c == '%' { let fin = self.fin_ligne(i); return self.saute(fin, Genre::Commentaire) }
        if c != '\\' || i + 1 >= n { return false }
        if !self.c[i + 1].is_alphabetic() { self.i += 2; return true }
        let fin = (i + 1..n).find(|e| !self.c[*e].is_alphabetic()).unwrap_or(n);
        let commande: String = self.c[i + 1..fin].iter().collect();
        self.saute(fin, Genre::MotCle);
        if (commande == "begin" || commande == "end") && self.c.get(self.i) == Some(&'{') && let Some(f) = self.cherche("}", self.i, true) {
            let a = self.i + 1;
            self.ajoute(a, f, Genre::Balise);
            self.i = f + 1;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn vus(texte: &str, ext: &str) -> Vec<String> {
        morceaux(texte, &Langage::de(ext).unwrap()).into_iter().map(|(r, g)| format!("{g:?}: {}", &texte[r])).collect()
    }

    #[test]
    fn mots_cles_chaines_commentaires_nombres() {
        let s = "// Point d'entrée\nlet total = 42 /* bloc */\nprint(\"let n'est pas un mot-clé ici\", 3.5e-2)\n#if DEBUG\n@MainActor func f() {}";
        assert_eq!(vus(s, "swift"), ["Commentaire: // Point d'entrée", "MotCle: let", "Nombre: 42", "Commentaire: /* bloc */",
            "Chaine: \"let n'est pas un mot-clé ici\"", "Nombre: 3.5e-2", "MotCle: #if", "Cle: @MainActor", "MotCle: func"]);
        assert_eq!(vus("echo $# ${HOME} $USER # fin", "sh"), ["MotCle: echo", "Variable: $#", "Variable: ${HOME}", "Variable: $USER", "Commentaire: # fin"]);
    }

    #[test]
    fn cles_json_yaml_ini() {
        assert_eq!(vus(r#"{"nom": "Lima", "n": 3, "ok": true}"#, "json"), [r#"Cle: "nom""#, r#"Chaine: "Lima""#, r#"Cle: "n""#, "Nombre: 3", r#"Cle: "ok""#, "MotCle: true"]);
        assert_eq!(vus("titre: Cours\n- page: 3 # vu\n", "yaml"), ["Cle: titre", "Cle: page", "Nombre: 3", "Commentaire: # vu"]);
        assert_eq!(vus("[réseau]\nport = 8080\n; note\n= orpheline\n", "ini"), ["Balise: [réseau]", "Cle: port", "Nombre: 8080", "Commentaire: ; note"]);
    }

    #[test]
    fn un_guillemet_ouvert_ne_colore_rien() {
        assert_eq!(vus("fn f<'a>(x: &'a str) -> char { 'z' }", "rs"), ["MotCle: fn", "Chaine: 'z'"]);
        assert_eq!(vus("titre: it's fine", "yaml"), ["Cle: titre"]);
    }

    #[test]
    fn css_latex_balisage() {
        assert_eq!(vus(".carte { color: #fff; margin: 4px; }", "css"), ["Balise: carte", "Cle: color", "Nombre: #fff", "Cle: margin", "Nombre: 4px"]);
        assert_eq!(vus("\\begin{itemize} 50\\% % note\n\\item x", "tex"), ["MotCle: \\begin", "Balise: itemize", "Commentaire: % note", "MotCle: \\item"]);
        assert_eq!(vus("<!-- c --><div class=\"a\">x</div>", "vue"), ["Commentaire: <!-- c -->", "Balise: <div", "Cle: class", "Chaine: \"a\"", "Balise: >", "Balise: </div", "Balise: >"]);
    }

    #[test]
    fn la_prose_n_a_pas_de_langage_et_tout_se_lit_en_entier() {
        for ext in ["txt", "md", "csv", "log", "html", "xml", "pdf"] { assert!(Langage::de(ext).is_none(), "{ext}"); }
        assert!(Langage::de("PY").is_some());
        let page = "# x = 1; y = \"deux\" // trois /* quatre */ '5' $six <b a=\"7\">8</b> \\cmd{9} [s]\nclé = valeur\n= sans clé\n".repeat(60);
        for ext in ["swift", "c", "js", "ts", "java", "cs", "go", "rs", "py", "rb", "php", "pl", "lua", "r", "sql", "sh", "css", "scss", "json", "yaml", "toml", "ini", "properties", "vue", "tex"] {
            let v = morceaux(&page, &Langage::de(ext).unwrap());
            assert!(v.windows(2).all(|w| w[0].0.end <= w[1].0.start), "{ext}");
        }
    }
}
