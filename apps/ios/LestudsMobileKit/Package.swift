// swift-tools-version: 6.2
// The iPhone app's code. `LestudsCommon` has no Rust dependency, so the share
// extension and the widget can link it. `LestudsMobileKit` is the app itself.
// Build the Rust library first: `just ios-ffi` (scripts/build-ios-ffi.sh).
import PackageDescription

let package = Package(
    name: "LestudsMobileKit",
    platforms: [.iOS(.v26)],
    products: [
        .library(name: "LestudsCommon", targets: ["LestudsCommon"]),
        .library(name: "LestudsMobileKit", targets: ["LestudsMobileKit"]),
    ],
    dependencies: [
        .package(path: "../../shared"),
    ],
    targets: [
        .binaryTarget(
            name: "LestudsMobileFFI",
            path: "../../../target/ios/LestudsMobileFFI.xcframework"
        ),
        .target(
            name: "LestudsCommon",
            resources: [.copy("Resources/Fonts"), .copy("Resources/Icons")],
            swiftSettings: [.treatAllWarnings(as: .error)]
        ),
        .target(
            name: "LestudsMobileKit",
            dependencies: [
                "LestudsCommon", "LestudsMobileFFI",
                .product(name: "LestudsSync", package: "shared"),
            ],
            swiftSettings: [.treatAllWarnings(as: .error)]
        ),
        .testTarget(
            name: "LestudsMobileKitTests",
            dependencies: [
                "LestudsMobileKit", "LestudsCommon",
                .product(name: "LestudsSync", package: "shared"),
            ],
            resources: [.copy("Fixtures")],
            swiftSettings: [.treatAllWarnings(as: .error)]
        ),
    ],
    swiftLanguageModes: [.v6]
)
