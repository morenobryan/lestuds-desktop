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

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            guard let window else { return }
            window.titlebarAppearsTransparent = true
            window.titleVisibility = .hidden
            window.styleMask.insert(.fullSizeContentView)
            window.isMovableByWindowBackground = false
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
        func place(_ window: NSWindow) {
            guard let close = window.standardWindowButton(.closeButton),
                let container = close.superview?.superview
            else { return }
            var frame = container.frame
            frame.size.height = Chrome.barHeight
            frame.origin.y = window.frame.height - Chrome.barHeight
            container.frame = frame
            let kinds: [NSWindow.ButtonType] = [.closeButton, .miniaturizeButton, .zoomButton]
            for (index, kind) in kinds.enumerated() {
                guard let button = window.standardWindowButton(kind), let parent = button.superview else { continue }
                let x = Chrome.lightX + CGFloat(index) * 20
                let y = parent.frame.height - Chrome.lightY - button.frame.height
                button.setFrameOrigin(NSPoint(x: x, y: y))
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
        if let title, nsView.window?.title != title { nsView.window?.title = title }
    }
}
