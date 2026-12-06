// Review: pending suggestions and audit verdicts (parity with review_view.rs).
// Every string comes from `ReviewState`; Swift only chooses which block to draw.
import SwiftUI

/// What the trigger row shows: the lane's command caption when `trigger` is present,
/// else the always-populated choose-a-lane copy (exactly as GPUI picked it).
func reviewTriggerCaption(_ review: ReviewState) -> String {
    review.trigger?.caption ?? review.chooseLaneCaption
}

/// One card, suggestion or verdict, flattened so a single view draws both.
struct ReviewCardModel: Identifiable {
    let id: String
    let target: ReviewTarget
    let title, meta, body: String
    let links: [LinkTargetState]
    let selected: Bool
    let acceptLabel, rejectLabel: String
    let confirmLine: String?
}

func reviewCards(_ review: ReviewState) -> [ReviewCardModel] {
    switch review.tab {
    case .suggestions:
        review.suggestions.map {
            ReviewCardModel(
                id: $0.id.raw, target: .suggestion($0.id), title: $0.title, meta: $0.meta,
                body: $0.body, links: $0.links, selected: $0.selected,
                acceptLabel: $0.acceptLabel, rejectLabel: $0.rejectLabel,
                confirmLine: $0.confirmLine)
        }
    case .verdicts:
        review.verdicts.map {
            ReviewCardModel(
                id: $0.id.raw, target: .verdict($0.id), title: $0.title, meta: $0.meta,
                body: $0.body, links: $0.links, selected: $0.selected,
                acceptLabel: $0.acceptLabel, rejectLabel: $0.rejectLabel,
                confirmLine: $0.confirmLine)
        }
    }
}

struct ReviewView: View {
    let store: AppStore
    let review: ReviewState
    @Environment(\.palette) private var p
    /// GPUI `p_6`.
    nonisolated static let emptyPadding: CGFloat = 24

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                Text(review.heading).ty(Ty.heading).foregroundStyle(Color(hex: p.text))
                tabs
                laneFilter
                triggerRow
                if let error = review.error { Banner(tone: .error, text: error) }
                if let notice = review.notice { Banner(tone: review.noticeTone, text: notice) }
                if let run = review.run { runBanner(run) }
                list
                HintLine(keys: review.hints, more: BannerButton(label: store.state?.nav.shortcutsLabel ?? "") {
                    store.send(.toggleShortcuts)
                })
            }
            .padding(.horizontal, 40)
            .padding(.vertical, 12)
            .frame(maxWidth: 1040)
            .frame(maxWidth: .infinity)
        }
        .accessibilityIdentifier("screen-review")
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
            Text(review.pendingLine).ty(Ty.meta).foregroundStyle(Color(hex: p.muted))
            Spacer(minLength: 0)
        }
    }

    private var laneFilter: some View {
        Wrap(spacing: 12, lineSpacing: 8) {
            Caps(label: review.laneCaps, colour: Color(hex: p.muted))
            SegTrack(size: .small) {
                ForEach(Array(review.filters.enumerated()), id: \.offset) { index, filter in
                    Segment(label: filter.label, active: filter.active, size: .small, id: "review-filter-\(index)") {
                        // The "All" segment carries an empty value: no lane filter.
                        store.send(.reviewSection(filter.value.isEmpty ? nil : Uid(raw: filter.value)))
                    }
                }
            }
        }
    }

    private var triggerRow: some View {
        VStack(alignment: .leading, spacing: 4) {
            triggerButtons
            if let explanation = review.trigger?.explanation {
                Text(explanation).ty(Ty.meta).foregroundStyle(Color(hex: p.muted))
            }
        }
    }

    private var triggerButtons: some View {
        HStack(spacing: 8) {
            Text(reviewTriggerCaption(review)).ty(Ty.body.with(size: 14, line: 20))
                .foregroundStyle(Color(hex: p.muted))
            if review.trigger != nil {
                TextButton(label: review.refreshLabel, id: "review-refresh") {
                    store.send(.reviewTrigger(.refresh))
                }
                TextButton(label: review.auditLabel, id: "review-audit") {
                    store.send(.reviewTrigger(.audit))
                }
            }
        }
    }

    private func runBanner(_ run: RunState) -> some View {
        let ink: UInt32 = switch run.tone {
        case .running: p.starText
        case .finished: p.success
        case .failed: p.danger
        }
        return VStack(alignment: .leading, spacing: 8) {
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
        .padding(.horizontal, 12).padding(.vertical, 8)
        .frame(maxWidth: .infinity, alignment: .leading)
        .panel()
    }

    @ViewBuilder private var list: some View {
        let cards = reviewCards(review)
        if cards.isEmpty {
            if let empty = review.emptyMessage {
                Text(empty).ty(Ty.body)
                    .foregroundStyle(Color(hex: p.muted))
                    .padding(Self.emptyPadding)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .panel()
            }
        } else {
            VStack(spacing: 8) {
                ForEach(cards) { card in cardView(card) }
            }
        }
    }

    private func cardView(_ card: ReviewCardModel) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            VStack(alignment: .leading, spacing: 4) {
                Text(card.title.noHyphenBreak).ty(Ty.title).foregroundStyle(Color(hex: p.text))
                Text(card.meta).ty(Ty.body.with(size: 14, line: 20)).foregroundStyle(Color(hex: p.muted))
                Text(card.body).ty(Ty.body.with(size: 14, line: 20)).foregroundStyle(Color(hex: p.text))
                ForEach(Array(card.links.enumerated()), id: \.offset) { index, link in
                    HStack(spacing: 8) {
                        Text(link.text).ty(Ty.body.with(size: 14, line: 20))
                            .foregroundStyle(Color(hex: p.accent))
                        TextButton(label: review.openLabel, id: "review-\(card.id)-link-\(index)") {
                            store.send(.openLink(link.url))
                        }
                    }
                }
                if let confirm = card.confirmLine {
                    Text(confirm).ty(Ty.body.with(size: 14, line: 20)).foregroundStyle(Color(hex: p.danger))
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            HStack(spacing: 8) {
                Spacer(minLength: 0)
                // The one filled pill is Accept on the card the keys act on; the rest are quiet.
                TextButton(label: card.rejectLabel, tone: .muted, id: "review-reject-\(card.id)") {
                    store.send(.reviewReject(target: card.target))
                }
                if card.selected {
                    PillButton(label: card.acceptLabel, id: "review-accept-\(card.id)") {
                        store.send(.reviewAccept(target: card.target))
                    }
                } else {
                    TextButton(label: card.acceptLabel, id: "review-accept-\(card.id)") {
                        store.send(.reviewAccept(target: card.target))
                    }
                }
            }
        }
        .padding(.horizontal, 18).padding(.vertical, 14)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(RoundedRectangle(cornerRadius: Radius.xl).fill(card.selected ? Color(hex: p.selected) : .clear))
        .background(SurfaceBackground(level: .l1, elevation: .e1, corner: Radius.xl))
        .contentShape(RoundedRectangle(cornerRadius: Radius.xl))
        .onTapGesture { store.send(.selectReview(target: card.target)) }
        .accessibilityIdentifier("review-card-\(card.id)")
    }
}
