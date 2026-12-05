// WhyFieldTests.swift — le champ `why` et la note « aucun de vos mots » (lot U1).
// SPDX-License-Identifier: LicenseRef-Fouine-Source-Available
//
// Les transcriptions golden figent `why` sur la base jetable ; ce fichier
// éprouve les deux règles qu'une séance ne montre pas : la valeur `null` quand
// il n'y a rien d'honnête à dire, et le CUMUL de la note avec les autres.

import XCTest
import FouineCore
@testable import FouineMCP

final class WhyFieldTests: XCTestCase {

    func testWhyIsAnObjectWhenTheSnippetCarriesTheWords() throws {
        let why = SearchTool.why(HitExplanation.words(ofQuery: "electrolyse"),
                                 text: "«electrolyse» enthalpie page 1",
                                 fuzzyDistance: 0)
        let object = HitExplanation.json(try XCTUnwrap(why))
        XCTAssertEqual(object["kind"] as? String, "exact")
        XCTAssertEqual(object["terms_found"] as? [String], ["electrolyse"])
    }

    func testTheSnippetNeverClaimsAWordIsMissing() throws {
        // L'extrait ne montre qu'un mot sur deux, mais FTS5 a apparié la page
        // sur les DEUX : `terms_missing` serait un mensonge, et ferait conclure
        // au modèle que le corpus ne traite qu'à moitié du sujet.
        let why = SearchTool.why(
            HitExplanation.words(ofQuery: "electrolyse enthalpie"),
            text: "…«electrolyse» du sel fondu…", fuzzyDistance: 0)
        let object = HitExplanation.json(try XCTUnwrap(why))
        XCTAssertEqual(object["kind"] as? String, "exact")
        XCTAssertEqual(object["terms_found"] as? [String],
                       ["electrolyse", "enthalpie"])
        XCTAssertNil(object["terms_missing"])
    }

    func testWhyIsAbsentWhenThereIsNothingToSay() {
        // Ici la page a été appariée par une VARIANTE que l'extrait ne montre
        // pas : impossible de dire laquelle, donc on se tait.
        let why = SearchTool.why(HitExplanation.words(ofQuery: "catalyseur"),
                                 text: "…suite du paragraphe…", fuzzyDistance: 1)
        XCTAssertNil(why)
    }

    /// `SearchDigest` ne publie `why` que quand il dit autre chose qu'« exact »
    /// (lot AG1) : un hit exact a ses mots surlignés dans l'extrait.
    func testAnExactHitCarriesNoWhy() {
        let exact = SearchDigest.Hit(docID: 1, page: 1, snippet: "«a»", relevancePct: 100,
                                     source: .native, fuzzyDistance: 0,
                                     explanation: .exact(terms: ["a"]))
        let partial = SearchDigest.Hit(docID: 1, page: 2, snippet: "«a»", relevancePct: 90,
                                       source: .native, fuzzyDistance: 0,
                                       explanation: .partial(found: ["a"], missing: []))
        let digest = SearchDigest(hits: [exact, partial],
                                  documents: [.init(id: 1, path: "/a.pdf", mounted: true,
                                                    pages: 2)],
                                  totalPages: 2, totalDocs: 1)
        let hits = digest.json()["hits"] as? [[String: Any]] ?? []
        XCTAssertNil(hits.first?["why"])
        XCTAssertEqual((hits.last?["why"] as? [String: Any])?["kind"] as? String, "partial")
        XCTAssertTrue(digest.text().contains("p.2 90% «a» [partial]"), digest.text())
    }

    func testNotesCumulate() {
        let note = SearchTool.notes(SearchTool.quorumNote(true),
                                    SearchTool.veryCommonWordNote(true),
                                    SearchTool.fuzzyFallbackNote(true))
        let text = try? XCTUnwrap(note)
        XCTAssertTrue(text?.contains(SearchAdvice.veryCommonWord) == true)
        XCTAssertTrue(text?.contains(SearchAdvice.quorum) == true)
        XCTAssertEqual(text?.components(separatedBy: " · ").count, 3)
    }
}
