// hudson-fleet 맥 네이티브 앱. 서버에 붙고 작업대를 띄운다.
// 시험: HF_SNAPSHOT=<png> 면 몇 초 뒤 창을 그림 파일로 찍고 끝난다, HF_OPEN="session:<sid>,web:#tasks" 면 그 탭을 연다
import AppKit
import SwiftUI

final class AppDelegate: NSObject, NSApplicationDelegate {
    func applicationDidFinishLaunching(_ notification: Notification) {
        // 시험(HF_PREFS) 때는 사람이 쓰는 앱의 초점을 뺏지 않는다: Dock 에 안 뜨고, 앞으로 나오지 않고, 창은 다른 창들 뒤로
        if ProcessInfo.processInfo.environment["HF_PREFS"] != nil {
            NSApp.setActivationPolicy(.accessory)
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.5) { for w in NSApp.windows { w.orderBack(nil) } }
            return
        }
        NSApp.setActivationPolicy(.regular)
        NSApp.activate(ignoringOtherApps: true)
    }
    /// 앱을 끌 때: 저장하지 않은 편집 탭이 있으면 묻는다
    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        guard let names = WB.current?.unsavedNames, !names.isEmpty else { return .terminateNow }
        return WB.askDiscard(names, quitting: true) ? .terminateNow : .terminateCancel
    }
    func applicationWillTerminate(_ notification: Notification) { Server.shared.stopOwned() }
    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { true }
    /// Dock 아이콘을 누름: 작업대 창이 닫혀 있으면 다시 연다 (설정 창·따로 띄운 탭 창만 남아 있어도)
    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        guard let wb = WB.current, !wb.mainOpen else { return true }
        wb.showMain()
        return false
    }
}

@main
struct HudsonFleetApp: App {
    @NSApplicationDelegateAdaptor(AppDelegate.self) var delegate
    @StateObject private var store = Store()
    @StateObject private var wb = WB()

    var body: some Scene {
        // 작업대 창은 하나뿐 (닫았다가 메뉴·Dock 으로 다시 열면 같은 창이 다시 뜬다)
        Window("hudson-fleet", id: "main") {
            Root()
                .environmentObject(store)
                .environmentObject(wb)
                .frame(minWidth: 900, minHeight: 560)
        }
        .windowStyle(.hiddenTitleBar)
        .defaultSize(width: 1360, height: 860)
        .commands {
            // 설정은 따로 뜨는 창 (⌘,)
            CommandGroup(replacing: .appSettings) { SettingsMenuButton() }
            // 작업대 창이 닫혀 있거나 뒤에 있어도: 작업대 창을 앞으로 꺼낸 뒤
            CommandGroup(replacing: .newItem) {
                BenchMenuButton(wb: wb, title: "새 세션…", key: "n") { wb.newSession = true }
                BenchMenuButton(wb: wb, title: "명령 팔레트…", key: "p", mods: [.command, .shift]) { wb.palette.toggle() }
            }
            CommandGroup(before: .windowList) {
                BenchMenuButton(wb: wb, title: "작업대 창 열기", key: "0", mods: [.command, .option]) {}
                Divider()
            }
            // 작업대에 하는 일은 작업대 창(또는 따로 띄운 탭 창)이 앞일 때만 (설정 창에서 누르면 뒤의 작업대가 바뀌지 않게)
            CommandGroup(after: .sidebar) {
                Button("탐색 보이기/숨기기") { onBench { wb.showExplorer.toggle(); wb.save() } }.keyboardShortcut("b")
                Button("아래 패널 접기/펴기") { onBench { wb.showPanel.toggle(); wb.save() } }.keyboardShortcut("`", modifiers: .control)
                Picker("테마", selection: Binding(get: { wb.theme }, set: { wb.setTheme($0) })) {
                    ForEach(WB.themes, id: \.0) { t in Text(t.1).tag(t.0) }
                }
            }
            CommandGroup(replacing: .help) { OnboardMenuButton(wb: wb) }
            CommandMenu("탭") {
                Button("다음 탭") { onBench { wb.step(1) } }.keyboardShortcut("]", modifiers: [.command, .shift])
                Button("이전 탭") { onBench { wb.step(-1) } }.keyboardShortcut("[", modifiers: [.command, .shift])
                Divider()
                Button("오른쪽으로 나누기") { onBench { wb.splitActive() } }.keyboardShortcut("\\", modifiers: .command)
                Button("아래로 나누기") { onBench { wb.splitActive(down: true) } }.keyboardShortcut("\\", modifiers: [.command, .shift])
                Button("다음 칸으로 초점") { onBench { wb.focusGroup(1) } }.keyboardShortcut(.rightArrow, modifiers: [.command, .control])
                Button("이전 칸으로 초점") { onBench { wb.focusGroup(-1) } }.keyboardShortcut(.leftArrow, modifiers: [.command, .control])
                Button("칸 하나로 합치기") { onBench { wb.joinAll() } }
                Divider()
                ForEach(1..<9) { n in Button("\(n)번째 탭") { onBench { wb.goTab(n) } }.keyboardShortcut(KeyEquivalent(Character("\(n)")), modifiers: .command) }
                Button("마지막 탭") { onBench { wb.goTab(9) } }.keyboardShortcut("9", modifiers: .command)
                Divider()
                // 작업대가 아닌 창(설정 등)이 앞이면 그 창을 닫는다 (작업대의 탭을 닫지 않게)
                Button("탭 닫기") { if wb.ownsKeys(NSApp.keyWindow) { wb.closeActive() } else { NSApp.keyWindow?.performClose(nil) } }.keyboardShortcut("w")
                Button("창 닫기") { NSApp.keyWindow?.performClose(nil) }.keyboardShortcut("w", modifiers: [.command, .shift])
            }
        }
        // 따로 띄운 탭 창 (탭을 창 밖 빈 곳으로 끌어 놓으면)
        WindowGroup("hudson-fleet", id: "tabwin", for: String.self) { $wid in
            TabWindowView(winId: wid ?? "")
                .environmentObject(store)
                .environmentObject(wb)
        }
        .windowStyle(.hiddenTitleBar)
        .defaultSize(width: 980, height: 680)
        // 설정 창: 작업대와 따로 (IntelliJ Settings 처럼 왼쪽 목록·찾기, 오른쪽 내용)
        Window("설정", id: "settings") {
            SettingsWindow()
                .environmentObject(store)
                .environmentObject(wb)
        }
        .defaultSize(width: 1000, height: 700)
        .windowResizability(.contentMinSize)
    }

    /// 작업대 창(또는 따로 띄운 탭 창)이 앞일 때만 한다
    @MainActor private func onBench(_ run: () -> Void) { if wb.ownsKeys(NSApp.keyWindow) { run() } }
}

struct Root: View {
    @EnvironmentObject var store: Store
    @EnvironmentObject var wb: WB
    @Environment(\.openWindow) private var openWindow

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
        // 작업대 창을 알려 둔다 (단축키를 받을 창인지 가리는 데)
        .background(WindowReader { [weak wb] w in wb?.mainWindow = w })
        .onAppear {
            wb.store = store
            WB.current = wb
            wb.openMainWindow = { [openWindow] in openWindow(id: "main") }
            // 설정은 따로 뜨는 창: 탭으로 열던 #settings 도 창으로 (예전에 열어 둔 설정 탭은 닫는다)
            wb.openSettings = { [openWindow] pane in
                if let p = pane { SetNav.shared.pane = p }
                openWindow(id: "settings")
            }
            if wb.tab("web:settings") != nil { wb.close("web:settings") }
            wb.openTabWindow = { [openWindow] id in openWindow(id: "tabwin", value: id) }
            store.visibleSessions = { [weak wb] in wb?.visibleSessionIds ?? [] }
            // 알림을 누르면 그 화면으로 (세션 알림은 그 세션 탭)
            Notifier.shared.open = { [weak wb] t in wb?.showMain(); wb?.open(t) }
            wb.applyTheme()
            // 작업대 창을 닫았다가 다시 열어도 한 번만 (단축키 가로채기가 겹치면 ⌘W 한 번에 탭이 둘 닫힌다)
            guard !wb.started else { return }
            wb.started = true
            installKeys(wb)
            store.connect()
            testHooks()
        }
    }

    func testHooks() {
        let env = ProcessInfo.processInfo.environment
        if let later = env["HF_OPEN_LATER"], let bar = later.firstIndex(of: "|"), let secs = Double(later[..<bar]) {
            let s = String(later[later.index(after: bar)...])
            DispatchQueue.main.asyncAfter(deadline: .now() + secs) { [weak wb] in
                if s.hasPrefix("session:") { wb?.openSession(String(s.dropFirst(8))) } else if s.hasPrefix("web:") { wb?.openWeb(String(s.dropFirst(4))) }
            }
        }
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
                    // newsession · newsession:<프리셋 id>: 새 세션 창
                    else if s.hasPrefix("newsession") { wb.newSession(preset: s.hasPrefix("newsession:") ? String(s.dropFirst(11)) : nil) }
                    // remotehelper:<세션 id>: 다른 Mac 의 도우미 연결 창
                    else if s.hasPrefix("remotehelper:") { wb.remoteHelperFor = RemoteHelperTarget(id: String(s.dropFirst(13))) }
                    else if s == "splitdown" { wb.splitActive(down: true) }
                    else if s == "splitright" { wb.splitActive() }
                    else if s.hasPrefix("close:") { wb.close(String(s.dropFirst(6))) }
                    // detach:<탭 id>: 그 탭을 새 창으로 (끌어 놓기와 같은 길, 작업대 창 오른쪽 아래에)
                    else if s.hasPrefix("detach:") {
                        let f = NSApp.windows.first { $0.isVisible }?.frame ?? NSRect(x: 0, y: 0, width: 1200, height: 800)
                        wb.detach(String(s.dropFirst(7)), at: NSPoint(x: f.midX, y: f.midY))
                    }
                    // settings · settings:<항목> (mcp·term·remote …): 설정 창
                    else if s.hasPrefix("settings") { wb.openSettings?(SetPane(rawValue: String(s.dropFirst(9)))) }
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
                    // 사람처럼: 누르고 0.08초 뒤에 뗀다 (큐로 보내 앱이 실제 입력처럼 받게)
                    if let e = NSEvent.mouseEvent(with: .leftMouseDown, location: pt, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: w.windowNumber, context: nil, eventNumber: 0, clickCount: 1, pressure: 1) { NSApp.postEvent(e, atStart: false) }
                    DispatchQueue.main.asyncAfter(deadline: .now() + 0.08) {
                        if let e = NSEvent.mouseEvent(with: .leftMouseUp, location: pt, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: w.windowNumber, context: nil, eventNumber: 0, clickCount: 1, pressure: 0) { NSApp.postEvent(e, atStart: false) }
                    }
                }
            }
        }
        // HF_DRAG="x1,y1>x2,y2;…": 창 왼쪽 위 기준으로 누른 채 끌어 놓는다 (그래프 편집기의 상자 옮기기·점 잇기 시험). 끌기마다 2초 간격, 클릭 뒤에
        if let drags = env["HF_DRAG"] {
            let wait = (Double(env["HF_CLICK_WAIT"] ?? "") ?? 5) + Double((env["HF_CLICK"] ?? "").split(separator: ";").count) * 1.5
            for (i, d) in drags.split(separator: ";").enumerated() {
                let pts = d.split(separator: ">").map { $0.split(separator: ",").compactMap { Double($0) } }
                guard pts.count == 2, pts[0].count == 2, pts[1].count == 2 else { continue }
                DispatchQueue.main.asyncAfter(deadline: .now() + wait + Double(i) * 2) {
                    guard let w = NSApp.windows.first(where: { $0.isVisible }) else { return }
                    let at = { (x: Double, y: Double) in NSPoint(x: x, y: w.frame.height - y) }
                    func post(_ t: NSEvent.EventType, _ p: NSPoint, _ delay: Double) {
                        DispatchQueue.main.asyncAfter(deadline: .now() + delay) {
                            if let e = NSEvent.mouseEvent(with: t, location: p, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: w.windowNumber, context: nil, eventNumber: 0, clickCount: 1, pressure: t == .leftMouseUp ? 0 : 1) { NSApp.postEvent(e, atStart: false) }
                        }
                    }
                    let (a, b) = ((pts[0][0], pts[0][1]), (pts[1][0], pts[1][1]))
                    post(.leftMouseDown, at(a.0, a.1), 0)
                    for k in 1...12 {
                        let f = Double(k) / 12
                        post(.leftMouseDragged, at(a.0 + (b.0 - a.0) * f, a.1 + (b.1 - a.1) * f), 0.05 + Double(k) * 0.03)
                    }
                    post(.leftMouseUp, at(b.0, b.1), 0.5)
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
        // HF_KEYS="글자": 그 글자들을 키보드처럼 창에 보내고 엔터 (창 → 초점을 가진 칸. 터미널이 초점을 못 가지면 가지 않는다)
        // HF_KEYS_AT="초;초": 보낼 때 (기본 HF_CLICK_WAIT 한 번). 글자 안의 # 은 몇 번째인지로 바뀐다
        if let text = env["HF_KEYS"] {
            let base = Double(env["HF_CLICK_WAIT"] ?? "") ?? 5
            let ats = (env["HF_KEYS_AT"] ?? "").split(separator: ";").compactMap { Double($0) }
            for (n, at) in (ats.isEmpty ? [base] : ats).enumerated() {
                DispatchQueue.main.asyncAfter(deadline: .now() + at) {
                    // HF_KEYS_WIN=<번호>: 보이는 창 중 그 번호의 창으로 (0 작업대, 1 따로 띄운 창 …)
                    let wins = NSApp.windows.filter { $0.isVisible && $0.sheetParent == nil }
                    let wi = Int(env["HF_KEYS_WIN"] ?? "") ?? 0
                    guard let w = wins.indices.contains(wi) ? wins[wi] : wins.first else { return }
                    FileHandle.standardError.write("HF_KEYS \(n): firstResponder=\(w.firstResponder.map { String(describing: type(of: $0)) } ?? "nil")\n".data(using: .utf8)!)
                    let keys = Array(text.replacingOccurrences(of: "#", with: "\(n)")).map { (String($0), UInt16(0)) } + [("\r", UInt16(36))]
                    for (i, k) in keys.enumerated() {
                        DispatchQueue.main.asyncAfter(deadline: .now() + Double(i) * 0.03) {
                            for type in [NSEvent.EventType.keyDown, .keyUp] {
                                if let e = NSEvent.keyEvent(with: type, location: .zero, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: w.windowNumber, context: nil, characters: k.0, charactersIgnoringModifiers: k.0, isARepeat: false, keyCode: k.1) { w.sendEvent(e) }
                            }
                        }
                    }
                }
            }
        }
        // HF_SNAPSHOT_ALL=<앞 이름> · HF_SNAPSHOT_ALL_AT=<초>: 보이는 창마다 <앞 이름>-<번호>.png (따로 띄운 탭 창 확인용), 창 위치·탭도 적는다
        if let pre = env["HF_SNAPSHOT_ALL"] {
            DispatchQueue.main.asyncAfter(deadline: .now() + (Double(env["HF_SNAPSHOT_ALL_AT"] ?? "") ?? 10)) {
                var log = "main groups=\(wb.groups.map(\.tabs)) windows=\(wb.windows.map(\.tabs)) focusedWin=\(wb.focusedWin ?? "-")\n"
                for (i, w) in NSApp.windows.filter({ $0.isVisible && $0.sheetParent == nil }).enumerated() {
                    log += "\(i): \(w.title) frame=\(w.frame)\n"
                    if let v = w.contentView, let rep = v.bitmapImageRepForCachingDisplay(in: v.bounds) {
                        v.cacheDisplay(in: v.bounds, to: rep)
                        try? rep.representation(using: .png, properties: [:])?.write(to: URL(fileURLWithPath: "\(pre)-\(i).png"))
                    }
                }
                try? log.write(toFile: "\(pre).txt", atomically: true, encoding: .utf8)
            }
        }
        // HF_DOCK_AT=<초>: 따로 띄운 탭 창을 닫는다 (탭이 작업대로 돌아오는지)
        if let at = Double(env["HF_DOCK_AT"] ?? "") {
            DispatchQueue.main.asyncAfter(deadline: .now() + at) {
                for n in wb.winNumbers.values { NSApp.windows.first { $0.windowNumber == n }?.performClose(nil) }
            }
        }
        // HF_KEY="13:ㅈ;…": ⌘+그 키(키 자리:글자)를 앱에 보낸다 (한글 입력 상태 흉내)
        if let keys = env["HF_KEY"] {
            let wait = Double(env["HF_CLICK_WAIT"] ?? "") ?? 5
            for (i, item) in keys.split(separator: ";").enumerated() {
                DispatchQueue.main.asyncAfter(deadline: .now() + wait + Double(i) * 1.5) {
                    let parts = item.split(separator: ":", maxSplits: 1).map(String.init)
                    guard let code = UInt16(parts[0]), let w = NSApp.windows.first(where: { $0.isVisible }) else { return }
                    let ch = parts.count > 1 ? parts[1] : ""
                    if let e = NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: .command, timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: w.windowNumber, context: nil, characters: ch, charactersIgnoringModifiers: ch, isARepeat: false, keyCode: code) { NSApp.postEvent(e, atStart: false) }
                }
            }
        }
        // HF_SNAPSHOT_WEB=<png>: 지금 웹 탭의 화면을 WebKit 으로 찍는다 (창 찍기가 웹 그림을 못 담을 때 확인용)
        if let wpath = env["HF_SNAPSHOT_WEB"] {
            let wait = (Double(env["HF_SNAPSHOT_WAIT"] ?? "") ?? 6) - 1
            DispatchQueue.main.asyncAfter(deadline: .now() + wait) {
                wb.activeWebView?.takeSnapshot(with: nil) { img, _ in
                    if let img, let tiff = img.tiffRepresentation, let rep = NSBitmapImageRep(data: tiff) { try? rep.representation(using: .png, properties: [:])?.write(to: URL(fileURLWithPath: wpath)) }
                }
            }
        }
        if let path = env["HF_SNAPSHOT"] {
            let wait = Double(env["HF_SNAPSHOT_WAIT"] ?? "") ?? 6
            DispatchQueue.main.asyncAfter(deadline: .now() + wait) {
                // HF_SNAPSHOT_WIN=<창 제목>: 그 창을 찍는다 (예: 설정)
                let title = env["HF_SNAPSHOT_WIN"]
                if let w = NSApp.windows.first(where: { $0.isVisible && $0.sheetParent == nil && (title == nil || $0.title == title) }), let v = w.contentView {
                    if let rep = v.bitmapImageRepForCachingDisplay(in: v.bounds) {
                        v.cacheDisplay(in: v.bounds, to: rep)
                        try? rep.representation(using: .png, properties: [:])?.write(to: URL(fileURLWithPath: path))
                    }
                    // HF_SNAPSHOT_SHEET=<png>: 떠 있는 창(시트)도 찍는다 (묻는 창·편집 창 확인용)
                    if let sp = env["HF_SNAPSHOT_SHEET"], let sv = w.attachedSheet?.contentView, let rep = sv.bitmapImageRepForCachingDisplay(in: sv.bounds) {
                        sv.cacheDisplay(in: sv.bounds, to: rep)
                        try? rep.representation(using: .png, properties: [:])?.write(to: URL(fileURLWithPath: sp))
                    }
                }
                NSApp.terminate(nil)
            }
        }
    }
}

/// 메뉴 단추: 작업대 창을 앞으로 꺼내고(닫혀 있으면 다시 열고) 할 일을 한다 (설정 창이 앞이어도)
struct BenchMenuButton: View {
    @Environment(\.openWindow) private var openWindow
    let wb: WB
    let title: String
    let key: KeyEquivalent
    var mods: EventModifiers = .command
    let run: () -> Void
    var body: some View {
        Button(title) {
            wb.showMain { openWindow(id: "main") }
            run()
        }
        .keyboardShortcut(key, modifiers: mods)
    }
}

/// 단축키: 메뉴보다 먼저 받는다 (터미널·웹 화면에 초점이 있어도).
/// 글자가 아니라 키 자리(keyCode)로 본다 — 한글 입력 상태면 ⌘W 의 글자가 "ㅈ" 로 와서 글자로는 못 알아본다
@MainActor func installKeys(_ wb: WB) {
    NSEvent.addLocalMonitorForEvents(matching: .keyDown) { e in
        // 새 세션 창 같은 시트가 떠 있으면 그 창이 키를 받는다
        if let w = NSApp.keyWindow, w.isSheet || w.attachedSheet != nil { return e }
        // 설정 창 등 작업대가 아닌 창이 앞이면 그 창·메뉴가 받는다 (⌘W 로 뒤의 작업대 탭이 닫히지 않게)
        guard wb.ownsKeys(NSApp.keyWindow ?? e.window) else { return e }
        let m = e.modifierFlags.intersection(.deviceIndependentFlagsMask).subtracting([.capsLock, .numericPad, .function])
        let k = e.keyCode
        if m == .command {
            switch k {
            case 13: if wb.palette { wb.palette = false } else { wb.closeActive() }; return nil // W: 지금 탭 닫기 (창은 ⌘⇧W)
            case 11: wb.showExplorer.toggle(); wb.save(); return nil // B
            case 45: wb.newSession = true; return nil // N
            case 40: wb.palette.toggle(); return nil // K
            case 42: wb.splitActive(); return nil // \
            default:
                // 1~9
                if let n = [18: 1, 19: 2, 20: 3, 21: 4, 23: 5, 22: 6, 26: 7, 28: 8, 25: 9][Int(k)] { wb.goTab(n); return nil }
            }
        }
        if m == [.command, .shift] {
            if k == 13 { NSApp.keyWindow?.performClose(nil); return nil } // ⌘⇧W: 창 닫기
            if k == 30 { wb.step(1); return nil } // ]
            if k == 33 { wb.step(-1); return nil } // [
            if k == 35 { wb.palette.toggle(); return nil } // P
            if k == 42 { wb.splitActive(down: true); return nil } // \\: 아래로 나누기
        }
        // ⌘⌥← → · ⌃Tab: 이전·다음 탭 (웹 작업대와 같게), ⌃⌘← →: 이웃 칸으로 초점
        if m == [.command, .option] {
            if k == 123 { wb.step(-1); return nil }
            if k == 124 { wb.step(1); return nil }
        }
        if m == [.command, .control] {
            if k == 123 { wb.focusGroup(-1); return nil }
            if k == 124 { wb.focusGroup(1); return nil }
        }
        if k == 48 && m.subtracting(.shift) == .control { wb.step(m.contains(.shift) ? -1 : 1); return nil } // ⌃Tab
        if m == .control && k == 50 { wb.showPanel.toggle(); wb.save(); return nil } // `
        return e
    }
    // 파일 메뉴의 "닫기"(창 닫기)는 ⌘⇧W 로 (⌘W 는 탭 닫기). SwiftUI 가 메뉴를 다시 만들면 다시 고친다
    fixCloseShortcut()
    NotificationCenter.default.addObserver(forName: NSMenu.didAddItemNotification, object: nil, queue: .main) { _ in MainActor.assumeIsolated { fixCloseShortcut() } }
    DispatchQueue.main.asyncAfter(deadline: .now() + 1) { fixCloseShortcut() }
}

@MainActor func fixCloseShortcut() {
    func walk(_ menu: NSMenu) {
        for it in menu.items {
            if it.action == #selector(NSWindow.performClose(_:)), !(it.keyEquivalent == "w" && it.keyEquivalentModifierMask == [.command, .shift]) {
                it.keyEquivalent = "w"
                it.keyEquivalentModifierMask = [.command, .shift]
            }
            if let sub = it.submenu { walk(sub) }
        }
    }
    if let m = NSApp.mainMenu { walk(m) }
}
