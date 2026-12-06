// 글꼴을 바꾸면 이미 떠 있는 터미널에 바로 적용되는지: 칸 너비(셀 픽셀)로 본다
import AppKit
import GhosttyTerminal

let app = NSApplication.shared
app.setActivationPolicy(.accessory)
nonisolated(unsafe) var lastCell: UInt32 = 0
func cfg(_ fonts: [String], reset: Bool) -> TerminalConfiguration {
    TerminalConfiguration { b in
        if reset { b.withCustom("font-family", "") }
        for (i, f) in fonts.enumerated() { if i == 0 { b.withFontFamily(f) } else { b.withCustom("font-family", f) } }
        b.withFontSize(15)
    }
}
func run(reset: Bool, done: @escaping () -> Void) {
    let window = NSWindow(contentRect: NSRect(x: 60, y: 60, width: 700, height: 400), styleMask: [.titled], backing: .buffered, defer: false)
    let session = InMemoryTerminalSession(write: { _ in }, resize: { vp in lastCell = UInt32(vp.columns) })
    MainActor.assumeIsolated {
        let controller = TerminalController(configuration: cfg(["Menlo"], reset: reset))
        let view = TerminalView(frame: window.contentView!.bounds)
        view.autoresizingMask = [.width, .height]
        view.controller = controller
        view.configuration = TerminalSurfaceOptions(backend: .inMemory(session))
        window.contentView!.addSubview(view)
        window.orderFrontRegardless()
        DispatchQueue.main.asyncAfter(deadline: .now() + 1.5) {
            MainActor.assumeIsolated {
                let before = lastCell
                _ = controller.setTerminalConfiguration(cfg(["Apple SD Gothic Neo"], reset: reset))
                DispatchQueue.main.asyncAfter(deadline: .now() + 1.0) {
                    MainActor.assumeIsolated {
                        view.fitToSize()
                        DispatchQueue.main.asyncAfter(deadline: .now() + 0.5) {
                            print("목록 비우기 \(reset ? "있음" : "없음"): Menlo \(before)칸 → 바꾼 뒤 \(lastCell)칸")
                            window.orderOut(nil)
                            done()
                        }
                    }
                }
            }
        }
    }
}
// 기준: 처음부터 Courier New 로 띄운 칸 너비
func baseline(done: @escaping () -> Void) {
    let window = NSWindow(contentRect: NSRect(x: 60, y: 60, width: 700, height: 400), styleMask: [.titled], backing: .buffered, defer: false)
    let session = InMemoryTerminalSession(write: { _ in }, resize: { vp in lastCell = UInt32(vp.columns) })
    MainActor.assumeIsolated {
        let view = TerminalView(frame: window.contentView!.bounds)
        view.controller = TerminalController(configuration: cfg(["Apple SD Gothic Neo"], reset: false))
        view.configuration = TerminalSurfaceOptions(backend: .inMemory(session))
        window.contentView!.addSubview(view)
        window.orderFrontRegardless()
        DispatchQueue.main.asyncAfter(deadline: .now() + 1.5) { print("기준 (처음부터 Apple SD Gothic Neo): \(lastCell)칸"); window.orderOut(nil); done() }
    }
}
DispatchQueue.main.async { baseline { run(reset: false) { run(reset: true) { exit(0) } } } }
app.run()
