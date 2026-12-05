// Transparent full-size title bar with the traffic lights at (14, 19).
import AppKit
import SwiftUI

struct WindowConfigurator: NSViewRepresentable {
    let title: String?
    @Binding var fullscreen: Bool

    final class Probe: NSView {
        private var observers: [NSObjectProtocol] = []
        private var titlebarObservation: NSKeyValueObservation?
        var onFullscreenChange: (Bool) -> Void = { _ in }
        /// The channel's name from ViewState. `updateNSView` can run before the view has a
        /// window, so the title is also applied when the window arrives.
        var title: String?

        func applyTitle() {
            if let title, window?.title != title { window?.title = title }
        }

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            guard let window else { return }
            applyTitle()
            window.titlebarAppearsTransparent = true
            window.titleVisibility = .hidden
            window.styleMask.insert(.fullSizeContentView)
            window.isMovableByWindowBackground = false
            // Narrow enough to sit beside another window, wide enough that the nav labels,
            // the headline and the pickers all fit without truncating.
            window.contentMinSize = NSSize(width: Chrome.minWindowWidth, height: Chrome.minWindowHeight)
            place(window)
            onFullscreenChange(window.styleMask.contains(.fullScreen))
            // AppKit re-lays out the title bar on its own schedule, so the placement is
            // re-applied whenever the title-bar view's frame changes.
            if let titlebar = window.standardWindowButton(.closeButton)?.superview {
                titlebarObservation = titlebar.observe(\.frame, options: [.new]) { [weak self] _, _ in
                    MainActor.assumeIsolated { if let w = self?.window { self?.place(w) } }
                }
            }
            for name in [
                NSWindow.didResizeNotification, NSWindow.didExitFullScreenNotification,
                NSWindow.didEnterFullScreenNotification, NSWindow.didBecomeKeyNotification,
                NSWindow.didResignKeyNotification,
            ] {
                observers.append(
                    NotificationCenter.default.addObserver(forName: name, object: window, queue: .main) {
                        [weak self] _ in
                        MainActor.assumeIsolated {
                            if let w = self?.window {
                                self?.place(w)
                                self?.onFullscreenChange(w.styleMask.contains(.fullScreen))
                            }
                        }
                    })
            }
        }

        override func layout() {
            super.layout()
            if let window { place(window) }
        }

        /// Move the three buttons so their top-left matches (14, 19) in a 52 pt bar.
        /// Re-entrant calls are ignored: setting the container frame fires the frame observer
        /// again, and in full screen AppKit resizes the title bar every time, which used to
        /// recurse until the stack overflowed. Full screen leaves the system's own buttons alone.
        private var placing = false

        func place(_ window: NSWindow) {
            guard !placing, !window.styleMask.contains(.fullScreen) else { return }
            placing = true
            defer { placing = false }
            guard let close = window.standardWindowButton(.closeButton),
                let container = close.superview?.superview
            else { return }
            var frame = container.frame
            frame.size.height = Chrome.barHeight
            frame.origin.y = window.frame.height - Chrome.barHeight
            if container.frame != frame { container.frame = frame }
            let kinds: [NSWindow.ButtonType] = [.closeButton, .miniaturizeButton, .zoomButton]
            for (index, kind) in kinds.enumerated() {
                guard let button = window.standardWindowButton(kind), let parent = button.superview else { continue }
                let x = Chrome.lightX + CGFloat(index) * 20
                let y = parent.frame.height - Chrome.lightY - button.frame.height
                let origin = NSPoint(x: x, y: y)
                if button.frame.origin != origin { button.setFrameOrigin(origin) }
            }
        }
    }

    func makeNSView(context: Context) -> Probe {
        let probe = Probe()
        let binding = $fullscreen
        probe.onFullscreenChange = { value in
            if binding.wrappedValue != value { binding.wrappedValue = value }
        }
        return probe
    }

    func updateNSView(_ nsView: Probe, context: Context) {
        nsView.title = title
        nsView.applyTitle()
    }
}
