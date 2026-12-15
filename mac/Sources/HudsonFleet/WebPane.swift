// 아직 네이티브로 옮기지 않은 화면(현황·Tasks·Projects·Workflows·설정 등): 지금 웹 화면을 칸 안에 넣는다 (?embed=1, 틀 없이 화면만).
// 웹 화면에서 세션이나 다른 화면으로 가면(링크·단추) 웹이 앱에 알리고(window.webkit.messageHandlers.hf), 앱의 탭으로 연다.
import SwiftUI
import WebKit

@MainActor final class WebLink: NSObject, ObservableObject, WKScriptMessageHandler, WKNavigationDelegate {
    let startHash: String
    let view: WKWebView
    var onOpen: ((String) -> Void)?
    /// 웹 화면을 누르면: 그 칸에 초점을 옮긴다
    var onFocus: (() -> Void)?
    /// 웹 화면이 "이 프리셋으로 새 세션" 을 부탁할 때 (프리셋 id)
    var onNewSession: ((String) -> Void)?
    // 세션 머리줄(head) 화면이 알려 주는 것: 내용 높이 · 창(dialog)이 떠서 칸 전체가 필요함 · 알림 글
    @Published var height: CGFloat = 0
    @Published var cover = false
    @Published var toast: String?
    /// 앱이 직접 알림 글을 잠깐 띄운다 (머리줄 아래)
    func flash(_ t: String) {
        toast = t
        toastClear?.cancel()
        let w = DispatchWorkItem { [weak self] in self?.toast = nil }
        toastClear = w
        DispatchQueue.main.asyncAfter(deadline: .now() + 4.5, execute: w)
    }
    // 한 줄 머리줄에 쓰는 것: 고친 파일 수·안 본 수, 도우미 연결 수, 진행 중인 부탁 수, 머리줄에 있는 단추
    @Published var files = 0
    @Published var unseen = 0
    @Published var links = 0
    @Published var asks = 0
    @Published var acts: [String] = []
    private var toastClear: DispatchWorkItem?
    /// 열고 잠시 뒤에 도우미 연결 수가 늘면 (사람이 이 세션에 도우미를 붙임) — 도우미 알림을 켤지 묻는 데 쓴다
    var onLinksGrew: (() -> Void)?
    private var firstLinks: Date?

    /// 대화 터미널(?feed): 웹이 만든 대화 글(ANSI)과 그 열 수 · 알림 글
    var onScreen: ((String, Int) -> Void)?
    var onToast: ((String) -> Void)?
    /// 웹 화면이 이 탭을 닫아 달라고 할 때 (Job 편집을 마침 등)
    var onClose: (() -> Void)?

    /// 다른 Mac 의 화면이면 그 기기 id
    let device: String?
    /// 처음 연 주소의 갈래 (머리줄 · 본문 · 대화 글) — 비밀 값이 바뀌어 다시 열 때 같은 주소로
    private let head: Bool
    private let body: Bool
    private let feed: Bool

    init(hash: String, theme: String, head: Bool = false, body: Bool = false, feed: Bool = false, device: String? = nil) {
        self.startHash = hash
        self.device = device
        self.head = head
        self.body = body
        self.feed = feed
        let cfg = WKWebViewConfiguration()
        let uc = WKUserContentController()
        // 앱의 테마를 웹 화면의 테마 설정으로 (첫 그림 전에)
        uc.addUserScript(WKUserScript(source: WebLink.themeJS(theme), injectionTime: .atDocumentStart, forMainFrameOnly: true))
        cfg.userContentController = uc
        uc.addUserScript(WKUserScript(source: "document.addEventListener('mousedown',()=>{try{window.webkit.messageHandlers.hf.postMessage({focus:1})}catch(e){}},true)", injectionTime: .atDocumentStart, forMainFrameOnly: true))
        if ProcessInfo.processInfo.environment["HF_DEBUG"] != nil {
            uc.addUserScript(WKUserScript(source: "window.addEventListener('hashchange',e=>{try{window.webkit.messageHandlers.hf.postMessage({log:'hash '+e.oldURL.split('#')[1]+' -> '+location.hash+' embed='+document.documentElement.className})}catch(x){}});window.addEventListener('error',e=>{try{window.webkit.messageHandlers.hf.postMessage({log:'err '+e.message})}catch(x){}});setTimeout(()=>window.webkit.messageHandlers.hf.postMessage({log:'ping '+typeof window.HFWB+' '+JSON.stringify(window.HFWB&&window.HFWB.embed)}),2500)", injectionTime: .atDocumentStart, forMainFrameOnly: true))
        }
        view = WKWebView(frame: .zero, configuration: cfg)
        super.init()
        // 처리기를 약하게 붙잡는다: 그대로 넣으면 WKUserContentController 가 WebLink 를 붙잡아(서로 붙잡음) 탭을 닫아도 웹 화면·WebKit 프로세스가 풀리지 않았다
        uc.add(WeakHandler(self), name: "hf")
        view.navigationDelegate = self
        view.setValue(false, forKey: "drawsBackground")
        view.load(URLRequest(url: Server.shared.webURL(hash, head: head, body: body, feed: feed, device: device)))
        if ProcessInfo.processInfo.environment["HF_DEBUG"] != nil { FileHandle.standardError.write("weblink init \(hash) head=\(head) body=\(body)\n".data(using: .utf8)!) }
    }
    deinit { if ProcessInfo.processInfo.environment["HF_DEBUG"] != nil { FileHandle.standardError.write("weblink deinit \(startHash)\n".data(using: .utf8)!) } }

    func userContentController(_ uc: WKUserContentController, didReceive message: WKScriptMessage) {
        dbg("msg \(message.name) \(message.body) onOpen=\(onOpen != nil)")
        guard let v = message.body as? [String: Any] else { return }
        if let to = v["open"] as? String { onOpen?(to) }
        if let s = v["screen"] as? String { onScreen?(s, v["cols"] as? Int ?? 0) }
        if v["close"] != nil { onClose?() }
        if let t = v["toast"] as? String, !t.isEmpty, let cb = onToast { cb(t); return }
        if v["focus"] != nil { onFocus?() }
        if let id = v["newSession"] as? String { onNewSession?(id) }
        if let h = v["height"] as? Double { height = CGFloat(h) }
        if let n = v["files"] as? Int, n != files { files = n }
        if let n = v["unseen"] as? Int, n != unseen { unseen = n }
        if let n = v["links"] as? Int {
            // 연 뒤 6초 동안은 늘어도 세지 않는다: 머리줄이 처음엔 0 이었다가 도우미 줄을 불러오면 있는 도우미 수로 바뀐다
            let now = Date()
            if firstLinks == nil { firstLinks = now }
            if let f = firstLinks, now.timeIntervalSince(f) > 6, n > links { onLinksGrew?() }
            if n != links { links = n }
        }
        if let n = v["asks"] as? Int, n != asks { asks = n }
        if let a = v["acts"] as? [String], a != acts { acts = a }
        if let c = v["cover"] as? Bool { cover = c }
        if let t = v["toast"] as? String, !t.isEmpty {
            toast = t
            toastClear?.cancel()
            let w = DispatchWorkItem { [weak self] in self?.toast = nil }
            toastClear = w
            DispatchQueue.main.asyncAfter(deadline: .now() + 4.5, execute: w)
        }
    }

    // 바깥 주소는 기본 브라우저로
    func webView(_ webView: WKWebView, decidePolicyFor action: WKNavigationAction, decisionHandler: @escaping @MainActor (WKNavigationActionPolicy) -> Void) {
        dbg("nav \(action.request.url?.absoluteString.suffix(60) ?? "") type=\(action.navigationType.rawValue)")
        if let u = action.request.url, u.host != "127.0.0.1", u.host != "localhost", action.navigationType == .linkActivated {
            NSWorkspace.shared.open(u)
            decisionHandler(.cancel)
            return
        }
        decisionHandler(.allow)
    }

    func reload() { view.reload() }

    /// 서버가 다시 켜져 앱 비밀 값이 바뀌면: 새 값을 담은 주소로 다시 연다 (보던 화면 주소 #… 는 그대로).
    /// 화면은 처음 주소의 k 를 기억해 요청마다 붙이므로, 다시 열지 않으면 옛 값으로 계속 거절당한다
    func rekey() {
        let hash = view.url?.fragment.map { "#" + $0 } ?? startHash
        view.load(URLRequest(url: Server.shared.webURL(hash, head: head, body: body, feed: feed, device: device)))
    }

    /// 안 보이는 탭: 웹 화면의 2초 새로 고침을 멈춘다 (안 보이는 탭도 창 안에 투명하게 남아 있어 웹은 스스로 알 수 없다).
    /// 다시 보이면 바로 한 번 읽는다
    var paused = false {
        didSet { if paused != oldValue { applyPause(wake: !paused) } }
    }
    private func applyPause(wake: Bool) {
        view.evaluateJavaScript("window.hfPaused=\(paused);" + (wake ? "window.hfWake&&window.hfWake()" : ""))
    }
    // 페이지를 (다시) 읽으면 멈춤 상태를 다시 알린다
    func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
        if paused { applyPause(wake: false) }
    }
    /// 숨은 웹 머리줄의 단추를 누른다 (이름 바꾸기·바뀐 내용·파일·도우미 연결·터미널 닫기·옮기기)
    func act(_ a: String) { view.evaluateJavaScript("window.hfAct && window.hfAct('\(a)')") }

    static func themeJS(_ t: String) -> String {
        let v = t.replacingOccurrences(of: "'", with: "")
        // 터미널로 옮길 앱(설정 → 터미널로 옮기기)도 웹 화면이 쓰는 자리에 넣는다
        // (앱에서 고른 적이 없으면 웹 화면에서 골라 둔 것을 그대로 둔다)
        let out = (livePref("hf.outTerm") as? String).map { "localStorage.setItem('hfoutterm','\($0.replacingOccurrences(of: "'", with: ""))');" } ?? ""
        return "try{localStorage.setItem('hftheme','\(v)');\(out)}catch(e){};if('\(v)')document.documentElement.dataset.theme='\(v)';else delete document.documentElement.dataset.theme;"
    }
    func setTheme(_ t: String) {
        let uc = view.configuration.userContentController
        uc.removeAllUserScripts()
        uc.addUserScript(WKUserScript(source: WebLink.themeJS(t), injectionTime: .atDocumentStart, forMainFrameOnly: true))
        uc.addUserScript(WKUserScript(source: "document.addEventListener('mousedown',()=>{try{window.webkit.messageHandlers.hf.postMessage({focus:1})}catch(e){}},true)", injectionTime: .atDocumentStart, forMainFrameOnly: true))
        view.evaluateJavaScript(WebLink.themeJS(t))
    }
}

struct WebPane: NSViewRepresentable {
    @ObservedObject var link: WebLink
    func makeNSView(context: Context) -> WKWebView { link.view }
    func updateNSView(_ v: WKWebView, context: Context) {}
}

func dbg(_ m: String) { if ProcessInfo.processInfo.environment["HF_DEBUG"] != nil { FileHandle.standardError.write((m + "\n").data(using: .utf8)!) } }

/// WKUserContentController 가 처리기를 강하게 붙잡으므로, WebLink 를 약하게 붙잡는 대리로 넣는다 (서로 붙잡아 풀리지 않는 것 막기)
final class WeakHandler: NSObject, WKScriptMessageHandler {
    weak var target: WKScriptMessageHandler?
    init(_ t: WKScriptMessageHandler) { target = t }
    func userContentController(_ uc: WKUserContentController, didReceive message: WKScriptMessage) {
        target?.userContentController(uc, didReceive: message)
    }
}
