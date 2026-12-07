import Foundation
import Testing

@testable import LestudsKit

@Suite struct LibraryViewTests {
    @Test func fixtureRowsAndFiltersComeFromRust() throws {
        let (state, _) = try Fixture.state("library")
        let library = try #require(state.library)
        #expect(library.heading == "Library")
        #expect(library.countLine == "2 items")
        #expect(library.rows.map(\.title) == ["Read me", "Watch me"])
        let row = try #require(library.rows.first)
        #expect(row.statusLabel == "Queued")
        #expect(row.lane == "AI")
        #expect(row.length == "3 min")
        #expect(row.selected)
        #expect(library.statusOptions.map(\.label) == ["Active", "Done", "All"])
        #expect(library.statusOptions.map(\.value) == ["active", "done", "all"])
        #expect(library.laneOptions.map(\.label) == ["All lanes", "AI"])
        #expect(library.laneOptions.first?.value == "")
        #expect(library.hints.first == HintState(key: "j/k", action: "move"))
        #expect(state.nav.libraryLabel == "Library")
    }

    @Test func layoutNarrowsLikeTheBench() {
        let wide = LibraryLayout.forWidth(1300)
        #expect(wide.showsLane && wide.showsKind)
        let roomy = LibraryLayout.forWidth(1000)
        #expect(roomy.showsLane && roomy.showsKind)
        let narrow = LibraryLayout.forWidth(900)
        #expect(narrow.showsLane && !narrow.showsKind)
        let tight = LibraryLayout.forWidth(700)
        #expect(!tight.showsLane && !tight.showsKind)
        #expect(tight.tier == .tight)
    }

    @Test func tabOrderPutsReviewFourth() throws {
        let (state, _) = try Fixture.state("library")
        #expect(state.view == .library)
        #expect(Command.navigate(.library).json == #"{"type":"navigate","view":"library"}"#)
        let menu = try String(
            contentsOf: URL(fileURLWithPath: #filePath)
                .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
                .appendingPathComponent("Sources/LestudsKit/Shell/Menu.swift"),
            encoding: .utf8)
        #expect(menu.contains(#"goToLibrary), "3""#))
        #expect(menu.contains(#"goToReview), "4""#))
    }
}
