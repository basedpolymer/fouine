//! Prépare le lexique (`lexique/fr-en.tsv`) : pour chaque langue, l'empreinte de la clé de chaque
//! terme et la place de sa ligne, rangées. Le programme y cherche sans rien lire ni bâtir.
#[allow(dead_code)]
#[path = "src/text.rs"]
mod text;
#[path = "src/query/stem.rs"]
mod stem;

fn main() {
    for f in ["build.rs", "lexique/fr-en.tsv", "src/text.rs", "src/query/stem.rs"] { println!("cargo:rerun-if-changed={f}"); }
    let lexicon = std::fs::read_to_string("lexique/fr-en.tsv").unwrap();
    let (mut fr, mut en, mut at) = (Vec::new(), Vec::new(), 0u32);
    for line in lexicon.split_inclusive('\n') {
        // Un troisième champ, « f » ou « e » : la paire ne se lit que depuis cette langue.
        let fields: Vec<&str> = line.trim_end().split('\t').collect();
        let only = fields.get(2).copied().unwrap_or_default();
        if only != "e" { fr.push((stem::hash(&stem::key(fields[0], false)), at)); }
        if only != "f" { en.push((stem::hash(&stem::key(fields[1], true)), at)); }
        at += line.len() as u32;
    }
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    for (name, mut index) in [("fr.bin", fr), ("en.bin", en)] {
        index.sort_unstable();
        std::fs::write(out.join(name), index.iter().flat_map(|(h, at)| [h.to_le_bytes(), at.to_le_bytes()].concat()).collect::<Vec<u8>>()).unwrap();
    }
}
