import Foundation
import Testing

@testable import LestudsKit

enum Fixture {
    static let names = [
        "bench", "bench-excluded", "inbox", "inbox-batch", "reader", "detail", "review", "review-verdicts", "settings",
        "settings-loading", "lanes-bench", "lanes-review", "lanes-review-verdicts", "lanes-detail", "lanes-reader",
        "lanes-palette", "lanes-settings", "palette", "pairing", "banners", "banners-undo", "pairing-error", "closed", "fatal", "add-sheet", "estimate-sheet",
    ]

    static func load(_ name: String) throws -> Push {
        let url = try #require(
            Bundle.module.url(forResource: name, withExtension: "json", subdirectory: "Fixtures"))
        return try JSONDecoder().decode(Push.self, from: Data(contentsOf: url))
    }

    static func state(_ name: String) throws -> (ViewState, [Effect]) {
        guard case .state(let state, let effects) = try load(name) else {
            throw FixtureError.notState(name)
        }
        return (state, effects)
    }
}

enum FixtureError: Error { case notState(String) }

@Suite struct DecodingTests {
    @Test(arguments: Fixture.names) func everyFixtureDecodes(name: String) throws {
        _ = try Fixture.load(name)
    }

    @Test func benchCarriesChromeCaptureAndBenchData() throws {
        let (state, effects) = try Fixture.state("bench")
        #expect(state.view == .bench)
        #expect(state.windowTitle == "Lestuds")
        #expect(state.nav.inboxCount == 1)
        #expect(state.nav.reviewCount == 2)
        #expect(state.capture?.addLabel == "Add")
        #expect(state.add == nil)
        #expect(state.settings == nil)
        #expect(effects.isEmpty)
        let bench = try #require(state.bench)
        let boarding = try #require(bench.board.first)
        #expect(boarding.boarding)
        #expect(boarding.openLabel == "Open in Reader")
        #expect(boarding.medium == .article)
        #expect(boarding.status == .now)
        #expect(boarding.statusLabel == "Now")
        #expect(bench.board.dropFirst().allSatisfy { !$0.boarding })
        #expect(bench.board.dropFirst().first?.medium == .video)
        // The context menus draw from these: lanes with ids, the five kinds, the row's lane id.
        #expect(bench.kinds.map(\.label) == ["Article", "Paper", "Video", "Book", "Project", "Course", "Podcast"])
        #expect(boarding.section != nil)
        #expect(bench.lanes.contains { $0.id == boarding.section })
        #expect(bench.columns.fits == "Fits")
        #expect(bench.columns.status == "Status")
        #expect(bench.otherLanesBefore == nil)
        #expect(bench.minutesOptions.map(\.value) == ["5", "15", "30", ""])
        #expect(bench.minutesOptions.filter(\.active).map(\.label) == ["15"])
        #expect(bench.placeOptions.map(\.value) == ["desk", "phone", "bed"])
        #expect(bench.lanes.first?.name == "AI")
        #expect(bench.lanes.allSatisfy { $0.empty == ($0.count == 0) })
        #expect(bench.allLanesChosen)
    }

    @Test func benchGuideDecodesWhenShownAndIsAbsentOtherwise() throws {
        let shown = try #require(try Fixture.state("bench").0.bench?.guide)
        #expect(shown.dismissLabel == "Got it")
        #expect(shown.text.hasPrefix("Choose how much time you have"))
        #expect(try Fixture.state("bench-excluded").0.bench?.guide == nil)
        #expect(Command.dismissBenchGuide.json == #"{"type":"dismissBenchGuide"}"#)
        #expect(Command.showBenchGuide.json == #"{"type":"showBenchGuide"}"#)
    }

    @Test func benchFooterActionDecodesAndMapsToAPlace() throws {
        let (state, _) = try Fixture.state("bench-excluded")
        let bench = try #require(state.bench)
        #expect(bench.footer == "1 not suited to desk")
        let action = try #require(bench.footerAction)
        #expect(action.label == "Show on Phone")
        #expect(PlaceChoice(rawValue: action.place) == .phone)
    }

    @Test func bannersDecode() throws {
        let json = """
            {"tone":"error","text":"Could not save"}
            """
        let banner = try JSONDecoder().decode(BannerState.self, from: Data(json.utf8))
        #expect(banner == BannerState(tone: .error, text: "Could not save"))
    }

    @Test func eachScreenFixtureSelectsItsView() throws {
        let expected: [(String, Screen)] = [
            ("inbox", .inbox), ("library", .library), ("reader", .reader), ("detail", .detail),
            ("review", .review), ("review-verdicts", .review), ("settings", .settings),
            ("settings-loading", .settings),
        ]
        for (name, screen) in expected {
            let (state, _) = try Fixture.state(name)
            #expect(state.view == screen)
        }
    }

    @Test func inboxBatchFixtureCarriesTheBatchBar() throws {
        let inbox = try #require(try Fixture.state("inbox-batch").0.inbox)
        #expect(inbox.batchCount == 1)
        let bar = try #require(inbox.batchBar)
        #expect(bar.countLine == "1 selected")
        #expect(bar.file == HintState(key: "t", action: "file"))
        #expect(bar.clearLabel == "Clear")
        #expect(try Fixture.state("inbox").0.inbox?.batchBar == nil)
    }

    @Test func inboxReaderAndDetailShapes() throws {
        let inbox = try #require(try Fixture.state("inbox").0.inbox)
        #expect(inbox.heading == "Inbox")
        #expect(inbox.picker == nil)
        let reader = try #require(try Fixture.state("reader").0.reader)
        #expect(reader.fontOptions.map(\.value) == ["s", "m", "l"])
        #expect(reader.widthOptions.map(\.value) == ["narrow", "medium", "wide"])
        #expect(reader.restore == nil)
        #expect(
            reader.blocks == [
                .paragraph([
                    .text("Hi "),
                    .link(children: [.text("there")], href: "https://example.test"),
                ])
            ])
        let detail = try #require(try Fixture.state("detail").0.detail)
        #expect(detail.card?.saveLabel == "Save")
        #expect(detail.card?.fields.first?.field == .detail(.positionHint))
        #expect(detail.actions.openExternal)
        // Reader and detail are null when closed.
        #expect(try Fixture.state("bench").0.reader == nil)
        #expect(try Fixture.state("bench").0.detail == nil)
    }

    @Test func deleteControlsDecodeOnEveryScreenThatHasOne() throws {
        let inbox = try #require(try Fixture.state("inbox").0.inbox)
        let cursor = try #require(inbox.rows.first(where: \.selected)?.delete)
        #expect(!cursor.armed && cursor.confirmLine == nil && !cursor.label.isEmpty)
        #expect(inbox.rows.filter { !$0.selected }.allSatisfy { $0.delete == nil })
        let reader = try #require(try Fixture.state("reader").0.reader)
        #expect(!reader.delete.armed)
        let detail = try #require(try Fixture.state("detail").0.detail)
        #expect(!detail.delete.armed && !detail.id.raw.isEmpty)
        let palette = try #require(try Fixture.state("palette").0.palette)
        #expect(palette.delete == nil || palette.delete?.armed == false)
    }

    @Test func anArmedDeleteControlDecodesItsConfirmLine() throws {
        let json = #"{"label":"Confirm delete","armed":true,"confirmLine":"Press again."}"#
        let control = try JSONDecoder().decode(DeleteControlState.self, from: Data(json.utf8))
        #expect(control.armed && control.confirmLine == "Press again.")
        let unarmed = #"{"label":"Delete…","armed":false,"confirmLine":null}"#
        let quiet = try JSONDecoder().decode(DeleteControlState.self, from: Data(unarmed.utf8))
        #expect(!quiet.armed && quiet.confirmLine == nil)
    }

    @Test func reviewShapes() throws {
        let review = try #require(try Fixture.state("review").0.review)
        #expect(review.tab == .suggestions)
        #expect(review.filters.map(\.value).first == "")
        #expect(review.suggestions.count == 1)
        #expect(review.trigger == nil)
        let verdicts = try #require(try Fixture.state("review-verdicts").0.review)
        #expect(verdicts.tab == .verdicts)
        #expect(verdicts.verdicts.first?.acceptLabel == "Confirm delete")
        #expect(verdicts.verdicts.first?.confirmLine != nil)
    }

    @Test func settingsFlattensItsBodyBesideLoading() throws {
        let loaded = try #require(try Fixture.state("settings").0.settings)
        #expect(loaded.loading == nil)
        let body = try #require(loaded.body)
        #expect(body.port.value.text == "0")
        #expect(body.port.value.revision == 1)
        #expect(body.tokenDisplay == "•••• abcd")
        #expect(body.calendar.status == "Off")
        #expect(body.commandRows.first?.refresh.field.isCommand == true)
        let loading = try #require(try Fixture.state("settings-loading").0.settings)
        #expect(loading.loading == "Loading settings…")
        #expect(loading.body == nil)
    }

    @Test func settingsRoundTripsFlat() throws {
        let loaded = try #require(try Fixture.state("settings").0.settings)
        let data = try JSONEncoder().encode(loaded)
        let object = try #require(try JSONSerialization.jsonObject(with: data) as? [String: Any])
        #expect(object["connection"] != nil)
        #expect(object["body"] == nil)
        #expect(try JSONDecoder().decode(SettingsState.self, from: data) == loaded)
    }

    @Test func everyBlockAndInlineKindRoundTrips() throws {
        let blocks: [BlockState] = [
            .paragraph([.text("a"), .emphasis([.text("b")]), .strong([.code("c")])]),
            .heading(level: 2, children: [.image(src: nil, alt: "x")]),
            .list(ordered: true, items: [[.paragraph([.text("one")])], [.rule]]),
            .blockquote([.codeBlock(language: "rust", text: "fn main() {}")]),
            .image(src: "https://example.test/i.png", alt: "pic"),
            .image(src: "https://example.test/i.png", alt: "sized", width: 640, height: 480),
            .table([TableRowState(header: true, cells: [[.text("a")], [.code("b")]])]),
            .rule,
        ]
        let data = try JSONEncoder().encode(blocks)
        #expect(try JSONDecoder().decode([BlockState].self, from: data) == blocks)
    }

    @Test func effectsDecode() throws {
        #expect(try Fixture.state("settings").1 == [.copyText("token-123")])
        #expect(try Fixture.state("inbox").1 == [.openUrl("https://example.test/Read-me")])
        #expect(try Fixture.state("closed").1 == [.closed])
    }

    @Test func overlaysAndFocusDecode() throws {
        let (palette, _) = try Fixture.state("palette")
        let overlay = try #require(palette.palette)
        #expect(palette.focus == .search)
        #expect(overlay.phase == .results)
        #expect(overlay.query.text == "read")
        #expect(overlay.rows.first?.selected == true)
        let pairing = try #require(try Fixture.state("pairing").0.pairing)
        #expect(pairing.clientLine == "An extension calling itself \u{201C}Lestuds Chrome\u{201D} wants to connect to Lestuds.")
        #expect(!pairing.busy)
    }

    @Test func fatalDecodes() throws {
        #expect(try Fixture.load("fatal") == .fatal("Could not open the library"))
    }

    @Test func fieldIdsRoundTripTheirWireShape() throws {
        let id = Uid(raw: "11111111-1111-1111-1111-111111111111")
        let fields: [FieldId] = [
            .add(.link), .add(.length), .search, .port, .command(section: id, kind: .audit), .detail(.totalPages),
        ]
        for field in fields {
            let data = try JSONEncoder().encode(field)
            #expect(try JSONDecoder().decode(FieldId.self, from: data) == field)
        }
    }
}

@Suite struct BenchScreenTests {
    @Test func planPlacesTheDividerBeforeTheRowRustNames() throws {
        let (state, _) = try Fixture.state("bench")
        let bench = try #require(state.bench)
        let none = BenchEntry.plan(bench)
        #expect(none.count == bench.board.count)
        #expect(none.allSatisfy { if case .row = $0 { true } else { false } })
        let json = try JSONEncoder().encode(bench)
        var object = try #require(JSONSerialization.jsonObject(with: json) as? [String: Any])
        object["otherLanesBefore"] = 1
        let patched = try JSONDecoder().decode(
            BenchState.self, from: JSONSerialization.data(withJSONObject: object))
        let plan = BenchEntry.plan(patched)
        #expect(plan.count == patched.board.count + 1)
        #expect(plan[1] == .divider(bench.otherLanesLabel))
        #expect(Set(plan.map(\.key)).count == plan.count, "every entry has its own identity")

        // Both dividers: other lanes inside the fitting rows, then the later section's own.
        object["laterBefore"] = bench.board.count - 1
        let both = try JSONDecoder().decode(
            BenchState.self, from: JSONSerialization.data(withJSONObject: object))
        let dividers = BenchEntry.plan(both).compactMap { entry -> String? in
            if case .divider(let label) = entry { label } else { nil }
        }
        #expect(dividers == [both.otherLanesLabel, both.laterLabel])
        #expect(Set(BenchEntry.plan(both).map(\.key)).count == both.board.count + 2)
    }

    @Test func actionChipsShrinkToKeysBelowTheWidestLayout() {
        #expect(!BoardLayout.forWidth(1440).keyOnlyActions)
        for width: CGFloat in [1100, 900, 640] { #expect(BoardLayout.forWidth(width).keyOnlyActions) }
    }

    @Test func theTitleBarGivesWayToTheCaptureFieldBeforeNavTruncates() {
        // With a capture field the search collapses to a magnifier sooner.
        #expect(!TitleBar.compactSearch(width: 1280, hasCapture: true))
        #expect(TitleBar.compactSearch(width: 1000, hasCapture: true))
        #expect(!TitleBar.compactSearch(width: 1000, hasCapture: false))
        #expect(TitleBar.compactSearch(width: 700, hasCapture: false))
        // Then the capture field shrinks and drops its progress word.
        #expect(TitleBar.roomyCapture(width: 1000))
        #expect(!TitleBar.roomyCapture(width: 700))
    }

    @Test func theBoardDropsKindThenLaneAsTheWindowNarrows() {
        let wide = BoardLayout.forWidth(1440)
        #expect(wide.showsLane && wide.showsKind)
        let mid = BoardLayout.forWidth(1100)
        #expect(mid.showsLane && mid.showsKind)
        let narrow = BoardLayout.forWidth(900)
        #expect(narrow.showsLane && !narrow.showsKind)
        let least = BoardLayout.forWidth(640)
        #expect(!least.showsLane && !least.showsKind)
        // The title always keeps room: what the fixed columns leave of the window.
        for width: CGFloat in [640, 820, 980, 1240, 1440] {
            let layout = BoardLayout.forWidth(width)
            let fixed =
                layout.fits + layout.status + (layout.showsLane ? layout.lane : 0)
                + (layout.showsKind ? layout.kind : 0)
            #expect(width - 2 * layout.inset - fixed >= 120, "width \(width)")
        }
    }

    @Test func labelsComeFromState() throws {
        let (state, _) = try Fixture.state("bench")
        let bench = try #require(state.bench)
        #expect(bench.nextLaneLabel == "Next lane")
        #expect(bench.momentCaption == nil, "a moment you set shows no caption")
        #expect(bench.laterLabel == "LONGER THAN 15 MIN")
        #expect(bench.hints.map(\.key) == ["↵", "x", "s", "1–4", "d/p/b", "i", "⌘K"])
        #expect(bench.minutesKey == "1–4")
        #expect(bench.minutesCaption == "time")
        #expect(bench.placeKeys == ["d", "p", "b"])
        #expect(bench.placeCaption == "place")
        #expect(bench.rowActions.open == HintState(key: "↵", action: "open"))
        #expect(bench.rowActions.done == HintState(key: "x", action: "mark done"))
        #expect(bench.rowActions.snooze == HintState(key: "s", action: "snooze"))
        #expect(bench.allLanesLabel == "All")
        #expect(bench.otherLanesLabel == "OTHER LANES")
        #expect(bench.doneLabel == "Mark done")
        #expect(bench.snoozeLabel == "Snooze")
        let capture = try #require(state.capture)
        #expect(capture.addLabel == "Add")
        #expect(capture.extractLabel == "Extract")
        #expect(capture.refreshLabel == "Refresh")
        #expect(capture.extractingLabel == "extracting…")
    }
}
