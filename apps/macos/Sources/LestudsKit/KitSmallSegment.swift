// The small segmented control (`ui::seg_track(small)` / `ui::segment(small)`): track radius
// 18, segments 30 pt tall, min 40 wide, 13/18 label.
import SwiftUI

struct SmallSegTrack<Content: View>: View {
    @ViewBuilder let content: Content
    @Environment(\.palette) private var p
    var body: some View {
        HStack(spacing: 2) { content }
            .padding(3)
            .background(RoundedRectangle(cornerRadius: 18).fill(Color(hex: p.inset0)))
    }
}

struct SmallSegment: View {
    let label: String
    let active: Bool
    var id: String?
    let action: () -> Void

    var body: some View {
        Pressable(id: id, action: action) { SmallSegmentFace(label: label, active: active) }
    }
}

private struct SmallSegmentFace: View {
    let label: String
    let active: Bool
    @Environment(\.palette) private var p
    @State private var hover = false
    var body: some View {
        Text(label).ty(Ty.label.with(size: 13, line: 18))
            .foregroundStyle(Color(hex: active || hover ? p.text : p.muted))
            .padding(.horizontal, 12)
            .frame(minWidth: 40, minHeight: 30, maxHeight: 30)
            .background {
                if active {
                    ZStack {
                        ShadowStack(elevation: .ep, corner: 15)
                        Capsule().fill(Color(hex: p.raised))
                    }
                }
            }
            .contentShape(Capsule())
            .onHover { hover = $0 }
    }
}
