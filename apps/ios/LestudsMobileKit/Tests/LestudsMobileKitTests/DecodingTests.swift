import Foundation
import LestudsCommon
import Testing
@testable import LestudsMobileKit

/// Every fixture was captured from the real Rust core (`cargo run -p lestuds-mobile --example
/// dump_fixtures`), so these tests fail when the contract and the Swift models drift apart.
private func fixture(_ name: String) throws -> Data {
    let url = try #require(Bundle.module.url(forResource: name, withExtension: "json", subdirectory: "Fixtures"))
    return try Data(contentsOf: url)
}

@Suite struct DecodingTests {
    @Test func bench() throws {
        let bench = try CoreResponse.decode(fixture("bench")).asBench
        #expect(bench.moment.minutes == 30)
        #expect(bench.moment.place == .phone)
        #expect(bench.sentence == "30 minutes on the phone")
        #expect(bench.sentenceLead + bench.sentencePlace == bench.sentence)
        #expect(bench.rows.first?.boarding == true)
        #expect(bench.rows.first?.status == .now)
        #expect(bench.rows.first?.statusLabel == "Now")
        #expect(bench.later.first?.status == .later)
        #expect(bench.laterLabel == "LONGER THAN 30 MIN")
        #expect(bench.minutesOptions.map(\.label) == ["5", "15", "30", "60+"])
        #expect(bench.minutesOptions.last?.minutes == nil)
        #expect(bench.minutesOptions.filter(\.active).count == 1)
        #expect(bench.placeOptions.map(\.place) == [.desk, .phone, .bed])
        #expect(bench.footerAction?.place == .desk)
        #expect(bench.lanes.first?.isFocus == true)
        #expect(bench.inboxCount == 2)
        // The core says what a row opens: the reader for an article, else its link.
        let article = try #require((bench.rows + bench.later).first { $0.medium == .article })
        #expect(article.canRead)
        #expect(article.url == "https://example.invalid/ownership")
        let other = try #require((bench.rows + bench.later).first { $0.medium != .article })
        #expect(!other.canRead)
    }

    @Test func openEndedBench() throws {
        let bench = try CoreResponse.decode(fixture("bench_open")).asBench
        #expect(bench.moment.minutes == nil)
        #expect(bench.moment.place == .desk)
        #expect(bench.moment.lane != nil)
        #expect(bench.lanes.contains { $0.chosen })
    }

    @Test func lanes() throws {
        let lanes = try CoreResponse.decode(fixture("lanes")).asLanes
        #expect(lanes.lanes.map(\.name) == ["Rust", "Design"])
        #expect(lanes.lanes[0].isFocus)
        #expect(lanes.lanes[1].colour == 3)
        #expect(lanes.lanes[1].colourSlot == 3)
        #expect(lanes.lanes[0].colour == nil)
        #expect(lanes.lanes[0].countLabel.contains("item"))
        #expect(lanes.inboxCount == 2)
    }

    @Test func laneItems() throws {
        let view = try CoreResponse.decode(fixture("lane_items")).asLaneItems
        #expect(view.lane.name == "Rust")
        #expect(!view.items.isEmpty)
        #expect(view.items.allSatisfy { $0.laneId == view.lane.id })
        #expect(view.items.contains { $0.medium == .book && $0.positionHint != nil })
    }

    @Test func inbox() throws {
        let inbox = try CoreResponse.decode(fixture("inbox")).asInbox
        #expect(inbox.count == 2)
        #expect(inbox.items.count == 2)
        #expect(inbox.items.allSatisfy { $0.state == .inbox })
        #expect(!inbox.estimatePresets.isEmpty)
        #expect(inbox.lanes.count == 2)
        #expect(inbox.countLine == "2 to file")
    }

    @Test func library() throws {
        let library = try CoreResponse.decode(fixture("library"))
        guard case .library(let view) = library else { Issue.record("not a library"); return }
        #expect(view.items.contains { $0.state == .done })
    }

    @Test func itemDetailFlattensTheRow() throws {
        let video = try CoreResponse.decode(fixture("item_video")).asItem
        #expect(video.row.medium == .video)
        #expect(video.row.title == "A talk on lifetimes")
        #expect(video.actions.snooze)
        #expect(video.actions.markConsumed)
        #expect(video.actions.editPosition)
        #expect(video.actions.markConsumedLabel == "Mark watched")
        #expect(!video.metadata.isEmpty)
        #expect(video.id == video.row.id)

        let book = try CoreResponse.decode(fixture("item_book")).asItem
        #expect(book.actions.editPages)
        #expect(book.page == 118 || book.page == 120)
        #expect(book.totalPages == 560)
        #expect(book.progressCaption != nil)

        let inbox = try CoreResponse.decode(fixture("item_inbox")).asItem
        #expect(inbox.actions.triage)
        #expect(!inbox.actions.complete)

        let article = try CoreResponse.decode(fixture("item_article")).asItem
        #expect(article.actions.openReader)
        #expect(article.byline == "Ferris")
    }

    @Test func itemDetailRoundTrips() throws {
        let item = try CoreResponse.decode(fixture("item_video")).asItem
        let again = try JSONDecoder().decode(ItemDetail.self, from: JSONEncoder().encode(item))
        #expect(again == item)
    }

    @Test func reader() throws {
        let reader = try CoreResponse.decode(fixture("reader")).asReader
        #expect(reader.hasContent)
        #expect(reader.state == .reading)
        #expect(reader.endLine == "End of article")
        #expect(reader.settings.fontPoints == 17)
        #expect(reader.settings.lineHeightFactor > 1)
        guard case .heading(let level, _) = reader.blocks[0] else { Issue.record("no heading"); return }
        #expect(level == 2)
        let kinds = reader.blocks.map { block -> String in
            switch block {
            case .paragraph: "paragraph"
            case .heading: "heading"
            case .list(let ordered, _): ordered ? "ol" : "ul"
            case .blockquote: "blockquote"
            case .codeBlock: "code"
            case .image: "image"
            case .rule: "rule"
            }
        }
        #expect(kinds == ["heading", "paragraph", "blockquote", "ul", "ol", "code", "image", "rule", "paragraph"])
        guard case .paragraph(let inlines) = reader.blocks[1] else { Issue.record("no paragraph"); return }
        #expect(inlines.contains { if case .emphasis = $0 { true } else { false } })
        #expect(inlines.contains { if case .link(_, let href) = $0 { href == "https://example.com/book" } else { false } })
        #expect(inlines.contains { if case .strong = $0 { true } else { false } })
        #expect(inlines.contains { if case .code(let value) = $0 { value == "cargo doc" } else { false } })
        guard case .codeBlock(let language, let text) = reader.blocks[5] else { Issue.record("no code"); return }
        #expect(language == "rust")
        #expect(text.contains("String::new"))
    }

    @Test func blocksRoundTrip() throws {
        let reader = try CoreResponse.decode(fixture("reader")).asReader
        let again = try JSONDecoder().decode([Block].self, from: JSONEncoder().encode(reader.blocks))
        #expect(again == reader.blocks)
    }

    @Test func search() throws {
        let search = try CoreResponse.decode(fixture("search")).asSearch
        #expect(search.query == "borrowing")
        let hit = try #require(search.results.first)
        #expect(hit.snippet.contains { $0.hit && $0.text.lowercased() == "borrowing" })
        #expect(hit.snippetPlain.contains("[Borrowing]"))
        #expect(hit.score > 0)
        #expect(hit.canRead)
    }

    @Test func settings() throws {
        let settings = try CoreResponse.decode(fixture("settings")).asSettings
        #expect(settings.places.map(\.place) == [.desk, .phone, .bed])
        #expect(settings.kinds.count == Medium.allCases.count)
        #expect(settings.kinds.first { $0.medium == .article }?.needsLink == true)
        #expect(settings.fontOptions.map(\.value) == ["s", "m", "l"])
        #expect(settings.widthOptions.map(\.value) == ["narrow", "medium", "wide"])
        #expect(settings.snoozeOptions.map(\.preset) == ["laterToday", "tomorrow", "nextWeek"])
        #expect(settings.laneColourSlots == Array(0..<8))
        #expect(settings.defaultMinutes == 15)
        #expect(settings.defaultMinutesOptions.map(\.minutes) == [5, 15, 30, 60])
    }

    @Test func commandResults() throws {
        let completed = try CoreResponse.decode(fixture("ok_undo")).asDone
        #expect(completed.undo?.label == "Marked done")
        #expect(completed.undo?.token.isEmpty == false)

        let duplicate = try CoreResponse.decode(fixture("ok_duplicate")).asDone
        #expect(duplicate.duplicate == true)
        #expect(duplicate.message == "Already in your library")
        #expect(duplicate.undo == nil)

        let captured = try CoreResponse.decode(fixture("ok_capture")).asDone
        #expect(captured.id != nil)
        #expect(captured.duplicate != true)
    }

    @Test func ingestReport() throws {
        let report = try CoreResponse.decode(fixture("ingested")).asIngested
        #expect(report.captured == 1)
        #expect(report.rejected.count == 1)
        #expect(report.rejected[0].file == "b.json")
        #expect(report.items[0].url == "https://example.invalid/shared")
    }

    @Test func errors() throws {
        let response = CoreResponse.decode(try fixture("error"))
        guard case .error(let message) = response else { Issue.record("not an error"); return }
        #expect(message.contains("not an item id"))
        #expect(throws: CoreError.self) { try response.asBench }
    }

    @Test func widgetResponse() throws {
        guard case .widget(_, let snapshot) = CoreResponse.decode(try fixture("widget")) else {
            Issue.record("not a widget response")
            return
        }
        #expect(snapshot.version == 1)
        #expect(snapshot.minutes == 30)
        #expect(snapshot.rows.first?.deepLink.hasPrefix("lestuds://item/") == true)
        #expect(snapshot.rows.first?.url?.host() == "item")
    }

    @Test func unknownFieldsAndTypesAreTolerated() throws {
        let json = #"{"type":"lanes","lanes":[],"inboxCount":4,"someFutureField":{"a":1}}"#
        #expect(try CoreResponse.decode(json).asLanes.inboxCount == 4)
        if case .error(let message) = CoreResponse.decode(#"{"type":"brandNew"}"#) {
            #expect(message.contains("brandNew"))
        } else {
            Issue.record("an unknown type must become an error")
        }
        if case .error = CoreResponse.decode("not json") {} else { Issue.record("garbage must become an error") }
    }

    @Test func requestsEncodeAsTheContractSays() throws {
        let object = try #require(
            JSONSerialization.jsonObject(with: Data(Request.bench(minutes: nil, place: .bed, lane: "L").json().utf8)) as? [String: Any])
        #expect(object["type"] as? String == "bench")
        #expect(object["place"] as? String == "bed")
        #expect(object["lane"] as? String == "L")
        #expect(object["minutes"] is NSNull)
        let move = try #require(
            JSONSerialization.jsonObject(with: Data(Request.moveItem("a", before: "b").json().utf8)) as? [String: Any])
        #expect(move["before"] as? String == "b")
        #expect(move["after"] == nil)
        #expect(!Request.bench(minutes: 5, place: .phone, lane: nil).mutates)
        #expect(Request.complete("x").mutates)
    }
}
