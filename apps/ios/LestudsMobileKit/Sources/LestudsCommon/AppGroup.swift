import Foundation

/// Paths inside the App Group container shared by the app, the share extension and the widget.
///
/// The container holds only what the extensions read or write: `captures/` and `widget.json`.
/// The database lives in the app's private Application Support folder, because a database lock
/// inside a shared container gets the app killed when iOS suspends it (0xdead10cc).
public enum AppGroup {
    public static let identifier = "group.dev.lestuds.Lestuds"

    /// The shared container, or nil when this build has no App Group entitlement (an unsigned
    /// build). Every process must treat nil as "not set up": falling back to its own sandbox
    /// would let the extension report "Saved" for a capture the app can never see. Only the app
    /// substitutes a folder of its own, for development builds (`AppModel.defaultShared`).
    public static var root: URL? {
        FileManager.default.containerURL(forSecurityApplicationGroupIdentifier: identifier)
    }
}

/// The App Group container is missing from this build.
public struct AppGroupUnavailable: Error, LocalizedError, Sendable {
    public init() {}
    public var errorDescription: String? { "Lestuds can't reach its shared folder. This build isn't signed with the App Group." }
}
