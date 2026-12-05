// SearchContractTests.swift — ce que `fouine search --json` et `fouine read
// --json` publient : la forme COURTE du lot AG1, tirée de `SearchDigest` et de
// `PageReading`, les mêmes objets que le serveur MCP.
// Propriété : A-Recette. Constats PM-16, PM-19, PM-22.
//
// Deux surfaces qui répondent de la même base doivent en dire la même chose,
// et c'est ce rapprochement — pas la recherche elle-même, éprouvée ailleurs —
// qui est l'objet de ces tests. Un champ absent vaut sa valeur ordinaire.

import Foundation
import XCTest
import FouineCore

final class SearchContractTests: XCTestCase {

    // Un seul index pour toutes les assertions : aucune ne modifie la base.
    private static var shared: Recette.CorpusScratch?

    private var scratch: Recette.CorpusScratch!
    private var database: URL { scratch.database }

    override func setUpWithError() throws {
        if Self.shared == nil {
            Self.shared = try Recette.makeIndexedCorpus("contrat")
        }
        scratch = try XCTUnwrap(Self.shared)
    }

    override class func tearDown() {
        if let shared {
            try? FileManager.default.removeItem(at: shared.directory)
        }
        shared = nil
        super.tearDown()
    }

    private func hits(_ arguments: [String]) throws -> [[String: Any]] {
        let result = try Recette.run(arguments, database: database)
        XCTAssertEqual(result.status, 0, result.describe)
        let object = try JSONSerialization.jsonObject(with: Data(result.stdout.utf8))
        let payload = try XCTUnwrap(object as? [String: Any])
        // Le chemin est écrit une fois par document : on le recopie sur
        // chaque hit pour les recherches de ce fichier.
        let documents = payload["documents"] as? [String: [String: Any]] ?? [:]
        return try XCTUnwrap(payload["hits"] as? [[String: Any]]).map { hit in
            var hit = hit
            if let id = hit["doc_id"] as? Int { hit["path"] = documents["\(id)"]?["path"] }
            return hit
        }
    }

    // MARK: - `--mark` : ce qui entoure les mots trouvés

    /// Les quatre valeurs de `marks` du serveur, dans la ligne de commande.
    /// Un corpus français écrit ses citations entre guillemets, et le
    /// surlignage par défaut est fait des mêmes caractères.
    func testMarkChoosesWhatSurroundsTheMatchedWords() throws {
        let byDefault = try hits(["search", "diffraction", "--json", "--limit", "3"])
        XCTAssertTrue(byDefault.contains {
            ($0["snippet"] as? String ?? "").contains("«")
        }, "le défaut reste les guillemets : \(byDefault)")

        let brackets = try hits(["search", "diffraction", "--json", "--limit", "3",
                                 "--mark", "brackets"])
        XCTAssertTrue(brackets.contains {
            let snippet = $0["snippet"] as? String ?? ""
            return snippet.contains("[diffraction]") || snippet.contains("[Diffraction]")
        }, "les crochets encadrent le mot trouvé : \(brackets)")

        let none = try hits(["search", "diffraction", "--json", "--limit", "3",
                             "--mark", "none"])
        XCTAssertFalse(none.contains { ($0["snippet"] as? String ?? "").contains("«") },
                       "« none » n'entoure rien : \(none)")

        // Une valeur qui n'existe pas est une erreur d'ARGUMENT, comme partout.
        let refused = try Recette.run(["search", "diffraction", "--mark", "quotes"],
                                      database: database)
        XCTAssertEqual(refused.status, 64, refused.describe)
    }

    // MARK: - Les clés de citation, les mêmes que celles de l'assistant

    /// Un hit dit `doc_id`, `page`, `snippet`, `relevance_pct`, et seulement
    /// ce qui sort de l'ordinaire. Ni `score` ni `bm25` : la pertinence est le
    /// chiffre qu'imprime la sortie texte.
    func testEveryHitIsShortAndSaysOnlyWhatIsNotOrdinary() throws {
        let entries = try hits(["search", "chromatographie", "--json",
                                "--limit", "10"])
        XCTAssertFalse(entries.isEmpty)
        let allowed: Set<String> = ["doc_id", "page", "snippet", "relevance_pct",
                                    "slide", "embedded_image", "time_seconds",
                                    "source", "fuzzy_distance", "why", "path"]
        for entry in entries {
            XCTAssertTrue(Set(entry.keys).isSubset(of: allowed), "\(entry.keys)")
            for key in ["doc_id", "page", "snippet", "relevance_pct"] {
                XCTAssertNotNil(entry[key], "clé « \(key) » absente : \(entry.keys)")
            }
            let pct = try XCTUnwrap(entry["relevance_pct"] as? Int)
            XCTAssertTrue((0...100).contains(pct), "pertinence hors bornes : \(pct)")
            // Rien de tout cela n'est un enregistrement : pas de moment.
            XCTAssertNil(entry["time_seconds"], "\(entry)")
        }
        // Le premier de la liste est la référence du pourcentage.
        XCTAssertEqual(entries.first?["relevance_pct"] as? Int, 100)

        // Et le chiffre publié est CELUI QU'IMPRIME la sortie texte : le type
        // est partagé depuis ce lot, la formule n'est plus recopiée.
        let text = try Recette.run(["search", "chromatographie", "--limit", "10"],
                                   database: database)
        XCTAssertEqual(text.status, 0, text.describe)
        for entry in entries.prefix(3) {
            let page = try XCTUnwrap(entry["page"] as? Int)
            let pct = try XCTUnwrap(entry["relevance_pct"] as? Int)
            XCTAssertTrue(text.stdout.contains("p.\(page)"), text.stdout)
            XCTAssertTrue(text.stdout.contains("\(pct)%"),
                          "« \(pct)% » attendu dans la sortie texte : \(text.stdout)")
        }
    }

    /// Une page de diaporama se cite par sa DIAPOSITIVE : les images
    /// incorporées d'un `.pptx` sont des pages elles aussi, et elles viennent
    /// après (PM-19).
    func testASlideshowPageSaysWhichSlideItIs() throws {
        let entries = try hits(["search", "diffraction", "--json", "--limit", "5"])
        let slide = try XCTUnwrap(entries.first { ($0["path"] as? String ?? "")
            .hasSuffix("diapositives.pptx") },
            "le corpus versionné porte un .pptx : \(entries)")
        XCTAssertEqual(slide["slide"] as? Int, slide["page"] as? Int,
                       "les trois pages du .pptx sont ses trois diapositives")
        XCTAssertNil(slide["embedded_image"],
                     "ce .pptx ne porte aucune image incorporée")

        // Un PDF n'est pas un conteneur : ses pages sont ses pages.
        let pdf = try XCTUnwrap(try hits(["search", "markovnikov", "--json",
                                          "--limit", "5"]).first)
        XCTAssertNil(pdf["slide"], "\(pdf)")
        XCTAssertNil(pdf["embedded_image"], "\(pdf)")
    }

    /// `fouine read --json` cite la page comme `fouine_read_page` : ce qu'elle
    /// DÉSIGNE, sur la page lue ET sur ses voisines — c'est là que se lit la
    /// page qu'on va citer.
    func testReadJSONSaysWhatThePageAndItsNeighboursDesignate() throws {
        let raw = try Recette.sqlite(
            "SELECT id FROM docs WHERE rel_path LIKE '%diapositives.pptx'",
            on: database).trimmingCharacters(in: .whitespacesAndNewlines)
        let docID = try XCTUnwrap(Int64(raw), "le .pptx du corpus versionné")

        let result = try Recette.run(["read", "\(docID)", "2", "--context", "1",
                                      "--json"], database: database)
        XCTAssertEqual(result.status, 0, result.describe)
        let payload = try XCTUnwrap(try JSONSerialization.jsonObject(
            with: Data(result.stdout.utf8)) as? [String: Any])

        XCTAssertEqual(payload["slide"] as? Int, 2,
                       "la deuxième page du diaporama est sa deuxième diapositive")
        XCTAssertNil(payload["embedded_image"], "\(payload)")
        // Rien de transcrit ici : pas de moment, et la CLI ne rend pas de lien.
        XCTAssertNil(payload["time_seconds"], "\(payload)")
        XCTAssertNil(payload["link"], "\(payload)")

        let context = try XCTUnwrap(payload["context"] as? [[String: Any]])
        XCTAssertFalse(context.isEmpty, "une page voisine au moins")
        for neighbour in context {
            XCTAssertEqual(neighbour["slide"] as? Int, neighbour["page"] as? Int)
        }
    }
}
