// swift-tools-version: 6.0
import PackageDescription

let package = Package(
    name: "ProactiveKit",
    platforms: [.iOS(.v17), .macOS(.v14)],
    products: [
        .library(name: "ProactiveDomain", targets: ["ProactiveDomain"])
    ],
    targets: [
        .target(name: "ProactiveDomain"),
        .testTarget(name: "ProactiveDomainTests", dependencies: ["ProactiveDomain"])
    ]
)
