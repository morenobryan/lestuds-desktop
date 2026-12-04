// swift-tools-version: 6.2
// Throwaway spike: can SwiftUI reproduce the Harbor look of the GPUI desktop app?
// Build the Rust side first: `cargo build -p lestuds-swift-bridge` from the repo root.
import PackageDescription

let package = Package(
    name: "HarborSpike",
    platforms: [.macOS(.v26)],
    targets: [
        .target(name: "CLestuds"),
        .executableTarget(
            name: "HarborSpike",
            dependencies: ["CLestuds"],
            resources: [.copy("Resources/Fonts")],
            linkerSettings: [.unsafeFlags(["-L../../target/debug", "-llestuds_swift_bridge"])]
        ),
    ]
)
