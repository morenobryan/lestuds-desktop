import Foundation
import LestudsCommon
import LestudsSync
import Observation
import SwiftUI
import UIKit
import WidgetKit

/// Where a push goes in a tab's navigation stack.
public enum Route: Hashable, Sendable {
    case item(String)
    case reader(String)
    case lane(String)
}

public enum AppTab: String, Hashable, Sendable, CaseIterable {
    case now, lanes, inbox, search
}

/// The bottom capsule after Done, Snooze, Delete and Triage.
public struct Toast: Identifiable, Equatable, Sendable {
    public let id = UUID()
    public let label: String
    public let undoToken: String?
}

/// Everything the screens share: the moment, the cached top-level screens, navigation, the undo
/// toast and the bridge to the core. Rust owns the data and the labels; this owns what is on
/// screen and when to fetch again.
@MainActor @Observable
public final class AppModel {
    // The moment (the bench's inputs).
    public var minutes: Int? = 15
    public var place: Place = .phone
    public var laneFilter: String?

    // Cached screens.
    public private(set) var bench: BenchData?
    public private(set) var lanes: [LaneInfo] = []
    public private(set) var inbox: InboxData?
    public private(set) var settings: SettingsData?
    public private(set) var inboxCount = 0
    public private(set) var openError: String?
    public private(set) var isReady = false

    /// Bumped after every change, so detail screens load again with `.task(id:)`.
    public private(set) var revision = 0

    // Navigation and presentation.
    public var selectedTab: AppTab = .now
    public var nowPath: [Route] = []
    public var lanesPath: [Route] = []
    public var inboxPath: [Route] = []
    public var searchPath: [Route] = []
    public var safariURL: URL?
    public var presenting: Sheet? {
        // An error belongs to the screen it happened on: a sheet opening or closing drops it, so
        // the root alert never fires for a command that failed inside a sheet.
        didSet { if presenting != oldValue { errorMessage = nil } }
    }
    public var searchText = ""
    /// The item a Snooze swipe asked about; the root shows the presets for it.
    public var snoozeTarget: String?

    public enum Sheet: Identifiable, Hashable {
        case add(prefill: String?)
        case settings
        case newLane
        case laneSettings(String)
        case triage([String])

        public var id: String {
            switch self {
            case .add: "add"
            case .settings: "settings"
            case .newLane: "newLane"
            case .laneSettings(let id): "lane-\(id)"
            case .triage(let ids): "triage-\(ids.joined())"
            }
        }
    }

    // Feedback.
    public private(set) var toast: Toast?
    public var errorMessage: String?
    public private(set) var doneTick = 0
    public private(set) var snoozeTick = 0
    public private(set) var reorderTick = 0

    /// iCloud sync: the host the Settings section drives. It does nothing in a build that
    /// names no CloudKit container (R5).
    public let sync: SyncHost

    private var core: MobileCore?
    private let coreSlot: CoreSlot
    private var startTask: Task<Void, Never>?
    /// Deep links that arrived before the core was open; they open once it is.
    private var pendingDeepLinks: [URL] = []
    private var appIsActive = false
    private var backgroundTask = UIBackgroundTaskIdentifier.invalid
    private var toastTask: Task<Void, Never>?
    private var refreshTask: Task<Void, Never>?
    private var widgetTask: Task<Void, Never>?
    private let home: URL
    private let shared: URL

    /// The app's private data folder: the database and `config.json`. Only the app opens SQLite,
    /// and a database lock inside the App Group container gets the app killed on suspension.
    public static var defaultDataHome: URL {
        URL.applicationSupportDirectory.appending(path: "Lestuds", directoryHint: .isDirectory)
    }

    /// The App Group container (captures and the widget snapshot). A build without one, which
    /// is a development build, uses a folder of its own so the app still runs; the share
    /// extension and the widget report the missing container instead.
    public static var defaultShared: URL {
        AppGroup.root ?? URL.applicationSupportDirectory.appending(path: "lestuds-shared", directoryHint: .isDirectory)
    }

    public init(
        home: URL = AppModel.defaultDataHome, shared: URL = AppModel.defaultShared,
        syncConfiguration: SyncConfiguration = SyncConfiguration(bundle: .main),
        syncBackend: (any SyncBackend)? = nil
    ) {
        self.home = home
        self.shared = shared
        let slot = CoreSlot()
        coreSlot = slot
        var configuration = syncConfiguration
        var backend = syncBackend
        #if DEBUG
        (configuration, backend) = DebugSync.override(configuration, backend)
        #endif
        sync = SyncHost(configuration: configuration, backend: backend, openStore: { await slot.syncStore() })
    }

    // MARK: Lifecycle

    /// Open the core and load the first screens. Safe to call again, and from several places at
    /// once: callers wait for the open already under way. A failed open is tried again on the
    /// next call (the scene becoming active, or the retry button).
    public func start() async {
        guard core == nil else { return }
        if let startTask {
            await startTask.value
            return
        }
        let task = Task { await openAndLoad() }
        startTask = task
        await task.value
        startTask = nil
    }

    private func openAndLoad() async {
        let (home, shared) = (self.home, self.shared)
        let onChange: @Sendable () -> Void = { [weak self] in
            Task { @MainActor in self?.coreChanged() }
        }
        // SQLite opens and migrates here: keep it off the main thread.
        let outcome = await Task.detached(priority: .userInitiated) {
            Result { try MobileCore(home: home, shared: shared, onChange: onChange) }
        }.value
        switch outcome {
        case .success(let opened):
            core = opened
            await coreSlot.set(opened)
            openError = nil
            _ = await opened.send(.setActive(appIsActive))
            sync.storeIsReady()
        case .failure(let error):
            openError = error.localizedDescription
            return
        }
        #if DEBUG
        await DemoSeed.runIfRequested(model: self)
        #endif
        await loadSettings()
        await ingestCaptures()
        await refreshAll()
        isReady = true
        #if DEBUG
        DebugLaunch.apply(to: self)
        #endif
        let queued = pendingDeepLinks
        pendingDeepLinks = []
        for url in queued { await handle(deepLink: url) }
    }

    /// The scene became active: take in share captures, then refresh. With no core yet (the first
    /// open failed or is still running) this opens it.
    public func sceneBecameActive() async {
        guard core != nil else {
            await start()
            return
        }
        await ingestCaptures()
        await refreshAll()
        refreshWidget()
    }

    /// The scene changed phase. Sync polls and the core's worker run only in the foreground, and
    /// going to the background asks iOS for time to let work in flight finish before suspension.
    public func scenePhaseChanged(_ phase: ScenePhase) async {
        let active = phase == .active
        appIsActive = active
        sync.setActive(active)
        if active {
            _ = await core?.send(.setActive(true))
            await sceneBecameActive()
        } else if phase == .background {
            await enteredBackground()
        }
    }

    /// Hold a background task while the core's queue drains, so a write in flight is not cut off
    /// by suspension. The worker starts no new job once it has been told the app is inactive.
    private func enteredBackground() async {
        let task = UIApplication.shared.beginBackgroundTask(withName: "lestuds.drain") { [weak self] in
            self?.endBackgroundTask()
        }
        backgroundTask = task
        // The call waits behind every request already queued on the core.
        _ = await core?.send(.setActive(false))
        endBackgroundTask()
    }

    private func endBackgroundTask() {
        guard backgroundTask != .invalid else { return }
        UIApplication.shared.endBackgroundTask(backgroundTask)
        backgroundTask = .invalid
    }

    /// The app is ending: release the database.
    public func shutDown() async {
        sync.setActive(false)
        await coreSlot.set(nil)
        await core?.close()
        core = nil
    }

    // MARK: Calls

    public func query(_ request: Request) async -> CoreResponse {
        guard let core else { return .error(openError ?? "The library is not open.") }
        return await core.send(request)
    }

    /// Run a command. Returns what it did, or nil after showing the core's message. A command
    /// that carries an undo token shows the toast.
    @discardableResult
    public func perform(_ request: Request, announce: Bool = true, refresh: Bool = true) async -> Done? {
        switch await query(request) {
        case .ok(let done):
            errorMessage = nil
            if refresh { changed() }
            if announce {
                if let undo = done.undo {
                    showToast(undo.label, undoToken: undo.token)
                } else if done.duplicate == true, let message = done.message {
                    showToast(message, undoToken: nil)
                }
            }
            return done
        case .error(let message):
            errorMessage = message
            return nil
        default:
            return nil
        }
    }

    /// Mark an item done. True when the core did it.
    @discardableResult
    public func complete(_ id: String) async -> Bool {
        guard await perform(.complete(id)) != nil else { return false }
        doneTick += 1
        return true
    }

    public func snooze(_ id: String, preset: String) async {
        if await perform(.snooze(id, preset: preset)) != nil { snoozeTick += 1 }
    }

    func reorderTickBump() { reorderTick += 1 }

    public func undo(_ toast: Toast) async {
        guard let token = toast.undoToken else { return }
        dismissToast()
        await perform(.undo(token), announce: false)
    }

    // MARK: Toast

    public func showToast(_ label: String, undoToken: String?) {
        let next = Toast(label: label, undoToken: undoToken)
        withAnimation(.snappy) { toast = next }
        AccessibilityNotification.Announcement(undoToken == nil ? label : "\(label). Undo available.").post()
        toastTask?.cancel()
        toastTask = Task { [weak self] in
            // Longer under VoiceOver: finding Undo takes more than five seconds.
            try? await Task.sleep(for: .seconds(UIAccessibility.isVoiceOverRunning ? 8 : 5))
            guard !Task.isCancelled else { return }
            self?.dismissToast(ifShowing: next.id)
        }
    }

    public func dismissToast(ifShowing id: UUID? = nil) {
        if let id, toast?.id != id { return }
        toastTask?.cancel()
        withAnimation(.snappy) { toast = nil }
    }

    // MARK: Refresh

    /// Something changed in the core outside a command of ours (extraction finished).
    func coreChanged() {
        revision += 1
        sync.localChangesMayExist()
        scheduleRefresh()
        refreshWidget()
    }

    /// A command of ours changed data.
    func changed() {
        revision += 1
        sync.localChangesMayExist()
        scheduleRefresh()
        refreshWidget()
    }

    private func scheduleRefresh() {
        refreshTask?.cancel()
        refreshTask = Task { await refreshAll() }
    }

    public func refreshAll() async {
        async let benchResponse = query(.bench(minutes: minutes, place: place, lane: laneFilter))
        async let lanesResponse = query(.lanes)
        async let inboxResponse = query(.inbox)
        let (b, l, i) = await (benchResponse, lanesResponse, inboxResponse)
        if let value = try? b.asBench { bench = value; inboxCount = value.inboxCount }
        if let value = try? l.asLanes { lanes = value.lanes; inboxCount = value.inboxCount }
        if let value = try? i.asInbox { inbox = value }
    }

    public func refreshBench() async {
        if let value = try? await query(.bench(minutes: minutes, place: place, lane: laneFilter)).asBench {
            bench = value
        }
    }

    public func reloadSettings() async { await loadSettings() }

    /// A removed lane's detail screen must not stay on the stack.
    public func popLane(_ id: String) {
        lanesPath.removeAll { $0 == .lane(id) }
    }

    private func loadSettings() async {
        if let value = try? await query(.settings).asSettings { settings = value }
    }

    /// The sync store over this model's core (tests).
    func syncStoreForTesting() async -> (any SyncStore)? { await coreSlot.syncStore() }

    /// A write that skipped `perform` (the reader's debounced progress save): tell sync soon.
    public func localDataChanged() { sync.localChangesMayExist() }

    // MARK: Moment

    public func setMinutes(_ value: Int?) async {
        minutes = value
        await refreshBench()
    }

    public func setPlace(_ value: Place) async {
        place = value
        await refreshBench()
    }

    public func setLaneFilter(_ id: String?) async {
        laneFilter = id
        await refreshBench()
    }

    // MARK: Captures and the widget

    private func ingestCaptures() async {
        guard case .ingested(let report) = await query(.ingestCaptures) else { return }
        if report.captured > 0 {
            changed()
            let label = report.captured == 1 ? "Saved 1 link to the inbox" : "Saved \(report.captured) links to the inbox"
            showToast(label, undoToken: nil)
        }
    }

    /// Write `widget.json` and ask WidgetKit to draw it again.
    func refreshWidget() {
        widgetTask?.cancel()
        widgetTask = Task { [weak self] in
            guard let self, core != nil else { return }
            _ = await query(.widgetSnapshot(minutes: nil))
            WidgetCenter.shared.reloadAllTimelines()
        }
    }

    // MARK: Navigation

    public func push(_ route: Route) {
        switch selectedTab {
        case .now: nowPath.append(route)
        case .lanes: lanesPath.append(route)
        case .inbox: inboxPath.append(route)
        case .search: searchPath.append(route)
        }
    }

    public func popToRoot() {
        nowPath = []
        lanesPath = []
        inboxPath = []
        searchPath = []
    }

    /// Pop the top screen of the current tab.
    public func pop() {
        switch selectedTab {
        case .now: if !nowPath.isEmpty { nowPath.removeLast() }
        case .lanes: if !lanesPath.isEmpty { lanesPath.removeLast() }
        case .inbox: if !inboxPath.isEmpty { inboxPath.removeLast() }
        case .search: if !searchPath.isEmpty { searchPath.removeLast() }
        }
    }

    /// A bench row was tapped: the reader for a readable article, else the link in Safari, else
    /// the detail screen. The core says which (`canRead`, `url`).
    public func open(_ row: BenchRow) {
        if row.canRead {
            push(.reader(row.id))
        } else if !openLink(row.url) {
            push(.item(row.id))
        }
    }

    /// A row in a lane, the inbox or the library was tapped.
    public func open(_ row: ItemRow) {
        push(row.canRead ? .reader(row.id) : .item(row.id))
    }

    /// A search result was tapped.
    public func open(_ result: SearchResult) {
        push(result.canRead ? .reader(result.id) : .item(result.id))
    }

    /// Show a web address in Safari. False when there is none.
    @discardableResult
    public func openLink(_ address: String?) -> Bool {
        guard let address, let url = URL(string: address) else { return false }
        safariURL = url
        return true
    }

    /// `lestuds://item/<uuid>`: the reader when the item is readable, else its detail.
    public func handle(deepLink url: URL) async {
        guard url.scheme == "lestuds", url.host() == "item" else { return }
        guard core != nil else {
            pendingDeepLinks.append(url)
            return
        }
        let id = url.lastPathComponent
        guard let item = try? await query(.item(id)).asItem else { return }
        presenting = nil
        safariURL = nil
        snoozeTarget = nil
        popToRoot()
        selectedTab = .now
        nowPath = [item.actions.openReader ? .reader(id) : .item(id)]
    }
}

/// Holds the open core for the sync store, which runs off the main actor: the store is an
/// `EnvelopeSyncStore` that sends `{"type":"sync","request":…}` through the core's own call, so
/// sync and the screens share one handle but not one executor.
private actor CoreSlot {
    private var core: MobileCore?

    func set(_ core: MobileCore?) { self.core = core }

    func syncStore() -> (any SyncStore)? {
        guard let core else { return nil }
        // Sync takes the core's concurrent path, so a large apply cannot stall the screens.
        return EnvelopeSyncStore(wrapsRequest: true) { json in await core.sendRawConcurrently(json) }
    }
}
