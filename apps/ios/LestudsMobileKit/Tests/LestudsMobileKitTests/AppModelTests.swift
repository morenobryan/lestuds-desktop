import Foundation
import LestudsCommon
import Testing
@testable import LestudsMobileKit

/// The model against the real core on a temporary home: what the screens depend on.
@MainActor @Suite struct AppModelTests {
    /// A model over a temporary root: the library in `data`, the shared folder in `shared`.
    private func makeModel() -> (AppModel, URL) {
        let root = FileManager.default.temporaryDirectory.appending(path: "lestuds-model-\(UUID().uuidString)", directoryHint: .isDirectory)
        return (AppModel(home: root.appending(path: "data"), shared: root.appending(path: "shared")), root)
    }

    private func shared(_ root: URL) -> URL { root.appending(path: "shared") }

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
        for _ in 0..<50 where WidgetFile.load(from: shared(home))?.minutes != 30 { try await Task.sleep(for: .milliseconds(100)) }
        #expect(WidgetFile.load(from: shared(home))?.minutes == 30)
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
        for _ in 0..<50 where WidgetFile.load(from: shared(home))?.rows.isEmpty != false { try await Task.sleep(for: .milliseconds(100)) }
        #expect(WidgetFile.load(from: shared(home))?.rows.map(\.id) == [item])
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
        try CaptureFile(url: "https://example.invalid/shared").write(in: shared(home))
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

    @Test func aDeepLinkBeforeTheCoreIsOpenWaitsForIt() async throws {
        let (model, home) = makeModel()
        defer { try? FileManager.default.removeItem(at: home) }
        // Make an item in a library of its own, then open a model on that library.
        let first = AppModel(home: home.appending(path: "data"), shared: shared(home))
        await first.start()
        let (_, item) = try await seed(first)
        await first.shutDown()

        let link = try #require(URL(string: "lestuds://item/\(item)"))
        await model.handle(deepLink: link)
        #expect(model.nowPath.isEmpty)
        await model.start()
        #expect(model.nowPath == [.item(item)])
        await model.shutDown()
    }

    @Test func aDeepLinkClearsWhatWasOnScreen() async throws {
        let (model, home) = makeModel()
        defer { try? FileManager.default.removeItem(at: home) }
        await model.start()
        let (_, item) = try await seed(model)
        model.safariURL = URL(string: "https://example.invalid")
        model.snoozeTarget = item
        model.presenting = .settings
        await model.handle(deepLink: try #require(URL(string: "lestuds://item/\(item)")))
        #expect(model.safariURL == nil)
        #expect(model.snoozeTarget == nil)
        #expect(model.presenting == nil)
        await model.shutDown()
    }

    @Test func aFailedOpenIsTriedAgainOnTheNextActivation() async throws {
        let root = FileManager.default.temporaryDirectory.appending(path: "lestuds-retry-\(UUID().uuidString)", directoryHint: .isDirectory)
        defer { try? FileManager.default.removeItem(at: root) }
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        // A file where the data folder should be: the open fails.
        let blocked = root.appending(path: "data")
        try Data("x".utf8).write(to: blocked)
        let model = AppModel(home: blocked, shared: root.appending(path: "shared"))
        await model.start()
        #expect(model.openError != nil)
        #expect(!model.isReady)
        try FileManager.default.removeItem(at: blocked)
        await model.sceneBecameActive()
        #expect(model.openError == nil)
        #expect(model.isReady)
        await model.shutDown()
    }

    @Test func anErrorInASheetIsNotLeftForTheRootAlert() async throws {
        let (model, home) = makeModel()
        defer { try? FileManager.default.removeItem(at: home) }
        await model.start()
        model.presenting = .add(prefill: nil)
        let done = await model.perform(.captureLink("not a web address"), announce: false)
        #expect(done == nil)
        // The sheet shows it inline, and the root alert stays quiet while a sheet is up.
        #expect(model.errorMessage != nil)
        #expect(model.presenting != nil)
        // Closing the sheet drops it, so the alert does not appear afterwards.
        model.presenting = nil
        #expect(model.errorMessage == nil)
        await model.shutDown()
    }

    @Test func aFailedCommandDoesNotPopTheScreen() async throws {
        let (model, home) = makeModel()
        defer { try? FileManager.default.removeItem(at: home) }
        await model.start()
        let done = await model.complete("not-a-uuid")
        #expect(!done)
        #expect(model.doneTick == 0)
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
