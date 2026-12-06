// 앱 안 네이티브 터미널: Ghostty 엔진(GhosttyTerminal)의 터미널 뷰를 Tauri 앱 창의 웹 화면 위에 겹쳐 띄운다.
// Tauri 앱(Rust)이 아래 C 함수로 부른다. 출력은 앱 서버가 터미널 지기에서 받은 바이트를 그대로 넣고(hf_term_feed),
// 사람이 친 키는 write 콜백으로, 칸 수가 바뀌면 resize 콜백으로 돌려준다.
//
// 화면 일(만들기·위치·보이기·초점·설정·없애기)은 메인 스레드에서 부른다. 출력 넣기는 아무 스레드에서나.
// 위치는 웹 화면 좌표(창 내용의 왼쪽 위가 0,0, CSS px = 포인트)로 받는다.
import AppKit
import GhosttyTerminal

public typealias HFWrite = @convention(c) (UnsafeMutableRawPointer?, UnsafePointer<UInt8>?, Int) -> Void
public typealias HFResize = @convention(c) (UnsafeMutableRawPointer?, UInt16, UInt16) -> Void
/// 앱 단축키(⌘K 등)를 웹 화면에 넘긴다: "cmd+k" · "ctrl+shift+k"
public typealias HFHotkey = @convention(c) (UnsafeMutableRawPointer?, UnsafePointer<CChar>?) -> Void

/// 앱 단축키는 터미널이 먹지 않고 웹 화면으로 (찾기 창 등은 웹 화면에 있다)
final class HFTerminalView: AppTerminalView {
    var onHotkey: ((String) -> Void)?

    override func performKeyEquivalent(with event: NSEvent) -> Bool {
        let m = event.modifierFlags.intersection(.deviceIndependentFlagsMask)
        let ch = event.charactersIgnoringModifiers?.lowercased() ?? ""
        let combo: String? = if m == .command && ch == "k" { "cmd+k" } else if m == [.control, .shift] && ch == "k" { "ctrl+shift+k" } else { nil }
        if let combo, window?.firstResponder === self {
            onHotkey?(combo)
            return true
        }
        return super.performKeyEquivalent(with: event)
    }
}

/// 터미널 안 링크: ⌘ 를 누른 채 올리면 손가락 커서, ⌘+클릭하면 기본 브라우저로 연다.
/// Ghostty 자체 열기는 macOS 에서 화면 속 링크를 모두 거절하므로 앱이 직접 연다. http·https·mailto 만 (파일·앱 실행 주소는 열지 않음)
@MainActor final class HFLinks: TerminalSurfaceOpenURLHandlingDelegate, TerminalSurfaceMouseShapeDelegate {
    func terminalShouldHandleOpenURL(_ url: String, kind: TerminalOpenURLKind) -> Bool {
        let raw = url.trimmingCharacters(in: .whitespacesAndNewlines)
        // 주소가 www. 로 시작하고 방식이 없으면 https 로
        let fixed = raw.lowercased().hasPrefix("www.") ? "https://" + raw : raw
        if let u = URL(string: fixed), let scheme = u.scheme?.lowercased(), ["http", "https", "mailto"].contains(scheme) {
            NSWorkspace.shared.open(u)
        }
        // 그 밖의 것도 처리한 것으로 (Ghostty 가 대신 열지 않게)
        return true
    }

    func terminalDidChangeMouseShape(_ shape: TerminalMouseShape) {
        switch shape {
        case .pointer: NSCursor.pointingHand.set()
        case .text: NSCursor.iBeam.set()
        case .notAllowed: NSCursor.operationNotAllowed.set()
        default: NSCursor.arrow.set()
        }
    }
}

/// 창 안의 웹뷰에 키보드 초점을 준다 (네이티브 터미널을 숨기거나 웹 화면이 단축키를 받을 때)
@MainActor func focusWeb(_ window: NSWindow?) {
    guard let window, let root = window.contentView else { return }
    func find(_ v: NSView) -> NSView? {
        if String(describing: type(of: v)).contains("WKWebView") { return v }
        for s in v.subviews { if let f = find(s) { return f } }
        return nil
    }
    if let web = find(root) { window.makeFirstResponder(web) }
}

/// 웹 화면 위에 놓는 터미널 하나
final class HFTerm {
    let session: InMemoryTerminalSession
    let view: HFTerminalView
    let controller: TerminalController
    /// 뷰의 delegate 는 약하게 잡으므로 여기서 붙들어 둔다
    let links: HFLinks
    weak var window: NSWindow?

    @MainActor init(window: NSWindow, ctx: UnsafeMutableRawPointer?, write: HFWrite, resize: HFResize, hotkey: HFHotkey, config: TerminalConfiguration) {
        let ctxBits = UInt(bitPattern: ctx)
        session = InMemoryTerminalSession(
            write: { data in
                data.withUnsafeBytes { raw in
                    write(UnsafeMutableRawPointer(bitPattern: ctxBits), raw.bindMemory(to: UInt8.self).baseAddress, raw.count)
                }
            },
            resize: { vp in
                resize(UnsafeMutableRawPointer(bitPattern: ctxBits), vp.columns, vp.rows)
            },
            suppressesPixelOnlyResizes: true
        )
        self.window = window
        links = HFLinks()
        view = HFTerminalView(frame: .zero)
        controller = TerminalController(configuration: config)
        view.controller = controller
        view.onHotkey = { [weak window] combo in
            focusWeb(window)
            combo.withCString { hotkey(UnsafeMutableRawPointer(bitPattern: ctxBits), $0) }
        }
        view.delegate = links
        view.configuration = TerminalSurfaceOptions(backend: .inMemory(session))
        // 창 크기가 바뀌면 웹 화면이 자리를 알려 주기 전에도 같이 늘어난다 (네 가장자리 간격 고정). 웹 화면의 자리 알림이 보정한다
        view.autoresizingMask = [.width, .height]
        // 레이어로 그려 겹치는 순서를 확실히: 창 뷰가 레이어가 아니면 레이어 뷰끼리 순서가 들쭉날쭉하다
        if let content = window.contentView, !content.wantsLayer { content.wantsLayer = true }
        view.wantsLayer = true
        // 웹뷰 위에 둔다 (웹 화면의 대화창·메뉴가 열리면 앱이 숨긴다)
        window.contentView?.addSubview(view, positioned: .above, relativeTo: nil)
        view.layer?.zPosition = 10
    }

    /// 맨 위에 있는지 (웹뷰가 다시 붙으며 위로 올라오면 다시 올린다)
    @MainActor func keepOnTop() {
        guard let content = window?.contentView, view.superview === content else { return }
        if content.subviews.last !== view {
            content.addSubview(view, positioned: .above, relativeTo: nil)
        }
    }

    /// 시험용: 뷰 계층
    @MainActor func describe() -> String {
        guard let content = window?.contentView else { return "창 없음" }
        let subs = content.subviews.map { v -> String in
            let me = v === view ? "*" : ""
            return "\(me)\(type(of: v))[\(Int(v.frame.minX)),\(Int(v.frame.minY)) \(Int(v.frame.width))x\(Int(v.frame.height)) layer=\(v.wantsLayer) hidden=\(v.isHidden)]"
        }
        return "content=\(type(of: content)) flipped=\(content.isFlipped) layer=\(content.wantsLayer) \(Int(content.bounds.width))x\(Int(content.bounds.height)) subs=\(subs.joined(separator: " ")) first=\(window.map { String(describing: type(of: $0.firstResponder as Any)) } ?? "-")"
    }

    /// 웹 좌표(왼쪽 위 기준) → 창 내용 뷰 좌표.
    /// 웹 화면은 제목 막대 아래(창의 contentLayoutRect)에서 시작한다: 내용 뷰가 제목 막대 밑까지 깔려 있어도 맞게
    @MainActor func setFrame(x: Double, y: Double, w: Double, h: Double) {
        guard let window, let content = window.contentView else { return }
        let layout = window.contentLayoutRect
        let cf = content.convert(content.bounds, to: nil)
        let left = layout.minX - cf.minX + x
        let top = content.isFlipped ? (cf.maxY - layout.maxY) + y : (layout.maxY - cf.minY) - y - h
        let f = NSRect(x: left, y: top, width: max(1, w), height: max(1, h))
        if view.frame != f {
            view.frame = f
            view.fitToSize()
        }
        keepOnTop()
    }
}

/// 설정 글(JSON): {"fonts":["SF Mono","Apple SD Gothic Neo"],"size":15,"light":false,"bg":"#141517","fg":"#e9eaec","cellHeight":15}
/// fonts 는 앞의 것부터 쓰고 없는 글자(한글 등)는 다음 글꼴에서 찾는다. cellHeight 는 줄 높이를 몇 % 늘릴지
func makeConfig(_ json: UnsafePointer<CChar>?) -> TerminalConfiguration {
    var fonts: [String] = []
    var cellHeight = 0
    var size: Float = 15
    var light = false
    var bg: String?
    var fg: String?
    if let json, let data = String(cString: json).data(using: .utf8),
       let v = try? JSONSerialization.jsonObject(with: data) as? [String: Any] {
        fonts = (v["fonts"] as? [String] ?? []).filter { !$0.isEmpty }
        cellHeight = (v["cellHeight"] as? NSNumber)?.intValue ?? 0
        size = (v["size"] as? NSNumber)?.floatValue ?? 15
        light = v["light"] as? Bool ?? false
        bg = v["bg"] as? String
        fg = v["fg"] as? String
    }
    return TerminalConfiguration { b in
        // font-family 는 덮어쓰지 않고 쌓이는 목록이고, 설정을 바꾸면 처음 설정 뒤에 덧붙는다:
        // 먼저 비워야 새 글꼴이 바로 적용된다 (안 비우면 처음 글꼴이 계속 맨 앞)
        if !fonts.isEmpty { b.withCustom("font-family", "") }
        for (i, f) in fonts.enumerated() {
            if i == 0 { b.withFontFamily(f) } else { b.withCustom("font-family", f) }
        }
        if cellHeight != 0 { b.withCustom("adjust-cell-height", "\(cellHeight)%") }
        b.withFontSize(size)
        b.withBackground(bg ?? (light ? "#ffffff" : "#141517"))
        b.withForeground(fg ?? (light ? "#111214" : "#e9eaec"))
        b.withCursorStyleBlink(true)
        b.withWindowPaddingX(10)
        b.withWindowPaddingY(8)
        // 앱의 단축키(⌘K 찾기 등)는 앱이 받는다: Ghostty 기본 키 묶음을 풀어 둔다
        for k in ["super+k", "super+comma", "super+n", "super+t", "super+w", "super+d", "super+shift+d", "super+f"] {
            b.withCustom("keybind", "\(k)=unbind")
        }
        if light { b.withMinimumContrast(4.5) }
    }
}

@_cdecl("hf_term_version")
public func hf_term_version() -> Int32 { 1 }

/// 만든다 → 핸들 (hf_term_free 로 없앤다). window: NSWindow*, config: 설정 JSON. 메인 스레드에서
@_cdecl("hf_term_new")
public func hf_term_new(_ window: UnsafeMutableRawPointer?, _ ctx: UnsafeMutableRawPointer?, _ write: HFWrite, _ resize: HFResize, _ hotkey: HFHotkey, _ config: UnsafePointer<CChar>?) -> UnsafeMutableRawPointer? {
    guard let window else { return nil }
    let win = Unmanaged<NSWindow>.fromOpaque(window).takeUnretainedValue()
    let cfg = makeConfig(config)
    let t = MainActor.assumeIsolated { HFTerm(window: win, ctx: ctx, write: write, resize: resize, hotkey: hotkey, config: cfg) }
    return Unmanaged.passRetained(t).toOpaque()
}

@inline(__always) func term(_ h: UnsafeMutableRawPointer?) -> HFTerm? {
    guard let h else { return nil }
    return Unmanaged<HFTerm>.fromOpaque(h).takeUnretainedValue()
}

@_cdecl("hf_term_frame")
public func hf_term_frame(_ h: UnsafeMutableRawPointer?, _ x: Double, _ y: Double, _ w: Double, _ hgt: Double) {
    guard let t = term(h) else { return }
    MainActor.assumeIsolated { t.setFrame(x: x, y: y, w: w, h: hgt) }
}

/// 출력 바이트를 넣는다 (아무 스레드에서나)
@_cdecl("hf_term_feed")
public func hf_term_feed(_ h: UnsafeMutableRawPointer?, _ bytes: UnsafePointer<UInt8>?, _ len: Int) {
    guard let t = term(h), let bytes, len > 0 else { return }
    t.session.receive(Data(bytes: bytes, count: len))
}

/// 붙을 때의 지난 출력 (다시 그리기 전 화면을 채운다)
@_cdecl("hf_term_replay")
public func hf_term_replay(_ h: UnsafeMutableRawPointer?, _ bytes: UnsafePointer<UInt8>?, _ len: Int) {
    guard let t = term(h), let bytes, len > 0 else { return }
    t.session.receiveReplay(Data(bytes: bytes, count: len))
}

@_cdecl("hf_term_visible")
public func hf_term_visible(_ h: UnsafeMutableRawPointer?, _ visible: Bool) {
    guard let t = term(h) else { return }
    MainActor.assumeIsolated {
        // 숨기면 키보드 초점이 숨은 터미널에 남지 않게 웹 화면으로
        if !visible, t.window?.firstResponder === t.view { focusWeb(t.window) }
        t.view.isHidden = !visible
        t.view.setSurfaceVisible(visible)
    }
}

@_cdecl("hf_term_focus")
public func hf_term_focus(_ h: UnsafeMutableRawPointer?) {
    guard let t = term(h) else { return }
    MainActor.assumeIsolated { _ = t.window?.makeFirstResponder(t.view) }
}

/// 글꼴·크기·밝기를 바꾼다
@_cdecl("hf_term_config")
public func hf_term_config(_ h: UnsafeMutableRawPointer?, _ config: UnsafePointer<CChar>?) {
    guard let t = term(h) else { return }
    let cfg = makeConfig(config)
    // 설정만 바꾼다 (뷰·스크롤 기록은 그대로)
    MainActor.assumeIsolated { _ = t.controller.setTerminalConfiguration(cfg) }
}

/// 지금 화면에 보이는 글자 (시험용, hf_term_text_free 로 푼다). 메인 스레드에서
@_cdecl("hf_term_text")
public func hf_term_text(_ h: UnsafeMutableRawPointer?) -> UnsafeMutablePointer<CChar>? {
    guard let t = term(h) else { return nil }
    return strdup(t.session.readViewportText() ?? "")
}

/// 시험용: 뷰 계층 설명 (hf_term_text_free 로 푼다). 메인 스레드에서
@_cdecl("hf_term_describe")
public func hf_term_describe(_ h: UnsafeMutableRawPointer?) -> UnsafeMutablePointer<CChar>? {
    guard let t = term(h) else { return nil }
    return strdup(MainActor.assumeIsolated { t.describe() })
}

@_cdecl("hf_term_text_free")
public func hf_term_text_free(_ p: UnsafeMutablePointer<CChar>?) {
    free(p)
}

@_cdecl("hf_term_free")
public func hf_term_free(_ h: UnsafeMutableRawPointer?) {
    guard let h else { return }
    let t = Unmanaged<HFTerm>.fromOpaque(h).takeRetainedValue()
    MainActor.assumeIsolated {
        if t.window?.firstResponder === t.view { focusWeb(t.window) }
        t.view.setSurfaceVisible(false)
        t.view.removeFromSuperview()
    }
}
