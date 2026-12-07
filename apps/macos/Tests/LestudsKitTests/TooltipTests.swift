// Icon-only controls name themselves with a quick tooltip: 200 ms, under the control, inside
// the window.
import CoreGraphics
import Testing

@testable import LestudsKit

@Suite struct TooltipTests {
    @Test func showsAfterTwoHundredMilliseconds() {
        #expect(tooltipDelay == .milliseconds(200))
    }

    @Test func centresUnderTheControl() {
        let control = CGRect(x: 100, y: 10, width: 28, height: 28)
        #expect(TooltipLayer.originX(controlMidX: control.midX, width: 60, container: 800) == 84)
        #expect(TooltipLayer.originY(control: control, height: 26, container: 600) == 44)
    }

    @Test func staysInsideTheWindowSides() {
        #expect(TooltipLayer.originX(controlMidX: 10, width: 80, container: 800) == 6)
        #expect(TooltipLayer.originX(controlMidX: 795, width: 80, container: 800) == 714)
    }

    @Test func flipsAboveWhenThereIsNoRoomBelow() {
        let control = CGRect(x: 100, y: 570, width: 28, height: 28)
        #expect(TooltipLayer.originY(control: control, height: 26, container: 600) == 538)
    }
}
