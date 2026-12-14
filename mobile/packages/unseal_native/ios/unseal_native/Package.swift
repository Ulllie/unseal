// swift-tools-version: 5.9
import PackageDescription

let package = Package(
    name: "unseal_native",
    platforms: [.iOS("17.0")],
    products: [.library(name: "unseal-native", targets: ["unseal_native"])],
    dependencies: [
        .package(name: "FlutterFramework", path: "../FlutterFramework"),
        .package(path: "UnsealKit"),
    ],
    targets: [
        .target(name: "unseal_native", dependencies: [
            .product(name: "FlutterFramework", package: "FlutterFramework"),
            .product(name: "UnsealKit", package: "UnsealKit"),
        ], resources: [.process("PrivacyInfo.xcprivacy")]),
    ]
)
