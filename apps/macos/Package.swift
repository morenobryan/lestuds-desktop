// swift-tools-version: 6.2
// The SwiftUI front end. Build the Rust staticlib first: `cargo build -p lestuds-ffi`
// (`just swift` does). LESTUDS_FFI_LIB_DIR overrides where liblestuds_ffi.a is found.
import PackageDescription

let ffiDir = Context.environment["LESTUDS_FFI_LIB_DIR"] ?? "../../target/debug"

let package = Package(
    name: "Lestuds",
    platforms: [.macOS(.v26)],
    products: [
        .executable(name: "Lestuds", targets: ["Lestuds"]),
    ],
    targets: [
        .target(name: "CLestuds"),
        .target(
            name: "LestudsKit",
            dependencies: ["CLestuds"],
            resources: [.copy("Resources/Fonts"), .copy("Resources/Icons")],
            swiftSettings: [.treatAllWarnings(as: .error)],
            linkerSettings: [
                .unsafeFlags(["-L\(ffiDir)"]),
                .linkedLibrary("lestuds_ffi"),
                // Rust's native-static-libs for lestuds-ffi (Task 6 report).
                .linkedLibrary("iconv"),
                .linkedLibrary("System"),
                .linkedLibrary("c"),
                .linkedLibrary("m"),
            ]
        ),
        .executableTarget(
            name: "Lestuds",
            dependencies: ["LestudsKit"],
            swiftSettings: [.treatAllWarnings(as: .error)]
        ),
        .testTarget(
            name: "LestudsKitTests",
            dependencies: ["LestudsKit"],
            resources: [.copy("Fixtures")],
            swiftSettings: [.treatAllWarnings(as: .error)]
        ),
    ],
    swiftLanguageModes: [.v6]
)
