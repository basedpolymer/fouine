//! Les PDF des essais, partagés entre les essais de la bibliothèque et ceux des lecteurs.

/// `Fixtures.filler`.
pub fn filler(marker: &str, lines: usize) -> Vec<String> {
    (0..lines).map(|i| format!("{marker} ligne {i} chromatographie enthalpie polymere azote")).collect()
}

/// `Fixtures.makePDF` : Helvetica 12, une ligne tous les 16 points depuis le haut.
pub fn pdf(pages: &[Vec<String>]) -> Vec<u8> {
    let pages: Vec<Vec<(u32, u32, String)>> = pages.iter().map(|lines| lines.iter().zip((40..=740).rev().step_by(16)).map(|(l, y)| (40, y, l.clone())).collect()).collect();
    placed(&pages)
}

/// Des lignes posées où l'on veut (x, y en points depuis le bas), dans l'ordre donné.
pub fn placed(pages: &[Vec<(u32, u32, String)>]) -> Vec<u8> {
    drawn(&pages.iter().map(|lines| lines.iter().map(|(x, y, line)| format!("1 0 0 1 {x} {y} Tm ({}) Tj", escaped(line))).collect::<Vec<_>>().join(" ")).collect::<Vec<_>>())
}

/// Une chaîne PDF en WinAnsi : les lettres accentuées en octal.
pub fn escaped(line: &str) -> String {
    line.chars().map(|c| match c {
        '(' | ')' | '\\' => format!("\\{c}"),
        c if c.is_ascii() => c.to_string(),
        c => format!("\\{:03o}", u32::from(c).min(255)),
    }).collect()
}

/// Des pages écrites en opérateurs de texte (`Tf`, `Ts`, `Tm`, `Tj`…), Helvetica 12 en `F1` au départ.
pub fn drawn(pages: &[String]) -> Vec<u8> {
    let font = 3 + 2 * pages.len();
    let mut objects = vec!["<</Type/Catalog/Pages 2 0 R>>".to_string(),
                           format!("<</Type/Pages/Kids[{}]/Count {}>>", (0..pages.len()).map(|i| format!("{} 0 R", 3 + 2 * i)).collect::<Vec<_>>().join(" "), pages.len())];
    for (i, ops) in pages.iter().enumerate() {
        let show = format!("BT /F1 12 Tf {ops} ET");
        objects.push(format!("<</Type/Page/Parent 2 0 R/MediaBox[0 0 612 792]/Contents {} 0 R/Resources<</Font<</F1 {font} 0 R>>>>>>", 4 + 2 * i));
        objects.push(format!("<</Length {}>>stream\n{show}\nendstream", show.len()));
    }
    objects.push("<</Type/Font/Subtype/Type1/BaseFont/Helvetica/Encoding/WinAnsiEncoding>>".into());
    let (mut out, mut offsets) = (String::from("%PDF-1.4\n"), Vec::new());
    for (i, o) in objects.iter().enumerate() { offsets.push(out.len()); out.push_str(&format!("{} 0 obj{o}endobj\n", i + 1)); }
    let start = out.len();
    out.push_str(&format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1));
    for o in offsets { out.push_str(&format!("{o:010} 00000 n \n")); }
    out.push_str(&format!("trailer<</Size {}/Root 1 0 R>>\nstartxref\n{start}\n%%EOF\n", objects.len() + 1));
    out.into_bytes()
}
