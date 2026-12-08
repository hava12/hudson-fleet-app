// hudson-fleet 맥 네이티브 앱 (베타). 서버에 붙고 작업대를 띄운다.
// 시험: HF_SNAPSHOT=<png> 면 몇 초 뒤 창을 그림 파일로 찍고 끝난다, HF_OPEN="session:<sid>,web:#tasks" 면 그 탭을 연다
import AppKit
import SwiftUI

final class AppDelegate: NSObject, NSApplicationDelegate {
    func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.setActivationPolicy(.regular)
        NSApp.activate(ignoringOtherApps: true)
    }
    func applicationWillTerminate(_ notification: Notification) { Server.shared.stopOwned() }
    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { true }
}

@main
struct HudsonFleetApp: App {
    @NSApplicationDelegateAdaptor(AppDelegate.self) var delegate
    @StateObject private var store = Store()
    @StateObject private var wb = WB()

    var body: some Scene {
        WindowGroup("hudson-fleet") {
            Root()
                .environmentObject(store)
                .environmentObject(wb)
                .frame(minWidth: 900, minHeight: 560)
        }
        .windowStyle(.hiddenTitleBar)
        .defaultSize(width: 1360, height: 860)
        .commands {
            CommandGroup(replacing: .newItem) {
                Button("새 세션…") { wb.newSession = true }.keyboardShortcut("n")
                Button("명령 팔레트…") { wb.palette.toggle() }.keyboardShortcut("p", modifiers: [.command, .shift])
            }
            CommandGroup(after: .sidebar) {
                Button("탐색 보이기/숨기기") { wb.showExplorer.toggle(); wb.save() }.keyboardShortcut("b")
                Button("아래 패널 접기/펴기") { wb.showPanel.toggle(); wb.save() }.keyboardShortcut("`", modifiers: .control)
                Picker("테마", selection: Binding(get: { wb.theme }, set: { wb.setTheme($0) })) {
                    ForEach(WB.themes, id: \.0) { t in Text(t.1).tag(t.0) }
                }
            }
            CommandMenu("탭") {
                Button("다음 탭") { wb.step(1) }.keyboardShortcut("]", modifiers: [.command, .shift])
                Button("이전 탭") { wb.step(-1) }.keyboardShortcut("[", modifiers: [.command, .shift])
                Divider()
                Button("오른쪽으로 나누기") { wb.splitActive() }.keyboardShortcut("\\", modifiers: .command)
                Button("다음 칸으로 초점") { wb.focusGroup(1) }.keyboardShortcut(.rightArrow, modifiers: [.command, .control])
                Button("이전 칸으로 초점") { wb.focusGroup(-1) }.keyboardShortcut(.leftArrow, modifiers: [.command, .control])
                Button("칸 하나로 합치기") { wb.joinAll() }
                Divider()
                ForEach(1..<9) { n in Button("\(n)번째 탭") { wb.goTab(n) }.keyboardShortcut(KeyEquivalent(Character("\(n)")), modifiers: .command) }
                Button("마지막 탭") { wb.goTab(9) }.keyboardShortcut("9", modifiers: .command)
                Divider()
                Button("탭 닫기") { wb.closeActive() }.keyboardShortcut("w")
            }
        }
    }
}

struct Root: View {
    @EnvironmentObject var store: Store
    @EnvironmentObject var wb: WB

    var body: some View {
        Group {
            if store.ready { Workbench().ignoresSafeArea(.container, edges: .top) } else {
                VStack(spacing: 14) {
                    if let e = store.error {
                        Text("서버에 붙지 못했어요").font(.title3.bold())
                        Text(e).foregroundStyle(.secondary).multilineTextAlignment(.center)
                        Button("다시 시도") { store.connect() }
                    } else {
                        ProgressView()
                        Text("서버에 붙는 중…").foregroundStyle(.secondary)
                    }
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .onAppear {
            wb.store = store
            wb.applyTheme()
            installKeys(wb)
            store.connect()
            testHooks()
        }
    }

    func testHooks() {
        let env = ProcessInfo.processInfo.environment
        if let open = env["HF_OPEN"] {
            Task { @MainActor in
                for _ in 0..<40 where !store.ready || store.sessions.isEmpty { try? await Task.sleep(nanoseconds: 250_000_000) }
                for item in open.split(separator: ",") {
                    let s = String(item)
                    if s.hasPrefix("session:") { wb.openSession(String(s.dropFirst(8))) }
                    else if s.hasPrefix("side:") { wb.openWeb(String(s.dropFirst(5)), side: true) }
                    else if s.hasPrefix("web:") { wb.openWeb(String(s.dropFirst(4))) }
                    else if s.hasPrefix("splitsession:") { wb.openSession(String(s.dropFirst(13)), side: true) }
                    else if s == "palette" { wb.palette = true }
                }
            }
        }
        // HF_CLICK="x,y;x,y": 창 왼쪽 위 기준 그 자리를 누른다 (창이 실제로 받는 길: NSWindow.sendEvent)
        if let clicks = env["HF_CLICK"] {
            let wait = Double(env["HF_CLICK_WAIT"] ?? "") ?? 5
            for (i, c) in clicks.split(separator: ";").enumerated() {
                // 누름 사이 1.5초 (화면이 바뀌는 것을 기다림)
                DispatchQueue.main.asyncAfter(deadline: .now() + wait + Double(i) * 1.5) {
                    guard let w = NSApp.windows.first(where: { $0.isVisible }) else { return }
                    let xy = c.split(separator: ",").compactMap { Double($0) }
                    guard xy.count == 2 else { return }
                    let pt = NSPoint(x: xy[0], y: w.frame.height - xy[1])
                    for type in [NSEvent.EventType.leftMouseDown, .leftMouseUp] {
                        if let e = NSEvent.mouseEvent(with: type, location: pt, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: w.windowNumber, context: nil, eventNumber: 0, clickCount: 1, pressure: 1) { w.sendEvent(e) }
                    }
                }
            }
        }
        // HF_WEBJS="js;;js": 지금 웹 탭에서 차례로 실행 (1.5초 간격)
        if let steps = env["HF_WEBJS"] {
            let wait = Double(env["HF_CLICK_WAIT"] ?? "") ?? 5
            for (i, js) in steps.components(separatedBy: ";;").enumerated() {
                DispatchQueue.main.asyncAfter(deadline: .now() + wait + Double(i) * 1.5) { wb.runJS(js) }
            }
        }
        if let path = env["HF_SNAPSHOT"] {
            let wait = Double(env["HF_SNAPSHOT_WAIT"] ?? "") ?? 6
            DispatchQueue.main.asyncAfter(deadline: .now() + wait) {
                if let w = NSApp.windows.first(where: { $0.isVisible }), let v = w.contentView {
                    if let rep = v.bitmapImageRepForCachingDisplay(in: v.bounds) {
                        v.cacheDisplay(in: v.bounds, to: rep)
                        try? rep.representation(using: .png, properties: [:])?.write(to: URL(fileURLWithPath: path))
                    }
                }
                NSApp.terminate(nil)
            }
        }
    }
}

/// 단축키: 메뉴보다 먼저 받는다 (터미널·웹 화면에 초점이 있어도)
@MainActor func installKeys(_ wb: WB) {
    NSEvent.addLocalMonitorForEvents(matching: .keyDown) { e in
        // 새 세션 창 같은 시트가 떠 있으면 그 창이 키를 받는다
        if let w = NSApp.keyWindow, w.isSheet || w.attachedSheet != nil { return e }
        let m = e.modifierFlags.intersection(.deviceIndependentFlagsMask)
        let ch = e.charactersIgnoringModifiers ?? ""
        if m == .command {
            switch ch {
            case "w": wb.closeActive(); return nil
            case "b": wb.showExplorer.toggle(); wb.save(); return nil
            case "n": wb.newSession = true; return nil
            case "k": wb.palette.toggle(); return nil
            case "\\": wb.splitActive(); return nil
            case "1", "2", "3", "4", "5", "6", "7", "8", "9": wb.goTab(Int(ch)!); return nil
            default: break
            }
        }
        if m == [.command, .shift] {
            if e.keyCode == 30 { wb.step(1); return nil } // ]
            if e.keyCode == 33 { wb.step(-1); return nil } // [
            if e.keyCode == 35 { wb.palette.toggle(); return nil } // P
        }
        // ⌘⌥← → · ⌃Tab: 이전·다음 탭 (웹 작업대와 같게), ⌃⌘← →: 이웃 칸으로 초점
        if m.contains(.command) && m.contains(.option) && !m.contains(.shift) && !m.contains(.control) {
            if e.keyCode == 123 { wb.step(-1); return nil }
            if e.keyCode == 124 { wb.step(1); return nil }
        }
        if m.contains(.command) && m.contains(.control) && !m.contains(.option) {
            if e.keyCode == 123 { wb.focusGroup(-1); return nil }
            if e.keyCode == 124 { wb.focusGroup(1); return nil }
        }
        if e.keyCode == 48 && m.subtracting([.shift, .numericPad, .function]) == .control { wb.step(m.contains(.shift) ? -1 : 1); return nil } // ⌃Tab
        if m == .control && e.keyCode == 50 { wb.showPanel.toggle(); wb.save(); return nil } // `
        return e
    }
}
