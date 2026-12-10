import LestudsSync
import UIKit

/// Whether to ask iOS for silent pushes. CKSyncEngine hears about the Mac's changes through
/// them, so a build with a CloudKit container registers. A build without one never does (R5):
/// it has no push entitlement to use.
public enum RemoteNotifications {
    public static func shouldRegister(_ configuration: SyncConfiguration) -> Bool {
        configuration.isConfigured
    }
}

/// Installed with `@UIApplicationDelegateAdaptor`. It owns the app's model and opens it at
/// launch, not when a view first appears: a launch for a silent push has no scene, so the sync
/// engine that hears the Mac's changes has to exist without one. It also registers for remote
/// notifications when the build has a CloudKit container.
@MainActor
public final class LestudsAppDelegate: NSObject, UIApplicationDelegate {
    public let model = AppModel()

    public func application(
        _ application: UIApplication, didFinishLaunchingWithOptions launchOptions: [UIApplication.LaunchOptionsKey: Any]? = nil
    ) -> Bool {
        if RemoteNotifications.shouldRegister(SyncConfiguration(bundle: .main)) {
            application.registerForRemoteNotifications()
        }
        Task { await model.start() }
        return true
    }
}
