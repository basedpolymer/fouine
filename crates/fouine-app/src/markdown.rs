//! Une page Markdown mise en forme : titres, listes, citations, code, tableaux ; gras, italique,
//! code et liens dans le texte. Ce qui n'est pas compris reste du texte, tel qu'écrit. Les formules
//! restent en TeX, en chasse fixe : rien ne s'exécute pour les dessiner.
use std::ops::Range;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sorte { Titre(u8), Paragraphe, Puce(u8), Numero(String, u8), Citation, Code(String), Tableau, Regle }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Style { Gras, Italique, Code, Lien }

#[derive(Debug, Clone, PartialEq)]
pub struct Bloc { pub sorte: Sorte, pub texte: String, pub styles: Vec<(Range<usize>, Style)> }

fn bloc(sorte: Sorte, source: &str) -> Bloc {
    if matches!(sorte, Sorte::Code(_) | Sorte::Tableau) { return Bloc { sorte, texte: source.into(), styles: vec![] } }
    let (texte, styles) = en_ligne(source);
    Bloc { sorte, texte, styles }
}

/// Les blocs d'une page, dans l'ordre.
/// Un extrait de Markdown sans son balisage : titres, citations, puces, gras, italique, code,
/// liens et tableaux ne gardent que leur texte. Les marques des mots trouvés (`\u{1}`, `\u{2}`)
/// passent telles quelles : elles ne font jamais partie d'une balise.
pub fn en_clair(brut: &str) -> String {
    let mut lignes = vec![];
    for ligne in brut.split('\n') {
        let mut l = ligne.trim_start();
        // Une règle de tableau ou une clôture de code ne dit rien.
        if l.starts_with("```") || l.starts_with("~~~") || (!l.is_empty() && l.chars().all(|c| matches!(c, '|' | '-' | ':' | ' '))) { continue }
        loop {
            let avant = l;
            let dieses = l.len() - l.trim_start_matches('#').len();
            if (1..=6).contains(&dieses) && l[dieses..].starts_with(' ') { l = l[dieses..].trim_start(); }
            for m in ["> ", "- ", "* ", "+ ", "[ ] ", "[x] "] { if let Some(r) = l.strip_prefix(m) { l = r.trim_start(); } }
            if l == avant { break }
        }
        lignes.push(en_ligne_clair(l));
    }
    lignes.join("\n")
}

/// Le balisage d'une ligne : `**`, `__`, `~~`, `` ` ``, l'italique à `*` ou `_` en bord de mot,
/// `[texte](lien)` et `![image](lien)` qui gardent leur texte, les barres d'un tableau.
fn en_ligne_clair(l: &str) -> String {
    let c: Vec<char> = l.chars().collect();
    let mot = |i: usize| c.get(i).is_some_and(|x| x.is_alphanumeric() || matches!(x, '\u{1}' | '\u{2}'));
    let (mut s, mut i) = (String::with_capacity(l.len()), 0);
    while i < c.len() {
        let deux = c.get(i + 1) == Some(&c[i]);
        match c[i] {
            '*' | '_' | '~' if deux => { i += 2; continue }
            '`' => { i += 1; continue }
            // `_` au milieu d'un mot (snake_case) reste ; en bord de mot, c'est de l'italique.
            '*' | '_' if !(i > 0 && mot(i - 1) && mot(i + 1)) && (mot(i + 1) || i > 0 && mot(i - 1)) => { i += 1; continue }
            '|' => { s.push(' '); i += 1; continue }
            '!' if c.get(i + 1) == Some(&'[') => { i += 1; continue }
            '[' => if let Some(f) = (i + 1..c.len()).find(|&k| c[k] == ']') && c.get(f + 1) == Some(&'(') && let Some(g) = (f + 2..c.len()).find(|&k| c[k] == ')') {
                s.extend(&c[i + 1..f]);
                i = g + 1;
                continue
            },
            _ => {}
        }
        s.push(c[i]);
        i += 1;
    }
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn blocs(source: &str) -> Vec<Bloc> {
    let lignes: Vec<&str> = source.lines().collect();
    let (mut out, mut para, mut i) = (vec![], Vec::<String>::new(), 0);
    let fin_para = |out: &mut Vec<Bloc>, para: &mut Vec<String>, sorte: Sorte| {
        if !para.is_empty() { out.push(bloc(sorte, &para.join(" "))); para.clear(); }
    };
    let mut sorte_para = Sorte::Paragraphe;
    while i < lignes.len() {
        let brute = lignes[i];
        let l = brute.trim_start();
        let retrait = (brute.len() - l.len()) as u8 / 2;
        i += 1;
        if l.is_empty() { fin_para(&mut out, &mut para, sorte_para.clone()); continue }
        if let Some(cloture) = ["```", "~~~"].into_iter().find(|f| l.starts_with(f)) {
            fin_para(&mut out, &mut para, sorte_para.clone());
            let langue = l[3..].split_whitespace().next().unwrap_or("").to_lowercase();
            let debut = i;
            while i < lignes.len() && !lignes[i].trim_start().starts_with(cloture) { i += 1 }
            out.push(bloc(Sorte::Code(langue), &lignes[debut..i].join("\n")));
            i += 1;
            continue
        }
        let dieses = l.chars().take_while(|c| *c == '#').count();
        if (1..=6).contains(&dieses) && l[dieses..].starts_with(' ') {
            fin_para(&mut out, &mut para, sorte_para.clone());
            out.push(bloc(Sorte::Titre(dieses as u8), l[dieses..].trim().trim_end_matches('#').trim_end()));
            continue
        }
        let compacte: String = l.chars().filter(|c| !c.is_whitespace()).collect();
        if compacte.len() >= 3 && ["-", "*", "_"].iter().any(|m| compacte.chars().all(|c| c.to_string() == *m)) {
            fin_para(&mut out, &mut para, sorte_para.clone());
            out.push(bloc(Sorte::Regle, ""));
            continue
        }
        if l.starts_with('|') {
            fin_para(&mut out, &mut para, sorte_para.clone());
            let mut t = vec![l];
            while i < lignes.len() && lignes[i].trim_start().starts_with('|') { t.push(lignes[i].trim_start()); i += 1 }
            // La ligne de tirets qui sépare l'en-tête ne dit rien au lecteur.
            // Une case par tabulation, une rangée par ligne, sans les marques de mise en forme.
            let rangees: Vec<String> = t.into_iter().filter(|r| !r.chars().all(|c| "|-: ".contains(c)))
                .map(|r| r.trim().trim_start_matches('|').trim_end_matches('|').split('|').map(|c| en_ligne(c.trim()).0).collect::<Vec<_>>().join("\t")).collect();
            out.push(bloc(Sorte::Tableau, &rangees.join("\n")));
            continue
        }
        if let Some(r) = l.strip_prefix('>') {
            if sorte_para != Sorte::Citation { fin_para(&mut out, &mut para, sorte_para.clone()); }
            sorte_para = Sorte::Citation;
            para.push(r.trim().into());
            continue
        }
        let puce = ["- ", "* ", "+ "].iter().find_map(|p| l.strip_prefix(p));
        let chiffres = l.chars().take_while(char::is_ascii_digit).count();
        let numero = (chiffres > 0 && l[chiffres..].starts_with(['.', ')']) && l[chiffres + 1..].starts_with(' ')).then(|| (l[..chiffres].to_owned(), &l[chiffres + 2..]));
        if puce.is_some() || numero.is_some() {
            fin_para(&mut out, &mut para, sorte_para.clone());
            sorte_para = match &numero { Some((n, _)) => Sorte::Numero(n.clone(), retrait), None => Sorte::Puce(retrait) };
            para.push(puce.or(numero.map(|n| n.1)).unwrap_or("").trim().into());
            continue
        }
        // Une ligne qui continue une puce ou une citation leur appartient.
        if para.is_empty() { sorte_para = Sorte::Paragraphe; }
        para.push(l.trim_end().into());
    }
    fin_para(&mut out, &mut para, sorte_para);
    out
}

/// Les morceaux de texte d'un bloc, chacun dessiné à part : un tableau en a un par case.
pub fn morceaux(b: &Bloc) -> Vec<&str> {
    match b.sorte { Sorte::Tableau => b.texte.split(['\t', '\n']).collect(), _ => vec![&b.texte] }
}

/// Le nom d'une langue après ```, en extension que la coloration connaît.
pub fn extension(langue: &str) -> &str {
    match langue {
        "python" => "py", "rust" => "rs", "javascript" => "js", "typescript" => "ts", "ruby" => "rb",
        "shell" | "console" | "shellsession" => "sh", "c++" => "cpp", "csharp" | "c#" => "cs", "kotlin" => "kt",
        "golang" => "go", "perl" => "pl", "objective-c" | "objc" => "m", "latex" => "tex", "yml" => "yaml",
        autre => autre,
    }
}

/// Le texte sans ses marques, et la place de chaque style.
pub fn en_ligne(s: &str) -> (String, Vec<(Range<usize>, Style)>) {
    let c: Vec<char> = s.chars().collect();
    let (mut out, mut styles, mut ouverts) = (String::new(), vec![], Vec::<(Style, String, usize)>::new());
    let mut i = 0;
    let cherche = |m: &str, depuis: usize| -> Option<usize> {
        let m: Vec<char> = m.chars().collect();
        (depuis..c.len()).find(|k| c[*k..].starts_with(&m))
    };
    while i < c.len() {
        let x = c[i];
        if x == '\\' && i + 1 < c.len() && c[i + 1].is_ascii_punctuation() { out.push(c[i + 1]); i += 2; continue }
        if x == '`' && let Some(f) = cherche("`", i + 1) {
            let a = out.len();
            out.extend(&c[i + 1..f]);
            styles.push((a..out.len(), Style::Code));
            i = f + 1;
            continue
        }
        if x == '$' && let Some(f) = cherche("$", i + 1).filter(|f| *f > i + 1) {
            // Une formule garde son TeX, en chasse fixe.
            let a = out.len();
            out.extend(&c[i..=f]);
            styles.push((a..out.len(), Style::Code));
            i = f + 1;
            continue
        }
        if x == '[' || (x == '!' && c.get(i + 1) == Some(&'[')) {
            let d = i + usize::from(x == '!');
            if let Some(f) = cherche("](", d + 1) && let Some(g) = cherche(")", f + 2) && !c[d + 1..f].contains(&'\n') {
                let a = out.len();
                out.extend(&c[d + 1..f]);
                styles.push((a..out.len(), if x == '!' { Style::Italique } else { Style::Lien }));
                i = g + 1;
                continue
            }
        }
        if x == '*' || x == '_' {
            let double = c.get(i + 1) == Some(&x);
            let marque: String = if double { [x, x].iter().collect() } else { x.to_string() };
            let style = if double { Style::Gras } else { Style::Italique };
            let n = marque.chars().count();
            if let Some(p) = ouverts.iter().rposition(|o| o.1 == marque) {
                let (st, _, a) = ouverts.remove(p);
                ouverts.truncate(p);
                styles.push((a..out.len(), st));
                i += n;
                continue
            }
            // `snake_case` n'ouvre rien : un tiret bas ouvrant suit un blanc ou un début.
            let avant = i == 0 || !c[i - 1].is_alphanumeric() || x == '*';
            let apres = c.get(i + n).is_some_and(|d| !d.is_whitespace());
            if avant && apres && cherche(&marque, i + n).is_some() { ouverts.push((style, marque, out.len())); i += n; continue }
        }
        out.push(x);
        i += 1;
    }
    styles.sort_by_key(|s| s.0.start);
    (out, styles)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sortes(s: &str) -> Vec<(Sorte, String)> { blocs(s).into_iter().map(|b| (b.sorte, b.texte)).collect() }

    #[test]
    fn un_extrait_sans_balisage() {
        let (o, f) = ('\u{1}', '\u{2}');
        assert_eq!(en_clair(&format!("# {o}Protocole{f} de relevé des berges\nUn relevé par **{o}quadrat{f}** d'un mètre")),
            format!("{o}Protocole{f} de relevé des berges\nUn relevé par {o}quadrat{f} d'un mètre"));
        assert_eq!(en_clair("> - une *fiche* par `quadrat`, voir [le tableau](#fiche) et ![photo](p.png)"), "une fiche par quadrat, voir le tableau et photo");
        assert_eq!(en_clair("| Q1 | Carex | 60 % |\n|---|---|---|\n```python\nrecouvrement_moyen(x)"), "Q1 Carex 60 %\nrecouvrement_moyen(x)");
        // Ce qui n'est pas du balisage reste : un dièse sans espace, une étoile entre deux espaces.
        assert_eq!(en_clair("#hashtag 3 * 4 et C# __init__"), "#hashtag 3 * 4 et C# init");
    }

    #[test]
    fn titres_paragraphes_listes() {
        let s = "# Titre #\n\nUne ligne\nqui continue.\n\nAutre.\n\n- un\n  suite\n- deux\n  - dedans\n1. premier\n2) second";
        assert_eq!(sortes(s), [(Sorte::Titre(1), "Titre".into()), (Sorte::Paragraphe, "Une ligne qui continue.".into()), (Sorte::Paragraphe, "Autre.".into()),
            (Sorte::Puce(0), "un suite".into()), (Sorte::Puce(0), "deux".into()), (Sorte::Puce(1), "dedans".into()),
            (Sorte::Numero("1".into(), 0), "premier".into()), (Sorte::Numero("2".into(), 0), "second".into())]);
    }

    #[test]
    fn code_tableaux_citations_regles() {
        let s = "```rust\nlet a = <b>;\n\nfin\n```\n| a | b |\n|---|:-:|\n| 1 | 2 |\n> cité\n> encore\n\n---\n#pasuntitre";
        assert_eq!(sortes(s), [(Sorte::Code("rust".into()), "let a = <b>;\n\nfin".into()), (Sorte::Tableau, "a\tb\n1\t2".into()),
            (Sorte::Citation, "cité encore".into()), (Sorte::Regle, String::new()), (Sorte::Paragraphe, "#pasuntitre".into())]);
        assert_eq!(morceaux(&blocs("| **x** | y |\n|-|-|\n| 1 | `2` |")[0]), ["x", "y", "1", "2"]);
        assert_eq!(extension("python"), "py");
    }

    #[test]
    fn gras_italique_code_liens_formules() {
        let (t, s) = en_ligne("La **cinétique** du *premier* ordre, `code`, [lien](http://x) et $E=mc^2$ \\*pas\\* snake_case_ici.");
        assert_eq!(t, "La cinétique du premier ordre, code, lien et $E=mc^2$ *pas* snake_case_ici.");
        let vus: Vec<(&str, Style)> = s.iter().map(|(r, st)| (&t[r.clone()], *st)).collect();
        assert_eq!(vus, [("cinétique", Style::Gras), ("premier", Style::Italique), ("code", Style::Code), ("lien", Style::Lien), ("$E=mc^2$", Style::Code)]);
        // Ce qui n'est pas fermé reste tel quel.
        assert_eq!(en_ligne("un *seul et `rien").0, "un *seul et `rien");
    }
}
