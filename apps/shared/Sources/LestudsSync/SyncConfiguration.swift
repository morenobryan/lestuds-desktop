// Whether this build may use CloudKit at all (R5). The Info.plist key `LestudsCloudContainer`
// names the container. Empty, missing, or an unexpanded build setting ("$(LESTUDS_CLOUD_CONTAINER)")
// means no container: sync stays off, the app works offline, and CloudKit is never touched.
import Foundation

public struct SyncConfiguration: Sendable, Equatable {
    public static let infoPlistKey = "LestudsCloudContainer"

    /// The CloudKit container identifier, or nil when this build has none.
    public let containerIdentifier: String?

    public var isConfigured: Bool { containerIdentifier != nil }

    public init(containerIdentifier: String?) {
        let trimmed = containerIdentifier?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        self.containerIdentifier = trimmed.isEmpty || trimmed.hasPrefix("$(") ? nil : trimmed
    }

    /// No container.
    public static let unconfigured = SyncConfiguration(containerIdentifier: nil)

    /// Read the key from an Info.plist dictionary.
    public init(infoDictionary: [String: Any]?) {
        self.init(containerIdentifier: infoDictionary?[Self.infoPlistKey] as? String)
    }

    /// Read the key from a bundle (the app's, by default).
    public init(bundle: Bundle = .main) {
        self.init(infoDictionary: bundle.infoDictionary)
    }
}
