// 따로 띄운 탭 창: 작업대의 탭을 창 밖 빈 곳으로 끌어 놓으면(또는 탭 메뉴의 "새 창으로 띄우기") 그 탭이 이 창으로 온다.
// 창 안은 작업대 칸과 같은 탭 줄 + 화면 (탭을 끌어 작업대 탭 줄에 놓으면 돌아가고, 다른 탭을 끌어 오면 이 창에 더해진다).
// 창을 닫으면 탭들은 작업대로 돌아간다. 창은 저장하지 않는다 (다시 켜면 탭은 작업대에).
import AppKit
import SwiftUI

struct TabWindowView: View {
    @EnvironmentObject var wb: WB
    let winId: String
    @Environment(\.dismiss) private var dismiss
    @Environment(\.openWindow) private var openWindow

    var body: some View {
        let alive = wb.windows.contains { $0.id == winId }
        Group {
            if alive { TabGroup(gi: -1, win: winId) } else { Color.clear }
        }
        .frame(minWidth: 480, minHeight: 320)
        .ignoresSafeArea(.container, edges: .top)
        .background(WindowReader { w in wb.attachWindow(winId, w) })
        // 탭이 다 빠지면(작업대로 끌어 갔거나 닫음) 창도 닫는다. 앱을 다시 켜 macOS 가 창을 되살려도 탭이 없으면 바로 닫는다
        .onChange(of: wb.windows.map(\.id)) { _, ids in if !ids.contains(winId) { dismiss() } }
        .onAppear {
            if !alive { dismiss() }
            // 작업대 창을 닫고 이 창만 남아도 메뉴·Dock 으로 작업대를 다시 열게
            wb.openMainWindow = { [openWindow] in openWindow(id: "main") }
        }
        .onDisappear { wb.dock(winId) }
    }
}

/// 창을 놓은 자리로 (탭 줄이 마우스 아래에 오게), 화면 밖으로 나가지 않게
func place(_ w: NSWindow, at p: NSPoint) {
    var f = w.frame
    f.origin = NSPoint(x: p.x - 120, y: p.y + 16 - f.height)
    if let sc = (NSScreen.screens.first { $0.frame.contains(p) } ?? NSScreen.main)?.visibleFrame {
        f.size.width = min(f.width, sc.width); f.size.height = min(f.height, sc.height)
        f.origin.x = min(max(f.origin.x, sc.minX), sc.maxX - f.width)
        f.origin.y = min(max(f.origin.y, sc.minY), sc.maxY - f.height)
    }
    w.setFrame(f, display: true)
}

extension WB {
    /// 창이 뜨면: 창 번호를 기억하고(앞에 올 때 단축키가 이 창을 다루게), 놓은 자리로 옮긴다 (탭 줄이 마우스 아래에 오게)
    func attachWindow(_ id: String, _ w: NSWindow) {
        winNumbers[id] = w.windowNumber
        if let p = winAt.removeValue(forKey: id) { place(w, at: p) }
        if w.isKeyWindow || focusedWin == nil { focusedWin = id }
    }
}

/// 이 뷰가 들어간 NSWindow 를 알려 준다
struct WindowReader: NSViewRepresentable {
    let got: (NSWindow) -> Void
    func makeNSView(context: Context) -> NSView { Probe(got) }
    func updateNSView(_ v: NSView, context: Context) {}
    final class Probe: NSView {
        let got: (NSWindow) -> Void
        init(_ got: @escaping (NSWindow) -> Void) { self.got = got; super.init(frame: .zero) }
        required init?(coder: NSCoder) { nil }
        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            if let w = window { DispatchQueue.main.async { self.got(w) } }
        }
    }
}
