// CodeSyntaxTests.swift — la coloration du code dans l'aperçu Texte (lot PV2).
// Propriété : A-App.
//
// Ce qui compte : ce que tout éditeur colore l'est (mots-clés, chaînes,
// commentaires, nombres, clés), ce qu'une passe lexicale ne sait pas trancher
// ne l'est PAS (une apostrophe sans jumelle n'avale pas la ligne), et les mots
// cherchés gardent leur fond par-dessus.

import XCTest
import SwiftUI
@testable import FouineApp

final class CodeSyntaxTests: XCTestCase {

    /// Les morceaux colorés, sous forme lisible : `[kind: texte]`.
    private func colored(_ text: String, _ ext: String) throws -> [String] {
        let language = try XCTUnwrap(CodeLanguage.forExtension(ext), ext)
        return CodeSyntax.spans(in: text, language: language)
            .map { "\($0.kind): \(text[$0.range])" }
    }

    func testSwiftKeywordsStringsCommentsAndNumbers() throws {
        let spans = try colored("""
        // Point d'entrée
        let total = 42 /* bloc */
        print("let n'est pas un mot-clé ici", 3.5e-2)
        #if DEBUG
        @MainActor func f() {}
        """, "swift")
        XCTAssertEqual(spans, [
            "comment: // Point d'entrée",
            "keyword: let", "number: 42", "comment: /* bloc */",
            "string: \"let n'est pas un mot-clé ici\"", "number: 3.5e-2",
            "keyword: #if",
            "attribute: @MainActor", "keyword: func",
        ])
    }

    /// `#` ne commente qu'après un blanc : `$#` est une variable du shell.
    func testShellHashCommentsAndVariables() throws {
        XCTAssertEqual(try colored("echo $# ${HOME} $USER # fin", "sh"), [
            "keyword: echo", "variable: $#", "variable: ${HOME}", "variable: $USER",
            "comment: # fin",
        ])
    }

    func testJSONKeysAreNotValues() throws {
        XCTAssertEqual(try colored(#"{"nom": "Lima", "n": 3, "ok": true}"#, "json"), [
            #"attribute: "nom""#, #"string: "Lima""#, #"attribute: "n""#, "number: 3",
            #"attribute: "ok""#, "keyword: true",
        ])
    }

    func testYAMLAndINIKeys() throws {
        XCTAssertEqual(try colored("titre: Cours\n- page: 3 # vu\n", "yaml"), [
            "attribute: titre", "attribute: page", "number: 3", "comment: # vu",
        ])
        XCTAssertEqual(try colored("[réseau]\nport = 8080\n; note\n= orpheline\n", "ini"), [
            "tag: [réseau]", "attribute: port", "number: 8080", "comment: ; note",
        ])
    }

    /// Une apostrophe sans jumelle sur la ligne n'ouvre pas une chaîne, et la
    /// durée de vie `'a` de Rust n'est pas un caractère.
    func testAnUnclosedQuoteColorsNothing() throws {
        XCTAssertEqual(try colored("fn f<'a>(x: &'a str) -> char { 'z' }", "rs"), [
            "keyword: fn", "string: 'z'",
        ])
        XCTAssertEqual(try colored("titre: it's fine", "yaml"), ["attribute: titre"])
    }

    func testCSSSelectorsPropertiesAndColors() throws {
        XCTAssertEqual(try colored(".carte { color: #fff; margin: 4px; }", "css"), [
            "tag: carte", "attribute: color", "number: #fff", "attribute: margin",
            "number: 4px",
        ])
    }

    func testLaTeXCommandsEnvironmentsAndComments() throws {
        XCTAssertEqual(try colored("\\begin{itemize} 50\\% % note\n\\item x", "tex"), [
            "keyword: \\begin", "tag: itemize", "comment: % note", "keyword: \\item",
        ])
    }

    func testMarkupTagsAndAttributes() throws {
        XCTAssertEqual(try colored("<!-- c --><div class=\"a\">x</div>", "vue"), [
            "comment: <!-- c -->", "tag: <div", "attribute: class", "string: \"a\"",
            "tag: >", "tag: </div", "tag: >",
        ])
    }

    /// Ce qui n'est pas du code n'a pas de langage : sa page reste nue.
    func testProseAndDataFormatsHaveNoLanguage() {
        for ext in ["txt", "md", "csv", "log", "html", "xml", "pdf"] {
            XCTAssertNil(CodeLanguage.forExtension(ext), ext)
        }
        XCTAssertNotNil(CodeLanguage.forExtension("PY"))
    }

    /// La passe tient sur une page entière de code, sans boucler ni avaler.
    @MainActor
    func testEveryLanguageScansAWholePage() {
        let page = String(repeating: """
        # x = 1; y = "deux" // trois /* quatre */ '5' $six <b a="7">8</b> \\cmd{9} [s]
        clé = valeur
        = sans clé

        """, count: 60)
        for ext in PreviewModel.monospacedExtensions {
            guard let language = CodeLanguage.forExtension(ext) else { continue }
            let spans = CodeSyntax.spans(in: page, language: language)
            for (a, b) in zip(spans, spans.dropFirst()) {
                XCTAssertLessThanOrEqual(a.range.upperBound, b.range.lowerBound, ext)
            }
        }
    }

    /// Le surlignage des mots cherchés garde son fond sur le code coloré, et
    /// la couleur de syntaxe reste sur le texte autour.
    func testHighlightedTermsKeepTheirBackgroundOverCode() throws {
        let terms = QueryTerms.extract(from: "total")
        let result = TextHighlighter.attributed("let total = 1 // total", terms: terms,
                                                monospaced: true,
                                                language: CodeLanguage.swift)
        let runs = result.text.runs.map {
            (String(result.text[$0.range].characters), $0.backgroundColor != nil,
             $0.foregroundColor != nil)
        }
        XCTAssertEqual(String(result.text.characters), "let total = 1 // total")
        XCTAssertTrue(runs.contains { $0.0 == "let" && !$0.1 && $0.2 })
        XCTAssertTrue(runs.contains { $0.0 == "total" && $0.1 && !$0.2 })
        XCTAssertTrue(runs.contains { $0.0 == "total" && $0.1 && $0.2 },
                      "dans le commentaire : le fond ET la couleur du commentaire")
        XCTAssertEqual(result.occurrences, 2)
    }

    /// Sans langage, le rendu est celui d'avant : aucune couleur de texte.
    func testWithoutALanguageNothingIsColored() {
        let result = TextHighlighter.attributed("let x = 1", terms: [], monospaced: true)
        XCTAssertTrue(result.text.runs.allSatisfy { $0.foregroundColor == nil })
    }

    /// Les fichiers techniques s'affichent en chasse fixe.
    @MainActor
    func testSourceFilesAreMonospaced() {
        for ext in ["swift", "py", "yaml", "tex", "json", "sh"] {
            XCTAssertTrue(PreviewModel.monospacedExtensions.contains(ext), ext)
        }
        XCTAssertFalse(PreviewModel.monospacedExtensions.contains("epub"))
    }
}
