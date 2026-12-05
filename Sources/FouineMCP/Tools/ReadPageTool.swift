// ReadPageTool.swift — `fouine_read_page` (D2 § 5.5 n° 2).
// SPDX-License-Identifier: LicenseRef-Fouine-Source-Available
//
// CE QUE CET OUTIL NE FAIT PAS, et c'est le premier point : il ne rend PAS le
// fichier d'origine. Il rend le TEXTE que Fouine a extrait ou OCRisé, c'est-à-
// dire ce qui est déjà dans sa base. Le chemin absolu est dans la réponse de
// `fouine_search` ; ouvrir le PDF est
// l'affaire de l'utilisateur ou d'un outil de fichiers. Un serveur de recherche
// qui déverse des documents entiers est une fuite de contexte et un risque de
// droit d'auteur — le refus est délibéré, pas une limite technique.
//
// LES CHIFFRES QUI FIXENT LES DÉFAUTS. Sur un échantillon de 20 000 pages de la
// production : page moyenne 2 528 caractères, maximum 15 667. Le défaut de
// 8 000 couvre donc la quasi-totalité des pages EN UN APPEL, et `offset` /
// `next_offset` traitent le reste sans qu'il faille un second outil. Rendre
// systématiquement 40 000 caractères « au cas où » coûterait ~13 000 jetons par
// appel pour une page qui en fait 850 en moyenne.
//
// UNE SEULE IMPLÉMENTATION, PARTAGÉE AVEC `fouine read` (lot MC4, constat
// PM-18). La lecture, la découpe, le contexte, ce que la page DÉSIGNE et les
// deux formes de sortie (texte et JSON, lot AG1) sont dans `PageReading`
// (FouineCore) ; cet outil n'ajoute que le plafond de réponse et le geste de
// ses messages d'erreur.
//
// LA PAGE VIDE N'EST PAS UNE ERREUR. Une page qui existe (`page ≤ page_count`)
// mais dont `page_fts` ne porte rien est une page image en attente d'OCR : elle
// est rendue en SUCCÈS, texte vide, avec un `note` qui explique. Un `isError`
// ferait croire au modèle que la page n'existe pas, et il abandonnerait le
// document. Ce qui est une erreur, c'est de demander une page que le document
// n'a PAS — et le message le dit avec le nombre de pages qu'il a vraiment.

import Foundation
import FouineCore
import FouineMCPKit

public final class ReadPageTool: MCPTool {

    public let name = "fouine_read_page"
    public let title = "Read one indexed page"
    public let description =
        "Read the indexed text of one page (what Fouine extracted or OCRed, not "
        + "the file). The header line says what to cite when it is not the page "
        + "number: the number printed on the page, a slide, a picture in the "
        + "file, or a time in a recording. Long pages come in slices: pass the "
        + "offset given at the end."

    static let maxChars = 40_000
    static let minChars = 200
    static let defaultChars = 8_000

    private let store: ReadOnlyStore
    private let links: Bool

    public init(store: ReadOnlyStore, links: Bool = false) {
        self.store = store
        self.links = links
    }

    // MARK: - Schémas

    public var inputSchema: [String: Any] {
        [
            "type": "object",
            "additionalProperties": false,
            "required": ["doc_id", "page"],
            "properties": [
                "doc_id": ["type": "integer", "minimum": 1] as [String: Any],
                "page": ["type": "integer", "minimum": 1, "maximum": Schema.maxPage]
                    as [String: Any],
                "max_chars": [
                    "type": "integer", "minimum": Self.minChars,
                    "maximum": Self.maxChars, "default": Self.defaultChars,
                    "description": "Per page, context pages included.",
                ] as [String: Any],
                "offset": ["type": "integer", "minimum": 0, "default": 0]
                    as [String: Any],
                "context_pages": [
                    "type": "integer", "minimum": 0, "maximum": 2, "default": 0,
                    "description": "Also read this many pages before and after.",
                ] as [String: Any],
            ] as [String: Any],
        ]
    }

    /// Un champ ABSENT vaut sa valeur ordinaire (lot AG1) : pas de
    /// `next_offset` = page complète, pas de `source` = texte natif.
    public var outputSchema: [String: Any] {
        let page: [String: Any] = [
            "page": ["type": "integer"],
            "text": ["type": "string"],
            "page_label": ["type": "string",
                           "description": "Number printed on the page, when it "
                               + "differs from the rank: cite it."],
            "slide": ["type": "integer"],
            "embedded_image": ["type": "integer",
                               "description": "Nth picture stored in the file."],
            "time_seconds": ["type": "integer",
                             "description": "Moment in a recording."],
            "source": ["enum": ["ocr", "transcript"]],
            "ocr_confidence": ["type": "number"],
            "note": ["type": "string"],
            "next_offset": ["type": "integer",
                            "description": "Pass back as offset to read the rest."],
            "total_chars": ["type": "integer"],
        ]
        var main = page
        main["doc_id"] = ["type": "integer"]
        main["page_count"] = ["type": "integer"]
        main["link"] = ["type": "string",
                        "description": "fouine:// link (server run with --links)."]
        main["context"] = [
            "type": "array",
            "description": "Neighbouring pages, nearest first.",
            "items": ["type": "object", "properties": page] as [String: Any],
        ] as [String: Any]
        return [
            "$schema": "https://json-schema.org/draft/2020-12/schema",
            "type": "object",
            "required": ["doc_id", "page", "page_count", "text"],
            "properties": main,
        ]
    }

    // MARK: - Appel

    public func call(arguments: [String: Any]) throws -> ToolResult {
        let docID = Int64(ToolSupport.int(arguments, "doc_id", 0))
        let page = ToolSupport.int(arguments, "page", 1)
        let chars = min(Self.maxChars,
                        max(Self.minChars, ToolSupport.int(arguments, "max_chars",
                                                           Self.defaultChars)))
        let offset = max(0, ToolSupport.int(arguments, "offset", 0))
        let context = min(2, max(0, ToolSupport.int(arguments, "context_pages", 0)))

        do {
            let reading: PageReading
            do {
                reading = try store.pageReading(docID: docID, page: page,
                                                maxChars: chars, offset: offset,
                                                contextPages: context)
            } catch let failure as PageReading.Failure {
                // Les phrases sont celles de `PageReading` ; l'outil y ajoute le
                // geste qui lui est propre — un assistant relance
                // `fouine_list_documents`, un humain au terminal `fouine list`.
                if case .unknownDocument = failure {
                    return .failure("\(failure) — use fouine_list_documents to see "
                                    + "what is indexed")
                }
                return .failure("\(failure)")
            }

            // Le texte suit EXACTEMENT la tranche que le plafond a retenue :
            // les deux formes sont refaites avec le même couple.
            var chosen: (chars: Int, pages: Int) = (chars, reading.context.count + 1)
            let (payload, budgeted) = ToolBudget.fit(
                textChars: chars, count: reading.context.count + 1) {
                shortened, keptPages in
                chosen = (shortened, keptPages)
                return reading.json(textLimit: shortened,
                                    keptContext: max(0, keptPages - 1),
                                    links: self.links)
            }
            var out = payload
            if budgeted { out["truncated"] = true }
            var text = reading.text(textLimit: chosen.chars,
                                    keptContext: max(0, chosen.pages - 1),
                                    links: links) { "offset=\($0)" }
            if budgeted { text += "\n(shortened to fit the size limit)" }
            return ToolResult(out, text: text)
        } catch {
            return .failure("cannot read this page: " + MCPText.describe(error))
        }
    }
}
