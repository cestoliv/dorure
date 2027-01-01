// swift-tools-version: 6.0

import PackageDescription

let package = Package(
  name: "DorureKit",
  // Keep them equal to build-core.sh and project.yml.
  platforms: [.iOS(.v18), .macOS(.v15)],
  products: [
    .library(name: "DorureCore", targets: ["DorureCore"]),
    .library(name: "DorureDesign", targets: ["DorureDesign"]),
  ],
  targets: [
    // build-core.sh makes this framework and the sources of DorureCore.
    .binaryTarget(name: "DorureCoreFFI", path: "DorureCoreFFI.xcframework"),
    .target(
      name: "DorureCore",
      dependencies: ["DorureCoreFFI"],
      linkerSettings: [
        .linkedFramework("Security"),
        .linkedFramework("SystemConfiguration"),
      ]
    ),
    .target(name: "DorureDesign", resources: [.process("Resources")]),
    .testTarget(name: "DorureKitTests", dependencies: ["DorureCore", "DorureDesign"]),
  ]
)
