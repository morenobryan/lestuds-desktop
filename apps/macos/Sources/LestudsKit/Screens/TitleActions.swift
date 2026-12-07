// The title bar's actions beside Search, on the Bench and Inbox (Rust gates them): the Add
// button, which opens the Add sheet (`a`, ⌘N), then Extract and Refresh as icon buttons.
import SwiftUI

struct TitleActions: View {
    let store: AppStore
    let strip: CaptureStripState
    /// The room the bar has left: below this the progress word drops.
    var roomy = true
    @Environment(\.palette) private var p

    var body: some View {
        HStack(spacing: 4) {
            PillButton(label: strip.addLabel, key: "a", id: "add-button") { store.send(.openAdd) }
                .tooltip(strip.addHelp)
                .accessibilityLabel(strip.addLabel)
                .padding(.trailing, 6)
            IconButton(symbol: "arrow.down.doc", label: strip.extractHelp, tone: strip.extracting ? .accent : .muted, id: "extract") {
                store.send(.extract)
            }
            .accessibilityLabel(strip.extractLabel)
            IconButton(symbol: "arrow.clockwise", label: strip.refreshHelp, id: "refresh") { store.send(.refresh) }
                .accessibilityLabel(strip.refreshLabel)
            if strip.extracting && roomy {
                Text(strip.extractingLabel).ty(Ty.meta).foregroundStyle(Color(hex: p.starText)).lineLimit(1).fixedSize()
            }
        }
    }

    /// The SF Symbol for each kind, shared by the Add sheet's kind control and menus.
    static func symbol(for medium: Medium) -> String {
        switch medium {
        case .article: "doc.text"
        case .paper: "doc.richtext"
        case .video: "play.rectangle"
        case .book: "book.closed"
        case .project: "square.stack.3d.up"
        case .course: "graduationcap"
        case .podcast: "headphones"
        }
    }
}
