import Foundation
import Testing
@testable import LestudsMobileKit

@MainActor @Test func rootViewBuilds() {
    _ = RootView(model: AppModel(home: URL.temporaryDirectory, shared: URL.temporaryDirectory))
}
