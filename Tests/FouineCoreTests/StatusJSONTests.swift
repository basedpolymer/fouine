// StatusJSONTests.swift — les objets d'état que trois surfaces publient.
// Propriété : A-Core. Lot MC4 (constat PM-32), lot QF1.
//
// `disk_budget` a été retiré le 06/12/2026 (lot QF1) : ce que `status`,
// `doctor` et le serveur MCP disent du disque est la PLACE LIBRE, avec les
// seuils de l'application.

import Foundation
import XCTest
@testable import FouineCore

final class StatusJSONTests: XCTestCase {

    func testTheDiskSpaceObjectCarriesTheFreeBytesAndTheLevel() {
        let json = StatusJSON.diskSpaceJSON(freeBytes: 3_200_000_000)
        XCTAssertEqual(json?["free_bytes"] as? Int, 3_200_000_000)
        XCTAssertEqual(json?["level"] as? String, "low")
        XCTAssertNil(StatusJSON.diskSpaceJSON(freeBytes: nil),
                     "un volume qui ne répond pas n'a pas de niveau")
    }

    /// Les deux seuils de l'application (5 Go, 1 Go), et rien d'autre.
    func testTheThresholdsAreTheAppOnes() {
        XCTAssertEqual(DiskSpace.level(freeBytes: 200_000_000_000), .ok)
        XCTAssertEqual(DiskSpace.level(freeBytes: 5_000_000_000), .ok)
        XCTAssertEqual(DiskSpace.level(freeBytes: 4_999_999_999), .low)
        XCTAssertEqual(DiskSpace.level(freeBytes: 1_000_000_000), .low)
        XCTAssertEqual(DiskSpace.level(freeBytes: 999_999_999), .tight)
    }

    /// Silence quand la place ne manque pas ; le geste quand elle manque
    /// vraiment.
    func testTheSentenceSpeaksOnlyWhenRoomIsShort() {
        XCTAssertNil(DiskSpace.sentence(freeBytes: 29_000_000_000, indexBytes: 2_830_000_000))
        XCTAssertNil(DiskSpace.sentence(freeBytes: nil, indexBytes: 2_830_000_000))
        XCTAssertEqual(DiskSpace.sentence(freeBytes: 3_200_000_000, indexBytes: 2_830_000_000),
                       "3.2 GB left on the index's disk; the index uses 2.83 GB")
        let tight = DiskSpace.sentence(freeBytes: 800_000_000, indexBytes: 2_830_000_000) ?? ""
        XCTAssertTrue(tight.hasPrefix("only 800 MB left"), tight)
        XCTAssertTrue(tight.contains("fouine maintain --vacuum"), tight)
    }

    func testSizesReadLikeTheFinder() {
        XCTAssertEqual(DiskSpace.human(2_833_777_480), "2.83 GB")
        XCTAssertEqual(DiskSpace.human(3_000_000_000), "3 GB")
        XCTAssertEqual(DiskSpace.human(3_200_000_000), "3.2 GB")
        XCTAssertEqual(DiskSpace.human(274_992), "275 kB")
        XCTAssertEqual(DiskSpace.human(800_000_000), "800 MB")
    }
}
