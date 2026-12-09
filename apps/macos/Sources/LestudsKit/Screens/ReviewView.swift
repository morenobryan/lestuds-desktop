// Review as a proposals board: pending suggestions and audit verdicts in one ruled table.
// Parity with crates/lestuds-desktop/src/app/view/review.rs. Every string and show/hide
// decision comes from `ReviewState`; Swift only chooses which block to draw.
import SwiftUI

/// What the trigger row shows: the lane's command caption when `trigger` is present,
/// else the always-populated choose-a-lane copy (exactly as GPUI picked it).
func reviewTriggerCaption(_ review: ReviewState) -> String {
    review.trigger?.caption ?? review.chooseLaneCaption
}

/// One row, suggestion or verdict, flattened so a single view draws both.
struct ReviewCardModel: Identifiable {
    let id: String
    let target: ReviewTarget
    let title, lane, kind, from, body: String
    var laneColour: Int? = nil
    /// Suggestions only: the proposed kind, drawn as its icon. Verdicts show a grade instead.
    var medium: Medium? = nil
    /// Suggestions only; verdicts have no length.
    let length: String?
    let links: [LinkTargetState]
    let selected: Bool
    let acceptLabel, rejectLabel: String
    let accept, reject: HintState
    let destructive: Bool
    let confirmLine: String?
}

func reviewCards(_ review: ReviewState) -> [ReviewCardModel] {
    switch review.tab {
    case .suggestions:
        review.suggestions.map {
            ReviewCardModel(
                id: $0.id.raw, target: .suggestion($0.id), title: $0.title, lane: $0.lane,
                kind: $0.kind, from: $0.from, body: $0.body, laneColour: $0.laneColour, medium: $0.medium,
                length: $0.length, links: $0.links,
                selected: $0.selected, acceptLabel: $0.acceptLabel, rejectLabel: $0.rejectLabel,
                accept: $0.accept, reject: $0.reject, destructive: $0.destructive,
                confirmLine: $0.confirmLine)
        }
    case .verdicts:
        review.verdicts.map {
            ReviewCardModel(
                id: $0.id.raw, target: .verdict($0.id), title: $0.title, lane: $0.lane,
                kind: $0.kind, from: $0.from, body: $0.body, laneColour: $0.laneColour, length: nil, links: $0.links,
                selected: $0.selected, acceptLabel: $0.acceptLabel, rejectLabel: $0.rejectLabel,
                accept: $0.accept, reject: $0.reject, destructive: $0.destructive,
                confirmLine: $0.confirmLine)
        }
    }
}

enum ReviewStyle {
    /// A confirmation reads in the success ink, a warning plainly, an error in danger.
    static func noticeInk(_ tone: Tone, _ p: Palette) -> UInt32 {
        switch tone {
        case .notice: p.success
        case .info: p.text
        case .error: p.danger
        }
    }
}

/// Which columns the table draws at a window width: From goes first, then Kind, then
/// Length; Title, Lane and Decision stay.
struct ReviewLayout: Equatable {
    var showsKind = true
    var showsLength = true
    var showsFrom = true
    var lane: CGFloat = 200
    var kind: CGFloat = 100
    var length: CGFloat = 100
    var from: CGFloat = 180
    var decision: CGFloat = 330
    var tier = BoardTier.wide

    nonisolated static func forWidth(_ width: CGFloat) -> ReviewLayout {
        let tier = BoardTier.forWidth(width)
        switch tier {
        case .wide: return ReviewLayout(tier: tier)
        case .roomy: return ReviewLayout(showsFrom: false, lane: 180, kind: 90, length: 90, decision: 300, tier: tier)
        case .narrow: return ReviewLayout(showsKind: false, showsFrom: false, lane: 170, length: 90, decision: 300, tier: tier)
        case .tight:
            return ReviewLayout(
                showsKind: false, showsLength: false, showsFrom: false, lane: 150, decision: 300, tier: tier)
        }
    }
}

struct ReviewView: View {
    let store: AppStore
    let review: ReviewState
    @Environment(\.palette) private var p
    @State private var layout = ReviewLayout()
    /// GPUI `p_6`.
    nonisolated static let emptyPadding: CGFloat = 24

    var body: some View {
        VStack(spacing: 0) {
            ScrollView(.vertical) {
                VStack(alignment: .leading, spacing: 0) {
                    heading
                    tabs.padding(.top, 16)
                    laneFilter.padding(.top, 12)
                    triggerRow.padding(.top, 12)
                    notes.padding(.top, 12)
                    board.padding(.top, 20)
                }
                .padding(.horizontal, layout.tier.inset)
                .padding(.top, 20)
                .padding(.bottom, 32)
                .frame(maxWidth: .infinity)
            }
            .overlay(alignment: .bottom) {
                LinearGradient(
                    colors: [Color(hex: p.ground).opacity(0), Color(hex: p.ground)],
                    startPoint: .top, endPoint: .bottom
                )
                .frame(height: 16)
                .allowsHitTesting(false)
            }
            HintLine(
                keys: review.hints,
                more: BannerButton(label: store.state?.nav.shortcutsLabel ?? "") { store.send(.toggleShortcuts) },
                pinned: true, inset: layout.tier.inset)
                .background(Color(hex: p.ground))
        }
        .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { layout = ReviewLayout.forWidth($0) }
        .accessibilityIdentifier("screen-review")
    }

    private var heading: some View {
        HStack(alignment: .firstTextBaseline, spacing: 16) {
            Text(review.heading).ty(Ty.board).foregroundStyle(Color(hex: p.text))
            Text(review.pendingLine).ty(Ty.body.with(size: 14, line: 20)).monospacedDigit()
                .foregroundStyle(Color(hex: p.muted))
            Spacer(minLength: 0)
        }
    }

    private var tabs: some View {
        HStack(spacing: 16) {
            SegTrack {
                Segment(
                    label: review.suggestionsTabLabel, active: review.tab == .suggestions,
                    id: "review-tab-suggestions"
                ) { store.send(.reviewTab(.suggestions)) }
                Segment(
                    label: review.verdictsTabLabel, active: review.tab == .verdicts,
                    id: "review-tab-verdicts"
                ) { store.send(.reviewTab(.verdicts)) }
            }
            Spacer(minLength: 0)
        }
    }

    /// One quiet line of lane chips, as on the Bench.
    private var laneFilter: some View {
        Wrap(spacing: 4, lineSpacing: 4) {
            ForEach(Array(review.filters.enumerated()), id: \.offset) { index, filter in
                Pressable(id: "review-filter-\(index)") {
                    // The "All" segment carries an empty value: no lane filter.
                    store.send(.reviewSection(filter.value.isEmpty ? nil : Uid(raw: filter.value)))
                } content: {
                    LaneChipFace(focus: false, chosen: filter.active) {
                        HStack(spacing: 6) {
                            LaneSwatch(index: filter.colour)
                            Text(filter.label)
                        }
                    }
                }
                .focusEffectDisabled()
                .accessibilityAddTraits(filter.active ? .isSelected : [])
            }
        }
    }

    private var triggerRow: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 8) {
                Text(reviewTriggerCaption(review)).ty(Ty.body.with(size: 14, line: 20))
                    .foregroundStyle(Color(hex: p.muted))
                if review.trigger != nil {
                    QuietChip(label: review.refreshLabel, id: "review-refresh") {
                        store.send(.reviewTrigger(.refresh))
                    }
                    QuietChip(label: review.auditLabel, id: "review-audit") {
                        store.send(.reviewTrigger(.audit))
                    }
                }
            }
            if let explanation = review.trigger?.explanation {
                Text(explanation).ty(Ty.meta).foregroundStyle(Color(hex: p.muted))
            }
        }
    }

    @ViewBuilder private var notes: some View {
        let hasNote = review.error != nil || review.notice != nil || review.run != nil
        if hasNote {
            VStack(spacing: 8) {
                if let error = review.error {
                    BoardNote(ink: p.danger) { Text(error).ty(Ty.meta) }
                }
                if let notice = review.notice {
                    BoardNote(ink: ReviewStyle.noticeInk(review.noticeTone, p)) { Text(notice).ty(Ty.meta) }
                }
                if let run = review.run { runNote(run) }
            }
        }
    }

    private func runNote(_ run: RunState) -> some View {
        let ink: UInt32 = switch run.tone {
        case .running: p.text
        case .finished: p.success
        case .failed: p.danger
        }
        return BoardNote {
            VStack(alignment: .leading, spacing: 8) {
                Text(run.message).ty(Ty.body.with(size: 14, line: 20)).foregroundStyle(Color(hex: ink))
                if let log = run.logTail {
                    Text(log).ty(Ty.body.with(size: 14, line: 20))
                        .foregroundStyle(Color(hex: p.muted))
                        .padding(8)
                        .frame(maxWidth: .infinity, maxHeight: 128, alignment: .topLeading)
                        .clipped()
                        .background(RoundedRectangle(cornerRadius: Radius.sm).fill(Color(hex: p.inset1)))
                }
            }
        }
    }

    // MARK: Board

    private var board: some View {
        let cards = reviewCards(review)
        return LazyVStack(spacing: 0) {
            BoardRule()
            columnHeads
            BoardRule()
            if cards.isEmpty, let empty = review.emptyMessage {
                Text(empty).ty(Ty.body).foregroundStyle(Color(hex: p.muted))
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, 16).padding(.vertical, Self.emptyPadding)
                BoardRule()
            }
            ForEach(cards) { card in
                VStack(spacing: 0) {
                    ReviewRow(store: store, review: review, card: card, layout: layout)
                    BoardRule()
                }
            }
        }
        .accessibilityElement(children: .contain)
    }

    private var columnHeads: some View {
        HStack(spacing: 0) {
            BoardHead(label: review.columns.title)
            BoardHead(label: review.columns.lane, width: layout.lane)
            if layout.showsKind { BoardHead(label: review.columns.kind, width: layout.kind) }
            if layout.showsLength, let length = review.columns.length { BoardHead(label: length, width: layout.length) }
            if layout.showsFrom { BoardHead(label: review.columns.from, width: layout.from) }
            BoardHead(label: review.columns.decision, width: layout.decision, trailing: true)
        }
        .frame(height: 36)
    }
}

private struct ReviewRow: View {
    let store: AppStore
    let review: ReviewState
    let card: ReviewCardModel
    let layout: ReviewLayout
    @Environment(\.palette) private var p
    @State private var hover = false

    var body: some View {
        HStack(alignment: .top, spacing: 0) {
            titleCell
            laneCell
            if layout.showsKind {
                if let medium = card.medium {
                    KindCellIcon(medium: medium, label: card.kind)
                        .foregroundStyle(Color(hex: p.secondary))
                        .padding(.horizontal, 16).padding(.vertical, 16)
                        .frame(width: layout.kind, alignment: .leading)
                } else {
                    cell(card.kind, width: layout.kind, ink: p.secondary, weight: 500)
                }
            }
            if layout.showsLength, review.columns.length != nil {
                cell(card.length ?? "", width: layout.length, ink: p.secondary)
            }
            if layout.showsFrom { cell(card.from, width: layout.from, ink: p.muted) }
            decisionCell
                .padding(.horizontal, 16)
                .frame(width: layout.decision, alignment: .trailing)
                .padding(.vertical, 10)
        }
        .frame(minHeight: 64)
        .modifier(BoardSelectionBackground(selected: card.selected, hover: hover))
        .contentShape(Rectangle())
        .onHover { hover = $0 }
        .onTapGesture { store.send(.selectReview(target: card.target)) }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("review-card-\(card.id)")
    }

    /// The lane's name with its line-colour swatch before it.
    private var laneCell: some View {
        HStack(spacing: 6) {
            LaneSwatch(index: card.laneColour)
            Text(card.lane).ty(Ty.body.with(size: 14, line: 20, weight: 400)).lineLimit(1)
                .foregroundStyle(Color(hex: p.secondary))
        }
        .padding(.horizontal, 16).padding(.vertical, 14)
        .frame(width: layout.lane, alignment: .leading)
    }

    private func cell(_ text: String, width: CGFloat, ink: UInt32, weight: Int = 400) -> some View {
        Text(text).ty(Ty.body.with(size: 14, line: 20, weight: weight)).lineLimit(1)
            .monospacedDigit()
            .foregroundStyle(Color(hex: ink))
            .padding(.horizontal, 16).padding(.vertical, 14)
            .frame(width: width, alignment: .leading)
    }

    private var titleCell: some View {
        VStack(alignment: .leading, spacing: 3) {
            Text(card.title.noHyphenBreak).ty(Ty.body.with(size: 16, line: 22, weight: 500))
                .foregroundStyle(Color(hex: p.text))
                .lineLimit(2)
            Text(card.body).ty(Ty.meta.with(size: 13, line: 18, weight: 400))
                .foregroundStyle(Color(hex: p.muted))
                .lineLimit(2)
            ForEach(Array(card.links.enumerated()), id: \.offset) { index, link in
                HStack(spacing: 8) {
                    QuietChip(label: review.openLabel, id: "review-\(card.id)-link-\(index)") {
                        store.send(.openLink(link.url))
                    }
                    Text(link.text).ty(Ty.meta.with(size: 12, line: 16, weight: 400))
                        .foregroundStyle(Color(hex: p.muted))
                        .lineLimit(1).truncationMode(.middle)
                }
                .padding(.top, 2)
            }
            if let confirm = card.confirmLine {
                Text(confirm).ty(Ty.meta.with(size: 12, line: 16, weight: 600))
                    .foregroundStyle(Color(hex: p.danger))
            }
        }
        .padding(.horizontal, 16).padding(.vertical, 12)
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    /// Unselected rows: quiet words. The selected row: the keys, with accept the one filled chip.
    private var decisionCell: some View {
        HStack(spacing: 6) {
            if card.selected {
                ActionChip(
                    hint: card.reject, label: card.rejectLabel, keyOnly: layout.tier.keyOnlyActions,
                    id: "review-reject-\(card.id)"
                ) { store.send(.reviewReject(target: card.target)) }
                FilledChip(
                    hint: card.accept, label: card.acceptLabel,
                    keyOnly: layout.tier.keyOnlyActions && !card.destructive,
                    id: "review-accept-\(card.id)"
                ) { store.send(.reviewAccept(target: card.target)) }
            } else {
                QuietChip(label: card.rejectLabel, id: "review-reject-\(card.id)") {
                    store.send(.reviewReject(target: card.target))
                }
                QuietChip(label: card.acceptLabel, id: "review-accept-\(card.id)") {
                    store.send(.reviewAccept(target: card.target))
                }
            }
        }
        .fixedSize()
    }
}
