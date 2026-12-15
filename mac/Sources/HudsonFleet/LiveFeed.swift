// 알림 통로 (/api/stream): 자주 묻는 것(세션 목록·기다리는 일·Tasks 보드…)은 서버가 지켜보다가 바뀌면 보내 준다.
// Server.get·raw 가 받아 둔 답을 먼저 쓰고(서버에 다시 묻지 않음), 바뀐 답이 오면 LiveFeed.changed 알림으로 화면이 바로 새로 읽게 한다.
// 20초 동안 다시 묻지 않은 길은 구독을 풀고, 쓰는 길이 없으면 통로를 닫는다. 통로가 끊기면 다시 이을 때까지 예전처럼 묻는다.
// 기기(다른 Mac)마다 통로 하나: 그 Mac 의 것은 이 앱 서버가 /api/peer/<id>/stream 으로 이어 준다 (바뀐 것만 중계를 건넘)
import Foundation

final class LiveFeed: @unchecked Sendable {
    static let shared = LiveFeed()
    /// 바뀐 답이 왔다 (userInfo: path, device — 이 Mac 이면 "")
    static let changed = Notification.Name("hf.live.changed")

    private final class Conn {
        var task: URLSessionWebSocketTask?
        var got: [String: Data] = [:]
        var subs: Set<String> = []
        var used: [String: Date] = [:]
        var retry = 0
        var nextTry = Date.distantPast
    }
    private var conns: [String: Conn] = [:]
    private let lock = NSLock()
    private var sweeper: DispatchSourceTimer?

    /// 구독할 수 있는 길 (서버 stream.rs 의 allowed 와 같게)
    private static let pattern = try! NSRegularExpression(pattern: "^/api/(sessions|waiting|live|todo|assignments|presets|projects|board|session|session/activity|session/files|helpers)(\\?[^#]*)?$")
    static func liveable(_ path: String) -> Bool {
        guard path.count <= 400, !path.contains("wait=") else { return false }
        return pattern.firstMatch(in: path, range: NSRange(path.startIndex..., in: path)) != nil
    }

    /// 받아 둔 답 (없으면 nil: 그 자리에서 서버에 묻는다. 처음 묻는 길은 구독해 두어 다음부터 받아 둔 답을 쓴다)
    func get(_ path: String, device: String?) -> Data? {
        guard Self.liveable(path), ProcessInfo.processInfo.environment["HF_NO_LIVE"] == nil else { return nil }
        let key = device ?? ""
        lock.lock()
        defer { lock.unlock() }
        startSweeper()
        let c = conns[key] ?? { let n = Conn(); conns[key] = n; return n }()
        c.used[path] = Date()
        if c.task == nil {
            guard Date() >= c.nextTry else { return nil }
            connect(key, c)
        }
        if !c.subs.contains(path) {
            c.subs.insert(path)
            send(c, ["sub": path])
            return nil
        }
        return c.got[path]
    }

    /// 앱 비밀 값이 바뀜: 끊겨 기다리던 통로는 기다리지 않고 다음 물음 때 새 값으로 다시 잇는다
    func retryNow() {
        lock.lock()
        for c in conns.values where c.task == nil { c.nextTry = .distantPast; c.retry = 0 }
        lock.unlock()
    }

    /// 쓰기(POST) 뒤: 받아 둔 답을 비워 바로 다음 물음은 서버에서 새로 (구독은 그대로, 곧 새 답이 온다)
    func dirty(_ device: String?) {
        lock.lock()
        conns[device ?? ""]?.got.removeAll()
        lock.unlock()
    }

    // ── 아래는 lock 을 잡은 채로 부른다 ──

    private func connect(_ key: String, _ c: Conn) {
        let dev = key.isEmpty ? nil : key
        var req = URLRequest(url: Server.shared.streamURL(device: dev))
        req.setValue(Server.shared.originFor(dev), forHTTPHeaderField: "Origin")
        let t = URLSession.shared.webSocketTask(with: req)
        c.task = t
        c.got.removeAll()
        c.subs.removeAll()
        t.resume()
        // 쓰던 길은 다시 구독 (보내기는 붙을 때까지 기다렸다 간다)
        for p in c.used.keys {
            c.subs.insert(p)
            send(c, ["sub": p])
        }
        receive(key, t)
    }

    private func send(_ c: Conn, _ v: [String: String]) {
        guard let t = c.task, let d = try? JSONSerialization.data(withJSONObject: v), let s = String(data: d, encoding: .utf8) else { return }
        t.send(.string(s)) { _ in }
    }

    private func startSweeper() {
        guard sweeper == nil else { return }
        let t = DispatchSource.makeTimerSource(queue: .global(qos: .utility))
        t.schedule(deadline: .now() + 10, repeating: 10)
        t.setEventHandler { [weak self] in self?.sweep() }
        t.resume()
        sweeper = t
    }

    // ── 통로에서 ──

    private func receive(_ key: String, _ t: URLSessionWebSocketTask) {
        t.receive { [weak self] r in
            guard let self else { return }
            switch r {
            case .failure:
                self.drop(key, t)
            case .success(let m):
                var s: String?
                switch m {
                case .string(let x): s = x
                case .data(let d): s = String(data: d, encoding: .utf8)
                @unknown default: break
                }
                if let s, let (p, body) = Self.split(s) { self.store(key, t, p, body) }
                self.receive(key, t)
            }
        }
    }

    /// {"p": 길, "b": 답} → (길, 답). 답은 맨 뒤라 `,"b":` 뒤를 그대로 자른다
    static func split(_ s: String) -> (String, Data)? {
        guard s.hasPrefix("{\"p\":"), s.hasSuffix("}"), let r = s.range(of: ",\"b\":") else { return nil }
        let pj = s[s.index(s.startIndex, offsetBy: 5)..<r.lowerBound]
        guard let p = try? JSONSerialization.jsonObject(with: Data(pj.utf8), options: .fragmentsAllowed) as? String else { return nil }
        return (p, Data(s[r.upperBound..<s.index(before: s.endIndex)].utf8))
    }

    private func store(_ key: String, _ t: URLSessionWebSocketTask, _ p: String, _ body: Data) {
        lock.lock()
        guard let c = conns[key], c.task === t, c.subs.contains(p) else { lock.unlock(); return }
        c.got[p] = body
        c.retry = 0
        lock.unlock()
        DispatchQueue.main.async { NotificationCenter.default.post(name: Self.changed, object: nil, userInfo: ["path": p, "device": key]) }
    }

    /// 끊김: 받아 둔 답을 버리고 (그동안은 서버에 묻는다) 잠시 뒤 다음 물음 때 다시 잇는다 (1·2·4…60초)
    private func drop(_ key: String, _ t: URLSessionWebSocketTask) {
        lock.lock()
        defer { lock.unlock() }
        guard let c = conns[key], c.task === t else { return }
        c.task = nil
        c.got.removeAll()
        c.subs.removeAll()
        c.nextTry = Date().addingTimeInterval(min(pow(2, Double(c.retry)), 60))
        c.retry += 1
    }

    /// 20초 동안 묻지 않은 길은 구독을 풀고, 쓰는 길이 없는 통로는 닫는다
    private func sweep() {
        lock.lock()
        defer { lock.unlock() }
        let old = Date().addingTimeInterval(-20)
        for c in conns.values {
            for (p, at) in c.used where at < old {
                c.used.removeValue(forKey: p)
                c.got.removeValue(forKey: p)
                if c.subs.remove(p) != nil { send(c, ["unsub": p]) }
            }
            if c.used.isEmpty, let t = c.task {
                c.task = nil
                c.subs.removeAll()
                t.cancel(with: .goingAway, reason: nil)
            }
        }
    }
}
