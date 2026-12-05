// CommandsList.swift — `fouine list` : PARCOURIR l'index, sans chercher un mot
// (lot BR1, constat PR-06). Propriété : A-Core.
// SPDX-License-Identifier: LicenseRef-Fouine-Source-Available
//
// CE QUE ÇA RÉPARE. `fouine search ""` répond « empty query », et il n'existait
// AUCUN moyen de voir ce que l'index contient : ni la liste des documents, ni un
// dossier parcouru sans requête, ni les derniers modifiés. L'assistant, lui,
// pouvait le faire depuis le palier 4 — `fouine_list_documents` sert exactement
// ces questions. Ce que l'assistant peut faire, l'humain doit pouvoir le faire.
//
// LA CLI S'ALIGNE SUR L'OUTIL MCP, JAMAIS L'INVERSE. Mêmes filtres (`folder`,
// `ext`, `path_contains`, `state`), même ordre (`path | pages | recent`), et la
// MÊME ligne et les MÊMES clés que `fouine_list_documents`, tirées de
// `DocumentEntry` (lot AG1) : `[id] /chemin/absolu · N p. · modified …` en
// texte, `doc_id`, `path`, `pages`, `modified` et ce qui sort de l'ordinaire en
// JSON. Seule la suite diffère : `next_offset` ici, un curseur là-bas.
//
// LECTURE SEULE. `openStoreReadOnly` : parcourir son index ne doit ni créer une
// base, ni prendre `fouine.lock` — sans quoi lister pendant une passe
// d'indexation serait refusé.
//
// PAGINATION PAR SQLITE (`limit`/`offset` sur un ordre TOTAL, voir
// `DocumentOrder`) : deux pages consécutives ne peuvent ni se recouvrir ni
// sauter une ligne, même si l'agent écrit entre les deux appels.

import Foundation
import ArgumentParser
import FouineCore

// MARK: - Énumérations d'options

/// Les états, avec les MOTS de l'outil MCP (`ToolSupport.states`) : `indexed`,
/// `failed`, `skipped`, `pending`. Un `ExpressibleByArgument & CaseIterable`
/// fait refuser toute autre valeur par ArgumentParser — code 64, avec la liste
/// des valeurs possibles dans le message.
enum DocStateArg: String, ExpressibleByArgument, CaseIterable {
    case indexed, failed, skipped, pending

    var value: DocState {
        switch self {
        case .indexed: return .extracted
        case .failed:  return .failed
        case .skipped: return .skipped
        case .pending: return .discovered
        }
    }
}

enum DocOrderArg: String, ExpressibleByArgument, CaseIterable {
    case path, pages, recent

    var value: DocumentOrder {
        switch self {
        case .path:   return .path
        case .pages:  return .pages
        case .recent: return .recent
        }
    }
}

// MARK: - fouine list

struct ListCommand: ParsableCommand {
    static let configuration = CommandConfiguration(
        commandName: "list",
        abstract: "List the indexed documents (browse, without searching).",
        discussion: """
            Answers “what does Fouine know, exactly?”. Read-only: it never \
            creates an index and never takes the write lock, so it works while \
            an indexing pass is running.

            Without --state, EVERY state is listed — indexed, pending, failed \
            and skipped — because the question is what the index contains. The \
            state column is omitted for the documents that are indexed, the \
            normal case. Repeat --state to combine two of them: \
            `--state failed --state skipped` lists exactly what \
            `status --unreadable` lists.
            """)

    @Option(name: .long, help: "One root label (see `fouine root list`).")
    var folder: String?

    @Option(name: .long, help: "Extension, without the dot.")
    var ext: String?

    @Option(name: .customLong("path-contains"),
            help: "Substring of the path, matched literally.")
    var pathContains: String?

    @Option(name: .long,
            help: "Keep only these states; repeat to combine (default: all).")
    var state: [DocStateArg] = []

    @Option(name: .long,
            help: "recent = newest first; path = alphabetical; pages = longest first.")
    var order: DocOrderArg = .recent

    @Option(name: .long, help: "Documents per page (max \(ListCommand.maxLimit)).")
    var limit: Int = 20

    @Option(name: .long, help: "Skip the first N documents (paging).")
    var offset: Int = 0

    @Flag(name: .long, help: "JSON output, for programs (compact when not on a terminal).")
    var json = false

    /// Au-delà, une liste ne se lit plus dans un terminal — et la pagination
    /// existe pour ça (`--offset`). Le plafond est celui de l'outil MCP porté à
    /// 500 : un terminal accepte ce qu'une réponse d'assistant ne peut pas.
    static let maxLimit = 500

    /// Refus en 64, AVANT la base : une limite hors bornes est une faute de
    /// frappe, pas une panne (§4.3).
    func validate() throws {
        guard limit > 0, limit <= Self.maxLimit else {
            throw ValidationError(
                "--limit must be between 1 and \(Self.maxLimit).")
        }
        guard offset >= 0 else {
            throw ValidationError("--offset must be 0 or more.")
        }
    }

    func run() {
        CLI.guarded {
            let store = try CLI.openStoreReadOnly()
            // `--folder` qui ne désigne AUCUNE racine : refus en 64 avec les
            // étiquettes réelles (la règle de `FolderCheck`, constat CM-11 —
            // on ne refuse que ce que la base contredit). Sans cela, une faute
            // de frappe rendait « 0 of 0 documents », indiscernable d'un
            // dossier réellement vide.
            if let folder, !folder.isEmpty {
                let labels = try store.roots().map(\.label)
                if !labels.isEmpty, !labels.contains(folder) {
                    throw UsageRefusal(
                        message: "unknown folder “\(folder)” — folders in this "
                        + "index: " + labels.joined(separator: ", "))
                }
            }
            let filter = DocumentFilter(
                folder: folder, ext: ext, pathContains: pathContains,
                states: state.isEmpty ? nil : state.map(\.value))
            let total = try store.countDocuments(filter)
            // Un de plus que demandé : `has_more` est OBSERVÉ, jamais déduit de
            // `offset + limit < total` — le total et la page sont deux requêtes,
            // et une écriture peut les séparer (même raison que l'outil MCP).
            let rows = try store.listDocuments(filter, order: order.value,
                                               limit: limit + 1, offset: offset)
            let hasMore = rows.count > limit
            let page = Array(rows.prefix(limit))

            // Les pages LUES SUR L'IMAGE, en UNE requête pour toute la page de
            // résultats : la même méthode que `fouine_list_documents`.
            let ocr = try store.ocrPageCounts(forDocIDs: page.map(\.id))
            let paths = DocumentEntry.absolutePaths(page)
            let entries = page.map {
                DocumentEntry.make($0, absolutePath: paths[$0.id],
                                   ocrPages: ocr[$0.id] ?? 0, links: false)
            }
            if json {
                var out: [String: Any] = ["documents": entries.map(\.json),
                                          "total": total]
                if hasMore { out["next_offset"] = offset + page.count }
                try CLI.printJSON(out)
                return
            }
            for entry in entries { print(entry.line) }
            print("\(page.count) of \(total) documents"
                  + (hasMore ? " — more: --offset \(offset + page.count)" : ""))
        }
    }
}
