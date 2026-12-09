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

/// Installed with `@UIApplicationDelegateAdaptor`. The only thing it does is register for
/// remote notifications when the build has a CloudKit container.
@MainActor
public final class LestudsAppDelegate: NSObject, UIApplicationDelegate {
    public func application(
        _ application: UIApplication, didFinishLaunchingWithOptions launchOptions: [UIApplication.LaunchOptionsKey: Any]? = nil
    ) -> Bool {
        if RemoteNotifications.shouldRegister(SyncConfiguration(bundle: .main)) {
            application.registerForRemoteNotifications()
        }
        return true
    }
}
