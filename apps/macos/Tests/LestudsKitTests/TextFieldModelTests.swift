import Testing

@testable import LestudsKit

@Suite struct TextFieldModelTests {
    @Test func sameRevisionWhileFocusedKeepsLocalText() {
        var model = TextFieldModel(text: "typed", revision: 4)
        model.adopt(TextValue(text: "stale", revision: 4), focused: true)
        #expect(model.text == "typed")
        #expect(model.revision == 4)
    }

    @Test func higherRevisionWhileFocusedIsAdopted() {
        var model = TextFieldModel(text: "typed", revision: 4)
        model.adopt(TextValue(text: "cleared", revision: 5), focused: true)
        #expect(model.text == "cleared")
        #expect(model.revision == 5)
    }

    @Test func lowerRevisionWhileFocusedIsIgnored() {
        var model = TextFieldModel(text: "typed", revision: 4)
        model.adopt(TextValue(text: "old", revision: 3), focused: true)
        #expect(model.text == "typed")
    }

    @Test func unfocusedAlwaysAdopts() {
        var model = TextFieldModel(text: "typed", revision: 4)
        model.adopt(TextValue(text: "from rust", revision: 4), focused: false)
        #expect(model.text == "from rust")
        model.adopt(TextValue(text: "older", revision: 1), focused: false)
        #expect(model.text == "older")
        #expect(model.revision == 1)
    }
}
