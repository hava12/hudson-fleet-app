// Ghostty 엔진(GhosttyTerminal)에 큰 출력을 넣어 다 받아 해석하기까지의 시간을 잰다.
// 작은 창을 잠깐 띄우고(그려야 엔진이 돈다) 끝나면 스스로 닫힌다.
import AppKit
import GhosttyTerminal

let files = Array(CommandLine.arguments.dropFirst())
let app = NSApplication.shared
app.setActivationPolicy(.accessory)
let window = NSWindow(contentRect: NSRect(x: 60, y: 60, width: 900, height: 560), styleMask: [.titled], backing: .buffered, defer: false)
window.title = "hudson-fleet 터미널 시험 (곧 닫혀요)"
func log(_ s: String) { print(s); fflush(stdout) }

@MainActor func run(_ i: Int) {
    if i >= files.count {
        let text = session.readViewportText() ?? "(없음)"
        log("── 화면 끝 몇 줄 ──")
        log(text.split(separator: "\n", omittingEmptySubsequences: false).suffix(4).joined(separator: "\n"))
        exit(0)
    }
    let path = files[i]
    guard let data = FileManager.default.contents(atPath: path) else { log("못 읽음 \(path)"); exit(1) }
    let t0 = Date()
    var off = 0
    let chunk = 64 * 1024
    while off < data.count {
        let end = min(off + chunk, data.count)
        session.receive(data.subdata(in: off..<end))
        off = end
    }
    let fed = Date().timeIntervalSince(t0)
    // 엔진이 다 받아 갈 때까지
    @MainActor func poll() {
        if session.pendingOutputByteCount > 0 {
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.002) { MainActor.assumeIsolated { poll() } }
            return
        }
        let dt = Date().timeIntervalSince(t0)
        log(String(format: "%@  %.1fMB  넣기 %.3fs  다 받음 %.3fs  (%.0f MB/s)", (path as NSString).lastPathComponent, Double(data.count) / 1e6, fed, dt, Double(data.count) / 1e6 / dt))
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.3) { MainActor.assumeIsolated { run(i + 1) } }
    }
    poll()
}

let session = InMemoryTerminalSession(write: { _ in }, resize: { vp in FileHandle.standardError.write("resize \(vp.columns)x\(vp.rows)\n".data(using: .utf8)!) })
MainActor.assumeIsolated {
    let controller = TerminalController { b in
        b.withFontSize(13)
    }
    let view = TerminalView(frame: window.contentView!.bounds)
    view.autoresizingMask = [.width, .height]
    view.controller = controller
    view.configuration = TerminalSurfaceOptions(backend: .inMemory(session))
    window.contentView!.addSubview(view)
    window.orderFrontRegardless()
    DispatchQueue.main.asyncAfter(deadline: .now() + 1.5) { MainActor.assumeIsolated { run(0) } }
}
app.run()
