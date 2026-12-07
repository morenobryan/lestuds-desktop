import Foundation
import Testing

@testable import LestudsKit

@Suite struct LaneColourTests {
    @Test func theIndexSelectsTheEightLineColoursAndWraps() {
        for p in [Palette.light, Palette.dark] {
            #expect(p.lanes.count == 8)
            #expect(Set(p.lanes).count == 8)
            for index in 0..<8 { #expect(p.lane(index) == p.lanes[index]) }
            #expect(p.lane(8) == p.lanes[0])
            #expect(p.lane(11) == p.lanes[3])
        }
    }

    @Test func benchStateCarriesLaneColoursFromRust() throws {
        let (state, _) = try Fixture.state("bench")
        let bench = try #require(state.bench)
        #expect(bench.lanes.map(\.colour) == Array(0..<bench.lanes.count))
        let boarding = try #require(bench.board.first)
        #expect(boarding.laneColour != nil)
    }

    @Test func detailAndPaletteCarryColours() throws {
        let (detail, _) = try Fixture.state("detail")
        let rail = try #require(detail.detail).metadata
        #expect(rail.first?.label == "Lane")
        #expect(rail.dropFirst().allSatisfy { $0.colour == nil })
        let (palette, _) = try Fixture.state("palette")
        for row in try #require(palette.palette).rows {
            #expect(row.metaLead + row.metaLane + row.metaTail == row.meta)
        }
    }

    @Test func theInboxPickerSwatchKeepsTheMarkerAndNameInItsLabel() {
        let lane = PickerLaneState(id: SectionId(raw: "x"), name: "Study", highlighted: true, colour: 2)
        #expect(InboxStyle.pickerLabel(lane) == "\u{25B8} Study")
        #expect(InboxStyle.pickerMarker(lane) == "\u{25B8} ")
    }
}
