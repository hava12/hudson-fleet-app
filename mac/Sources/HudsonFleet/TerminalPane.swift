// 세션 탭의 터미널: Ghostty 엔진의 네이티브 터미널 뷰를 칸 안에 그대로 둔다 (웹 위에 겹치지 않아 잘리거나 어긋나지 않는다).
// 출력·입력·크기는 서버의 앱 터미널 웹소켓(/api/term/ws)으로 주고받는다:
//   서버 → 앱: 바이너리 = 출력, 글 = {"t":"replay"} …(지난 출력) {"t":"live"} · {"t":"exit"} · {"t":"gone"} · {"t":"size"}
//   앱 → 서버: {"t":"i","d":"키 입력"} · {"t":"r","c":열,"r":줄}
import AppKit
import GhosttyTerminal
import Network
import SwiftUI

/// 깨어남·네트워크 바뀜 알림: Mac 이 잠들었다 깨거나 와이파이·테더링이 바뀌면 열린 터미널들이 바로 다시 잇게 한다
/// (그냥 두면 다시 잇기를 그만둔 터미널은 그대로 멈춰 있고, 다시 잇는 중인 것도 다음 차례까지 기다린다)
@MainActor final class NetKick {
    static let shared = NetKick()
    static let name = Notification.Name("hf.netKick")
    private let monitor = NWPathMonitor()
    private var seen: String?

    private init() {
        NSWorkspace.shared.notificationCenter.addObserver(forName: NSWorkspace.didWakeNotification, object: nil, queue: .main) { _ in
            NotificationCenter.default.post(name: NetKick.name, object: nil)
        }
        monitor.pathUpdateHandler = { path in
            // 망이 있고, 쓰는 망(와이파이·유선·테더링)이 바뀌었을 때만 (처음 한 번은 그냥 기억)
            let sig = path.status == .satisfied ? path.availableInterfaces.map(\.name).joined(separator: ",") : ""
            Task { @MainActor in
                let k = NetKick.shared
                defer { k.seen = sig }
                guard let old = k.seen, !sig.isEmpty, sig != old else { return }
                NotificationCenter.default.post(name: NetKick.name, object: nil)
            }
        }
        monitor.start(queue: DispatchQueue(label: "hf.netkick"))
    }

    /// 지켜보기 시작 (처음 부를 때 한 번)
    func start() {}
}

final class TermView: AppTerminalView {
    /// 이 터미널을 누르면(초점을 받으면): 그 칸에 초점을 옮긴다
    var focusHook: (() -> Void)?
    /// 한글 등 입력기로 조합 중인 글자 (미리 그리기가 미리 그린 글자 뒤에 이어 그린다 — 터미널은 커서 칸에 그리므로 겹치지 않게)
    private(set) var composing = ""
    var onComposing: (() -> Void)?
    override func setMarkedText(_ string: Any, selectedRange: NSRange, replacementRange: NSRange) {
        super.setMarkedText(string, selectedRange: selectedRange, replacementRange: replacementRange)
        composing = (string as? NSAttributedString)?.string ?? (string as? String) ?? ""
        onComposing?()
    }
    override func unmarkText() {
        super.unmarkText()
        composing = ""
        onComposing?()
    }
    override func insertText(_ string: Any, replacementRange: NSRange) {
        composing = ""
        super.insertText(string, replacementRange: replacementRange)
        onComposing?()
    }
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

    // ⌘+클릭 링크: Claude Code 처럼 마우스를 가져가는 프로그램(마우스 보고 모드)이 돌면 Ghostty 는 클릭을 그 프로그램에 넘겨
    // 링크를 보지 않는다. 그동안 ⌘ 를 누른 채 움직이면(버튼은 안 누른 채) ⇧ 를 더해 넘긴다 — Ghostty 는 ⇧ 가 눌리면 마우스 보고를
    // 건너뛰고 링크를 찾아 손가락 커서와 그 주소를 알려 준다 (mouse-shift-capture = never, link-previews = true).
    // 링크 위에서 ⌘ 로 누르면 그 누름·끌기·뗌은 터미널에 넘기지 않고 뗄 때 앱이 그 주소를 연다 (선택이 늘어나거나 프로그램이
    // 짝 없는 끌기를 받지 않게). 링크가 아닌 곳의 ⌘+클릭·끌기는 원래대로 프로그램에 간다.
    // 마우스 보고가 꺼져 있으면 Ghostty 가 그대로 ⌘+클릭을 처리한다 (⇧ 를 더하면 오히려 링크가 안 맞는다).
    /// 프로그램이 켠 마우스 보고 모드 (앱 터미널은 받은 출력으로 따라간다)
    var mouseModes = MouseModes()
    /// 링크 위에서 ⌘ 로 누른 주소 (떼면 연다)
    private var linkPress: String?
    private var cmdHover = false
    private var links: TermLinks? { delegate as? TermLinks }
    private var captured: Bool { mouseModes.on }
    private func moved(_ e: NSEvent, at p: NSPoint? = nil, mods: NSEvent.ModifierFlags) -> NSEvent? {
        NSEvent.mouseEvent(with: .mouseMoved, location: p ?? e.locationInWindow, modifierFlags: mods, timestamp: e.timestamp,
                           windowNumber: e.windowNumber, context: nil, eventNumber: 0, clickCount: 0, pressure: 0)
    }
    override func mouseMoved(with event: NSEvent) {
        // 버튼을 누른 채 끄는 것도 여기로 온다 (부모의 mouseDragged → mouseMoved)
        guard event.type == .mouseMoved else {
            if linkPress == nil { super.mouseMoved(with: event) }
            return
        }
        let cmd = event.modifierFlags.contains(.command)
        if captured, cmd || cmdHover, let m = moved(event, mods: event.modifierFlags.union(.shift)) {
            // ⌘ 를 막 뗐으면 ⇧ 만 더해 한 번 더 넘겨 링크 표시(손가락 커서)를 지운 뒤 진짜 움직임을 넘긴다
            cmdHover = cmd
            super.mouseMoved(with: m)
            if cmd { return }
        }
        super.mouseMoved(with: event)
    }
    override func mouseDown(with event: NSEvent) {
        linkPress = nil
        if captured, event.modifierFlags.contains(.command) {
            // 움직이지 않고 ⌘ 만 눌렀을 수도 있다: 그 자리 링크를 먼저 확인
            if let m = moved(event, mods: event.modifierFlags.union(.shift)) { super.mouseMoved(with: m) }
            if links?.pointing == true, let u = links?.hoverURL, !u.isEmpty { linkPress = u; return }
        }
        super.mouseDown(with: event)
    }
    override func mouseUp(with event: NSEvent) {
        if let u = linkPress {
            linkPress = nil
            links?.open(u, kind: "hover")
            return
        }
        super.mouseUp(with: event)
    }
    /// ⌘ 를 누르거나 떼면 지금 마우스 자리에서 링크 표시를 다시 본다 (움직이지 않아도 손가락 커서가 바로)
    override func flagsChanged(with event: NSEvent) {
        super.flagsChanged(with: event)
        guard captured || cmdHover, NSEvent.pressedMouseButtons == 0, let w = window else { return }
        let p = w.mouseLocationOutsideOfEventStream
        guard bounds.contains(convert(p, from: nil)) else { return }
        let cmd = event.modifierFlags.contains(.command)
        guard cmd != cmdHover else { return }
        cmdHover = cmd
        if let m = moved(event, at: p, mods: event.modifierFlags.union(.shift)) { super.mouseMoved(with: m) }
        // ⌘ 를 뗐으면 진짜 키 상태로 한 번 더 (Ghostty 에 ⇧ 가 남아 휠·클릭 보고에 붙지 않게)
        if !cmd, let m = moved(event, at: p, mods: event.modifierFlags) { super.mouseMoved(with: m) }
    }
}

/// 터미널 출력에서 마우스 보고 모드(DEC 9·1000·1002·1003)를 켜고 끄는 것을 따라간다. Ghostty 처럼 하나만 기억한다:
/// 어느 것을 켜도 켜짐, 어느 것을 꺼도 꺼짐. 조각 사이에 잘린 글자열은 다음 조각과 이어 본다. ESC c(전체 초기화)면 끈다.
struct MouseModes {
    private(set) var on = false
    private var tail: [UInt8] = []
    static let tracked: Set<Int> = [9, 1000, 1002, 1003]
    mutating func reset() { on = false; tail = [] }
    mutating func feed(_ d: Data) {
        guard !tail.isEmpty || d.contains(0x1b) else { return }
        let b = tail + [UInt8](d)
        tail = []
        var i = 0
        while i < b.count {
            guard b[i] == 0x1b else { i += 1; continue }
            guard i + 1 < b.count else { tail = Array(b[i...]); return }
            if b[i + 1] == 0x63 { on = false; i += 2; continue }  // ESC c
            guard b[i + 1] == 0x5b else { i += 1; continue }      // ESC [
            guard i + 2 < b.count else { tail = Array(b[i...]); return }
            guard b[i + 2] == 0x3f else { i += 2; continue }      // ?
            var j = i + 3, nums: [Int] = [], cur = 0, has = false
            while j < b.count, (0x30...0x39).contains(b[j]) || b[j] == 0x3b {
                if b[j] == 0x3b { if has { nums.append(cur) }; cur = 0; has = false } else { cur = min(cur * 10 + Int(b[j] - 0x30), 99999); has = true }
                j += 1
            }
            guard j < b.count else { if j - i < 64 { tail = Array(b[i...]) }; return }
            if has { nums.append(cur) }
            if b[j] == 0x68 || b[j] == 0x6c {                      // h / l
                if nums.contains(where: { MouseModes.tracked.contains($0) }) { on = b[j] == 0x68 }
            }
            i = j + 1
        }
    }
}

@MainActor final class TermLinks: TerminalSurfaceOpenURLHandlingDelegate, TerminalSurfaceMouseShapeDelegate, TerminalSurfaceHoverLinkDelegate, TerminalSurfaceGridResizeDelegate,
    TerminalSurfaceClipboardConfirmationDelegate {
    /// 붙여넣기 확인: Ghostty 는 붙여넣기 보호 모드(2004)를 켜지 않은 프로그램에 줄바꿈이 든 글을 붙여 넣으면 묻는데,
    /// 이 대리가 없으면 라이브러리가 묻지 않고 거절해 여러 줄 붙여넣기가 소리 없이 막혔다.
    /// allowPaste 면 묻지 않고 받는다 (앱이 직접 그리는 대화 입력 줄 — 엔터로 실행되지 않는다). 아니면 Ghostty 처럼 묻는다.
    /// 프로그램이 클립보드를 읽으려는 것(OSC 52) 등은 지금처럼 막는다
    var allowPaste = false
    func terminalDidRequestClipboardConfirmation(_ request: TerminalClipboardConfirmationRequest) {
        guard request.kind == .paste else { request.respond(allow: false); return }
        if allowPaste { request.respond(allow: true); return }
        // 붙여넣기 처리 중에 창을 띄우지 않게 다음 차례에 묻는다
        Task { @MainActor in
            let lines = request.contents.split(separator: "\n", omittingEmptySubsequences: false)
            var peek = lines.prefix(4).joined(separator: "\n")
            if peek.count > 300 { peek = String(peek.prefix(300)) + "…" } else if lines.count > 4 { peek += "\n…" }
            let a = NSAlert()
            a.messageText = "여러 줄을 붙여 넣을까요?"
            a.informativeText = "지금 터미널의 프로그램은 붙여넣기를 따로 받지 않아, 줄마다 엔터를 친 것처럼 바로 실행될 수 있어요 (\(lines.count)줄).\n\n\(peek)"
            a.addButton(withTitle: "붙여 넣기")
            a.addButton(withTitle: "취소")
            request.respond(allow: a.runModal() == .alertFirstButtonReturn)
        }
    }
    /// 칸 크기가 바뀜 (화소: 칸 너비). 미리 그리기가 글자 폭을 맞추는 데 쓴다
    var onCell: ((UInt32) -> Void)?
    func terminalDidResize(_ size: TerminalGridMetrics) {
        if size.cellWidthPixels > 0 { onCell?(size.cellWidthPixels) }
    }
    /// 시험: HF_LINK_PROBE=<파일> 이면 브라우저를 열지 않고 그 파일에 적는다
    static let probeOut = ProcessInfo.processInfo.environment["HF_LINK_PROBE"]
    static func probeLog(_ s: String) {
        guard let p = probeOut, let d = (s + "\n").data(using: .utf8) else { return }
        if let h = FileHandle(forWritingAtPath: p) { h.seekToEndOfFile(); h.write(d); try? h.close() } else { try? d.write(to: URL(fileURLWithPath: p)) }
    }
    /// 손가락 커서로 바뀌었는지 (링크 위인지)
    var pointing = false
    /// 마우스가 올라간 링크 주소 (Ghostty 가 알려 준다. 없으면 nil)
    var hoverURL: String?
    func terminalShouldHandleOpenURL(_ url: String, kind: TerminalOpenURLKind) -> Bool {
        open(url, kind: "\(kind)")
        return true
    }
    func terminalDidUpdateHoverLink(_ url: String?) {
        hoverURL = url.flatMap { $0.isEmpty ? nil : $0 }
    }
    /// http·https·mailto 만 기본 브라우저로 연다 (www. 은 https). 파일·앱 실행 주소는 열지 않는다
    func open(_ url: String, kind: String) {
        let raw = url.trimmingCharacters(in: .whitespacesAndNewlines)
        let fixed = raw.lowercased().hasPrefix("www.") ? "https://" + raw : raw
        if TermLinks.probeOut != nil { TermLinks.probeLog("open \(kind) \(fixed)"); return }
        if let u = URL(string: fixed), let s = u.scheme?.lowercased(), ["http", "https", "mailto"].contains(s) { NSWorkspace.shared.open(u) }
    }
    func terminalDidChangeMouseShape(_ shape: TerminalMouseShape) {
        pointing = shape == .pointer
        switch shape {
        case .pointer: NSCursor.pointingHand.set()
        case .text: NSCursor.iBeam.set()
        default: NSCursor.arrow.set()
        }
    }
}

/// 터미널 색 (설정 → 터미널 → 색). 앱 모양(밝게·어둡게)과 따로 정한다.
/// 기본 어둡게·밝게는 지금까지 앱 터미널이 실제로 그리던 색이다 (Ghostty 라이브러리의 기본 테마 Afterglow·Alabaster —
/// 예전에는 앱 모양에 따라 이 테마가 앱이 정한 바탕색 위에 덮였다)
struct TermTheme: Identifiable {
    let id: String
    let name: String
    let light: Bool
    let bg: String
    let fg: String
    let cursor: String
    let selBg: String
    var selFg: String? = nil
    let palette: [String]

    static let all: [TermTheme] = [
        TermTheme(id: "dark", name: "기본 어둡게", light: false, bg: "#212121", fg: "#d0d0d0", cursor: "#d0d0d0", selBg: "#303030",
                  palette: ["#151515", "#ac4142", "#7e8e50", "#e4b567", "#6c99bb", "#9f4e86", "#7dd5cf", "#d0d0d0",
                            "#505050", "#ac4142", "#7e8e50", "#e4b567", "#6c99bb", "#9f4e86", "#7dd5cf", "#f5f5f5"]),
        TermTheme(id: "light", name: "밝게", light: true, bg: "#f7f7f7", fg: "#000000", cursor: "#007acc", selBg: "#c9d0d9",
                  palette: ["#000000", "#aa3731", "#448c27", "#cb8800", "#325cc0", "#7a3e9d", "#0083b2", "#f7f7f7",
                            "#777777", "#f03e31", "#60cb00", "#ffbc5d", "#007acc", "#e64ce6", "#00aacb", "#f7f7f7"]),
        TermTheme(id: "night", name: "푸른 밤", light: false, bg: "#0e1726", fg: "#d5dceb", cursor: "#7fb4ff", selBg: "#26406a", selFg: "#eef2fa",
                  palette: ["#1b2638", "#f2777a", "#8fd19e", "#f5c97a", "#74a8f5", "#c49cf0", "#6fd3d8", "#c9d2e3",
                            "#4a5a75", "#ff8f8f", "#a6e3b3", "#ffd98f", "#94bdff", "#d6b5ff", "#8fe6ea", "#eef2fa"]),
        TermTheme(id: "paper", name: "종이", light: true, bg: "#f6f1e5", fg: "#2a2620", cursor: "#b4532a", selBg: "#e2d6b8", selFg: "#2a2620",
                  palette: ["#2a2620", "#b23a2f", "#4c7a2e", "#946508", "#2f5d9e", "#8a3f8f", "#1f7672", "#d9d1bf",
                            "#7d7466", "#c94f3f", "#5e8f3a", "#a87810", "#3f72b8", "#a052a5", "#2a8a86", "#fbf8f0"]),
    ]
    static let defaultId = "dark"
    static func find(_ id: String) -> TermTheme { all.first { $0.id == id } ?? all[0] }

    /// Ghostty 에 넘기는 색 설정. 라이브러리의 테마 자리(설정보다 나중에 적용된다)에 밝게·어둡게 모두 이것을 넣는다
    var ghostty: TerminalTheme {
        let c = TerminalConfiguration { b in
            b.withBackground(bg)
            b.withForeground(fg)
            b.withCursorColor(cursor)
            b.withSelectionBackground(selBg)
            if let f = selFg { b.withSelectionForeground(f) }
            for (i, col) in palette.enumerated() { b.withPalette(i, color: col) }
            // 밝은 바탕: 어두운 화면용 색(Claude Code 의 어두운 테마 등)도 읽히게 글자 대비를 올린다
            if light { b.withMinimumContrast(4.5) }
        }
        return TerminalTheme(light: c, dark: c)
    }
}

/// 터미널 글자·색 (설정 → 터미널): 크기 · 글꼴(비면 시스템 고정폭) · 한글 글꼴 · 색 테마
enum TermLook {
    static let defaultSize: Double = 14
    static let defaultKo = "Apple SD Gothic Neo"
    static var size: Double { (livePref("hf.termSize") as? Double) ?? defaultSize }
    static var font: String { (livePref("hf.termFont") as? String) ?? "" }
    static var ko: String { (livePref("hf.termKo") as? String) ?? defaultKo }
    static var themeId: String { (livePref("hf.termTheme") as? String) ?? TermTheme.defaultId }
    static var theme: TermTheme { TermTheme.find(themeId) }
}

/// 터미널 글자·여백·단축키 (색은 TermTheme.ghostty — 테마 자리로 따로 넘긴다)
func termConfig() -> TerminalConfiguration {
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
        b.withCursorStyleBlink(true)
        b.withWindowPaddingX(10)
        b.withWindowPaddingY(8)
        // ⇧ 는 프로그램이 달라고 해도 마우스 보고를 건너뛴다 → ⌘+클릭 링크(TermView)가 Claude Code 안에서도 된다
        b.withCustom("mouse-shift-capture", "never")
        // 링크 위에 올리면 그 주소를 앱에 알려 준다 (마우스 보고 중의 ⌘+클릭은 앱이 이 주소를 연다)
        b.withCustom("link-previews", "true")
        // 앱 단축키는 앱이 받는다
        for k in ["super+k", "super+comma", "super+n", "super+t", "super+w", "super+d", "super+shift+d", "super+f", "super+p", "super+shift+p", "super+b",
                  "super+shift+bracket_left", "super+shift+bracket_right", "super+one", "super+two", "super+three", "super+four", "super+five",
                  "super+six", "super+seven", "super+eight", "super+nine", "super+alt+left", "super+alt+right"] {
            b.withCustom("keybind", "\(k)=unbind")
        }
    }
}

extension TerminalController {
    /// 설정 → 터미널의 글자·색을 다시 적용
    func relook() {
        _ = setTerminalConfiguration(termConfig())
        _ = setTheme(TermLook.theme.ghostty)
    }
}

/// 칸에 넣는 터미널 (앱 터미널 · 대화 터미널)
@MainActor protocol TermSurface: ObservableObject {
    var view: TermView { get }
    func fit()
    func focus()
    func setVisible(_ on: Bool)
}

extension TermSurface {
    /// 창에 초점을 가진 칸이 없을 때만 초점을 가져온다 (크기는 건드리지 않는다: 쉬고 있는 다른 Mac 이 크기를 뺏지 않게)
    func takeKeysIfOrphaned() {
        guard let w = view.window, w.firstResponder === w || w.firstResponder == nil else { return }
        w.makeFirstResponder(view)
    }
}

/// 터미널 하나와 그 웹소켓 (탭이 살아 있는 동안 붙들어 둔다).
/// 연결이 끊기면(네트워크가 바뀜·앱 서버가 다시 켜짐·다른 Mac 으로 가는 길이 끊김) 스스로 다시 잇고 지난 출력부터 다시 그린다
@MainActor final class TermLink: ObservableObject, TermSurface {
    let termId: String
    let session: InMemoryTerminalSession
    let view: TermView
    let controller: TerminalController
    let links = TermLinks()
    /// 다시 잇기를 그만둠 (프로세스가 끝났거나 2분 넘게 못 이음) → "다시 잇기" 단추
    @Published var ended = false
    /// 끊겨서 다시 잇는 중
    @Published var retrying = false
    var onFocus: (() -> Void)? { didSet { view.focusHook = onFocus } }
    private var socket: URLSessionWebSocketTask?
    /// 붙어서 서버가 받고 있는지 (끊김·다시 잇는 중이면 false: 그동안 친 글자는 outbox 에 모은다)
    private var live = false
    /// 끊긴 동안 친 글자 (친 때와 함께). 다시 붙으면 보낸다
    private var outbox: [(String, TimeInterval)] = []
    private var replaying = false
    private var lastSize: (UInt16, UInt16)?
    /// 서버(그 PTY)에 마지막으로 보낸 크기 · 모아 보내기 대기
    private var sentSize: (UInt16, UInt16)?
    /// 지금 PTY 크기 (다른 화면 — 다른 Mac 의 같은 세션 — 이 바꾸면 서버가 알려 준다)
    private var ptySize: (UInt16, UInt16)?
    private var pendingSize: DispatchWorkItem?
    private var typed = false
    private var exited = false
    private var closed = false
    /// 한 번이라도 붙었는지 (다시 이을 때 화면을 지우고 지난 출력부터 그린다)
    private var everLive = false
    /// 끊긴 때 (깨어 있던 시간으로 센다: 잠든 동안은 2분에 넣지 않는다)
    private var dropAt: TimeInterval?
    private var tries = 0
    private var lastKick: TimeInterval = 0
    private var pinger: Timer?
    private var kickWatch: NSObjectProtocol?

    /// 다른 Mac 의 세션이면 그 기기 id (터미널을 그 Mac 으로 잇는다)
    let device: String?

    // ── 내 화면에 먼저 그리기 (다른 Mac 의 세션) ──
    // 친 글자를 그 Mac 의 되울림(중계 왕복) 전에 커서 자리에 흐리게 그려 둔다 (mosh 방식). 터미널(Ghostty)은 그대로, 위에 투명한 겹만.
    // 바로 앞에 친 글자의 되울림이 왔을 때만 그린다 (비밀번호처럼 되울림이 없는 곳에서는 그리지 않음). 엔터 뒤에는 다시 확인부터.
    // 되울림이 왔을 글자(보낸 지 왕복 시간의 60%)는 지우고 남은 것은 새 커서 자리에 다시 그린다. 1초 넘게 안 오면 다 지운다
    private var echoView: EchoOverlay?
    private var predicted: [(text: String, at: TimeInterval)] = []
    /// 바로 앞 글자의 되울림이 왔나
    private var echoOK = false
    /// 되울림을 기다리는 글자를 처음 보낸 때 (왕복 시간 재기)
    private var keyAt: TimeInterval?
    /// 되울림까지 걸린 시간 (지수 평균)
    private var rtt: TimeInterval = 0.15
    private var echoTimer: Timer?
    /// 터미널 칸 너비 (화소, 크기가 바뀔 때 터미널이 알려 준다. 커서 칸 자리에는 너비가 오지 않는다)
    private var cellPx: UInt32 = 0

    init(termId: String, device: String? = nil) {
        self.termId = termId
        self.device = device
        var sendRef: ((String) -> Void)?
        var sizeRef: ((UInt16, UInt16) -> Void)?
        var cellRef: ((UInt32) -> Void)?
        session = InMemoryTerminalSession(
            write: { data in let s = String(decoding: data, as: UTF8.self); DispatchQueue.main.async { sendRef?(s) } },
            resize: { vp in let c = vp.columns, r = vp.rows, cw = vp.cellWidthPixels; DispatchQueue.main.async { sizeRef?(c, r); cellRef?(cw) } },
            suppressesPixelOnlyResizes: true
        )
        controller = TerminalController(configuration: termConfig(), theme: TermLook.theme.ghostty)
        view = TermView(frame: .zero)
        view.controller = controller
        view.delegate = links
        view.configuration = TerminalSurfaceOptions(backend: .inMemory(session))
        view.autoresizingMask = [.width, .height]
        sendRef = { [weak self] s in self?.typedInput(s) }
        cellRef = { [weak self] px in if px > 0 { self?.cellPx = px } }
        links.onCell = { [weak self] px in self?.cellPx = px }
        if (device != nil || ProcessInfo.processInfo.environment["HF_PREDICT"] != nil) && ProcessInfo.processInfo.environment["HF_NO_PREDICT"] == nil {
            let o = EchoOverlay(frame: view.bounds)
            o.autoresizingMask = [.width, .height]
            view.addSubview(o)
            echoView = o
            view.onComposing = { [weak self] in self?.drawPredicted() }
        }
        if ProcessInfo.processInfo.environment["HF_DEBUG"] != nil { FileHandle.standardError.write("termlink \(termId) device=\(device ?? "-") predict=\(echoView != nil)\n".data(using: .utf8)!) }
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
        // 소리 없이 끊긴 연결을 알아채려고 20초마다 핑 (15초 안에 답이 없으면 다시 잇는다)
        pinger = Timer.scheduledTimer(withTimeInterval: 20, repeats: true) { [weak self] t in
            DispatchQueue.main.async {
                guard let self else { t.invalidate(); return }
                self.ping()
            }
        }
        // 깨어나거나 네트워크가 바뀌면 바로 다시 잇는다
        NetKick.shared.start()
        kickWatch = NotificationCenter.default.addObserver(forName: NetKick.name, object: nil, queue: .main) { [weak self] _ in
            MainActor.assumeIsolated { self?.kick() }
        }
    }

    /// 깨어남·네트워크 바뀜: 다시 잇는 중이거나 그만뒀으면 지금 바로 다시 (2분도 새로 센다). 붙어 있으면 핑으로 바로 확인
    func kick() {
        guard !closed, !exited else { return }
        guard ended || retrying || socket == nil else { ping(); return }
        // 깨어남과 망 바뀜 알림이 잇달아 오면(와이파이 → VPN …) 막 시작한 다시 잇기를 또 끊지 않는다
        let t = ProcessInfo.processInfo.systemUptime
        if retrying, t - lastKick < 3 { return }
        lastKick = t
        socket?.cancel(with: .goingAway, reason: nil)
        socket = nil
        tries = 0
        dropAt = nil
        ended = false
        retrying = true
        connect()
    }

    func connect() {
        guard !closed else { return }
        var req = URLRequest(url: Server.shared.termSocketURL(termId, device: device))
        req.setValue(Server.shared.originFor(device), forHTTPHeaderField: "Origin")
        let ws = URLSession.shared.webSocketTask(with: req)
        socket = ws
        live = false
        replaying = false
        ws.resume()
        receive(ws)
        if let (c, r) = lastSize { sentSize = (c, r); ptySize = (c, r); sendJSON(["t": "r", "c": Int(c), "r": Int(r)]) }
    }

    private func receive(_ ws: URLSessionWebSocketTask) {
        ws.receive { [weak self] result in
            DispatchQueue.main.async {
                // 다시 이은 뒤에 예전 연결에서 늦게 온 것은 버린다
                guard let self, ws === self.socket else { return }
                switch result {
                case .failure:
                    self.dropped()
                case .success(let msg):
                    switch msg {
                    case .data(let d):
                        self.view.mouseModes.feed(d)
                        if self.replaying { self.session.receiveReplay(d) } else { self.session.receive(d); self.echoArrived() }
                    case .string(let s):
                        if let v = try? JSONSerialization.jsonObject(with: Data(s.utf8)) as? [String: Any], let t = v["t"] as? String {
                            switch t {
                            // 처음 오는 것은 지금 PTY 크기 (붙었다는 뜻)
                            case "size":
                                if let c = v["c"] as? Int, let r = v["r"] as? Int, c > 0, r > 0 { self.ptySize = (UInt16(c), UInt16(r)) }
                                self.connected()
                            case "replay":
                                // 다시 이었으면 화면을 지우고 지난 출력부터 다시 그린다 (겹쳐 그려지지 않게)
                                if self.everLive { self.session.receiveReplay(Data("\u{1b}c".utf8)); self.view.mouseModes.reset() }
                                self.replaying = true
                            case "live": self.replaying = false; self.connected(); self.fit(); self.testType()
                            case "exit": self.exited = true; self.retrying = false; self.ended = true
                            case "gone":
                                if self.exited { self.ended = true } else { self.dropped() }
                                return
                            default: break
                            }
                        }
                    @unknown default: break
                    }
                    self.receive(ws)
                }
            }
        }
    }

    private func connected() {
        live = true
        clearPredicted()
        flushOutbox()
        everLive = true
        tries = 0
        dropAt = nil
        if retrying { retrying = false }
        if ended && !exited { ended = false }
    }

    /// 끊김: 잠깐 뒤 다시 잇는다 (1·2·4·8초, 그 뒤 10초마다). 2분 넘게 못 이으면 그만두고 "다시 잇기" 단추를 보인다
    private func dropped() {
        guard !closed, !exited else { return }
        live = false
        clearPredicted()
        socket?.cancel(with: .goingAway, reason: nil)
        socket = nil
        let now = ProcessInfo.processInfo.systemUptime
        let start = dropAt ?? now
        dropAt = start
        if now - start > 120 {
            retrying = false
            ended = true
            return
        }
        retrying = true
        let wait = min(pow(2, Double(tries)), 10)
        tries += 1
        DispatchQueue.main.asyncAfter(deadline: .now() + wait) { [weak self] in
            guard let self, !self.closed, self.socket == nil else { return }
            self.connect()
        }
    }

    private final class Flag { var on = false }
    private func ping() {
        guard let ws = socket, !closed else { return }
        let answered = Flag()
        ws.sendPing { [weak self] err in
            DispatchQueue.main.async {
                answered.on = true
                guard err != nil, let self, ws === self.socket else { return }
                self.dropped()
            }
        }
        DispatchQueue.main.asyncAfter(deadline: .now() + 15) { [weak self] in
            guard !answered.on, let self, ws === self.socket else { return }
            self.dropped()
        }
    }

    /// 키 입력. 입력하는 화면이 크기를 갖는다: 다른 화면(다른 Mac 의 같은 세션)이 PTY 크기를 바꿔 놨으면 이 칸 크기로 먼저 돌려놓는다
    private func typedInput(_ s: String) {
        // 끊긴 동안(다시 잇는 중) 친 글자는 버리지 않고 모았다가 다시 붙으면 보낸다
        guard live, socket != nil else {
            outbox.append((s, ProcessInfo.processInfo.systemUptime))
            if outbox.count > 4000 { outbox.removeFirst(outbox.count - 4000) }
            return
        }
        // 프로그램의 질문에 터미널이 스스로 한 답·창 초점·마우스 보고로는 크기를 가져가지 않는다
        // (지켜보기만 하는 화면이 그때마다 크기를 되찾으면 키를 치는 쪽 화면이 키마다 깜빡이며 출렁인다)
        if !TermLink.autoReply(s) { claimSize() }
        sendJSON(["t": "i", "d": s])
        predictTyped(s)
    }

    /// 화면의 터미널이 스스로 보낸 것뿐인가 (서버의 auto_reply 와 같은 규칙)
    nonisolated static func autoReply(_ s: String) -> Bool {
        let d = Array(s.utf8)
        var i = 0
        while i < d.count {
            guard d[i] == 0x1b, i + 1 < d.count else { return false }
            switch d[i + 1] {
            case UInt8(ascii: "["):
                var j = i + 2
                if j < d.count, d[j] == UInt8(ascii: "M") {
                    guard j + 3 < d.count else { return false }
                    i = j + 4
                    continue
                }
                let start = j
                while j < d.count, (0x30...0x3f).contains(d[j]) { j += 1 }
                let params = d[start..<j]
                while j < d.count, (0x20...0x2f).contains(d[j]) { j += 1 }
                guard j < d.count else { return false }
                let fin = d[j], lead = params.first
                let ok: Bool
                switch fin {
                case UInt8(ascii: "R"), UInt8(ascii: "t"), UInt8(ascii: "n"): ok = true
                case UInt8(ascii: "c"): ok = lead == UInt8(ascii: "?") || lead == UInt8(ascii: ">") || lead == UInt8(ascii: "=")
                case UInt8(ascii: "u"), UInt8(ascii: "y"): ok = lead == UInt8(ascii: "?")
                case UInt8(ascii: "I"), UInt8(ascii: "O"): ok = params.isEmpty
                case UInt8(ascii: "M"), UInt8(ascii: "m"): ok = lead == UInt8(ascii: "<")
                default: ok = false
                }
                guard ok else { return false }
                i = j + 1
            case UInt8(ascii: "]"), UInt8(ascii: "P"), UInt8(ascii: "_"):
                var j = i + 2
                while true {
                    guard j < d.count else { return false }
                    if d[j] == 0x07 { break }
                    if d[j] == 0x1b, j + 1 < d.count, d[j + 1] == UInt8(ascii: "\\") { j += 1; break }
                    j += 1
                }
                i = j + 1
            default: return false
            }
        }
        return !d.isEmpty
    }

    /// 친 글자를 미리 그린다 (글자만. 엔터·화살표·지우기 같은 것은 미리 그린 것을 지우고 되울림 확인부터 다시)
    private func predictTyped(_ s: String) {
        guard echoView != nil else { return }
        let now = ProcessInfo.processInfo.systemUptime
        let plain = !s.isEmpty && s.unicodeScalars.allSatisfy { $0.value >= 0x20 && $0.value != 0x7F }
        guard plain else {
            clearPredicted()
            if s.contains("\r") || s.contains("\n") { echoOK = false }
            keyAt = nil
            return
        }
        if keyAt == nil { keyAt = now }
        startEchoTimer()
        guard echoOK else { return }
        predicted.append((s, now))
        drawPredicted()
    }

    /// 출력이 왔다: 왕복 시간을 재고, 되울림이 왔을 글자는 지우고 남은 것은 새 커서 자리에
    private func echoArrived() {
        guard echoView != nil else { return }
        let now = ProcessInfo.processInfo.systemUptime
        if let k = keyAt {
            let d = now - k
            if d < 2 {
                rtt = rtt * 0.7 + d * 0.3
                echoOK = true
            }
            keyAt = nil
        }
        guard !predicted.isEmpty else { return }
        predicted.removeAll { now - $0.at >= rtt * 0.6 }
        // 터미널이 출력을 그려 커서가 옮겨 간 뒤에 그 자리에서
        DispatchQueue.main.async { [weak self] in self?.drawPredicted() }
    }

    /// 되울림이 1초(또는 왕복 시간의 4배) 넘게 안 오면: 미리 그린 것을 지우고 다시 확인될 때까지 그리지 않는다
    private func startEchoTimer() {
        guard echoTimer == nil else { return }
        echoTimer = Timer.scheduledTimer(withTimeInterval: 0.1, repeats: true) { [weak self] _ in
            MainActor.assumeIsolated {
                guard let self else { return }
                let now = ProcessInfo.processInfo.systemUptime
                let limit = max(1.0, self.rtt * 4)
                if let k = self.keyAt, now - k > limit { self.keyAt = nil; self.echoOK = false }
                if let first = self.predicted.first, now - first.at > limit { self.echoOK = false; self.clearPredicted() }
                if self.keyAt == nil && self.predicted.isEmpty { self.echoTimer?.invalidate(); self.echoTimer = nil }
            }
        }
    }

    private func clearPredicted() {
        predicted.removeAll()
        echoView?.clear()
    }

    /// 미리 그린 글자(와 그 뒤의 조합 중인 글자)를 지금 커서 칸부터 그린다. 커서 칸은 입력기 후보창 자리(firstRect)로 안다
    private func drawPredicted() {
        guard let o = echoView else { return }
        let text = predicted.map { $0.text }.joined()
        guard !text.isEmpty, let win = view.window else { o.clear(); return }
        let screen = view.firstRect(forCharacterRange: NSRange(location: 0, length: 0), actualRange: nil)
        var cell = view.convert(win.convertFromScreen(screen), from: nil)
        guard cell.height > 1 else { o.clear(); return }
        // 입력기 자리(firstRect)는 너비가 0 이고 x 가 커서 칸의 가운데쯤이다: 칸 너비를 알면 반 칸 당겨 칸 왼쪽에 맞춘다
        if cellPx > 0 {
            cell.size.width = CGFloat(cellPx) / win.backingScaleFactor
            cell.origin.x -= cell.size.width / 2
        }
        let t = TermLook.theme
        let hex = { (s: String) -> UInt32 in UInt32(s.trimmingCharacters(in: CharacterSet(charactersIn: "#")), radix: 16) ?? 0 }
        let size = CGFloat(TermLook.size)
        let font = TermLook.font.isEmpty ? NSFont.monospacedSystemFont(ofSize: size, weight: .regular) : (NSFont(name: TermLook.font, size: size) ?? NSFont.monospacedSystemFont(ofSize: size, weight: .regular))
        o.show(text, composing: view.composing, cell: cell, font: font, fg: NSColor(hex: hex(t.fg)), bg: NSColor(hex: hex(t.bg)))
        if ProcessInfo.processInfo.environment["HF_DEBUG"] != nil { FileHandle.standardError.write("predict \(text.count)자 at \(Int(cell.minX)),\(Int(cell.minY)) cell=\(cell.width) rtt=\(Int(rtt * 1000))ms\n".data(using: .utf8)!) }
    }

    /// 모아 둔 글자를 보낸다. 10초 넘게 지난 것은 버린다 (한참 뒤에 엔터가 들어가 뜻밖의 명령이 실행되지 않게)
    private func flushOutbox() {
        guard !outbox.isEmpty else { return }
        let now = ProcessInfo.processInfo.systemUptime
        let text = outbox.filter { now - $0.1 <= 10 }.map { $0.0 }.joined()
        outbox = []
        guard !text.isEmpty else { return }
        claimSize()
        sendJSON(["t": "i", "d": text])
    }

    private func claimSize() {
        guard let my = lastSize, let p = ptySize, p != my else { return }
        sentSize = my
        ptySize = my
        sendJSON(["t": "r", "c": Int(my.0), "r": Int(my.1)])
    }

    private func sendJSON(_ v: [String: Any]) {
        guard let data = try? JSONSerialization.data(withJSONObject: v), let s = String(data: data, encoding: .utf8) else { return }
        socket?.send(.string(s)) { _ in }
    }

    /// 시험: HF_TYPE 의 글자를 터미널에 친다 (사람이 친 것과 같은 길: Ghostty → 웹소켓 → 서버)
    private func testType() {
        if !typed, let steps = ProcessInfo.processInfo.environment["HF_TYPE_STEPS"] {
            typed = true
            let parts = steps.split(separator: "|").map(String.init)
            for (i, p) in parts.enumerated() {
                DispatchQueue.main.asyncAfter(deadline: .now() + 0.8 + Double(i) * 1.2) { [weak self] in
                    guard let self else { return }
                    self.view.window?.makeFirstResponder(self.view)
                    // 한 덩어리 안의 쉼표로 나눈 글자는 30ms 간격으로 하나씩 키 누름으로 (사람이 치듯. 키 누름 밖의 글자 넣기는 붙여넣기로 간다)
                    let keys = p.split(separator: ",").map(String.init)
                    for (j, k) in keys.enumerated() {
                        DispatchQueue.main.asyncAfter(deadline: .now() + Double(j) * 0.03) { [weak self] in
                            guard let self else { return }
                            for type in [NSEvent.EventType.keyDown, .keyUp] {
                                if let e = NSEvent.keyEvent(with: type, location: .zero, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: self.view.window?.windowNumber ?? 0, context: nil, characters: k, charactersIgnoringModifiers: k, isARepeat: false, keyCode: 0) {
                                    if type == .keyDown { self.view.keyDown(with: e) } else { self.view.keyUp(with: e) }
                                }
                            }
                        }
                    }
                    guard i == parts.count - 1, let snap = ProcessInfo.processInfo.environment["HF_TYPE_SNAP"] else { return }
                    DispatchQueue.main.asyncAfter(deadline: .now() + Double(keys.count - 1) * 0.03 + 0.04) { [weak self] in
                        guard let v = self?.view.window?.contentView, let rep = v.bitmapImageRepForCachingDisplay(in: v.bounds) else { return }
                        v.cacheDisplay(in: v.bounds, to: rep)
                        try? rep.representation(using: .png, properties: [:])?.write(to: URL(fileURLWithPath: snap))
                    }
                }
            }
            return
        }
        guard !typed, let t = ProcessInfo.processInfo.environment["HF_TYPE"] else { return }
        typed = true
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.5) { [weak self] in
            guard let self else { return }
            if ProcessInfo.processInfo.environment["HF_TYPE_OFFLINE"] != nil { self.dropped() }
            self.view.insertText(t, replacementRange: NSRange(location: NSNotFound, length: 0))
            // 엔터는 키 누름으로 (글자 넣기는 붙여넣기로 들어가 줄바꿈이 실행되지 않는다)
            for type in [NSEvent.EventType.keyDown, .keyUp] {
                if let e = NSEvent.keyEvent(with: type, location: .zero, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: self.view.window?.windowNumber ?? 0, context: nil, characters: "\r", charactersIgnoringModifiers: "\r", isARepeat: false, keyCode: 36) {
                    if type == .keyDown { self.view.keyDown(with: e) } else { self.view.keyUp(with: e) }
                }
            }
            if TermLinks.probeOut != nil { DispatchQueue.main.asyncAfter(deadline: .now() + 2.5) { [weak self] in self?.probeLinks() } }
        }
    }

    /// 시험(HF_LINK_PROBE): ⌘ 를 누른 채 마우스를 화면 위에서 훑어 손가락 커서가 되는 자리를 찾고, 거기서 ⌘+클릭한다
    private func probeLinks() {
        let v = view
        guard let w = v.window else { TermLinks.probeLog("no window"); return }
        w.makeFirstResponder(v)
        func ev(_ t: NSEvent.EventType, _ p: NSPoint, _ mods: NSEvent.ModifierFlags) -> NSEvent? {
            NSEvent.mouseEvent(with: t, location: v.convert(p, to: nil), modifierFlags: mods, timestamp: ProcessInfo.processInfo.systemUptime,
                               windowNumber: w.windowNumber, context: nil, eventNumber: 0, clickCount: t == .mouseMoved ? 0 : 1, pressure: t == .leftMouseDown ? 1 : 0)
        }
        let h = v.bounds.height, wd = v.bounds.width
        TermLinks.probeLog("view \(Int(wd))x\(Int(h)) flipped=\(v.isFlipped)")
        func sweep(_ mods: NSEvent.ModifierFlags) -> NSPoint? {
            for yy in stride(from: 3.0, to: min(h, 320), by: 4) {
                for xx in stride(from: 3.0, to: min(wd, 900), by: 4) {
                    let p = NSPoint(x: xx, y: v.isFlipped ? yy : h - yy)
                    links.pointing = false
                    if let e = ev(.mouseMoved, p, mods) { v.mouseMoved(with: e) }
                    if links.pointing { return p }
                }
            }
            return nil
        }
        let plain = sweep([])
        TermLinks.probeLog("hover-plain \(plain.map { "\(Int($0.x)),\(Int($0.y))" } ?? "none")")
        guard let p = sweep(.command) else { TermLinks.probeLog("hover-cmd none"); return }
        TermLinks.probeLog("hover-cmd \(Int(p.x)),\(Int(p.y))")
        TermLinks.probeLog("click-link")
        if let d = ev(.leftMouseDown, p, .command) { v.mouseDown(with: d) }
        if let u = ev(.leftMouseUp, p, .command) { v.mouseUp(with: u) }
        // 링크가 아닌 곳(오른쪽 아래 빈 곳)의 ⌘+클릭은 원래대로 프로그램에 가야 한다
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.5) {
            let q = NSPoint(x: wd - 40, y: v.isFlipped ? h - 40 : 40)
            TermLinks.probeLog("click-plain")
            if let d = ev(.leftMouseDown, q, .command) { v.mouseDown(with: d) }
            if let u = ev(.leftMouseUp, q, .command) { v.mouseUp(with: u) }
            DispatchQueue.main.asyncAfter(deadline: .now() + 1) { TermLinks.probeLog("done") }
        }
    }

    /// 터미널 글자·색을 바꾼 뒤 다시 적용
    func relook() { controller.relook() }
    func fit() { view.fitToSize() }
    /// 초점: 이 칸이 키 입력을 받는다 (창에 아직 안 붙었으면 잠깐 뒤 다시) · 이 칸 크기로
    func focus() { focusTry(0) }
    private func focusTry(_ n: Int) {
        claimSize()
        guard let w = view.window else {
            if n < 10 { DispatchQueue.main.asyncAfter(deadline: .now() + 0.2) { [weak self] in self?.focusTry(n + 1) } }
            return
        }
        if w.firstResponder !== view { w.makeFirstResponder(view) }
    }
    func setVisible(_ on: Bool) { view.setSurfaceVisible(on) }
    func close() {
        closed = true
        pinger?.invalidate()
        pinger = nil
        if let k = kickWatch { NotificationCenter.default.removeObserver(k) }
        kickWatch = nil
        socket?.cancel(with: .goingAway, reason: nil)
        socket = nil
        view.setSurfaceVisible(false)
    }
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
        } else if visible && focus {
            // 초점이 아무 데도 없으면(창 자신 — 잡고 있던 칸이 사라짐 등) 이 터미널이 다시 받는다. 입력칸 등 다른 곳에 있으면 그대로
            DispatchQueue.main.async { link.takeKeysIfOrphaned() }
        }
    }
}

/// 미리 그린 글자 (TermLink 가 쓴다): 커서 칸부터 글자마다 칸 폭(한글·한자·그림 글자는 두 칸)으로 배경을 깔고 흐리게,
/// 그 뒤에 조합 중인 글자(밑줄)와 커서. 눌러도 아래 터미널로 간다
final class EchoOverlay: NSView {
    private var text = ""
    private var composing = ""
    private var cell = NSRect.zero
    private var font = NSFont.monospacedSystemFont(ofSize: 14, weight: .regular)
    private var fg = NSColor.textColor
    private var bg = NSColor.textBackgroundColor

    override func hitTest(_ point: NSPoint) -> NSView? { nil }

    func show(_ text: String, composing: String, cell: NSRect, font: NSFont, fg: NSColor, bg: NSColor) {
        self.text = text
        self.composing = composing
        self.cell = cell
        self.font = font
        self.fg = fg
        self.bg = bg
        needsDisplay = true
    }

    func clear() {
        guard !text.isEmpty else { return }
        text = ""
        composing = ""
        needsDisplay = true
    }

    override func draw(_ dirtyRect: NSRect) {
        guard !text.isEmpty else { return }
        let w = cell.width > 1 ? cell.width : cell.height * 0.6
        var x = cell.minX
        func put(_ s: String, alpha: CGFloat, underline: Bool) {
            for ch in s {
                let cw = w * CGFloat(Self.cells(ch))
                let r = NSRect(x: x, y: cell.minY, width: cw, height: cell.height)
                bg.setFill()
                r.fill()
                var attrs: [NSAttributedString.Key: Any] = [.font: font, .foregroundColor: fg.withAlphaComponent(alpha)]
                if underline { attrs[.underlineStyle] = NSUnderlineStyle.single.rawValue }
                let a = NSAttributedString(string: String(ch), attributes: attrs)
                let sz = a.size()
                // 터미널처럼 칸 왼쪽에 붙여 (한 칸 글자는 글자 폭이 칸과 거의 같다)
                a.draw(at: NSPoint(x: x + (Self.cells(ch) == 1 ? max(0, (cw - sz.width) / 2) : 0), y: cell.minY + (cell.height - sz.height) / 2))
                x += cw
            }
        }
        put(text, alpha: 0.7, underline: false)
        put(composing, alpha: 1, underline: true)
        // 커서는 미리 그린 글자 뒤로
        fg.withAlphaComponent(0.55).setFill()
        NSRect(x: x, y: cell.minY, width: max(2, w * 0.12), height: cell.height).fill()
    }

    /// 터미널에서 차지하는 칸 수 (한글·한자·전각·그림 글자는 두 칸)
    static func cells(_ ch: Character) -> Int {
        guard let v = ch.unicodeScalars.first?.value else { return 1 }
        let wide: [ClosedRange<UInt32>] = [0x1100...0x115F, 0x2E80...0x303E, 0x3041...0x33FF, 0x3400...0x4DBF, 0x4E00...0x9FFF, 0xA000...0xA4CF,
                                           0xAC00...0xD7A3, 0xF900...0xFAFF, 0xFE30...0xFE4F, 0xFF00...0xFF60, 0xFFE0...0xFFE6, 0x1F300...0x1FAFF, 0x20000...0x3FFFD]
        return wide.contains { $0.contains(v) } ? 2 : 1
    }
}
