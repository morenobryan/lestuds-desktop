import Foundation

/// One link the share extension hands to the app: a JSON file in `captures/` of the App Group
/// container. The extension never opens SQLite; the app takes these in when it becomes active.
public struct CaptureFile: Codable, Equatable, Sendable {
    public var url: String
    public var title: String?
    public var capturedAt: Date

    public init(url: String, title: String? = nil, capturedAt: Date = .now) {
        self.url = url
        self.title = title
        self.capturedAt = capturedAt
    }

    /// The folder the app ingests from.
    public static func directory(in home: URL) -> URL {
        home.appending(path: "captures", directoryHint: .isDirectory)
    }

    /// Write the capture under a temporary name, then rename it to `*.json` so a reader never
    /// sees half a file. Returns the final file.
    @discardableResult
    public func write(in home: URL) throws -> URL {
        let directory = Self.directory(in: home)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        let name = UUID().uuidString.lowercased()
        let temporary = directory.appending(path: "\(name).tmp")
        let final = directory.appending(path: "\(name).json")
        let encoder = JSONEncoder()
        encoder.dateEncodingStrategy = .iso8601
        try encoder.encode(self).write(to: temporary, options: .atomic)
        try FileManager.default.moveItem(at: temporary, to: final)
        return final
    }

    /// Write into the App Group container; throws `AppGroupUnavailable` in a build without one.
    @discardableResult
    public func writeToAppGroup() throws -> URL {
        guard let root = AppGroup.root else { throw AppGroupUnavailable() }
        return try write(in: root)
    }

    /// The first web address in text a person shared (a URL attachment is the common case; a
    /// shared page often arrives as plain text with the link inside).
    public static func firstWebURL(in text: String) -> URL? {
        let detector = try? NSDataDetector(types: NSTextCheckingResult.CheckingType.link.rawValue)
        let range = NSRange(text.startIndex..., in: text)
        for match in detector?.matches(in: text, range: range) ?? [] {
            if let url = match.url, let scheme = url.scheme?.lowercased(), scheme == "http" || scheme == "https" {
                return url
            }
        }
        return nil
    }
}
