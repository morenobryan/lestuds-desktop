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

    /// Two lanes (colours 0 and 1) and an unfiled search row, framed by Rust. A renamed
    /// wire key would decode to the default (nil/0) and fail these.
    @Test func everyScreenCarriesItsLaneColourFromRust() throws {
        let bench = try #require(Fixture.state("lanes-bench").0.bench)
        #expect(bench.lanes.map(\.colour) == [0, 1])
        #expect(bench.board.map(\.laneColour).sorted { ($0 ?? -1) < ($1 ?? -1) } == [0, 1])

        let review = try #require(Fixture.state("lanes-review").0.review)
        #expect(review.filters.map(\.colour) == [nil, 0, 1])
        #expect(review.suggestions.map(\.laneColour) == [1])
        let verdicts = try #require(Fixture.state("lanes-review-verdicts").0.review).verdicts
        #expect(verdicts.map(\.laneColour) == [0])

        let detail = try #require(Fixture.state("lanes-detail").0.detail)
        #expect(detail.metadata.first?.label == "Lane")
        #expect(detail.metadata.first?.colour == 1)

        let reader = try #require(Fixture.state("lanes-reader").0.reader)
        #expect(reader.lane == "Systems")
        #expect(reader.laneColour == 0)

        let rows = try #require(Fixture.state("lanes-palette").0.palette).rows
        #expect(rows.map(\.laneColour) == [0, 1, nil])
        #expect(rows.map(\.metaLane) == ["Systems", "Renamed design", "\u{2014}"])

        let settings = try #require(Fixture.state("lanes-settings").0.settings?.body)
        #expect(settings.lanes.rows.map(\.colour) == [5, 1])
        #expect(settings.defaultSectionColour == 1)
    }

    @Test func theInboxPickerSwatchKeepsTheMarkerAndNameInItsLabel() {
        let lane = PickerLaneState(id: SectionId(raw: "x"), name: "Study", highlighted: true, colour: 2)
        #expect(InboxStyle.pickerLabel(lane) == "\u{25B8} Study")
        #expect(InboxStyle.pickerMarker(lane) == "\u{25B8} ")
    }
}
