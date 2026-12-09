// 세션 탭의 터미널: Ghostty 엔진의 네이티브 터미널 뷰를 칸 안에 그대로 둔다 (웹 위에 겹치지 않아 잘리거나 어긋나지 않는다).
// 출력·입력·크기는 서버의 앱 터미널 웹소켓(/api/term/ws)으로 주고받는다:
//   서버 → 앱: 바이너리 = 출력, 글 = {"t":"replay"} …(지난 출력) {"t":"live"} · {"t":"exit"} · {"t":"gone"} · {"t":"size"}
//   앱 → 서버: {"t":"i","d":"키 입력"} · {"t":"r","c":열,"r":줄}
import AppKit
import GhosttyTerminal
import SwiftUI

final class TermView: AppTerminalView {
    /// 이 터미널을 누르면(초점을 받으면): 그 칸에 초점을 옮긴다
    var focusHook: (() -> Void)?
    override func becomeFirstResponder() -> Bool {
        let ok = super.becomeFirstResponder()
        if ok { focusHook?() }
        return ok
    }
    /// 앱 단축키는 터미널이 먹지 않고 메뉴로 (⌘W·⌘N·⌘1~9·⌘⇧[ ] 등)
    override func performKeyEquivalent(with event: NSEvent) -> Bool {
        let m = event.modifierFlags.intersection(.deviceIndependentFlagsMask)
        if m.contains(.command), let menu = NSApp.mainMenu, menu.performKeyEquivalent(with: event) { return true }
        return super.performKeyEquivalent(with: event)
    }
}

@MainActor final class TermLinks: TerminalSurfaceOpenURLHandlingDelegate, TerminalSurfaceMouseShapeDelegate {
    func terminalShouldHandleOpenURL(_ url: String, kind: TerminalOpenURLKind) -> Bool {
        let raw = url.trimmingCharacters(in: .whitespacesAndNewlines)
        let fixed = raw.lowercased().hasPrefix("www.") ? "https://" + raw : raw
        if let u = URL(string: fixed), let s = u.scheme?.lowercased(), ["http", "https", "mailto"].contains(s) { NSWorkspace.shared.open(u) }
        return true
    }
    func terminalDidChangeMouseShape(_ shape: TerminalMouseShape) {
        switch shape {
        case .pointer: NSCursor.pointingHand.set()
        case .text: NSCursor.iBeam.set()
        default: NSCursor.arrow.set()
        }
    }
}

/// 터미널 글자 (설정 → 터미널 글자): 크기 · 글꼴(비면 시스템 고정폭) · 한글 글꼴
enum TermLook {
    static let defaultSize: Double = 14
    static let defaultKo = "Apple SD Gothic Neo"
    static var size: Double { (livePref("hf.termSize") as? Double) ?? defaultSize }
    static var font: String { (livePref("hf.termFont") as? String) ?? "" }
    static var ko: String { (livePref("hf.termKo") as? String) ?? defaultKo }
}

func termConfig(light: Bool) -> TerminalConfiguration {
    let font = TermLook.font, ko = TermLook.ko, size = TermLook.size
    return TerminalConfiguration { b in
        b.withCustom("font-family", "")
        if font.isEmpty {
            b.withFontFamily(".AppleSystemUIFontMonospaced")
            b.withCustom("font-family", "SF Mono")
        } else {
            b.withFontFamily(font)
        }
        b.withCustom("font-family", "Menlo")
        b.withCustom("font-family", ko)
        b.withFontSize(Float(size))
        b.withBackground(light ? "#ffffff" : "#141517")
        b.withForeground(light ? "#111214" : "#e9eaec")
        b.withCursorStyleBlink(true)
        b.withWindowPaddingX(10)
        b.withWindowPaddingY(8)
        // 앱 단축키는 앱이 받는다
        for k in ["super+k", "super+comma", "super+n", "super+t", "super+w", "super+d", "super+shift+d", "super+f", "super+p", "super+shift+p", "super+b",
                  "super+shift+bracket_left", "super+shift+bracket_right", "super+one", "super+two", "super+three", "super+four", "super+five",
                  "super+six", "super+seven", "super+eight", "super+nine", "super+alt+left", "super+alt+right"] {
            b.withCustom("keybind", "\(k)=unbind")
        }
        if light { b.withMinimumContrast(4.5) }
    }
}

/// 칸에 넣는 터미널 (앱 터미널 · 대화 터미널)
@MainActor protocol TermSurface: ObservableObject {
    var view: TermView { get }
    func fit()
    func focus()
    func setVisible(_ on: Bool)
}

/// 터미널 하나와 그 웹소켓 (탭이 살아 있는 동안 붙들어 둔다)
@MainActor final class TermLink: ObservableObject, TermSurface {
    let termId: String
    let session: InMemoryTerminalSession
    let view: TermView
    let controller: TerminalController
    let links = TermLinks()
    @Published var ended = false
    var onFocus: (() -> Void)? { didSet { view.focusHook = onFocus } }
    private var socket: URLSessionWebSocketTask?
    private var replaying = false
    private var lastSize: (UInt16, UInt16)?
    /// 서버(그 PTY)에 마지막으로 보낸 크기 · 모아 보내기 대기
    private var sentSize: (UInt16, UInt16)?
    private var pendingSize: DispatchWorkItem?
    private var typed = false

    /// 다른 Mac 의 세션이면 그 기기 id (터미널을 그 Mac 으로 잇는다)
    let device: String?

    init(termId: String, light: Bool, device: String? = nil) {
        self.termId = termId
        self.device = device
        var sendRef: ((String) -> Void)?
        var sizeRef: ((UInt16, UInt16) -> Void)?
        session = InMemoryTerminalSession(
            write: { data in let s = String(decoding: data, as: UTF8.self); DispatchQueue.main.async { sendRef?(s) } },
            resize: { vp in let c = vp.columns, r = vp.rows; DispatchQueue.main.async { sizeRef?(c, r) } },
            suppressesPixelOnlyResizes: true
        )
        controller = TerminalController(configuration: termConfig(light: light))
        view = TermView(frame: .zero)
        view.controller = controller
        view.delegate = links
        view.configuration = TerminalSurfaceOptions(backend: .inMemory(session))
        view.autoresizingMask = [.width, .height]
        sendRef = { [weak self] s in self?.sendJSON(["t": "i", "d": s]) }
        // 크기 바뀜은 잠깐(0.15초) 모았다가 진짜로 달라졌을 때만 한 번 보낸다.
        // (자주 보내면 Claude Code 가 그때마다 화면을 다시 그려 윗줄이 겹치거나 밀린다)
        sizeRef = { [weak self] c, r in
            guard let self else { return }
            self.lastSize = (c, r)
            self.pendingSize?.cancel()
            let w = DispatchWorkItem { [weak self] in
                guard let self, let (c, r) = self.lastSize else { return }
                if let s = self.sentSize, s == (c, r) { return }
                self.sentSize = (c, r)
                self.sendJSON(["t": "r", "c": Int(c), "r": Int(r)])
            }
            self.pendingSize = w
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.15, execute: w)
        }
        connect()
    }

    func connect() {
        var req = URLRequest(url: Server.shared.termSocketURL(termId, device: device))
        req.setValue(Server.shared.originFor(device), forHTTPHeaderField: "Origin")
        let ws = URLSession.shared.webSocketTask(with: req)
        socket = ws
        ws.resume()
        receive()
        if let (c, r) = lastSize { sentSize = (c, r); sendJSON(["t": "r", "c": Int(c), "r": Int(r)]) }
    }

    private func receive() {
        socket?.receive { [weak self] result in
            DispatchQueue.main.async {
                guard let self else { return }
                switch result {
                case .failure:
                    self.ended = true
                case .success(let msg):
                    switch msg {
                    case .data(let d):
                        if self.replaying { self.session.receiveReplay(d) } else { self.session.receive(d) }
                    case .string(let s):
                        if let v = try? JSONSerialization.jsonObject(with: Data(s.utf8)) as? [String: Any], let t = v["t"] as? String {
                            switch t {
                            case "replay": self.replaying = true
                            case "live": self.replaying = false; self.fit(); self.testType()
                            case "exit", "gone": self.ended = true
                            default: break
                            }
                        }
                    @unknown default: break
                    }
                    self.receive()
                }
            }
        }
    }

    private func sendJSON(_ v: [String: Any]) {
        guard let data = try? JSONSerialization.data(withJSONObject: v), let s = String(data: data, encoding: .utf8) else { return }
        socket?.send(.string(s)) { _ in }
    }

    /// 시험: HF_TYPE 의 글자를 터미널에 친다 (사람이 친 것과 같은 길: Ghostty → 웹소켓 → 서버)
    private func testType() {
        guard !typed, let t = ProcessInfo.processInfo.environment["HF_TYPE"] else { return }
        typed = true
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.5) { [weak self] in
            guard let self else { return }
            self.view.insertText(t, replacementRange: NSRange(location: NSNotFound, length: 0))
            // 엔터는 키 누름으로 (글자 넣기는 붙여넣기로 들어가 줄바꿈이 실행되지 않는다)
            for type in [NSEvent.EventType.keyDown, .keyUp] {
                if let e = NSEvent.keyEvent(with: type, location: .zero, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: self.view.window?.windowNumber ?? 0, context: nil, characters: "\r", charactersIgnoringModifiers: "\r", isARepeat: false, keyCode: 36) {
                    if type == .keyDown { self.view.keyDown(with: e) } else { self.view.keyUp(with: e) }
                }
            }
        }
    }

    func setLight(_ light: Bool) { _ = controller.setTerminalConfiguration(termConfig(light: light)) }
    func fit() { view.fitToSize() }
    func focus() { view.window?.makeFirstResponder(view) }
    func setVisible(_ on: Bool) { view.setSurfaceVisible(on) }
    func close() { socket?.cancel(with: .goingAway, reason: nil); socket = nil; view.setSurfaceVisible(false) }
}

/// SwiftUI 칸에 터미널 뷰를 그대로 (칸 크기를 따라 늘고 준다)
struct TerminalPane<L: TermSurface>: NSViewRepresentable {
    @ObservedObject var link: L
    /// 칸에서 고른 탭이라 보임 (그리기)
    var visible: Bool
    /// 초점 칸의 고른 탭이라 키 입력을 받음
    var focus: Bool

    /// 보이기 시작했는지 알려고 (그때만 크기를 맞춘다)
    final class Coordinator { var shown = false; var focused = false }
    func makeCoordinator() -> Coordinator { Coordinator() }

    func makeNSView(context: Context) -> NSView {
        let box = NSView(frame: .zero)
        link.view.frame = box.bounds
        link.view.autoresizingMask = [.width, .height]
        box.addSubview(link.view)
        return box
    }

    func updateNSView(_ box: NSView, context: Context) {
        if link.view.superview !== box {
            box.subviews.forEach { $0.removeFromSuperview() }
            link.view.removeFromSuperview()
            link.view.frame = box.bounds
            box.addSubview(link.view)
        }
        link.setVisible(visible)
        // 크기 맞추기·초점은 보이기 시작할 때(또는 초점을 막 받을 때)만.
        // 예전에는 화면이 다시 그려질 때마다(목록이 바뀌기만 해도) 맞춰서 크기가 흔들리고 Claude Code 화면이 조금씩 깨졌다.
        // 칸 크기가 바뀌는 것은 뷰가 스스로 따라간다 (autoresizing)
        let c = context.coordinator
        let becameVisible = visible && !c.shown
        let becameFocused = visible && focus && !c.focused
        c.shown = visible
        c.focused = visible && focus
        if becameVisible || becameFocused {
            DispatchQueue.main.async { if becameVisible { link.fit() }; if focus { link.focus() } }
        }
    }
}
