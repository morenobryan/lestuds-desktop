// LESTUDS_PERF_LOG=1 together with LESTUDS_PERF_DRIVE=1 plays a fixed browsing session through
// `AppStore.send`, as a user would: tabs, j/k, the reader, the palette, settings. Every step
// goes through the real SwiftUI render path and is timed by `PerfProbe`. It exists so the app
// can be measured end to end without accessibility permission for synthetic key events.
import Foundation

@MainActor
final class PerfDriver {
    static var isEnabled: Bool {
        PerfProbe.isEnabled && ProcessInfo.processInfo.environment["LESTUDS_PERF_DRIVE"] == "1"
    }

    private let store: AppStore
    private let gap: Duration

    init(_ store: AppStore, gap: Duration = .milliseconds(450)) {
        self.store = store
        self.gap = gap
    }

    func start() {
        Task { @MainActor in
            await self.run()
        }
    }

    private func step(_ command: Command) async {
        store.send(command)
        try? await Task.sleep(for: gap)
    }

    private func key(_ name: String) async { await step(.key(KeyInput(key: name))) }

    private func waitFor(_ ready: @MainActor () -> Bool) async {
        for _ in 0..<100 where !ready() { try? await Task.sleep(for: .milliseconds(100)) }
    }

    private func say(_ text: String) {
        FileHandle.standardError.write(Data("lestuds-perf: ---- \(text)\n".utf8))
    }

    private func run() async {
        await waitFor { self.store.state?.bench != nil }
        try? await Task.sleep(for: .seconds(2))
        say("tabs")
        for _ in 0..<3 {
            for target in [NavTarget.inbox, .library, .review, .bench] { await step(.navigate(target)) }
        }
        say("inbox j/k")
        await step(.navigate(.inbox))
        for name in ["j", "j", "j", "j", "j", "k", "k", "k", "k", "k"] { await key(name) }
        say("library j/k")
        await step(.navigate(.library))
        for name in ["j", "j", "j", "j", "j", "k", "k", "k", "k", "k"] { await key(name) }
        say("library filters")
        for status in [LibraryStatus.done, .all, .active] { await step(.setLibraryStatus(status)) }
        say("reader")
        let long = (store.state?.library?.rows ?? []).filter { $0.title.hasPrefix("Long read") }.prefix(6)
        for row in long {
            await step(.openLibraryItem(row.id))
            for fraction in [0.2, 0.4, 0.6] { await step(.readerScrolled(fraction)) }
            await step(.closeReader)
        }
        say("palette")
        await step(.toggleSearch)
        var typed = ""
        for ch in "harbor" {
            typed.append(ch)
            await step(.setText(field: .search, text: typed))
        }
        await step(.toggleSearch)
        say("settings")
        for _ in 0..<5 {
            await step(.navigate(.settings))
            await step(.navigate(.bench))
        }
        say("done")
    }
}
