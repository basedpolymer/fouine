// LinkFieldTests.swift — le champ `link` des outils (lots INT-L1, AG1).
// SPDX-License-Identifier: LicenseRef-Fouine-Source-Available
//
// Depuis le lot AG1, le lien n'est rendu que sous `--links` (Claude Desktop,
// qui le rend cliquable), et UNE fois par document dans une recherche.
// Ce fichier éprouve la forme CANONIQUE, par chemin absolu, celle qui survit à
// une réindexation, la forme de repli quand le volume est démonté, et le fait
// que ce que les outils rendent se RELIT en un lien Fouine valide.

import XCTest
import FouineCore
@testable import FouineMCP

final class LinkFieldTests: XCTestCase {

    // MARK: - Les deux formes, au point unique qui les choisit

    private func record(volUUID: String) -> DocRecord {
        DocRecord(volUUID: volUUID, relPath: "Users/essai/Livres/document.pdf",
                  ext: "pdf", topFolder: "Livres", size: 1_000, mtime: 1_700_000_000)
    }

    func testTheLinkUsesTheAbsolutePathWhenTheVolumeIsMounted() throws {
        // Le volume de la machine qui rejoue les tests : le seul moyen
        // d'obtenir un chemin absolu sans monter quoi que ce soit.
        let volumes = VolumeResolver.mountedVolumes()
        guard let mounted = volumes.first(where: { $0.mountPoint.path == "/" })
                ?? volumes.first else {
            throw XCTSkip("aucun volume monté : rien à résoudre")
        }
        let document = SearchDigest.Document(
            id: 7, record: record(volUUID: mounted.uuid), links: true)
        XCTAssertTrue(document.mounted)
        let link = try XCTUnwrap(document.link)
        XCTAssertTrue(link.hasPrefix("fouine://open?path="), link)
        // Et il désigne le MÊME fichier que `path` : deux champs de la même
        // ligne qui montreraient deux documents seraient pires qu'un seul.
        let read = try XCTUnwrap(DeepLink(url: try XCTUnwrap(URL(string: link))))
        XCTAssertEqual(read, .open(target: .path(document.path), page: nil, query: nil))
    }

    func testTheLinkFallsBackToTheDocumentWhenTheVolumeIsAway() throws {
        // Disque externe débranché : pas de chemin absolu, et taire le lien
        // serait pire que d'en donner un qui vaut sur cette machine.
        let document = SearchDigest.Document(
            id: 7, record: record(volUUID: "TEST-VOL"), links: true)
        XCTAssertFalse(document.mounted)
        XCTAssertEqual(document.path, "Users/essai/Livres/document.pdf")
        XCTAssertEqual(document.link, "fouine://open?doc=7")
    }

    /// Le document a disparu de `docs` entre la recherche et l'habillage : il
    /// reste l'identifiant, et le lien le dit.
    func testAMissingDocumentRowStillProducesADocumentLink() {
        let document = SearchDigest.Document(id: 9, record: nil, links: true)
        XCTAssertEqual(document.link, "fouine://open?doc=9")
    }

    /// `fouine_list_documents` cite un DOCUMENT, pas une page : un lien qui
    /// prétendrait à la page 1 mentirait sur ce qui a été trouvé.
    func testADocumentListingLinksWithoutAPage() {
        let row = DocumentListing(id: 4, volUUID: "TEST-VOL",
                                  relPath: "Users/essai/Livres/document.pdf",
                                  ext: "pdf", topFolder: "Livres", nPages: 3,
                                  mtime: 1_700_000_000, state: .extracted, err: nil)
        let entry = DocumentEntry.make(row, absolutePath: nil, ocrPages: 0, links: true)
        XCTAssertEqual(entry.json["link"] as? String, "fouine://open?doc=4")
        XCTAssertEqual(entry.json["unmounted"] as? Bool, true)
    }

    // MARK: - Les outils le portent SOUS `--links`, et seulement là (lot AG1)

    /// Un lien PAR DOCUMENT, sans page : le modèle ajoute `&page=N`. Par page,
    /// il coûtait ~150 caractères dix fois par recherche.
    func testUnderLinksEachDocumentOfASearchCarriesAReadableLink() throws {
        let payload = call("fouine_search", ["query": "electrolyse", "limit": 3],
                           links: true)
        let documents = try XCTUnwrap(payload["documents"] as? [String: [String: Any]])
        XCTAssertFalse(documents.isEmpty)
        for (id, document) in documents {
            XCTAssertEqual(try readable(document["link"]),
                           .open(target: .doc(Int64(id)!), page: nil, query: nil))
        }
        let hits = try XCTUnwrap(payload["hits"] as? [[String: Any]])
        XCTAssertTrue(hits.allSatisfy { $0["link"] == nil })
    }

    func testWithoutLinksNoToolCarriesOne() throws {
        let search = call("fouine_search", ["query": "electrolyse", "limit": 3])
        let documents = try XCTUnwrap(search["documents"] as? [String: [String: Any]])
        XCTAssertTrue(documents.values.allSatisfy { $0["link"] == nil })
        XCTAssertNil(call("fouine_read_page", ["doc_id": 1, "page": 2])["link"])
        let listed = try XCTUnwrap(
            call("fouine_list_documents", [:])["documents"] as? [[String: Any]])
        XCTAssertTrue(listed.allSatisfy { $0["link"] == nil })
    }

    func testUnderLinksReadPageCarriesTheLinkOfThePage() throws {
        let payload = call("fouine_read_page",
                           ["doc_id": 1, "page": 2, "context_pages": 1], links: true)
        XCTAssertEqual(payload["link"] as? String, "fouine://open?doc=1&page=2")
    }

    func testUnderLinksListDocumentsCarriesALinkWithoutAPage() throws {
        let payload = call("fouine_list_documents", [:], links: true)
        let documents = try XCTUnwrap(payload["documents"] as? [[String: Any]])
        XCTAssertEqual(documents.compactMap { $0["link"] as? String },
                       ["fouine://open?doc=1", "fouine://open?doc=2"])
    }

    // MARK: - Plomberie

    /// Un appel d'outil par le VRAI chemin (JSON-RPC), comme les transcriptions :
    /// c'est la seule façon de prouver que le champ sort de l'enveloppe.
    private func call(_ tool: String, _ arguments: [String: Any],
                      index: TempIndex? = nil, links: Bool = false,
                      file: StaticString = #filePath,
                      line: UInt = #line) -> [String: Any] {
        do {
            let index = try index ?? TempIndex()
            let server = try index.makeServer(links: links)
            _ = server.handle(Data("""
                {"jsonrpc":"2.0","id":1,"method":"initialize",\
                "params":{"protocolVersion":"2025-06-18","capabilities":{}}}
                """.utf8))
            let request: [String: Any] = [
                "jsonrpc": "2.0", "id": 2, "method": "tools/call",
                "params": ["name": tool, "arguments": arguments],
            ]
            let raw = try XCTUnwrap(
                server.handle(try JSONSerialization.data(withJSONObject: request)),
                file: file, line: line)
            let result = try XCTUnwrap(
                try JSONMatch.object(raw)["result"] as? [String: Any],
                file: file, line: line)
            return try XCTUnwrap(result["structuredContent"] as? [String: Any],
                                 file: file, line: line)
        } catch {
            XCTFail("\(tool) : \(error)", file: file, line: line)
            return [:]
        }
    }

    /// Le lien rendu, RELU. C'est ce qui compte : une chaîne bien formée que
    /// `DeepLink` refuserait n'ouvrirait rien du tout.
    private func readable(_ value: Any?) throws -> DeepLink {
        let text = try XCTUnwrap(value as? String)
        return try XCTUnwrap(DeepLink(url: try XCTUnwrap(URL(string: text))))
    }
}
