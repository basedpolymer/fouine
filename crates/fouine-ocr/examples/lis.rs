//! Mesure la lecture des scans sans `fouine` autour :
//! `lis <dossier des modèles> <small|medium> <gpu|cpu> <côté de détection|min> <lot> image…`.
//! Une ligne par image : nom, secondes, texte lu (lignes de haut en bas). Le côté de détection est
//! celui auquel la page est réduite avant de chercher les lignes ; `min` ne la réduit pas.
#[cfg(not(target_os = "macos"))]
mod paddle {
    use oar_ocr::core::config::{OrtExecutionProvider as Provider, OrtSessionConfig};
    use oar_ocr::domain::tasks::TextDetectionConfig;
    use oar_ocr::prelude::*;
    use oar_ocr::processors::LimitType;
    use std::{path::Path, time::Instant};

    pub fn main() {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let [dir, size, device, side, batch, files @ ..] = &args[..] else { panic!("lis <modèles> <small|medium> <gpu|cpu> <côté|min> <lot> image…") };
        let dir = Path::new(dir);
        let session = OrtSessionConfig::new();
        let session = if device == "gpu" { session.with_execution_providers(vec![Provider::WebGPU]) } else {
            session.with_execution_providers(vec![Provider::CPU]).with_intra_threads(6)
        };
        let (limit_side_len, limit_type) = match side.as_str() { "min" => (Some(64), Some(LimitType::Min)), n => (Some(n.parse().unwrap()), Some(LimitType::Max)) };
        let detection = TextDetectionConfig { score_threshold: 0.2, box_threshold: 0.45, unclip_ratio: 1.4, max_candidates: 3000, limit_side_len, limit_type, ..Default::default() };
        let start = Instant::now();
        let engine = OAROCRBuilder::new(dir.join(format!("pp-ocrv6_{size}_det.onnx")), dir.join(format!("pp-ocrv6_{size}_rec.onnx")), dir.join("ppocrv6_dict.txt"))
            .ort_session(session).region_batch_size(batch.parse().unwrap()).image_batch_size(1)
            .text_detection_config(detection).return_word_box(true).build().unwrap();
        eprintln!("chargé en {:.1} s", start.elapsed().as_secs_f64());
        for f in files.iter().map(Path::new) {
            let image = image::open(f).unwrap().to_rgb8();
            let t = Instant::now();
            let read = engine.predict(vec![image]).unwrap().pop().unwrap();
            let took = t.elapsed().as_secs_f64();
            let mut lines: Vec<(f32, f32, String)> = read.text_regions.iter()
                .filter_map(|r| Some((r.bounding_box.y_min(), r.bounding_box.x_min(), r.text.as_ref()?.to_string()))).collect();
            lines.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
            let text: Vec<&str> = lines.iter().map(|l| l.2.as_str()).collect();
            println!("{}\t{took:.3}\t{}", f.file_stem().unwrap().to_string_lossy(), text.join(" "));
        }
    }
}

#[cfg(not(target_os = "macos"))]
fn main() { paddle::main() }

/// Vision n'a rien à régler ici : l'exemple `banc` de `fouine-engine` le mesure.
#[cfg(target_os = "macos")]
fn main() { eprintln!("lis measures PP-OCRv6, which macOS does not use: see the banc example of fouine-engine") }
