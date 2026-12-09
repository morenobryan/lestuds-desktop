import LestudsCommon
import LestudsMobileKit
import SwiftUI

@main
struct LestudsApp: App {
    init() {
        Fonts.register()
    }

    var body: some Scene {
        WindowGroup {
            RootView()
        }
    }
}
