//! Vision, le lecteur de texte de macOS : rien à installer, rien à lier que le système.
//!
//! Les boîtes de Vision comptent déjà de 0 à 1 depuis le bas à gauche, comme l'index : recopiées telles quelles.
use fouine_core::{OcrLine, WordBox};
use fouine_engine::PageRequest;
use objc2::rc::{Retained, autoreleasepool};
use objc2::{AnyThread, msg_send};
use objc2_core_foundation::{CFData, CFRetained, CGRect};
use objc2_core_graphics::{CGBitmapInfo, CGColorRenderingIntent, CGColorSpace, CGDataProvider, CGImage};
use objc2_foundation::{NSArray, NSDictionary, NSError, NSRange, NSString};
use objc2_vision::{VNImageRequestHandler, VNRecognizeTextRequest, VNRecognizeTextRequestRevision3, VNRecognizedText, VNRectangleObservation,
    VNRequestTextRecognitionLevel};

/// Ce que `ocr.languages` vaut d'office, et ce qui sert quand la machine ne lit aucune des langues voulues.
const DEFAULT: [&str; 2] = ["fr-FR", "en-US"];

/// Les langues que cette machine sait lire : elles dépendent de la version de macOS.
pub struct Reader { known: Vec<String> }

pub fn build(_: &[String]) -> Result<(Reader, String), String> {
    let known = autoreleasepool(|_| {
        // SAFETY : aucun argument ; la méthode rend un tableau de chaînes ou une erreur.
        unsafe { request().supportedRecognitionLanguagesAndReturnError() }.map(|l| l.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }).map_err(|e| format!("Vision: {}", e.localizedDescription()))?;
    let reader = Reader { known };
    // Le premier appel charge le modèle : que ce soit ici, pas pendant l'échéance de la première page.
    let (side, mut pixels) = (64, vec![255; 64 * 64 * 3]);
    for row in 28..36 { pixels[(row * side + 10) * 3..(row * side + 54) * 3].fill(0); }
    read(&reader, PageRequest { width: 64, height: 64, languages: vec![] }, pixels)?;
    Ok((reader, "text reader of macOS (Vision)".into()))
}

/// La révision 3 est celle des mesures : le système n'en choisit pas une autre à notre place.
fn request() -> Retained<VNRecognizeTextRequest> {
    let r = VNRecognizeTextRequest::new();
    // SAFETY : la révision 3 existe depuis macOS 13.
    unsafe { r.setRevision(VNRecognizeTextRequestRevision3) };
    r.setRecognitionLevel(VNRequestTextRecognitionLevel::Accurate);
    r.setUsesLanguageCorrection(true);
    // `automaticallyDetectsLanguage` reste éteint : il annulerait les langues demandées.
    r
}

pub fn read(reader: &Reader, page: PageRequest, pixels: Vec<u8>) -> Result<Vec<OcrLine>, String> {
    if page.width < 16 || page.height < 16 { return Ok(vec![]) }
    // Tout ce que Vision prête pour une page part avec elle.
    autoreleasepool(|_| {
        let image = picture(&page, &pixels).ok_or("pixels missing")?;
        drop(pixels);
        let request = request();
        let languages: Vec<_> = languages(&page.languages, &reader.known).iter().map(|l| NSString::from_str(l)).collect();
        request.setRecognitionLanguages(&NSArray::from_retained_slice(&languages));
        // SAFETY : un dictionnaire d'options vide est du bon type.
        let handler = unsafe { VNImageRequestHandler::initWithCGImage_options(VNImageRequestHandler::alloc(), &image, &NSDictionary::new()) };
        handler.performRequests_error(&NSArray::from_slice(&[&***request])).map_err(|e| format!("Vision: {}", e.localizedDescription()))?;
        let (width, height) = (f64::from(page.width), f64::from(page.height));
        Ok(request.results().iter().flat_map(|found| found.iter()).filter_map(|line| {
            let best = line.topCandidates(1).firstObject()?;
            let text = best.string().to_string();
            if text.trim().is_empty() { return None }
            // SAFETY : simple lecture d'une propriété.
            let b = place(unsafe { line.boundingBox() });
            // Une ligne debout garde sa boîte seule, comme sous Linux.
            let upright = b.h * height > 1.5 * b.w * width && text.chars().count() > 1;
            let words = if upright { vec![] } else { words(&best, &text) };
            Some(OcrLine { words, text, x: b.x, y: b.y, w: b.w, h: b.h, confidence: f64::from(best.confidence()) })
        }).collect())
    })
}

fn picture(page: &PageRequest, pixels: &[u8]) -> Option<CFRetained<CGImage>> {
    let (width, height) = (page.width as usize, page.height as usize);
    if pixels.len() != width * height * 3 { return None }
    let data = CGDataProvider::with_cf_data(Some(&CFData::from_bytes(pixels)))?;
    // SAFETY : la taille des données vient d'être vérifiée ; pas de table de décodage.
    unsafe {
        CGImage::new(width, height, 8, 24, width * 3, CGColorSpace::new_device_rgb().as_deref(), CGBitmapInfo(0), Some(&data),
                     std::ptr::null(), false, CGColorRenderingIntent::RenderingIntentDefault)
    }
}

/// Un bord de Vision dépasse parfois l'image d'un rien.
fn place(r: CGRect) -> WordBox {
    let (x0, y0) = (r.origin.x.clamp(0.0, 1.0), r.origin.y.clamp(0.0, 1.0));
    let (x1, y1) = ((r.origin.x + r.size.width).clamp(0.0, 1.0), (r.origin.y + r.size.height).clamp(0.0, 1.0));
    WordBox { x: x0, y: y0, w: x1 - x0, h: y1 - y0 }
}

/// Une boîte par mot du texte ; rien s'il en manque une.
fn words(read: &VNRecognizedText, text: &str) -> Vec<WordBox> {
    ranges(text).into_iter().map(|range| {
        // `boundingBoxForRange:error:` manque aux liaisons d'`objc2-vision`.
        // SAFETY : signature de l'en-tête de Vision ; l'intervalle est dans la chaîne.
        let found: Result<Retained<VNRectangleObservation>, Retained<NSError>> = unsafe { msg_send![read, boundingBoxForRange: range, error: _] };
        // SAFETY : simple lecture d'une propriété.
        found.ok().map(|f| place(unsafe { f.boundingBox() }))
    }).collect::<Option<_>>().unwrap_or_default()
}

/// Les mots du texte, en unités UTF-16 comme les compte une `NSString`.
fn ranges(text: &str) -> Vec<NSRange> {
    let (mut at, mut out) = (0, vec![]);
    for piece in text.split_inclusive(char::is_whitespace) {
        let word = piece.trim_end().encode_utf16().count();
        if word > 0 { out.push(NSRange::new(at, word)); }
        at += piece.encode_utf16().count();
    }
    out
}

/// Vision refuse la page ENTIÈRE pour une langue inconnue : on ne lui passe que les siennes. « fr » ou
/// « fr-CA » valent « fr-FR » ; à égalité, la première de sa liste.
fn languages(wanted: &[String], known: &[String]) -> Vec<String> {
    let mut kept: Vec<String> = vec![];
    for w in wanted {
        let common = |k: &str| k.split('-').zip(w.split(['-', '_'])).take_while(|(a, b)| a.eq_ignore_ascii_case(b)).count();
        // `max_by_key` rendrait la dernière.
        let best = known.iter().rev().max_by_key(|k| common(k)).filter(|k| common(k) > 0);
        if let Some(k) = best && !kept.contains(k) { kept.push(k.clone()); }
    }
    if kept.is_empty() { DEFAULT.map(str::to_owned).to_vec() } else { kept }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn les_langues_que_la_machine_lit() {
        let known = ["en-US", "fr-FR", "pt-BR", "zh-Hans", "zh-Hant"].map(str::to_owned);
        let kept = |w: &[&str]| languages(&w.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>(), &known);
        assert_eq!(kept(&["fr-fr", "en-GB", "fr"]), ["fr-FR", "en-US"]);
        assert_eq!(kept(&["zh", "pt-PT", "zh-Hant-TW", "el"]), ["zh-Hans", "pt-BR", "zh-Hant"]);
        assert_eq!(kept(&["el"]), DEFAULT);
        assert_eq!(kept(&[]), DEFAULT);
    }
    #[test]
    fn les_mots_se_comptent_en_utf16() {
        let found: Vec<_> = ranges(" l’été  𝛼 fin").iter().map(|r| (r.location, r.length)).collect();
        assert_eq!(found, [(1, 5), (8, 2), (11, 3)]);
    }
}
