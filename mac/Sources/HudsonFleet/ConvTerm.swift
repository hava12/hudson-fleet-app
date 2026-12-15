// 앱 터미널이 아닌 세션(끝난 세션·밖의 터미널 세션)의 대화 터미널: 앱 세션과 같은 Ghostty 뷰에
// 대화 기록을 Claude Code 모양으로 그리고(글은 웹 본문 ?feed 가 만들어 넘김), 맨 아래에 Claude Code 같은 입력 줄을 둔다.
// 입력 줄에서 친 말은 웹 본문의 보내기와 같은 길로 보낸다 (끝난 세션은 앱 터미널로 이어 열고 그 말을 보냄 → 진짜 앱 세션이 된다).
import AppKit
import GhosttyTerminal
import SwiftUI

@MainActor final class ConvLink: ObservableObject, TermSurface {
    let session: InMemoryTerminalSession
    let view: TermView
    let controller: TerminalController
    let links = TermLinks()
    /// 입력 줄에서 엔터
    var onSend: ((String) -> Void)?
    /// 열 수나 밝기가 바뀌면 (웹이 그 폭·색으로 다시 만든다)
    var onLayout: ((Int, Bool) -> Void)?
    var onFocus: (() -> Void)? { didSet { view.focusHook = onFocus } }
    /// 입력 줄 아래 안내 (흐리게)
    var hint = "" { didSet { if hint != oldValue { redrawAll() } } }
    private var screen = ""
    private var input = ""
    /// 붙여넣기 표시(ESC[200~ … ESC[201~) 안인가: Ghostty 는 표시와 글을 따로 보내 여러 조각으로 온다
    private var pasting = false
    private(set) var cols = 0
    private var light: Bool

    init(light: Bool) {
        self.light = light
        var inRef: ((Data) -> Void)?
        var sizeRef: ((UInt16, UInt16) -> Void)?
        session = InMemoryTerminalSession(
            write: { d in DispatchQueue.main.async { inRef?(d) } },
            resize: { vp in let c = vp.columns, r = vp.rows; DispatchQueue.main.async { sizeRef?(c, r) } },
            suppressesPixelOnlyResizes: true
        )
        controller = TerminalController(configuration: termConfig(), theme: TermLook.theme.ghostty)
        view = TermView(frame: .zero)
        view.controller = controller
        view.delegate = links
        // 여러 줄 붙여넣기는 입력 줄에 그대로 받는다 (엔터로 실행되지 않으니 묻지 않는다)
        links.allowPaste = true
        view.configuration = TerminalSurfaceOptions(backend: .inMemory(session))
        view.autoresizingMask = [.width, .height]
        inRef = { [weak self] d in self?.typed(String(decoding: d, as: UTF8.self)) }
        sizeRef = { [weak self] c, _ in
            guard let self, Int(c) != self.cols else { return }
            self.cols = Int(c)
            self.onLayout?(self.cols, self.light)
            self.redrawAll()
        }
    }

    /// 대화 기록(ANSI 글)을 바꾼다. 같으면 그대로 (읽던 자리를 지킨다)
    func setScreen(_ text: String) {
        guard text != screen else { return }
        screen = text
        redrawAll()
        testType()
    }

    /// 시험: HF_CONV_TYPE 의 글자를 입력 줄에 친다 (사람이 친 것과 같은 길: Ghostty → 입력). 엔터는 치지 않는다
    private var tested = false
    private func testType() {
        guard !tested, let t = ProcessInfo.processInfo.environment["HF_CONV_TYPE"] else { return }
        tested = true
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.8) { [weak self] in
            self?.view.insertText(t, replacementRange: NSRange(location: NSNotFound, length: 0))
        }
    }

    private func out(_ s: String) { session.receive(Data(s.utf8)) }

    /// 다시 그리기: 화면·스크롤백을 지우고 대화 → 입력 줄 상자 → 안내. 커서는 입력 줄 끝
    private func redrawAll() {
        guard cols > 0 else { return }
        let body = screen.replacingOccurrences(of: "\r\n", with: "\n").replacingOccurrences(of: "\n", with: "\r\n")
        let rule = "\u{1b}[2m" + String(repeating: "─", count: max(cols - 1, 10)) + "\u{1b}[22m"
        // ?2004h: 붙여넣기 보호 모드를 켜 둔다 (Ghostty 가 붙여 넣은 글을 표시로 감싸 보내고, 줄바꿈을 엔터로 바꾸지 않는다)
        var s = "\u{1b}[?2004h\u{1b}[?25l\u{1b}[0m\u{1b}[H\u{1b}[2J\u{1b}[3J"
        s += body
        if !body.isEmpty { s += "\r\n\r\n" }
        s += rule + "\r\n" + inputLine() + "\r\n" + rule + "\r\n" + "\u{1b}[2m  \(hint)\u{1b}[22m"
        // 입력 줄로 올라가 끝에 커서
        s += "\u{1b}[2A\r" + inputLine() + "\u{1b}[?25h"
        out(s)
    }

    private func redrawInput() { out("\r\u{1b}[2K" + inputLine()) }

    /// "> " + 친 글 (넓으면 뒤쪽만 보인다)
    private func inputLine() -> String {
        let room = max(cols - 4, 8)
        var shown = input.replacingOccurrences(of: "\n", with: " ")
        while displayWidth(shown) > room, !shown.isEmpty { shown.removeFirst() }
        return "\u{1b}[1m>\u{1b}[22m " + shown
    }

    private func displayWidth(_ s: String) -> Int {
        s.unicodeScalars.reduce(0) { w, u in
            let v = u.value
            if v < 0x20 || (0x300...0x36F).contains(v) || (0x200B...0x200F).contains(v) { return w }
            let wide = (0x1100...0x115F).contains(v) || (0x2E80...0xA4CF).contains(v) || (0xAC00...0xD7A3).contains(v) || (0xF900...0xFAFF).contains(v)
                || (0xFE30...0xFE4F).contains(v) || (0xFF00...0xFF60).contains(v) || (0xFFE0...0xFFE6).contains(v) || (0x1F300...0x1FAFF).contains(v) || (0x20000...0x3FFFD).contains(v)
            return w + (wide ? 2 : 1)
        }
    }

    /// Ghostty 가 보낸 바이트: 붙여넣기 표시 안의 글은 줄바꿈까지 그대로 입력 줄에, 밖은 키 입력으로
    private func typed(_ raw: String) {
        var s = Substring(raw)
        while !s.isEmpty {
            let mark = pasting ? "\u{1b}[201~" : "\u{1b}[200~"
            let r = s.range(of: mark)
            let part = r.map { s[..<$0.lowerBound] } ?? s
            if pasting { input += part.replacingOccurrences(of: "\r\n", with: "\n").replacingOccurrences(of: "\r", with: "\n") } else { keys(String(part)) }
            guard let r else { break }
            pasting.toggle()
            s = s[r.upperBound...]
        }
        redrawInput()
    }

    /// 키 입력: 글자는 입력 줄에, 엔터는 보내기, 지우기·Ctrl-U·Ctrl-C, 나머지 특수 키는 버린다
    private func keys(_ s: String) {
        var i = s.startIndex
        while i < s.endIndex {
            let c = s[i]
            switch c {
            case "\r", "\n":
                let text = input.trimmingCharacters(in: .whitespacesAndNewlines)
                if !text.isEmpty { input = ""; onSend?(text) }
            case "\u{7f}", "\u{8}":
                if !input.isEmpty { input.removeLast() }
            case "\u{15}", "\u{3}":
                input = ""
            case "\u{1b}":
                // ESC 로 시작하는 특수 키(화살표 등)는 끝 글자까지 건너뛴다
                var j = s.index(after: i)
                if j < s.endIndex, s[j] == "[" || s[j] == "O" {
                    j = s.index(after: j)
                    while j < s.endIndex, !(s[j].isLetter || s[j] == "~") { j = s.index(after: j) }
                    if j < s.endIndex { j = s.index(after: j) }
                } else if j < s.endIndex {
                    // ⌥⌫ 등: 마지막 낱말 지우기
                    if s[j] == "\u{7f}" { while let l = input.last, l != " " { input.removeLast() }; if input.last == " " { input.removeLast() } }
                    j = s.index(after: j)
                }
                i = j
                continue
            default:
                if let a = c.asciiValue, a < 0x20 { break }
                input.append(c)
            }
            i = s.index(after: i)
        }
    }

    /// 터미널 글자·색을 바꾼 뒤 (l: 터미널 바탕이 밝은지 — 웹이 만드는 글의 색을 그 바탕에 맞춘다)
    func setLight(_ l: Bool) {
        light = l
        controller.relook()
        onLayout?(cols, l)
    }
    func fit() { view.fitToSize() }
    func focus() { view.window?.makeFirstResponder(view) }
    func setVisible(_ on: Bool) { view.setSurfaceVisible(on) }
    func close() { view.setSurfaceVisible(false) }
}
