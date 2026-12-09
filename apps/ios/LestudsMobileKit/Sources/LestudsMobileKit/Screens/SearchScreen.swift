// Search: full-text search over titles and stored text with the hit runs highlighted.
import LestudsCommon
import SwiftUI

struct SearchScreen: View {
    @Environment(AppModel.self) private var model
    @Environment(\.palette) private var p
    @State private var results: [SearchResult] = []
    @State private var searched = ""
    @State private var searching = false

    var body: some View {
        @Bindable var model = model
        NavigationStack(path: $model.searchPath) {
            List {
                SerifTitle("Search")
                if model.searchText.trimmingCharacters(in: .whitespaces).isEmpty {
                    ContentUnavailableView {
                        Label("Search your library", systemImage: "magnifyingglass")
                    } description: {
                        Text("Titles and the text of saved articles.")
                    }
                    .listRowBackground(Color.clear)
                    .listRowSeparator(.hidden)
                } else if results.isEmpty && !searching && searched == model.searchText {
                    ContentUnavailableView.search(text: model.searchText)
                        .listRowBackground(Color.clear)
                        .listRowSeparator(.hidden)
                }
                ForEach(results) { result in
                    Button { open(result) } label: { SearchRow(result: result) }
                        .buttonStyle(.plain)
                        .listRowInsets(EdgeInsets())
                        .listRowBackground(Color(hex: p.ground))
                        .listRowSeparatorTint(Color(hex: p.hairlineGround))
                }
            }
            .listStyle(.plain)
            .lestudsGround()
            .serifScreen("Search")
            .searchable(text: $model.searchText, prompt: "Titles and saved text")
            .autocorrectionDisabled()
            .task(id: model.searchText) { await run(model.searchText) }
            .task(id: model.revision) { if !searched.isEmpty { await run(model.searchText, debounce: false) } }
            .routes()
        }
    }

    private func run(_ text: String, debounce: Bool = true) async {
        let query = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !query.isEmpty else {
            results = []
            searched = ""
            return
        }
        if debounce {
            try? await Task.sleep(for: .milliseconds(250))
            guard !Task.isCancelled else { return }
        }
        searching = true
        defer { searching = false }
        if let view = try? await model.query(.search(query)).asSearch, !Task.isCancelled {
            results = view.results
            searched = text
        }
    }

    private func open(_ result: SearchResult) {
        let readable = result.medium == .article && (result.state == .queued || result.state == .reading)
        model.push(readable ? .reader(result.id) : .item(result.id))
    }
}

private struct SearchRow: View {
    let result: SearchResult
    @Environment(\.palette) private var p

    var body: some View {
        BoardRowSnippet(result: result)
    }
}

/// A search row: the board row's frame with the highlighted snippet under the title.
private struct BoardRowSnippet: View {
    let result: SearchResult
    @Environment(\.palette) private var p

    var body: some View {
        HStack(alignment: .top, spacing: 12) {
            KindIcon(result.medium, size: 22)
                .foregroundStyle(Color(hex: p.muted))
                .padding(.top, 3)
            VStack(alignment: .leading, spacing: 4) {
                Text(result.title)
                    .ty(Ty.title, relativeTo: .title3)
                    .foregroundStyle(Color(hex: p.text))
                    .lineLimit(2)
                if !result.snippet.isEmpty {
                    Text(highlighted)
                        .ty(Ty.body.with(size: 15), relativeTo: .subheadline)
                        .foregroundStyle(Color(hex: p.secondary))
                        .lineLimit(3)
                }
                Text([result.lane, result.stateLabel].compactMap { $0 }.joined(separator: " · "))
                    .ty(Ty.meta, relativeTo: .footnote)
                    .foregroundStyle(Color(hex: p.muted))
            }
            Spacer(minLength: 4)
            Text(result.length)
                .ty(Ty.label, relativeTo: .subheadline)
                .monospacedDigit()
        }
        .padding(.vertical, 12)
        .padding(.leading, 20)
        .padding(.trailing, 16)
        .frame(maxWidth: .infinity, alignment: .leading)
        .overlay(alignment: .leading) { Rectangle().fill(p.laneColorOrClear(result.laneColour)).frame(width: 4) }
        .contentShape(Rectangle())
        .accessibilityElement(children: .combine)
    }

    /// The hit runs in bold ink on the amber focus tint.
    private var highlighted: AttributedString {
        var out = AttributedString()
        for part in result.snippet {
            var piece = AttributedString(part.text)
            if part.hit {
                piece.font = .custom("InstrumentSans-Bold", size: 15, relativeTo: .subheadline)
                piece.foregroundColor = Color(hex: p.text)
                piece.backgroundColor = Color(hex: p.isDark ? 0x5A4510 : 0xFFE08A)
            }
            out.append(piece)
        }
        return out
    }
}
