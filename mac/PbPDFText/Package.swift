// swift-tools-version:5.10
import PackageDescription

let package = Package(
    name: "PbPDFText",
    platforms: [.macOS(.v14)],
    products: [.library(name: "PbPDFText", targets: ["PbPDFText"])],
    targets: [
        .target(name: "PbPDFText"),
        .testTarget(name: "PbPDFTextTests", dependencies: ["PbPDFText"]),
    ]
)
