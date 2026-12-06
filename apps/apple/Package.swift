// swift-tools-version: 5.9
import PackageDescription

let package = Package(
    name: "Alting",
    platforms: [
        .macOS(.v14),
        .iOS(.v17),
    ],
    products: [
        .library(
            name: "AltingKit",
            targets: ["AltingKit"]
        ),
        .executable(
            name: "AltingMac",
            targets: ["AltingMac"]
        ),
        .executable(
            name: "AltingIOS",
            targets: ["AltingIOS"]
        ),
    ],
    targets: [
        .binaryTarget(
            name: "AltingCoreFFI",
            path: "Artifacts/AltingCoreFFI.xcframework"
        ),
        .target(
            name: "AltingFFI",
            dependencies: ["AltingCoreFFI"],
            path: "Sources/AltingFFI",
            linkerSettings: [
                .linkedLibrary("sqlite3"),
                .linkedFramework("Security"),
                .linkedFramework("SystemConfiguration"),
            ]
        ),
        .target(
            name: "AltingKit",
            dependencies: ["AltingFFI"],
            path: "Sources/AltingKit"
        ),
        .executableTarget(
            name: "AltingMac",
            dependencies: ["AltingKit"],
            path: "Sources/AltingMac"
        ),
        .executableTarget(
            name: "AltingIOS",
            dependencies: ["AltingKit"],
            path: "Sources/AltingIOS"
        ),
    ]
)
