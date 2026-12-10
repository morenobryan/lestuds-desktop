#if DEBUG
import CloudKit
import Foundation
import LestudsCommon
import LestudsSync

/// `-LestudsSeedDemo` fills an empty home with demo lanes and items through the core's own
/// commands, so screenshots show real content. Debug builds only.
enum DemoSeed {
    static var requested: Bool { ProcessInfo.processInfo.arguments.contains("-LestudsSeedDemo") }

    static func runIfRequested(model: AppModel) async {
        guard requested else { return }
        guard let lanes = try? await model.query(.lanes).asLanes, lanes.lanes.isEmpty, lanes.inboxCount == 0 else { return }

        func lane(_ name: String) async -> String {
            await model.perform(.createLane(name), announce: false)?.id ?? ""
        }
        let rust = await lane("Rust")
        let design = await lane("Design")
        let essays = await lane("Essays")
        let later = await lane("Watch and listen")
        await model.perform(.setFocus(rust), announce: false)
        await model.perform(.setLaneColour(later, 5), announce: false)

        func add(_ title: String, _ medium: Medium, _ lane: String?, _ minutes: Int?, url: String? = nil, notes: String? = nil) async -> String {
            await model.perform(
                .addEntry(title: title, medium: medium, lane: lane, minutes: minutes, url: url, notes: notes),
                announce: false)?.id ?? ""
        }

        // Real links: the core extracts them in the background.
        let links: [(String, String)] = [
            ("https://doc.rust-lang.org/book/ch04-01-what-is-ownership.html", rust),
            ("https://practicaltypography.com/summary-of-key-rules.html", design),
            ("https://paulgraham.com/greatwork.html", essays),
            ("https://en.wikipedia.org/wiki/Split-flap_display", ""),
        ]
        for (url, target) in links {
            guard let id = await model.perform(.captureLink(url), announce: false)?.id else { continue }
            if !target.isEmpty { await model.perform(.triage(id, lane: target, minutes: nil), announce: false) }
        }

        _ = await add("Why Rust's borrow checker says no", .video, rust, 22, url: "https://en.wikipedia.org/wiki/Rust_(programming_language)")
        let book = await add("The Rust Programming Language", .book, rust, 540, notes: "Chapters 4 and 10 first.")
        await model.perform(.setPages(book, page: 118, totalPages: 560), announce: false)
        _ = await add("Types and programming languages, ch. 1", .paper, rust, 35, url: "https://en.wikipedia.org/wiki/Type_system")
        _ = await add("Refactoring UI, the colour chapter", .article, design, 9, url: "https://en.wikipedia.org/wiki/Color_theory")
        _ = await add("Port the tokenizer to the new parser", .project, design, 45)
        _ = await add("A conversation about reading slowly", .podcast, later, 48, url: "https://en.wikipedia.org/wiki/Slow_reading")
        let course = await add("Swift concurrency, in depth", .course, later, 180, url: "https://en.wikipedia.org/wiki/Concurrency_(computer_science)")
        await model.perform(.setCourseProgress(course, percent: 35), announce: false)
        _ = await add("Look at the departure board typeface", .project, nil, nil)
        _ = await add("Notes on the lamp metaphor", .article, nil, 6, url: "https://en.wikipedia.org/wiki/Oil_lamp")
    }
}

/// `-LestudsSyncDemo` shows the Settings sync section as a signed build would: a container
/// name and a backend with no CloudKit behind it, and sync switched on. Debug builds only.
enum DebugSync {
    static var requested: Bool { ProcessInfo.processInfo.arguments.contains("-LestudsSyncDemo") }

    private final class InertControl: SyncEngineControl, @unchecked Sendable {
        var pendingChanges: [PendingChange] { [] }
        func add(_ changes: [PendingChange]) {}
        func remove(_ changes: [PendingChange]) {}
        func ensureZone(_ zoneID: CKRecordZone.ID) {}
        func fetchChanges() async throws {}
        func sendChanges() async throws {}
    }

    private struct InertBackend: SyncBackend {
        func makeEngine(stateData: Data?, handler: SyncEventHandler) throws -> any SyncEngineControl { InertControl() }
        func accountStatus() async -> AccountStatus { .available }
    }

    static func override(
        _ configuration: SyncConfiguration, _ backend: (any SyncBackend)?
    ) -> (SyncConfiguration, (any SyncBackend)?) {
        guard requested else { return (configuration, backend) }
        return (SyncConfiguration(containerIdentifier: "iCloud.demo"), InertBackend())
    }
}

/// Launch arguments that put a screen on screen without taps, for screenshots.
///
/// `-LestudsTab now|lanes|inbox|search`, `-LestudsPresent add|manual|settings|newLane|triage|laneSettings`,
/// `-LestudsAddText <text>` fills the Add sheet's link and `-LestudsAddSubmit` taps Add (to see the inline error),
/// `-LestudsAction done|snooze` (the first bench row), `-LestudsAddMode manual`, `-LestudsOpen reader|detail|lane`, `-LestudsSearch <text>`, `-LestudsMinutes <n>`.
enum DebugLaunch {
    @MainActor
    static func apply(to model: AppModel) {
        let args = ProcessInfo.processInfo.arguments
        func value(_ key: String) -> String? {
            args.firstIndex(of: key).flatMap { args.indices.contains($0 + 1) ? args[$0 + 1] : nil }
        }
        if DebugSync.requested { Task { @MainActor in try? await Task.sleep(for: .milliseconds(300)); model.sync.setEnabled(true) } }
        if let minutes = value("-LestudsMinutes").flatMap(Int.init) { Task { await model.setMinutes(minutes > 0 ? minutes : nil) } }
        if let tab = value("-LestudsTab").flatMap(AppTab.init(rawValue:)) { model.selectedTab = tab }
        if let text = value("-LestudsSearch") {
            model.selectedTab = .search
            model.searchText = text
        }
        Task { @MainActor in
            try? await Task.sleep(for: .milliseconds(600))
            switch value("-LestudsOpen") {
            case "reader":
                if let row = (model.bench?.rows ?? []).first(where: \.canRead) { model.selectedTab = .now; model.push(.reader(row.id)) }
            case "detail":
                if let row = model.bench?.rows.first { model.selectedTab = .now; model.push(.item(row.id)) }
            case "lane":
                if let lane = model.lanes.first { model.selectedTab = .lanes; model.push(.lane(lane.id)) }
            default: break
            }
            if value("-LestudsAction") == "done", let row = model.bench?.rows.first { await model.complete(row.id) }
            if value("-LestudsAction") == "snooze", let row = model.bench?.rows.first { await model.snooze(row.id, preset: "tomorrow") }
            switch value("-LestudsPresent") {
            case "add": model.presenting = .add(prefill: value("-LestudsAddText"))
            case "manual": model.presenting = .add(prefill: nil)
            case "settings": model.presenting = .settings
            case "newLane": model.presenting = .newLane
            case "laneSettings": if let lane = model.lanes.first { model.presenting = .laneSettings(lane.id) }
            case "triage": if let row = model.inbox?.items.first { model.presenting = .triage([row.id]) }
            default: break
            }
        }
    }
}
#endif
