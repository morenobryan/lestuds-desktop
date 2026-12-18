import LestudsCommon
import LestudsMobileKit
import SwiftUI

@main
struct LestudsApp: App {
    @UIApplicationDelegateAdaptor(LestudsAppDelegate.self) private var delegate

    init() {
        Fonts.register()
    }

    var body: some Scene {
        WindowGroup {
            RootView(model: delegate.model)
        }
    }
}
