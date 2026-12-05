// CitationFieldsTests.swift — ce qu'une citation doit dire (lot MC2) :
// `time_seconds`, `slide`, `embedded_image`, `relevance_pct`, et la
// description qui pose la réserve.
// SPDX-License-Identifier: LicenseRef-Fouine-Source-Available
//
// TROIS CORPUS RENDAIENT LA PHRASE DE CITATION FAUSSE (PM-30) : « page 170 »
// d'un `.pptx` désigne une image incorporée, « page 1 » d'une vidéo désigne dix
// minutes de parole, et un livre à préliminaires décale ses numéros. Les deux
// premiers se corrigent ici ; le troisième est écarté explicitement (PM-20).

import Foundation
import XCTest
import GRDB
import FouineCore
import FouineMCPKit
@testable import FouineMCP

final class CitationFieldsTests: XCTestCase {

    /// Un diaporama (deux diapositives puis deux images incorporées) et une
    /// vidéo transcrite, ajoutés à la base jetable par les API d'écriture.
    private func mixedIndex() throws -> (index: TempIndex, deck: Int64,
                                         video: Int64) {
        let index = try TempIndex(documents: 1, pagesPerDocument: 1)
        let store = GRDBStore()
        try store.open(at: index.databaseURL)
        defer { store.releaseWriteLock() }
        let deck = try store.upsertDoc(DocRecord(
            volUUID: "TEST-VOL", relPath: "Users/essai/M2SU/cours.pptx",
            ext: "pptx", topFolder: "M2SU", size: 9_000, mtime: 1_700_000_000))
        try store.setPageCount(deck, 4)
        try store.replacePages(docID: deck, pages: [
            PageText(page: 1, text: "titre du cours de genie", source: .native),
            PageText(page: 2, text: "bilan de matiere du reacteur", source: .native),
            PageText(page: 3, text: "figure du reacteur scannee", source: .ocrAccurate),
            PageText(page: 4, text: "schema du reacteur scanne", source: .ocrAccurate),
        ])
        try store.setDocState(deck, .extracted, err: nil)

        let video = try store.upsertDoc(DocRecord(
            volUUID: "TEST-VOL", relPath: "Users/essai/M2SU/solveur.mp4",
            ext: "mp4", topFolder: "M2SU", size: 500_000, mtime: 1_700_000_000))
        try store.setPageCount(video, 1)
        try store.replacePages(docID: video, pages: [
            PageText(page: 1,
                     text: "[00:01] Dans cette video je vais vous expliquer.\n\n"
                         + "[12:40] charger la commande soldeur dans le tableur.",
                     source: .transcript),
        ])
        try store.setDocState(video, .extracted, err: nil)
        return (index, deck, video)
    }

    private func payload(_ index: TempIndex, _ arguments: String,
                         tool: String = "fouine_search", links: Bool = false) throws
        -> [String: Any] {
        try call(index, arguments, tool: tool, links: links).structured
    }

    /// Les DEUX formes d'une réponse (lot AG1) : le JSON des programmes et le
    /// texte que lit le modèle.
    private func call(_ index: TempIndex, _ arguments: String,
                      tool: String = "fouine_search", links: Bool = false) throws
        -> (structured: [String: Any], text: String) {
        let server = try index.makeServer(links: links)
        let response = try XCTUnwrap(server.handle(Data(
            #"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"\#(tool)","arguments":\#(arguments)}}"#.utf8)))
        let object = try JSONMatch.object(response)
        XCTAssertNil(object["error"], "\(object)")
        let result = try XCTUnwrap(object["result"] as? [String: Any])
        let text = try XCTUnwrap(((result["content"] as? [[String: Any]])?.first)?["text"]
            as? String)
        return (try XCTUnwrap(result["structuredContent"] as? [String: Any]), text)
    }

    private func hits(_ payload: [String: Any]) throws -> [[String: Any]] {
        try XCTUnwrap(payload["hits"] as? [[String: Any]])
    }

    // MARK: - Le moment d'une transcription (PM-22)

    func testUneTranscriptionCiteSonMomentEtLeTexteLeDit() throws {
        let fixture = try mixedIndex()
        let reply = try call(fixture.index, #"{"query":"soldeur","limit":5}"#)
        let hit = try XCTUnwrap(try hits(reply.structured).first)
        XCTAssertEqual(hit["doc_id"] as? Int64, fixture.video)
        XCTAssertEqual(hit["time_seconds"] as? Int, 12 * 60 + 40,
                       "le marqueur qui PRÉCÈDE le mot trouvé, pas celui de la page")
        XCTAssertEqual(hit["source"] as? String, "transcript")
        XCTAssertTrue(reply.text.contains("p.1 (at 12:40)"), reply.text)
    }

    /// L'extrait ne porte pas toujours un marqueur : le début de la page prend
    /// alors le relais — c'est mieux que rien, et jamais faux.
    func testSansMarqueurDansLExtraitLeDebutDeLaPagePrendLeRelais() throws {
        let fixture = try mixedIndex()
        let hits = try hits(try payload(fixture.index,
            #"{"query":"video","limit":5,"snippet_words":8}"#))
        XCTAssertEqual(hits.first?["time_seconds"] as? Int, 1)
    }

    /// Une page qui n'est pas transcrite n'a PAS la clé (lot AG1) : un champ
    /// absent vaut sa valeur ordinaire, et le schéma de sortie le dit.
    func testUnePageNonTranscriteNaPasLaCle() throws {
        let fixture = try mixedIndex()
        let hits = try hits(try payload(fixture.index,
            #"{"query":"electrolyse","limit":5}"#))
        XCTAssertFalse(hits.isEmpty)
        XCTAssertTrue(hits.allSatisfy { $0["time_seconds"] == nil })
        XCTAssertTrue(hits.allSatisfy { $0["source"] == nil },
                      "texte natif : la clé n'est pas écrite")
    }

    // MARK: - Diapositive et image incorporée (PM-19)

    func testUnDiaporamaDistingueSesDiapositivesDeSesImages() throws {
        let fixture = try mixedIndex()
        let hits = try hits(try payload(fixture.index,
            #"{"query":"reacteur","limit":10}"#))
        var byPage: [Int: [String: Any]] = [:]
        for hit in hits where (hit["doc_id"] as? Int64) == fixture.deck {
            byPage[hit["page"] as? Int ?? -1] = hit
        }
        XCTAssertEqual(byPage[2]?["slide"] as? Int, 2)
        XCTAssertNil(byPage[2]?["embedded_image"])
        XCTAssertEqual(byPage[3]?["embedded_image"] as? Int, 1,
                       "la première image incorporée, et non « page 3 »")
        XCTAssertNil(byPage[3]?["slide"])
        XCTAssertEqual(byPage[3]?["source"] as? String, "ocr",
                       "le mot du filtre d'entrée, pas ocr_accurate")
    }

    /// Le texte dit ce qu'il faut citer, sur la ligne de la page.
    func testLeTexteDitDiapositiveEtImage() throws {
        let fixture = try mixedIndex()
        let text = try call(fixture.index, #"{"query":"reacteur","limit":10}"#).text
        XCTAssertTrue(text.contains("p.2 (slide 2)"), text)
        XCTAssertTrue(text.contains("p.3 (picture 1 in the file)"), text)
        XCTAssertTrue(text.contains("[ocr]"), text)
    }

    func testUnPDFNaNiDiapositiveNiImageIncorporee() throws {
        let fixture = try mixedIndex()
        let hits = try hits(try payload(fixture.index, #"{"query":"electrolyse"}"#))
        XCTAssertTrue(hits.allSatisfy { $0["slide"] == nil })
        XCTAssertTrue(hits.allSatisfy { $0["embedded_image"] == nil })
    }

    // MARK: - Pertinence relative (PM-16d)

    func testChaqueHitPorteSaPertinenceRelative() throws {
        let fixture = try mixedIndex()
        let hits = try hits(try payload(fixture.index,
            #"{"query":"reacteur","limit":10}"#))
        XCTAssertEqual(hits.compactMap { $0["relevance_pct"] as? Int }.max(), 100,
                       "le mieux classé de la réponse est la référence")
        XCTAssertTrue(hits.allSatisfy {
            let pct = $0["relevance_pct"] as? Int ?? -1
            return pct >= 0 && pct <= 100
        })
    }

    // MARK: - La description (PM-29, PM-30)

    /// Les noms ANGLAIS de la syntaxe (lot AG1) : les alias français marchent
    /// toujours, mais une description relue à chaque session n'en dit qu'un.
    func testLaDescriptionDitToutTeLaSyntaxeEtLaReserveDeCitation() throws {
        let tool = SearchTool(store: ReadOnlyStore(path: URL(fileURLWithPath: "/x")))
        for fragment in ["name:X", "body:X", "path:X", "folder:X", "-folder:",
                         "-ext:", "-name:", "-path:", "near:5", "prefix*",
                         "fouine_read_page", "slide", "time"] {
            XCTAssertTrue(tool.description.contains(fragment),
                          "la description tait \(fragment) — un modèle ne lit "
                          + "que `tools/list`")
        }
        XCTAssertFalse(tool.description.contains("link"),
                       "sans --links, pas un mot sur un lien qui n'est pas rendu")
        let linked = SearchTool(store: ReadOnlyStore(path: URL(fileURLWithPath: "/x")),
                                links: true)
        XCTAssertTrue(linked.description.contains("&page=N"))
    }

    // MARK: - La page qu'on LIT avant de la citer (lot MC4)

    /// `fouine_read_page` porte les mêmes réserves que la recherche, et c'est
    /// là qu'elles comptent le plus : c'est la page que le modèle a sous les
    /// yeux au moment d'écrire sa phrase.
    private func readPage(_ index: TempIndex, _ arguments: String) throws
        -> [String: Any] {
        let server = try index.makeServer()
        let response = try XCTUnwrap(server.handle(Data(
            #"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"fouine_read_page","arguments":\#(arguments)}}"#.utf8)))
        let object = try JSONMatch.object(response)
        XCTAssertNil(object["error"], "\(object)")
        return try XCTUnwrap((object["result"] as? [String: Any])?["structuredContent"]
            as? [String: Any])
    }

    func testLireUneDiapositiveDitQueCEnEstUne() throws {
        let fixture = try mixedIndex()
        let slide = try readPage(fixture.index,
                                 #"{"doc_id":\#(fixture.deck),"page":2}"#)
        XCTAssertEqual(slide["slide"] as? Int, 2)
        // Un champ absent vaut sa valeur ordinaire (lot AG1).
        XCTAssertNil(slide["embedded_image"])
        XCTAssertNil(slide["time_seconds"])
        XCTAssertNil(slide["page_label"])

        // Page 3 : au-delà des deux diapositives, c'est une image incorporée —
        // « page 3 » désignerait quelque chose que personne ne retrouvera en
        // feuilletant le diaporama.
        let picture = try readPage(fixture.index,
                                   #"{"doc_id":\#(fixture.deck),"page":3}"#)
        XCTAssertNil(picture["slide"])
        XCTAssertEqual(picture["embedded_image"] as? Int, 1)
        let text = try call(fixture.index, #"{"doc_id":\#(fixture.deck),"page":3}"#,
                            tool: "fouine_read_page").text
        XCTAssertTrue(text.hasPrefix("[\(fixture.deck)] cours.pptx · p.3/4 · "
                                     + "picture 1 in the file · ocr"), text)
    }

    func testLireUneTranscriptionDonneSonMomentEtUnLienHorodate() throws {
        let fixture = try mixedIndex()
        let page = try readPage(fixture.index,
                                #"{"doc_id":\#(fixture.video),"page":1}"#)
        // Le PREMIER marqueur du texte rendu : il n'y a pas d'extrait ici qui
        // désignerait un paragraphe plus loin, la page commence à son début.
        XCTAssertEqual(page["time_seconds"] as? Int, 1)
        XCTAssertNil(page["link"], "sans --links, pas de lien")
        let linked = try payload(fixture.index,
                                 #"{"doc_id":\#(fixture.video),"page":1}"#,
                                 tool: "fouine_read_page", links: true)
        XCTAssertTrue((linked["link"] as? String ?? "").contains("&t=1"),
                      "le lien doit porter le moment : \(linked["link"] ?? "")")
    }

    /// LA FORME COURTE (lot AG1) : le texte, et seulement ce qui change sa
    /// lecture. L'agent connaît déjà le document — il vient de le trouver.
    func testLaLectureNePorteQueCeQuiChangeSaLecture() throws {
        let fixture = try mixedIndex()
        let page = try readPage(fixture.index,
                                #"{"doc_id":\#(fixture.deck),"page":2}"#)
        XCTAssertEqual(Set(page.keys), ["doc_id", "page", "page_count", "text",
                                        "slide"])
        XCTAssertEqual(page["page_count"] as? Int, 4)
    }
}
