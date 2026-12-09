// swift-tools-version: 6.2
// Code both apps share. `LestudsSync` is the CloudKit side of two-way sync: it maps the
// store's sync records (crates/lestuds-store/src/sync) to CKRecords and drives CKSyncEngine.
// It has no UI and no FFI: each app supplies a `SyncStore` over its own C ABI.
// `swift test` here needs no iCloud account (the engine sits behind small protocols).
import PackageDescription

let package = Package(
    name: "LestudsShared",
    platforms: [.iOS(.v26), .macOS(.v26)],
    products: [
        .library(name: "LestudsSync", targets: ["LestudsSync"]),
    ],
    targets: [
        .target(
            name: "LestudsSync",
            swiftSettings: [.treatAllWarnings(as: .error)]
        ),
        .testTarget(
            name: "LestudsSyncTests",
            dependencies: ["LestudsSync"],
            swiftSettings: [.treatAllWarnings(as: .error)]
        ),
    ],
    swiftLanguageModes: [.v6]
)
