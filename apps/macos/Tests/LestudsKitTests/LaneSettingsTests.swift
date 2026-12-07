import Foundation
import Testing

@testable import LestudsKit

@Suite struct LaneSettingsTests {
    @Test func theLanesCardDecodesRowsColoursAndCopyFromRust() throws {
        let body = try #require(Fixture.state("lanes-settings").0.settings?.body)
        let lanes = body.lanes
        #expect(lanes.rows.count == 2)
        // One lane has a chosen colour, the other follows its position.
        #expect(lanes.rows.map(\.colour) == [5, 1])
        #expect(lanes.rows.map(\.chosenColour) == [5, nil])
        #expect(lanes.rows[0].colourName == "Steel")
        #expect(lanes.rows[0].canMoveUp == false)
        #expect(lanes.rows[0].canMoveDown == true)
        #expect(lanes.rows[1].canMoveDown == false)
        #expect(lanes.rows.allSatisfy { $0.removeLabel == "Remove\u{2026}" && !$0.removeArmed })
        #expect(lanes.rows.allSatisfy { $0.editing == nil })
        #expect(lanes.colours.map(\.name) == [
            "Teal", "Cobalt", "Plum", "Brick", "Olive", "Steel", "Rose", "Indigo",
        ])
        #expect(lanes.automaticLabel == "Automatic")
        #expect(body.labels.lanes == "Lanes")
    }

    @Test func laneFieldsAndCommandsRoundTripTheWireShapes() throws {
        let id = Uid(raw: "11111111-1111-4111-8111-111111111111")
        for field in [FieldId.newLaneSetting, .laneName(section: id)] {
            let data = try JSONEncoder().encode(field)
            #expect(try JSONDecoder().decode(FieldId.self, from: data) == field)
        }
        let json = try Command.setLaneColour(section: id, colour: nil).encoded()
        #expect(json.contains("\"colour\":null"))
        #expect(json.contains("\"type\":\"setLaneColour\""))
    }
}
