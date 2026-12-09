import Foundation

/// Paths inside the App Group container shared by the app, the share extension and the widget.
public enum AppGroup {
    public static let identifier = "group.dev.lestuds.Lestuds"

    /// The shared container, or the app's own Application Support folder when the
    /// build has no App Group entitlement (unsigned simulator builds).
    public static var root: URL {
        if let url = FileManager.default.containerURL(forSecurityApplicationGroupIdentifier: identifier) {
            return url
        }
        return URL.applicationSupportDirectory.appending(path: "lestuds-shared", directoryHint: .isDirectory)
    }
}
