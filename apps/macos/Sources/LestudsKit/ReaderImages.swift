// Loads the pictures in an article: off the main thread, without cookies, kept on disk so an
// article read once still has them offline.
import AppKit
import ImageIO

@MainActor
final class ReaderImages {
    static let shared = ReaderImages()

    /// Larger files are not pictures worth drawing in a text column.
    nonisolated static let maxBytes = 30 * 1024 * 1024
    /// Decoded pixels on the longer side: the widest column at 2x, with room to spare.
    nonisolated static let maxPixels = 2400

    private let decoded = NSCache<NSURL, NSImage>()
    private let session: URLSession

    init(configuration: URLSessionConfiguration = ReaderImages.configuration()) {
        session = URLSession(configuration: configuration)
        decoded.totalCostLimit = 256 * 1024 * 1024
    }

    nonisolated static func configuration() -> URLSessionConfiguration {
        let configuration = URLSessionConfiguration.default
        configuration.httpCookieStorage = nil
        configuration.httpShouldSetCookies = false
        configuration.urlCredentialStorage = nil
        configuration.timeoutIntervalForRequest = 20
        configuration.requestCachePolicy = .returnCacheDataElseLoad
        configuration.urlCache = URLCache(
            memoryCapacity: 0, diskCapacity: 512 * 1024 * 1024,
            directory: URL.cachesDirectory
                .appending(path: Bundle.main.bundleIdentifier ?? "dev.lestuds.Lestuds")
                .appending(path: "reader-images"))
        return configuration
    }

    /// Where a picture is fetched from: https only, so plain http is upgraded.
    nonisolated static func address(_ src: String) -> URL? {
        guard var parts = URLComponents(string: src), parts.host?.isEmpty == false else { return nil }
        switch parts.scheme?.lowercased() {
        case "https": break
        case "http" where parts.port == nil: parts.scheme = "https"
        default: return nil
        }
        return parts.url
    }

    /// The picture if it is already decoded, so a block scrolled back into view does not flash.
    func cached(_ url: URL) -> NSImage? { decoded.object(forKey: url as NSURL) }

    /// The picture, or nil when it cannot be fetched or drawn.
    func load(_ url: URL) async -> NSImage? {
        if let hit = cached(url) { return hit }
        guard let (data, response) = try? await session.data(from: url),
            (response as? HTTPURLResponse).map({ (200..<300).contains($0.statusCode) }) ?? true,
            data.count <= Self.maxBytes,
            let image = await Self.decode(data)
        else { return nil }
        decoded.setObject(image, forKey: url as NSURL, cost: Int(image.size.width * image.size.height) * 4)
        return image
    }

    /// Decode off the main thread, scaled down to what a column can show. ImageIO reads every
    /// raster format; AppKit covers SVG.
    @concurrent
    nonisolated static func decode(_ data: Data) async -> NSImage? {
        if let source = CGImageSourceCreateWithData(data as CFData, nil),
            let image = CGImageSourceCreateThumbnailAtIndex(
                source, 0,
                [
                    kCGImageSourceCreateThumbnailFromImageAlways: true,
                    kCGImageSourceCreateThumbnailWithTransform: true,
                    kCGImageSourceShouldCacheImmediately: true,
                    kCGImageSourceThumbnailMaxPixelSize: maxPixels,
                ] as CFDictionary)
        {
            return NSImage(cgImage: image, size: NSSize(width: image.width, height: image.height))
        }
        guard let image = NSImage(data: data), image.size.width > 0, image.size.height > 0 else {
            return nil
        }
        return image
    }
}
