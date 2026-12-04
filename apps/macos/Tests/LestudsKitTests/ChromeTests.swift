import Testing

@testable import LestudsKit

@Suite struct ChromeTests {
    @Test func windowedInsetClearsTheTrafficLights() {
        #expect(Chrome.leadingInset(fullscreen: false) == Chrome.windowedInset)
        #expect(Chrome.leadingInset(fullscreen: false) > Chrome.lightX + 54)
    }

    @Test func fullscreenCollapsesTheInset() {
        #expect(Chrome.leadingInset(fullscreen: true) == Chrome.fullscreenInset)
        #expect(Chrome.fullscreenInset < Chrome.windowedInset)
    }
}
