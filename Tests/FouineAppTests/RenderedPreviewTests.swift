// RenderedPreviewTests.swift — le Markdown mis en forme et la carte Anki
// (lot PV2). Propriété : A-App.
//
// Trois promesses : les formules arrivent INTACTES à KaTeX (ni emphase, ni
// `<mark>` au milieu), les mots cherchés sont marqués dans le texte et jamais
// dans un attribut, et la page ne peut rien charger.

import XCTest
@testable import FouineApp

final class RenderedPreviewTests: XCTestCase {

    // MARK: - Formules

    func testFormulasAreSetAsideFromEmphasis() {
        let html = MarkdownHTML.body("Soit $a_1 * b_2 *$ et \\(x_{n+1}\\), puis\n\n$$\\int_0^1 f$$")
        XCTAssertTrue(html.contains(#"<span class="math">a_1 * b_2 *</span>"#), html)
        XCTAssertTrue(html.contains(#"<span class="math">x_{n+1}</span>"#), html)
        XCTAssertTrue(html.contains(#"<span class="math display">\int_0^1 f</span>"#), html)
        XCTAssertFalse(html.contains("<em>"), html)
    }

    /// La règle de Pandoc : un montant n'est pas une formule.
    func testDollarAmountsStayText() {
        let html = MarkdownHTML.body("De 5 $ à 10 $, ou $5 et $10.")
        XCTAssertFalse(html.contains("math"), html)
    }

    /// La source d'une formule est échappée : `<` n'y ouvre pas de balise.
    func testFormulaSourceIsEscaped() {
        XCTAssertTrue(MarkdownHTML.body("$a<b$").contains(#"<span class="math">a&lt;b</span>"#))
    }

    func testDeepHeadingsAndImages() {
        let html = MarkdownHTML.body("##### Cinq\n\n###### Six\n\n![schéma](https://x.test/a.png)")
        XCTAssertTrue(html.contains("<h5 id=\"cinq\">Cinq</h5>"), html)
        XCTAssertTrue(html.contains("<h6 id=\"six\">Six</h6>"), html)
        XCTAssertTrue(html.contains(#"<span class="image">schéma</span>"#), html)
        XCTAssertFalse(html.contains("<img"), "une image Markdown n'est jamais chargée")
        XCTAssertFalse(html.contains("x.test"), html)
    }

    // MARK: - Mots cherchés

    func testTermsAreMarkedInTextOnly() {
        let terms = QueryTerms.extract(from: "lien carte")
        let html = MarkdownHTML.body("Un [lien](https://carte.test/lien) vers la carte & $carte$.")
        let marked = PreviewHTML.marking(html, terms: terms)
        XCTAssertTrue(marked.html.contains("href=\"https://carte.test/lien\""),
                      "un attribut ne reçoit jamais de balise : \(marked.html)")
        XCTAssertTrue(marked.html.contains(#"<mark class="t0">lien</mark>"#), marked.html)
        XCTAssertTrue(marked.html.contains(#"la <mark class="t1">carte</mark> &amp;"#), marked.html)
        XCTAssertTrue(marked.html.contains(#"<span class="math">carte</span>"#),
                      "rien ne se marque dans une formule : \(marked.html)")
        // Les comptes sont par TERME, formes fléchies comprises (`QueryTerms`).
        let counts = OccurrenceTally.counts(in: marked.visibleText, terms: terms)
        let lien = terms.firstIndex { $0.text == "lien" }
        let carte = terms.firstIndex { $0.text == "carte" }
        XCTAssertEqual(lien.flatMap { counts.byTerm[$0] }, 1)
        XCTAssertEqual(carte.flatMap { counts.byTerm[$0] }, 1, "la formule ne compte pas")
    }

    /// Une entité n'est pas un mot : « lt » ne se marque pas dans `&lt;`.
    func testEntitiesAreNotWords() {
        let marked = PreviewHTML.marking("<p>a &lt; b, lt</p>",
                                         terms: QueryTerms.extract(from: "lt"))
        XCTAssertEqual(marked.html, #"<p>a &lt; b, <mark class="t0">lt</mark></p>"#)
    }

    // MARK: - La page

    func testThePageCanLoadNothing() {
        let page = PreviewHTML.page(body: "<p>x</p>")
        XCTAssertTrue(page.contains("default-src 'none'"))
        XCTAssertFalse(page.contains("<script"))
        XCTAssertTrue(page.contains("mark.t7"), "les huit couleurs des termes")
    }

    // MARK: - Carte Anki

    func testACardHasAFrontABackAndItsClozeAnswer() {
        let html = AnkiCardHTML.body(
            fields: ["Quelle base ?\n\n\u{E000}NaOH\u{E001}",
                     "Forte.\nSource : cours.pdf, p. 3"],
            images: ["data:image/png;base64,AAAA"])
        XCTAssertTrue(html.contains(#"<section class="front"><div class="field">Quelle base ?"#), html)
        XCTAssertTrue(html.contains(#"<span class="cloze">NaOH</span>"#), html)
        XCTAssertTrue(html.contains(#"<hr class="flip">"#), html)
        XCTAssertTrue(html.contains(#"<div class="field">Forte.</div><div class="source">Source : cours.pdf, p. 3</div>"#), html)
        XCTAssertTrue(html.contains(#"<a href="fouine-image://0"><img src="data:image/png;base64,AAAA""#), html)
        XCTAssertFalse(html.contains("\u{E000}") || html.contains("\u{E001}"))
    }

    /// Un trou DANS une formule : KaTeX reçoit la formule sans les bornes. Un
    /// trou coupé par une formule ne laisse pas de balise orpheline.
    func testClozeBoundsInsideFormulasAreDropped() {
        let inside = AnkiCardHTML.inline("\\(x = \u{E000}2\u{E001}\\)")
        XCTAssertEqual(inside, #"<span class="math">x = 2</span>"#)
        let split = AnkiCardHTML.inline("\\(a \u{E000}b\\) c\u{E001} d")
        XCTAssertEqual(split, #"<span class="math">a b</span> c d"#)
    }

    func testACardWithOneFieldHasNoBack() {
        let html = AnkiCardHTML.body(fields: ["L'\u{E000}éthanol\u{E001} bout à 78 °C"], images: [])
        XCTAssertFalse(html.contains("flip"), html)
        XCTAssertTrue(html.contains(#"L'<span class="cloze">éthanol</span> bout"#), html)
    }

    func testSourceLines() {
        XCTAssertTrue(AnkiCardHTML.isSourceLine("Source : cours.pdf, p. 3"))
        XCTAssertTrue(AnkiCardHTML.isSourceLine("Sources: a, b"))
        XCTAssertFalse(AnkiCardHTML.isSourceLine("Sourcer : non"))
        XCTAssertFalse(AnkiCardHTML.isSourceLine("La source : non"))
    }

    // MARK: - KaTeX

    /// Les polices entrent dans la feuille de style ; celles qui manquent
    /// gardent leur adresse (WebKit ne la chargera pas : la page l'interdit).
    func testFontsAreInlinedAsWoff2Only() throws {
        let folder = URL(fileURLWithPath: NSTemporaryDirectory())
            .appendingPathComponent("fouine-katex-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: folder) }
        try Data([1, 2, 3]).write(to: folder.appendingPathComponent("KaTeX_Main-Regular.woff2"))
        let css = #"@font-face{src:url(fonts/KaTeX_Main-Regular.woff2) format("woff2"),url(fonts/KaTeX_Main-Regular.woff) format("woff"),url(fonts/KaTeX_Main-Regular.ttf) format("truetype")}"#
        XCTAssertEqual(KaTeXAssets.inliningFonts(css, fonts: folder),
                       #"@font-face{src:url(data:font/woff2;base64,AQID) format("woff2")}"#)
    }

    /// Les fichiers livrés sont ceux que `KaTeXAssets` sait lire.
    func testTheVendoredKaTeXLoads() throws {
        let folder = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
            .appendingPathComponent("Packaging/katex")
        let loaded = try XCTUnwrap(KaTeXAssets.load(from: folder))
        XCTAssertTrue(loaded.script.contains("katex.render"))
        XCTAssertTrue(loaded.script.contains("\\ce"), "mhchem")
        XCTAssertFalse(loaded.style.contains("url(fonts/"), "toutes les polices sont en data:")
    }
}
