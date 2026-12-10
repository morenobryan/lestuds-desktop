// The share sheet's "Lestuds" action. It finds the link in what was shared, drops one JSON
// file into the App Group's captures folder, shows "Saved to Lestuds" and finishes. It never
// opens SQLite: the app takes the file in when it next becomes active.
import LestudsCommon
import SwiftUI
import UIKit
import UniformTypeIdentifiers

final class ShareViewController: UIViewController {
    private let state = ShareState()

    override func viewDidLoad() {
        super.viewDidLoad()
        Fonts.register()
        view.backgroundColor = .clear
        let host = UIHostingController(rootView: ShareConfirmation(state: state))
        host.view.backgroundColor = .clear
        addChild(host)
        view.addSubview(host.view)
        host.view.translatesAutoresizingMaskIntoConstraints = false
        NSLayoutConstraint.activate([
            host.view.leadingAnchor.constraint(equalTo: view.leadingAnchor),
            host.view.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            host.view.topAnchor.constraint(equalTo: view.topAnchor),
            host.view.bottomAnchor.constraint(equalTo: view.bottomAnchor),
        ])
        host.didMove(toParent: self)
    }

    override func viewDidAppear(_ animated: Bool) {
        super.viewDidAppear(animated)
        Task { await capture() }
    }

    private func capture() async {
        let items = (extensionContext?.inputItems as? [NSExtensionItem]) ?? []
        guard let found = await Self.findLink(in: items) else {
            state.phase = .failed
            try? await Task.sleep(for: .seconds(1.6))
            extensionContext?.cancelRequest(withError: CocoaError(.userCancelled))
            return
        }
        do {
            try CaptureFile(url: found.url.absoluteString, title: found.title).writeToAppGroup()
            state.phase = .saved
            try? await Task.sleep(for: .seconds(1.0))
            extensionContext?.completeRequest(returningItems: nil)
        } catch {
            state.phase = .failed
            state.failure = error is AppGroupUnavailable ? "Lestuds isn't set up on this device" : "Couldn't save the link"
            try? await Task.sleep(for: .seconds(1.6))
            extensionContext?.cancelRequest(withError: error)
        }
    }

    /// The first web address among the attachments: a URL attachment, else a link inside text.
    private static func findLink(in items: [NSExtensionItem]) async -> (url: URL, title: String?)? {
        for item in items {
            let title = item.attributedTitle?.string ?? item.attributedContentText?.string.components(separatedBy: .newlines).first
            for provider in item.attachments ?? [] {
                if provider.hasItemConformingToTypeIdentifier(UTType.url.identifier),
                    let url = await load(provider, UTType.url.identifier, as: URL.self), isWeb(url)
                {
                    return (url, cleaned(title, for: url))
                }
            }
            for provider in item.attachments ?? [] {
                if provider.hasItemConformingToTypeIdentifier(UTType.plainText.identifier),
                    let text = await load(provider, UTType.plainText.identifier, as: String.self),
                    let url = CaptureFile.firstWebURL(in: text)
                {
                    return (url, nil)
                }
            }
            if let text = item.attributedContentText?.string, let url = CaptureFile.firstWebURL(in: text) {
                return (url, nil)
            }
        }
        return nil
    }

    /// One attachment, read as `T` (a URL attachment sometimes arrives as text or data).
    private static func load<T: Sendable>(_ provider: NSItemProvider, _ type: String, as: T.Type) async -> T? {
        await withCheckedContinuation { continuation in
            provider.loadItem(forTypeIdentifier: type) { item, _ in
                if let value = item as? T {
                    continuation.resume(returning: value)
                } else if T.self == URL.self, let text = item as? String, let url = URL(string: text) {
                    continuation.resume(returning: url as? T)
                } else if T.self == URL.self, let data = item as? Data, let text = String(data: data, encoding: .utf8),
                    let url = URL(string: text)
                {
                    continuation.resume(returning: url as? T)
                } else {
                    continuation.resume(returning: nil)
                }
            }
        }
    }

    private static func isWeb(_ url: URL) -> Bool {
        url.scheme?.lowercased() == "http" || url.scheme?.lowercased() == "https"
    }

    /// A page title worth sending: not blank and not just the address again.
    private static func cleaned(_ title: String?, for url: URL) -> String? {
        guard let title = title?.trimmingCharacters(in: .whitespacesAndNewlines), !title.isEmpty,
            title != url.absoluteString
        else { return nil }
        return title
    }
}

@MainActor @Observable
final class ShareState {
    enum Phase { case working, saved, failed }
    var phase = Phase.working
    /// Why a save failed, when the share sheet has something better than "No link to save".
    var failure: String?
}

private struct ShareConfirmation: View {
    let state: ShareState
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        let p = Palette.resolved(for: scheme)
        ZStack {
            Color.black.opacity(0.18).ignoresSafeArea()
            VStack(spacing: 12) {
                Group {
                    switch state.phase {
                    case .working: ProgressView()
                    case .saved:
                        Image(systemName: "checkmark.circle.fill").font(.system(size: 38)).foregroundStyle(Color(hex: p.success))
                    case .failed:
                        Image(systemName: "exclamationmark.circle").font(.system(size: 38)).foregroundStyle(Color(hex: p.danger))
                    }
                }
                .frame(height: 42)
                Text(message)
                    .font(.custom("NewsreaderRoman-SemiBold", size: 20, relativeTo: .title3))
                    .foregroundStyle(Color(hex: p.text))
                    .multilineTextAlignment(.center)
            }
            .padding(.horizontal, 32)
            .padding(.vertical, 24)
            .background(RoundedRectangle(cornerRadius: 22, style: .continuous).fill(Color(hex: p.ground)))
            .shadow(color: .black.opacity(0.25), radius: 20, y: 8)
            .padding(40)
            .accessibilityElement(children: .combine)
        }
        .animation(.snappy, value: state.phase)
    }

    private var message: String {
        switch state.phase {
        case .working: "Saving…"
        case .saved: "Saved to Lestuds"
        case .failed: state.failure ?? "No link to save"
        }
    }
}
