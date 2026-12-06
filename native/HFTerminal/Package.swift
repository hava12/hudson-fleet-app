// swift-tools-version: 6.2
// 앱 안 네이티브 터미널 화면: Ghostty 엔진(libghostty, GhosttyTerminal 패키지)으로 그린다.
// HFTerminal 은 Tauri 앱(Rust)이 C 함수로 부르는 정적 라이브러리, hfterm-bench 는 속도를 재는 시험 프로그램
import PackageDescription

let package = Package(
    name: "HFTerminal",
    platforms: [.macOS(.v13)],
    products: [
        .library(name: "HFTerminal", type: .static, targets: ["HFTerminal"]),
        .executable(name: "hfterm-bench", targets: ["hfterm-bench"]),
    ],
    dependencies: [
        .package(url: "https://github.com/Lakr233/libghostty-spm.git", from: "2.2.0"),
    ],
    targets: [
        .target(name: "HFTerminal", dependencies: [.product(name: "GhosttyTerminal", package: "libghostty-spm")]),
        .executableTarget(name: "hfterm-bench", dependencies: [.product(name: "GhosttyTerminal", package: "libghostty-spm")]),
    ],
    swiftLanguageModes: [.v5]
)
