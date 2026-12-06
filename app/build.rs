// Tauri 빌드 + (macOS) 네이티브 터미널 Swift 라이브러리 빌드·링크
use std::{path::Path, process::Command};

fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        native_terminal();
    }
    // 앱이 만든 명령도 권한 목록(capabilities/ui.json 의 allow-native-term)에 올려야 화면이 부를 수 있다
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(tauri_build::AppManifest::new().commands(&["native_term"])))
        .expect("tauri 빌드 설정을 만들지 못했어요")
}

fn out(cmd: &mut Command) -> String {
    let o = cmd.output().unwrap_or_else(|e| panic!("{cmd:?} 를 실행하지 못했어요: {e}"));
    if !o.status.success() {
        panic!("{cmd:?} 실패:\n{}\n{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    }
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

/// native/HFTerminal (Ghostty 엔진의 터미널 뷰)을 정적 라이브러리로 빌드해 링크한다.
/// Swift 런타임(macOS 에 들어 있음)·하위 호환 라이브러리는 Swift 오브젝트의 자동 링크 정보로 붙고, 그 경로를 알려 준다
fn native_terminal() {
    let pkg = Path::new(env!("CARGO_MANIFEST_DIR")).join("../native/HFTerminal");
    for f in ["Package.swift", "Package.resolved", "Sources"] {
        println!("cargo:rerun-if-changed={}", pkg.join(f).display());
    }
    let pkg_s = pkg.to_string_lossy().to_string();
    out(Command::new("swift").args(["build", "-c", "release", "--product", "HFTerminal", "--package-path", &pkg_s]));
    let bin = out(Command::new("swift").args(["build", "-c", "release", "--show-bin-path", "--package-path", &pkg_s]));
    println!("cargo:rustc-link-search=native={bin}");
    println!("cargo:rustc-link-lib=static=HFTerminal");
    println!("cargo:rustc-link-lib=static=ghostty");
    println!("cargo:rustc-link-lib=c++");
    let sdk = out(Command::new("xcrun").args(["--sdk", "macosx", "--show-sdk-path"]));
    println!("cargo:rustc-link-search=native={sdk}/usr/lib/swift");
    let swiftc = out(Command::new("xcrun").args(["-f", "swiftc"]));
    if let Some(tc) = Path::new(&swiftc).parent().and_then(|p| p.parent()) {
        println!("cargo:rustc-link-search=native={}", tc.join("lib/swift/macosx").display());
    }
    println!("cargo:rustc-link-search=native=/usr/lib/swift");
    println!("cargo:rustc-link-arg=-Wl,-rpath,/usr/lib/swift");
    for fw in ["AppKit", "Foundation", "Metal", "QuartzCore", "CoreText", "CoreGraphics", "CoreVideo", "IOSurface", "Carbon", "UniformTypeIdentifiers", "IOKit"] {
        println!("cargo:rustc-link-lib=framework={fw}");
    }
}
