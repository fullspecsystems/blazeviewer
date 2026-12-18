// swift-tools-version:5.10
import PackageDescription

let package = Package(
    name: "BlazePDFText",
    platforms: [.macOS(.v14)],
    products: [.library(name: "BlazePDFText", targets: ["BlazePDFText"])],
    targets: [
        .target(name: "BlazePDFText"),
        .testTarget(name: "BlazePDFTextTests", dependencies: ["BlazePDFText"]),
    ]
)
