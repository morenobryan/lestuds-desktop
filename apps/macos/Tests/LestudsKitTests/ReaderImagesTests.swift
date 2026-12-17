import AppKit
import Testing

@testable import LestudsKit

@Suite struct ReaderImagesTests {
    @Test func picturesAreFetchedOverHttpsOnly() {
        #expect(ReaderImages.address("https://a.test/i.png")?.absoluteString == "https://a.test/i.png")
        #expect(ReaderImages.address("http://a.test/i.png")?.absoluteString == "https://a.test/i.png")
        #expect(ReaderImages.address("http://127.0.0.1:8765/v1/items") == nil)
        #expect(ReaderImages.address("file:///etc/passwd") == nil)
        #expect(ReaderImages.address("data:image/png;base64,AA") == nil)
        // Substack addresses carry commas, a dollar sign and an encoded address.
        let substack = "https://substackcdn.com/image/fetch/$s_!6c7Z!,w_1456,c_limit/https%3A%2F%2Fs3.test%2Fa.png"
        #expect(ReaderImages.address(substack)?.absoluteString == substack)
    }

    private func png(_ width: Int, _ height: Int) throws -> Data {
        let rep = try #require(NSBitmapImageRep(
            bitmapDataPlanes: nil, pixelsWide: width, pixelsHigh: height, bitsPerSample: 8,
            samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB,
            bytesPerRow: 0, bitsPerPixel: 0))
        return try #require(rep.representation(using: .png, properties: [:]))
    }

    @Test func decodingReadsRasterAndSvgAndRejectsTheRest() async throws {
        #expect(await ReaderImages.decode(try png(3000, 1500))?.size == NSSize(width: 2400, height: 1200))
        #expect(await ReaderImages.decode(try png(60, 30))?.size == NSSize(width: 60, height: 30))

        let svg = #"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><rect width="40" height="20"/></svg>"#
        #expect(await ReaderImages.decode(Data(svg.utf8))?.size == NSSize(width: 40, height: 20))
        #expect(await ReaderImages.decode(Data("<html></html>".utf8)) == nil)
    }

    @Test @MainActor func spaceIsReservedOnlyForACompleteSize() {
        #expect(ReaderPicture.declaredSize(width: 640, height: 480) == CGSize(width: 640, height: 480))
        #expect(ReaderPicture.declaredSize(width: 640, height: nil) == nil)
        #expect(ReaderPicture.declaredSize(width: 0, height: 480) == nil)
    }
}
