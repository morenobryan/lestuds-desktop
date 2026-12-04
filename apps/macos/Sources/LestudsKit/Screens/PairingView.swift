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
            Overlay {
                VStack(alignment: .leading, spacing: 12) {
                    HStack {
                        Text("Connect browser extension").ty(Ty.section.with(size: 22, line: 28))
                        Spacer(minLength: 8)
                        if !pairing.busy {
                            PillButton(label: "×", id: "pair-close") { store.send(.pairingDeny) }
                        }
                    }
                    Text(pairing.clientLine).ty(Ty.body)
                    Text("Only allow this if you started the pairing from that extension.")
                        .ty(Ty.meta).foregroundStyle(Color(hex: p.muted))
                    Text(pairing.origin).ty(Ty.meta)
                        .foregroundStyle(Color(hex: p.starText))
                        .padding(.horizontal, 12).padding(.vertical, 8)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .background(RoundedRectangle(cornerRadius: Radius.sm).fill(Color(hex: p.inset1)))
                        .accessibilityIdentifier("pair-origin")
                    if let notice = pairing.notice { Banner(tone: .error, text: notice) }
                    if pairing.busy {
                        Text("Waiting for Lestuds…").ty(Ty.meta).foregroundStyle(Color(hex: p.muted))
                    } else {
                        HStack(spacing: 8) {
                            Spacer(minLength: 0)
                            PillButton(label: "Deny", id: "pair-deny") { store.send(.pairingDeny) }
                            PillButton(label: "Allow", kind: .primary, id: "pair-allow") {
                                store.send(.pairingAllow)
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
