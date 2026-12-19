//! Sonde d'atelier (non versée) : les codes que PDFium rend pour une page.
use pdfium_render::prelude::*;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let doc = fouine_extract::pdfium().unwrap().load_pdf_from_file(&a[1], None).unwrap();
    let page = doc.pages().get(a[2].parse::<i32>().unwrap() - 1).unwrap();
    let text = page.text().unwrap();
    for c in text.chars().iter().take(a.get(3).and_then(|n| n.parse().ok()).unwrap_or(120)) {
        let b = c.loose_bounds().ok().map(|b| format!("{:.1}-{:.1} {:.1}-{:.1}", b.left().value, b.right().value, b.bottom().value, b.top().value)).unwrap_or_default();
        let t = c.tight_bounds().ok().map(|b| format!("{:.1}-{:.1} {:.1}-{:.1}", b.left().value, b.right().value, b.bottom().value, b.top().value)).unwrap_or_default();
        println!("{:x} {:?} g{} [{b}] serré [{t}]", c.unicode_value(), c.unicode_char(), c.is_generated().unwrap_or(true) as u8);
    }
    println!("\n---\n{}", text.all().chars().take(400).collect::<String>());
}
