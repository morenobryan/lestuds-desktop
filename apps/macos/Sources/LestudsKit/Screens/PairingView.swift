// The pairing approval prompt: a scrim and a 540 pt overlay card. All text but the
// fixed headings comes from `PairingState`.
import SwiftUI

struct PairingView: View {
    let store: AppStore
    let pairing: PairingState
    @Environment(\.palette) private var p

    var body: some View {
        ZStack {
            Color(hex: p.scrim).opacity(p.scrimAlpha)
                .contentShape(Rectangle())
                .onTapGesture {}
                .accessibilityHidden(true)
            BoardPopover(corner: Radius.lg) {
                VStack(alignment: .leading, spacing: 12) {
                    HStack {
                        Text(pairing.title).ty(Ty.board.with(size: 24, line: 30))
                        Spacer(minLength: 8)
                        if !pairing.busy {
                            IconButton(symbol: "xmark", label: pairing.denyLabel, id: "pair-close") { store.send(.pairingDeny) }
                        }
                    }
                    Text(pairing.clientLine).ty(Ty.body)
                    Text(pairing.caution)
                        .ty(Ty.meta).foregroundStyle(Color(hex: p.muted))
                    Text(pairing.expiresLine).ty(Ty.meta).foregroundStyle(Color(hex: p.muted))
                        .accessibilityIdentifier("pair-expires")
                    BoardNote {
                        Text(pairing.origin).font(.system(size: 13, design: .monospaced))
                    }
                    .accessibilityIdentifier("pair-origin")
                    if let notice = pairing.notice { Banner(tone: .error, text: notice) }
                    if pairing.busy {
                        Text(pairing.waitingLabel).ty(Ty.meta).foregroundStyle(Color(hex: p.muted))
                    } else {
                        HStack(spacing: 8) {
                            Spacer(minLength: 0)
                            QuietChip(label: pairing.denyLabel, ink: p.muted, id: "pair-deny") { store.send(.pairingDeny) }
                            if !pairing.expired {
                                PrimaryChip(label: pairing.allowLabel, id: "pair-allow") {
                                    store.send(.pairingAllow)
                                }
                            }
                        }
                    }
                }
                .foregroundStyle(Color(hex: p.text))
                .padding(24)
            }
            .frame(width: 540)
            .accessibilityIdentifier("pairing")
        }
    }
}
