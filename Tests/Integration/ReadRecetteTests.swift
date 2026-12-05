// ReadRecetteTests.swift — recette de `fouine read`, des clés que
// `list --json` a gagnées et de la facette renommée (lot MC3, constats PM-18,
// PM-16a, PM-25).
// Propriété : A-Recette.
//
// Base JETABLE indexée : ce qui se vérifie ici est un CONTRAT DE SORTIE — les
// clés sont celles des outils MCP correspondants, et une demande impossible
// sort en 64 avec le renseignement qui évite le second essai. Rien n'a besoin
// du corpus personnel.

import Foundation
import XCTest
import FouineCore

final class ReadRecetteTests: XCTestCase {

    private var scratch: Recette.Scratch!
    private var database: URL { scratch.database }

    override func setUpWithError() throws {
        scratch = try Recette.makeIndexedScratch("lire")
    }

    override func tearDownWithError() throws {
        if let scratch {
            try? FileManager.default.removeItem(at: scratch.directory)
        }
    }

    private func json(_ arguments: [String]) throws -> [String: Any] {
        let result = try Recette.run(arguments, database: database)
        XCTAssertEqual(result.status, 0, result.describe)
        let object = try JSONSerialization.jsonObject(with: Data(result.stdout.utf8))
        return try XCTUnwrap(object as? [String: Any])
    }

    /// Un identifiant de document réel de la base jetable.
    private func aDocumentID() throws -> Int64 {
        let raw = try Recette.sqlite("SELECT id FROM docs ORDER BY id LIMIT 1",
                                     on: database)
            .trimmingCharacters(in: .whitespacesAndNewlines)
        return try XCTUnwrap(Int64(raw))
    }

    // MARK: - PM-18 : lire une page

    /// La sortie texte porte l'en-tête d'une ligne — de quel document, quelle
    /// page, d'où vient le texte — puis la page telle quelle.
    func testReadPrintsTheHeaderAndTheText() throws {
        let docID = try aDocumentID()
        let result = try Recette.run(["read", "\(docID)", "1"], database: database)
        XCTAssertEqual(result.status, 0, result.describe)
        // `[id] nom · p.1/N`, puis le texte (lot AG1) : la provenance n'est
        // dite que quand elle n'est pas le texte natif.
        let header = result.stdout.split(separator: "\n").first.map(String.init) ?? ""
        XCTAssertTrue(header.hasPrefix("[\(docID)] "), result.stdout)
        XCTAssertTrue(header.contains(" · p.1/"), result.stdout)
        XCTAssertFalse(header.contains("native"), result.stdout)
        XCTAssertTrue(result.stdout.contains("corpus jetable"), result.stdout)
    }

    /// Les clés de `fouine_read_page`, tirées du même `PageReading` (lot AG1) :
    /// le texte et ce qui change sa lecture, rien d'autre. Un champ absent
    /// vaut sa valeur ordinaire.
    func testReadJSONCarriesTheKeysOfTheMCPTool() throws {
        let docID = try aDocumentID()
        let payload = try json(["read", "\(docID)", "1", "--json"])
        XCTAssertEqual(Set(payload.keys), ["doc_id", "page", "page_count", "text"],
                       "page native entière : \(payload.keys)")
        XCTAssertEqual(payload["doc_id"] as? Int, Int(docID))
        XCTAssertEqual(payload["page"] as? Int, 1)
        XCTAssertFalse((payload["text"] as? String ?? "").isEmpty)
    }


    /// Une tranche courte annonce la suivante, et la suivante la reprend.
    func testReadSlicesALongPageAndAnnouncesTheNextOffset() throws {
        let docID = try aDocumentID()
        let head = try json(["read", "\(docID)", "1", "--max-chars", "200", "--json"])
        let next = try XCTUnwrap(head["next_offset"] as? Int)
        XCTAssertEqual(next, 200)
        XCTAssertNotNil(head["total_chars"] as? Int, "la taille du reste est dite")

        let rest = try json(["read", "\(docID)", "1", "--max-chars", "200",
                             "--offset", "\(next)", "--json"])
        let whole = try json(["read", "\(docID)", "1", "--json"])
        let joined = (head["text"] as? String ?? "") + (rest["text"] as? String ?? "")
        XCTAssertTrue((whole["text"] as? String ?? "").hasPrefix(joined),
                      "deux tranches consécutives se recollent")
    }

    /// Une page que le document n'a pas est une erreur d'USAGE, et le message
    /// dit combien il en a vraiment : c'est ce qui évite le second essai à
    /// l'aveugle. Un document inconnu, de même.
    func testReadRefusesAnImpossibleRequestInSixtyFour() throws {
        let docID = try aDocumentID()
        let outOfRange = try Recette.run(["read", "\(docID)", "9999"],
                                         database: database)
        XCTAssertEqual(outOfRange.status, 64, outOfRange.describe)
        XCTAssertTrue(outOfRange.stderr.contains("no page 9999"), outOfRange.stderr)
        XCTAssertTrue(outOfRange.stderr.contains("pages"), outOfRange.stderr)

        let unknown = try Recette.run(["read", "999999", "1"], database: database)
        XCTAssertEqual(unknown.status, 64, unknown.describe)
        XCTAssertTrue(unknown.stderr.contains("no document 999999"), unknown.stderr)
        XCTAssertTrue(unknown.stderr.contains("fouine list"), unknown.stderr)
    }

    // MARK: - PM-16a : ce que `list --json` a gagné

    func testListJSONCarriesTheErrorOfEachDocument() throws {
        let documents = try XCTUnwrap(
            json(["list", "--json", "--limit", "500"])["documents"]
                as? [[String: Any]])
        XCTAssertFalse(documents.isEmpty)
        // Un document INDEXÉ n'a rien à dire : ni `state`, ni `error` (lot
        // AG1, un champ absent vaut sa valeur ordinaire).
        let indexed = documents.filter { $0["state"] == nil }
        XCTAssertFalse(indexed.isEmpty)
        XCTAssertTrue(indexed.allSatisfy { $0["error"] == nil })
        // La base jetable porte un `.pages` sans aperçu : c'est le cas qui
        // justifie la clé, et sa cause doit être lisible sans seconde commande.
        let failed = documents.filter { $0["state"] as? String == "failed" }
        XCTAssertFalse(failed.isEmpty, "la base jetable doit porter un échec")
        for document in failed {
            XCTAssertFalse((document["error"] as? String ?? "").isEmpty,
                           "un document en échec DIT pourquoi : \(document)")
        }
        // Et la table la dit aussi, à la suite de l'état.
        let text = try Recette.run(["list", "--limit", "500"], database: database)
        XCTAssertEqual(text.status, 0, text.describe)
        let cause = try XCTUnwrap(failed.first?["error"] as? String)
        XCTAssertTrue(text.stdout.contains("failed: " + cause), text.stdout)
    }

    // MARK: - PM-25 : la facette renommée

    /// La clé rendue est `modified_year`, et `--facet year` reste accepté en
    /// entrée — un script écrit avant ce lot ne doit pas tomber en 64.
    func testModifiedYearFacetAndItsSilentAlias() throws {
        let renamed = try json(["search", "azote", "--facet", "modified_year",
                                "--json"])
        let facets = try XCTUnwrap(renamed["facets"] as? [String: [String: Int]])
        XCTAssertNotNil(facets["modified_year"], "\(facets.keys)")
        XCTAssertNil(facets["year"])

        let alias = try json(["search", "azote", "--facet", "year", "--json"])
        let aliased = try XCTUnwrap(alias["facets"] as? [String: [String: Int]])
        XCTAssertEqual(aliased["modified_year"], facets["modified_year"],
                       "l'alias rend exactement la même chose, sous le nouveau nom")

        // `doc_year` est intacte, et c'est une autre question.
        let unknown = try Recette.run(["search", "azote", "--facet", "zzz"],
                                      database: database)
        XCTAssertEqual(unknown.status, 64, unknown.describe)
    }
}
