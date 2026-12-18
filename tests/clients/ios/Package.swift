// swift-tools-version: 5.9
import PackageDescription

let tracker = Target.Dependency.product(name: "SnowplowTracker", package: "snowplow-ios-tracker")
let package = Package(
    name: "OpenTPConsumer",
    platforms: [.macOS(.v13), .iOS(.v16)],
    products: [
        .library(name: "OpenTPConsumer", targets: ["SelfClient", "StructuredClient", "ConvertClient", "GenericClient", "BareClient", "WebClient", "LimitsClient"])
    ],
    dependencies: [
        // Snowplow iOS 6.5.0
        .package(url: "https://github.com/snowplow/snowplow-ios-tracker.git",
                 revision: "60a2c3812c3b7c72e5c3b9c3fbc6f025bdbe5f9e")
    ],
    targets: [
        .target(name: "SelfClient", dependencies: [tracker]),
        .target(name: "StructuredClient", dependencies: [tracker]),
        .target(name: "ConvertClient", dependencies: [tracker]),
        .target(name: "GenericClient"),
        .target(name: "BareClient"),
        .target(name: "WebClient"),
        .target(name: "LimitsClient"),
        .testTarget(
            name: "ConsumerTests",
            dependencies: [tracker, "SelfClient", "StructuredClient", "ConvertClient", "GenericClient", "BareClient", "WebClient", "LimitsClient"],
            resources: [.copy("expected.json")]
        )
    ]
)
