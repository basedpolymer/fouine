// ListDocumentsTool.swift — `fouine_list_documents` (D2 § 5.5 n° 4).
// SPDX-License-Identifier: LicenseRef-Fouine-Source-Available
//
// L'OUTIL QUI RÉPOND À LA PREMIÈRE QUESTION D'UN UTILISATEUR : « pourquoi ce
// document n'apparaît pas ? ». `state: "failed"` avec le champ `error` la
// traite en un appel, et c'est ce qui rend cet outil utile bien au-delà d'un
// listage. Les autres états servent le même but sous un autre angle :
// `skipped` (trop gros, format inconnu), `pending` (vu par le crawler, pas
// encore extrait), `indexed` (le cas normal, et le défaut).
//
// `docs.err` EST EN ANGLAIS depuis B1-33, et c'était un prérequis du palier 4,
// pas une finition : une vingtaine de messages y étaient français, et un
// serveur MCP anglophone aurait exposé le mélange à un modèle qui n'a aucun
// moyen de savoir laquelle des deux langues est la bonne.
//
// PAGINATION PAR SQLITE. `LIMIT`/`OFFSET` sur un ordre TOTAL (le champ demandé,
// puis `id`) : une pagination faite en mémoire sur un listage complet
// recouvrirait ou sauterait des lignes dès qu'une passe d'indexation écrit
// entre deux appels, et il n'y aurait aucun moyen de s'en apercevoir.

import Foundation
import FouineCore
import FouineMCPKit

public final class ListDocumentsTool: MCPTool {

    public let name = "fouine_list_documents"
    public let title = "List indexed documents"
    public let description =
        "List indexed documents, with filters: what is in a folder, the most "
        + "recent files, or with state \"failed\" why a document is missing "
        + "(its error says why)."

    static let maxLimit = 200
    /// 20 et non plus 50 (lot AG1) : une ligne par document, et un agent qui
    /// parcourt demande la suite par le curseur.
    static let defaultLimit = 20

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
            "properties": [
                "folder": ["type": "string", "description": "Root label."]
                    as [String: Any],
                "ext": ["type": "string", "description": "Extension, no dot."]
                    as [String: Any],
                "path_contains": ["type": "string", "maxLength": 200]
                    as [String: Any],
                "state": [
                    "type": "string",
                    "enum": ["indexed", "failed", "skipped", "pending", "any"],
                    "default": "indexed",
                    "description": "failed = extraction error; skipped = too large or "
                        + "unsupported; pending = not extracted yet.",
                ] as [String: Any],
                "limit": [
                    "type": "integer", "minimum": 1, "maximum": Self.maxLimit,
                    "default": Self.defaultLimit,
                ] as [String: Any],
                "cursor": ["type": "string",
                           "description": "next_cursor of the previous call."]
                    as [String: Any],
                "order": [
                    "type": "string", "enum": ["path", "pages", "recent"],
                    "default": "path",
                    "description": "recent = most recently modified file first.",
                ] as [String: Any],
            ] as [String: Any],
        ]
    }

    public var outputSchema: [String: Any] {
        [
            "$schema": "https://json-schema.org/draft/2020-12/schema",
            "type": "object",
            "description": "An absent field has its ordinary value: no state = "
                + "indexed, no ocr_pages = 0.",
            "required": ["documents", "total"],
            "properties": [
                "documents": [
                    "type": "array",
                    "items": [
                        "type": "object",
                        "required": ["doc_id", "path", "pages", "modified"],
                        "properties": [
                            "doc_id": ["type": "integer"],
                            "path": ["type": "string",
                                     "description": "Absolute path; the path inside "
                                         + "the volume when unmounted is true."],
                            "unmounted": ["type": "boolean"],
                            "pages": ["type": "integer"],
                            "modified": ["type": "string",
                                         "description": "Day the FILE last changed, "
                                             + "YYYY-MM-DD (UTC)."],
                            "doc_date": ["type": "string",
                                         "description": "Date the document carries."],
                            "state": ["enum": ["failed", "skipped", "pending"]],
                            "error": ["type": "string"],
                            "ocr_pages": ["type": "integer"],
                            "link": ["type": "string"],
                        ] as [String: Any],
                    ] as [String: Any],
                ] as [String: Any],
                "total": ["type": "integer",
                          "description": "Documents matching the filter."]
                    as [String: Any],
                "next_cursor": ["type": "string"] as [String: Any],
                "truncated": ["type": "boolean"] as [String: Any],
            ] as [String: Any],
        ]
    }

    // MARK: - Appel

    public func call(arguments: [String: Any]) throws -> ToolResult {
        let limit = min(Self.maxLimit, max(1, ToolSupport.int(arguments, "limit",
                                                              Self.defaultLimit)))
        let offset = try ToolSupport.offset(from: arguments)
        let order = DocumentOrder(rawValue: (arguments["order"] as? String) ?? "path")
            ?? .path
        let filter = DocumentFilter(
            folder: ToolSupport.string(arguments, "folder"),
            ext: ToolSupport.string(arguments, "ext"),
            pathContains: ToolSupport.string(arguments, "path_contains"),
            states: ToolSupport.states(for: (arguments["state"] as? String) ?? "indexed"))

        do {
            let total = try store.countDocuments(filter)
            // Un de plus que demandé : `has_more` est OBSERVÉ, pas déduit de
            // `offset + limit < total`. Le total et la page sont deux requêtes,
            // et une écriture concurrente peut les séparer.
            let rows = try store.listDocuments(filter, order: order,
                                               limit: limit + 1, offset: offset)
            let hasMore = rows.count > limit
            let page = Array(rows.prefix(limit))
            let ocr = try store.ocrPageCounts(forDocIDs: page.map(\.id))
            let paths = DocumentEntry.absolutePaths(page)
            let entries = page.map {
                DocumentEntry.make($0, absolutePath: paths[$0.id],
                                   ocrPages: ocr[$0.id] ?? 0, links: links)
            }

            // Le budget ne raccourcit pas d'extrait ici — il n'y en a pas : un
            // listage trop gros perd des LIGNES, et le curseur les rend.
            var kept = entries.count
            let (payload, truncated) = ToolBudget.fit(textChars: 80,
                                                      count: entries.count) { _, count in
                kept = count
                var out: [String: Any] = [
                    "documents": entries.prefix(count).map(\.json),
                    "total": total,
                ]
                if hasMore || count < entries.count {
                    out["next_cursor"] = Cursor.encode(offset: offset + count,
                                                       arguments: arguments)
                }
                return out
            }
            var out = payload
            if truncated { out["truncated"] = true }
            var lines = ["\(total) document\(total == 1 ? "" : "s")"]
            for entry in entries.prefix(kept) {
                lines.append(entry.line)
                if let link = entry.json["link"] as? String { lines.append("  link: " + link) }
            }
            if truncated { lines.append("(shortened to fit the size limit)") }
            if let cursor = out["next_cursor"] as? String {
                lines.append("more: cursor=\"\(cursor)\"")
            }
            return ToolResult(out, text: lines.joined(separator: "\n"))
        } catch {
            return .failure("cannot list documents: " + MCPText.describe(error))
        }
    }
}
