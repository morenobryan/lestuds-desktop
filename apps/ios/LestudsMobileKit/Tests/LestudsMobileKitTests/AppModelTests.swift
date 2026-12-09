import Foundation
import LestudsCommon
import Testing
@testable import LestudsMobileKit

/// The model against the real core on a temporary home: what the screens depend on.
@MainActor @Suite struct AppModelTests {
    private func makeModel() -> (AppModel, URL) {
        let home = FileManager.default.temporaryDirectory.appending(path: "lestuds-model-\(UUID().uuidString)", directoryHint: .isDirectory)
        return (AppModel(home: home), home)
    }

    /// A lane with one 10-minute podcast.
    private func seed(_ model: AppModel) async throws -> (lane: String, item: String) {
        let lane = try #require(await model.perform(.createLane("Rust"), announce: false)?.id)
        let item = try #require(await model.perform(
            .addEntry(title: "Write the thing", medium: .podcast, lane: lane, minutes: 10, url: "https://example.invalid/v", notes: nil),
            announce: false)?.id)
        return (lane, item)
    }

    @Test func startLoadsTheTopLevelScreens() async throws {
        let (model, home) = makeModel()
        defer { try? FileManager.default.removeItem(at: home) }
        await model.start()
        #expect(model.isReady)
        #expect(model.openError == nil)
        #expect(model.bench?.sentence == "15 minutes on the phone")
        #expect(model.settings?.snoozeOptions.count == 3)
        #expect(model.lanes.isEmpty)
        await model.shutDown()
    }

    @Test func theWidgetTimeIsKeptByTheCoreAndUsedForTheWidgetFile() async throws {
        let (model, home) = makeModel()
        defer { try? FileManager.default.removeItem(at: home) }
        await model.start()
        #expect(model.settings?.defaultMinutes == 15)
        await model.perform(.setDefaultMinutes(30), announce: false)
        await model.reloadSettings()
        #expect(model.settings?.defaultMinutes == 30)
        for _ in 0..<50 where WidgetFile.load(from: home)?.minutes != 30 { try await Task.sleep(for: .milliseconds(100)) }
        #expect(WidgetFile.load(from: home)?.minutes == 30)
        await model.shutDown()
    }

    @Test func aCommandRefreshesTheScreensAndTheWidgetFile() async throws {
        let (model, home) = makeModel()
        defer { try? FileManager.default.removeItem(at: home) }
        await model.start()
        let (_, item) = try await seed(model)
        await model.refreshAll()
        #expect(model.lanes.map(\.name) == ["Rust"])
        #expect(model.bench?.rows.map(\.id) == [item])
        for _ in 0..<50 where WidgetFile.load(from: home)?.rows.isEmpty != false { try await Task.sleep(for: .milliseconds(100)) }
        #expect(WidgetFile.load(from: home)?.rows.map(\.id) == [item])
        await model.shutDown()
    }

    @Test func doneShowsAnUndoToastAndUndoRestoresTheItem() async throws {
        let (model, home) = makeModel()
        defer { try? FileManager.default.removeItem(at: home) }
        await model.start()
        let (_, item) = try await seed(model)
        await model.complete(item)
        let toast = try #require(model.toast)
        #expect(toast.label == "Marked done")
        #expect(toast.undoToken != nil)
        #expect(model.doneTick == 1)
        await model.refreshAll()
        #expect(model.bench?.rows.isEmpty == true)

        await model.undo(toast)
        #expect(model.toast == nil)
        await model.refreshAll()
        #expect(model.bench?.rows.map(\.id) == [item])
        await model.shutDown()
    }

    @Test func snoozeAndDeleteOfferUndoToo() async throws {
        let (model, home) = makeModel()
        defer { try? FileManager.default.removeItem(at: home) }
        await model.start()
        let (_, item) = try await seed(model)
        await model.snooze(item, preset: "tomorrow")
        #expect(model.toast?.undoToken != nil)
        #expect(model.snoozeTick == 1)
        await model.undo(try #require(model.toast))
        await model.perform(.delete(item))
        #expect(model.toast?.label.isEmpty == false)
        #expect(model.toast?.undoToken != nil)
        await model.shutDown()
    }

    @Test func aCoreErrorBecomesAMessageNotAToast() async throws {
        let (model, home) = makeModel()
        defer { try? FileManager.default.removeItem(at: home) }
        await model.start()
        let done = await model.perform(.complete("not-a-uuid"))
        #expect(done == nil)
        #expect(model.errorMessage?.contains("not an item id") == true)
        #expect(model.toast == nil)
        await model.shutDown()
    }

    @Test func theMomentDrivesTheBench() async throws {
        let (model, home) = makeModel()
        defer { try? FileManager.default.removeItem(at: home) }
        await model.start()
        _ = try await seed(model)
        await model.setMinutes(5)
        #expect(model.bench?.moment.minutes == 5)
        #expect(model.bench?.rows.isEmpty == true)
        await model.setMinutes(nil)
        #expect(model.bench?.moment.minutes == nil)
        await model.setPlace(.bed)
        #expect(model.bench?.moment.place == .bed)
        await model.shutDown()
    }

    @Test func shareCapturesAreTakenInWhenTheSceneBecomesActive() async throws {
        let (model, home) = makeModel()
        defer { try? FileManager.default.removeItem(at: home) }
        await model.start()
        try CaptureFile(url: "https://example.invalid/shared").write(in: home)
        await model.sceneBecameActive()
        #expect(model.inbox?.items.map(\.url) == ["https://example.invalid/shared"])
        #expect(model.inboxCount == 1)
        #expect(model.toast?.label == "Saved 1 link to the inbox")
        await model.shutDown()
    }

    @Test func deepLinksOpenTheDetailOrTheReader() async throws {
        let (model, home) = makeModel()
        defer { try? FileManager.default.removeItem(at: home) }
        await model.start()
        let (_, item) = try await seed(model)
        await model.handle(deepLink: try #require(URL(string: "lestuds://item/\(item)")))
        #expect(model.selectedTab == .now)
        #expect(model.nowPath == [.item(item)])
        // A link for an item that does not exist, or a foreign scheme, changes nothing.
        model.popToRoot()
        await model.handle(deepLink: try #require(URL(string: "lestuds://item/11111111-1111-1111-1111-111111111111")))
        await model.handle(deepLink: try #require(URL(string: "https://example.com/item/\(item)")))
        #expect(model.nowPath.isEmpty)
        await model.shutDown()
    }

    @Test func rowsOpenTheirDestination() async throws {
        let (model, home) = makeModel()
        defer { try? FileManager.default.removeItem(at: home) }
        await model.start()
        let (_, item) = try await seed(model)
        await model.refreshAll()
        let row = try #require(model.bench?.rows.first)
        #expect(!row.canRead)
        // A podcast with a link goes to the browser: the bench row carries the address.
        #expect(row.id == item)
        #expect(row.url == "https://example.invalid/v")
        model.open(row)
        #expect(model.safariURL?.host() == "example.invalid")
        #expect(model.nowPath.isEmpty)
        model.safariURL = nil
        model.selectedTab = .lanes
        model.push(.lane("x"))
        #expect(model.lanesPath == [.lane("x")])
        model.pop()
        #expect(model.lanesPath.isEmpty)
        await model.shutDown()
    }

    @Test func toastsHideThemselves() async throws {
        let (model, home) = makeModel()
        defer { try? FileManager.default.removeItem(at: home) }
        model.showToast("Hello", undoToken: nil)
        #expect(model.toast?.label == "Hello")
        model.dismissToast()
        #expect(model.toast == nil)
    }

    @Test func appearanceMapsToAColourScheme() {
        #expect(Appearance.system.scheme == nil)
        #expect(Appearance.light.scheme == .light)
        #expect(Appearance.dark.scheme == .dark)
    }
}
