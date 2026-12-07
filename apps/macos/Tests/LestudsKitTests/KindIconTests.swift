import AppKit
import Testing

@testable import LestudsKit

@MainActor
struct KindIconTests {
    @Test func everyKindHasABundledTemplateIcon() {
        for medium in [Medium.article, .paper, .video, .book, .project, .course, .podcast] {
            let image = KindIcons.image(medium)
            #expect(image != nil, "missing icon for \(medium)")
            #expect(image?.isTemplate == true)
        }
    }

    @Test func kindsUseDistinctIcons() {
        let names = [Medium.article, .paper, .video, .book, .project, .course, .podcast].map(\.tablerIcon)
        #expect(Set(names).count == names.count)
    }
}
