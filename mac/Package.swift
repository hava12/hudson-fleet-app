// swift-tools-version: 6.2
// hudson-fleet 맥 네이티브 앱 (SwiftUI). 서버는 지금 Rust 서버(hudson-fleet serve)를 그대로 쓰고, 터미널은 Ghostty 엔진으로 그린다.
// 빌드·묶기: mac/build.sh → mac/build/hudson-fleet 베타.app
import PackageDescription

let package = Package(
    name: "HudsonFleetMac",
    platforms: [.macOS(.v14)],
    products: [
        .executable(name: "HudsonFleet", targets: ["HudsonFleet"]),
    ],
    dependencies: [
        .package(url: "https://github.com/Lakr233/libghostty-spm.git", from: "2.2.0"),
    ],
    targets: [
        .executableTarget(name: "HudsonFleet", dependencies: [.product(name: "GhosttyTerminal", package: "libghostty-spm")]),
    ],
    swiftLanguageModes: [.v5]
)
