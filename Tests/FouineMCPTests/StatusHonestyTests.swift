// StatusHonestyTests.swift — ce que `fouine_status` doit dire, et ne plus
// taire (lot MC4 : PM-17, PM-32, PM-05).
// SPDX-License-Identifier: LicenseRef-Fouine-Source-Available
//
// LA CONTRADICTION QU'ON FIGE ICI. Le 13/09/2026, sur la même machine et à la
// même seconde : launchd répondait « Could not find service », `fouine status
// --json` disait `alive: false, stale: true`, et `fouine_status` disait
// `healthy: true` en publiant dans le même souffle
// `report_detail: "SIGTERM received"`. Deux surfaces, une seule table.

import Foundation
import XCTest
import FouineCore
import FouineMCP
import FouineMCPKit

final class StatusHonestyTests: XCTestCase {

    private func statusTool(_ index: TempIndex,
                            probe: @escaping () -> LaunchdAgentResult
                                = { .notRegistered },
                            freeDiskBytes: Int? = 200_000_000_000) -> StatusTool {
        return StatusTool(store: ReadOnlyStore(path: index.databaseURL),
                          launchdProbe: probe,
                          freeDiskBytes: { freeDiskBytes })
    }

    // MARK: - L'agent (PM-17)

    func testAnAgentThatFellOverIsNotHealthy() throws {
        let index = try TempIndex(agentStatus: AgentStatusRecord(
            phase: .stopped, detail: "signal-received(SIGTERM)",
            updatedAt: Date().addingTimeInterval(-93), pid: 72_830))
        let agent = try XCTUnwrap(
            statusTool(index).call(arguments: [:]).structured["agent"]
                as? [String: Any])

        XCTAssertEqual(agent["healthy"] as? Bool, false)
        // DEUX CLÉS (lot AG1) : le verdict, et la phrase qui dit ce que
        // l'agent a rapporté en dernier — la phase et son détail en anglais.
        XCTAssertEqual(Set(agent.keys), ["healthy", "summary"])
        let summary = agent["summary"] as? String ?? ""
        XCTAssertTrue(summary.hasSuffix(" — stopped: SIGTERM received"),
                      summary)
    }

    /// Aucun rapport : personne n'a jamais armé la mise à jour automatique, ou
    /// l'utilisateur l'a éteinte. Ce n'est pas une panne, et le dire panne
    /// ferait alarmer sur un réglage assumé.
    func testAnAgentThatNeverRanIsNotAFault() throws {
        // La base doit rester VIVANTE le temps de l'appel : son `deinit` efface
        // le dossier, et `ReadOnlyStore` n'ouvre qu'à la première lecture.
        let index = try TempIndex()
        let agent = try XCTUnwrap(
            statusTool(index).call(arguments: [:]).structured["agent"]
                as? [String: Any])
        XCTAssertEqual(agent["healthy"] as? Bool, true)
        XCTAssertFalse((agent["summary"] as? String ?? "").contains(" — "),
                       "aucun rapport : rien à citer")
    }

    // MARK: - La place libre (lot QF1, remplace le budget de PM-32)

    /// Rien à dire quand la place ne manque pas : ni clé, ni ligne.
    func testPlentyOfRoomSaysNothing() throws {
        let index = try TempIndex()
        let result = try statusTool(index).call(arguments: [:])
        XCTAssertNil(result.structured["disk_space"])
        XCTAssertNil(result.structured["disk_budget"], "le budget est retiré")
        XCTAssertNotNil(result.structured["database_bytes"] as? Int)
        XCTAssertFalse((result.text ?? "").contains("left on the index's disk"), result.text ?? "")
    }

    /// Ce qu'un assistant doit savoir avant de conseiller d'indexer davantage.
    func testARunningOutDiskIsReported() throws {
        let index = try TempIndex()
        let low = try statusTool(index, freeDiskBytes: 3_200_000_000).call(arguments: [:])
        let disk = try XCTUnwrap(low.structured["disk_space"] as? [String: Any])
        XCTAssertEqual(disk["level"] as? String, "low")
        XCTAssertEqual(disk["free_bytes"] as? Int, 3_200_000_000)
        XCTAssertTrue((low.text ?? "").contains("3.2 GB left on the index's disk"), low.text ?? "")

        let tight = try statusTool(index, freeDiskBytes: 800_000_000).call(arguments: [:])
        XCTAssertEqual((tight.structured["disk_space"] as? [String: Any])?["level"] as? String,
                       "tight")
        XCTAssertTrue((tight.text ?? "").contains("Free up some space"), tight.text ?? "")
    }

    /// Un volume qui ne répond pas : silence, pas une phrase fausse.
    func testAnUnreadableVolumeSaysNothing() throws {
        let index = try TempIndex()
        let result = try statusTool(index, freeDiskBytes: nil).call(arguments: [:])
        XCTAssertNil(result.structured["disk_space"])
    }

    // MARK: - Les racines servies

    /// Chaque racine déclarée est rendue, volume monté ou non : c'est ce qui
    /// explique un index qui paraît incomplet.
    func testEachDeclaredRootIsReported() throws {
        let index = try TempIndex(roots: ["Livres", "Archives"])
        let roots = try XCTUnwrap(
            statusTool(index).call(arguments: [:]).structured["roots"]
                as? [[String: Any]])
        XCTAssertEqual(Set(roots.compactMap { $0["label"] as? String }),
                       ["Livres", "Archives"])
    }

    /// `include_roots: false` ne rend pas la liste des racines.
    func testIncludeRootsFalseCostsNothing() throws {
        let index = try TempIndex(roots: ["Livres"])
        let structured = try statusTool(index)
            .call(arguments: ["include_roots": false]).structured
        XCTAssertNil(structured["roots"])
    }
}
