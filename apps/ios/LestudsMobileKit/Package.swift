// swift-tools-version: 6.2
// The iPhone app's code. `LestudsCommon` has no Rust dependency, so the share
// extension and the widget can link it. `LestudsMobileKit` is the app itself.
import PackageDescription

let package = Package(
    name: "LestudsMobileKit",
    platforms: [.iOS(.v26)],
    products: [
        .library(name: "LestudsCommon", targets: ["LestudsCommon"]),
        .library(name: "LestudsMobileKit", targets: ["LestudsMobileKit"]),
    ],
    targets: [
        .target(
            name: "LestudsCommon",
            swiftSettings: [.treatAllWarnings(as: .error)]
        ),
        .target(
            name: "LestudsMobileKit",
            dependencies: ["LestudsCommon"],
            swiftSettings: [.treatAllWarnings(as: .error)]
        ),
        .testTarget(
            name: "LestudsMobileKitTests",
            dependencies: ["LestudsMobileKit"],
            swiftSettings: [.treatAllWarnings(as: .error)]
        ),
    ],
    swiftLanguageModes: [.v6]
)
