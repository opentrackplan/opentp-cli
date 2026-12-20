// swift-tools-version: 5.9
import PackageDescription

let package = Package(
    name: "OpenTPFirebase",
    platforms: [.iOS(.v16)],
    products: [.library(name: "OpenTPFirebase", targets: ["OrchardClient"])],
    dependencies: [
        // Firebase Apple SDK 12.7.0
        .package(url: "https://github.com/firebase/firebase-ios-sdk.git",
                 revision: "45210bd1ea695779e6de016ab00fea8c0b7eb2ef")
    ],
    targets: [
        .target(name: "OrchardClient", dependencies: [
            .product(name: "FirebaseAnalytics", package: "firebase-ios-sdk")
        ]),
        .testTarget(name: "OrchardTests", dependencies: ["OrchardClient"],
                    resources: [.copy("expected.json")])
    ]
)
