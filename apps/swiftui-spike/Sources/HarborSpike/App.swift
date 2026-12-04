// Window, title bar and keyboard for the spike.
import AppKit
import SwiftUI

enum Chrome {
    static let barHeight: CGFloat = 52
    static let lightX: CGFloat = 14
    static let lightY: CGFloat = 19
    static let lightsReserve: CGFloat = 88
}

@main
enum Main {
    @MainActor static func main() {
        Fonts.register()
        let app = NSApplication.shared
        let delegate = AppDelegate()
        app.delegate = delegate
        app.setActivationPolicy(.regular)
        app.run()
    }
}

/// The window is built in AppKit and hosts SwiftUI content: deterministic on every
/// launch, and the title bar is ours to configure.
@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate {
    private var window: NSWindow?

    func applicationDidFinishLaunching(_ notification: Notification) {
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 980, height: 720),
            styleMask: [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView],
            backing: .buffered,
            defer: false
        )
        window.title = "Lestuds (SwiftUI spike)"
        window.isRestorable = false
        window.minSize = NSSize(width: 760, height: 520)
        window.contentView = NSHostingView(rootView: RootView())
        window.center()
        window.makeKeyAndOrderFront(nil)
        self.window = window
        NSApp.activate()
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { true }
}

struct RootView: View {
    @State private var model = BenchModel()
    @State private var override: ColorScheme?
    @State private var shadowMode = ShadowMode.spread
    @Environment(\.colorScheme) private var system
    @FocusState private var focused: Bool

    private var scheme: ColorScheme { override ?? system }

    var body: some View {
        let palette = scheme == .dark ? Palette.darkPalette : Palette.light
        VStack(spacing: 0) {
            TitleBar(model: model)
            CaptureStrip()
            BenchView(model: model)
        }
        .background(Color(hex: palette.ground))
        .ignoresSafeArea(.container, edges: .top)
        .overlay(alignment: .bottomTrailing) {
            Text("\(model.source) · \(shadowMode.rawValue)")
                .ty(Ty.key).foregroundStyle(Color(hex: palette.muted))
                .padding(.horizontal, 8).padding(.vertical, 2)
                .background(Capsule().fill(Color(hex: palette.inset0)))
                .padding(10)
        }
        .environment(\.palette, palette)
        .environment(\.shadowMode, shadowMode)
        .preferredColorScheme(override)
        .background(WindowConfigurator())
        .focusable()
        .focusEffectDisabled()
        .focused($focused)
        .onAppear { focused = true; applyLaunchArguments() }
        .onKeyPress { press in handle(press) }
    }

    private func handle(_ press: KeyPress) -> KeyPress.Result {
        switch press.characters {
        case "j": model.move(1)
        case "k": model.move(-1)
        case "1": model.minutes = 5
        case "2": model.minutes = 15
        case "3": model.minutes = 30
        case "4": model.minutes = nil
        case "d": model.place = .desk
        case "p": model.place = .phone
        case "b": model.place = .bed
        case "/":
            let ids = [nil] + model.lanes.map(\.id)
            let i = ids.firstIndex(where: { $0 == model.laneFilter }) ?? 0
            model.laneFilter = ids[(i + 1) % ids.count]
        case "t": override = scheme == .dark ? .light : .dark
        case "e": shadowMode = shadowMode.next
        default: return .ignored
        }
        if "1234dpb".contains(press.characters) { model.reload() }
        return .handled
    }

    /// `--dark`, `--light`, `--shadows native|spread|layer`, `--snapshot <path>` for the comparison shots.
    private func applyLaunchArguments() {
        let args = CommandLine.arguments
        if let i = args.firstIndex(of: "--home"), i + 1 < args.count {
            model.home = args[i + 1]
        } else if !args.contains("--fixtures") {
            // Default to the stable app's library, read-only, when it exists.
            let stable = FileManager.default.homeDirectoryForCurrentUser
                .appending(path: "Library/Application Support/lestuds")
            if FileManager.default.fileExists(atPath: stable.appending(path: "lestuds.db").path) {
                model.home = stable.path
            }
        }
        model.reload()
        if args.contains("--dark") { override = .dark }
        if args.contains("--light") { override = .light }
        if let i = args.firstIndex(of: "--shadows"), i + 1 < args.count,
           let mode = ShadowMode.allCases.first(where: { "\($0)" == args[i + 1] }) {
            shadowMode = mode
        }
        if let i = args.firstIndex(of: "--snapshot"), i + 1 < args.count {
            Snapshot.schedule(to: args[i + 1])
        }
    }
}

// MARK: - Title bar

struct TitleBar: View {
    let model: BenchModel
    @Environment(\.palette) private var p

    var body: some View {
        HStack(spacing: 8) {
            Color.clear.frame(width: 8, height: 1)
            NavTab(label: "Bench", active: true)
            NavTab(label: "Inbox", count: model.inboxCount, active: false)
            NavTab(label: "Review", count: model.reviewCount, active: false)
            // The whole 52 pt bar drags the window and double-click zooms; GPUI could only
            // drag from the native 28 pt strip (ruling R4).
            Color.clear
                .contentShape(Rectangle())
                .gesture(WindowDragGesture())
                .onTapGesture(count: 2) { NSApp.keyWindow?.zoom(nil) }
            HStack(spacing: 8) {
                Text("Search everything").ty(Ty.meta)
                    .frame(maxWidth: .infinity, alignment: .leading)
                KeyChip(label: "⌘K", kind: .filled)
            }
            .foregroundStyle(Color(hex: p.muted))
            .padding(.leading, 12).padding(.trailing, 6)
            .frame(width: 220, height: 32)
            .background(RoundedRectangle(cornerRadius: Radius.sm).fill(Color(hex: p.inset0)))
            Text("⚙").ty(Ty.label).foregroundStyle(Color(hex: p.muted))
                .frame(width: 32, height: 32)
        }
        .padding(.leading, Chrome.lightsReserve)
        .padding(.trailing, 20)
        .frame(height: Chrome.barHeight)
        .background(Color(hex: p.ground).gesture(WindowDragGesture()))
    }
}

struct CaptureStrip: View {
    @Environment(\.palette) private var p
    var body: some View {
        HStack(spacing: 8) {
            HStack {
                Text("Add a URL").ty(Ty.meta).foregroundStyle(Color(hex: p.muted))
                Spacer()
                KeyChip(label: "u", kind: .ground)
            }
            .padding(.horizontal, 12).padding(.vertical, 4)
            .frame(width: 300)
            .frame(minHeight: 32)
            .background(RoundedRectangle(cornerRadius: Radius.sm).fill(Color(hex: p.inset0)))
            PillButton(label: "Add")
            PillButton(label: "Extract")
            PillButton(label: "Refresh")
            Spacer(minLength: 0)
        }
        .frame(maxWidth: 880)
        .padding(.horizontal, 20)
        .padding(.bottom, 4)
        .frame(maxWidth: .infinity)
    }
}

// MARK: - AppKit window tweaks

/// Transparent full-size title bar with the traffic lights at the GPUI app's position.
struct WindowConfigurator: NSViewRepresentable {
    final class Probe: NSView {
        private var observers: [NSObjectProtocol] = []

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            guard let window else { return }
            window.titlebarAppearsTransparent = true
            window.titleVisibility = .hidden
            window.styleMask.insert(.fullSizeContentView)
            window.isMovableByWindowBackground = false
            place(window)
            if let titlebar = window.standardWindowButton(.closeButton)?.superview {
                titlebarObservation = titlebar.observe(\.frame, options: [.new]) { [weak self] _, _ in
                    MainActor.assumeIsolated { if let w = self?.window { self?.place(w) } }
                }
            }
            for name in [NSWindow.didResizeNotification, NSWindow.didExitFullScreenNotification, NSWindow.didBecomeKeyNotification] {
                observers.append(NotificationCenter.default.addObserver(forName: name, object: window, queue: .main) { [weak self] _ in
                    MainActor.assumeIsolated { if let w = self?.window { self?.place(w) } }
                })
            }
        }

        /// AppKit re-lays out the title bar on its own schedule (content changes, key state,
        /// full screen), so the placement is re-applied whenever the title bar view lays out.
        private var titlebarObservation: NSKeyValueObservation?

        override func layout() {
            super.layout()
            if let window { place(window) }
        }

        /// Move the three buttons so their top-left matches (14, 19) in a 52 pt bar.
        func place(_ window: NSWindow) {
            guard let close = window.standardWindowButton(.closeButton),
                  let container = close.superview?.superview else { return }
            // Grow the title-bar container to the 52 pt bar so the buttons are not clipped.
            var frame = container.frame
            frame.size.height = Chrome.barHeight
            frame.origin.y = window.frame.height - Chrome.barHeight
            container.frame = frame
            let kinds: [NSWindow.ButtonType] = [.closeButton, .miniaturizeButton, .zoomButton]
            for (i, kind) in kinds.enumerated() {
                guard let button = window.standardWindowButton(kind), let parent = button.superview else { continue }
                let x = Chrome.lightX + CGFloat(i) * 20
                let y = parent.frame.height - Chrome.lightY - button.frame.height
                button.setFrameOrigin(NSPoint(x: x, y: y))
            }
        }
    }

    func makeNSView(context: Context) -> Probe { Probe() }
    func updateNSView(_ nsView: Probe, context: Context) {}
}

// MARK: - Snapshot

/// Captures the window (including layer shadows) via `screencapture -l` and quits.
enum Snapshot {
    @MainActor static func schedule(to path: String) {
        DispatchQueue.main.asyncAfter(deadline: .now() + 1.5) {
            FileHandle.standardError.write("windows: \(NSApp.windows.map { "\($0.windowNumber) visible=\($0.isVisible) \($0.frame)" })\n".data(using: .utf8)!)
            guard let window = NSApp.windows.first(where: { $0.isVisible }) else { exit(1) }
            let task = Process()
            task.executableURL = URL(fileURLWithPath: "/usr/sbin/screencapture")
            task.arguments = ["-x", "-o", "-l", String(window.windowNumber), path]
            FileHandle.standardError.write("capturing \(window.windowNumber)\n".data(using: .utf8)!)
            try? task.run()
            task.waitUntilExit()
            exit(task.terminationStatus)
        }
    }
}
