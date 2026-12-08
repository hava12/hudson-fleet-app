// 아직 네이티브로 옮기지 않은 화면(현황·Tasks·Projects·Workflows·설정 등): 지금 웹 화면을 칸 안에 넣는다 (?embed=1, 틀 없이 화면만).
// 웹 화면에서 세션이나 다른 화면으로 가면(링크·단추) 웹이 앱에 알리고(window.webkit.messageHandlers.hf), 앱의 탭으로 연다.
import SwiftUI
import WebKit

@MainActor final class WebLink: NSObject, ObservableObject, WKScriptMessageHandler, WKNavigationDelegate {
    let startHash: String
    let view: WKWebView
    var onOpen: ((String) -> Void)?

    init(hash: String, theme: String) {
        self.startHash = hash
        let cfg = WKWebViewConfiguration()
        let uc = WKUserContentController()
        // 앱의 테마를 웹 화면의 테마 설정으로 (첫 그림 전에)
        uc.addUserScript(WKUserScript(source: WebLink.themeJS(theme), injectionTime: .atDocumentStart, forMainFrameOnly: true))
        cfg.userContentController = uc
        if ProcessInfo.processInfo.environment["HF_DEBUG"] != nil {
            uc.addUserScript(WKUserScript(source: "window.addEventListener('hashchange',e=>{try{window.webkit.messageHandlers.hf.postMessage({log:'hash '+e.oldURL.split('#')[1]+' -> '+location.hash+' embed='+document.documentElement.className})}catch(x){}});window.addEventListener('error',e=>{try{window.webkit.messageHandlers.hf.postMessage({log:'err '+e.message})}catch(x){}});setTimeout(()=>window.webkit.messageHandlers.hf.postMessage({log:'ping '+typeof window.HFWB+' '+JSON.stringify(window.HFWB&&window.HFWB.embed)}),2500)", injectionTime: .atDocumentStart, forMainFrameOnly: true))
        }
        view = WKWebView(frame: .zero, configuration: cfg)
        super.init()
        uc.add(self, name: "hf")
        view.navigationDelegate = self
        view.setValue(false, forKey: "drawsBackground")
        view.load(URLRequest(url: Server.shared.webURL(hash)))
    }

    func userContentController(_ uc: WKUserContentController, didReceive message: WKScriptMessage) {
        dbg("msg \(message.name) \(message.body) onOpen=\(onOpen != nil)")
        if let v = message.body as? [String: Any], let to = v["open"] as? String { onOpen?(to) }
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

    static func themeJS(_ t: String) -> String {
        let v = t.replacingOccurrences(of: "'", with: "")
        return "try{localStorage.setItem('hftheme','\(v)')}catch(e){};if('\(v)')document.documentElement.dataset.theme='\(v)';else delete document.documentElement.dataset.theme;"
    }
    func setTheme(_ t: String) {
        let uc = view.configuration.userContentController
        uc.removeAllUserScripts()
        uc.addUserScript(WKUserScript(source: WebLink.themeJS(t), injectionTime: .atDocumentStart, forMainFrameOnly: true))
        view.evaluateJavaScript(WebLink.themeJS(t))
    }
}

struct WebPane: NSViewRepresentable {
    @ObservedObject var link: WebLink
    func makeNSView(context: Context) -> WKWebView { link.view }
    func updateNSView(_ v: WKWebView, context: Context) {}
}

func dbg(_ m: String) { if ProcessInfo.processInfo.environment["HF_DEBUG"] != nil { FileHandle.standardError.write((m + "\n").data(using: .utf8)!) } }
