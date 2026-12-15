// 서버 잇기: 127.0.0.1:<포트> 에 hudson-fleet 서버가 켜져 있으면(지금 Tauri 앱이 켠 것 등) 그것을 쓰고,
// 아니면 앱 안에 묶은 서버 실행 파일(Contents/Resources/bin/hudson-fleet serve)을 띄운다.
// 앱 비밀 값은 기록 폴더의 secret 파일 (모든 /api 요청에 X-HF-Key 로).
import Foundation

final class Server: @unchecked Sendable {
    static let shared = Server()
    /// 앱 비밀 값이 바뀌었다 (서버가 다시 켜지면 새 값을 만든다): 열린 웹 화면·터미널이 새 값으로 다시 잇는다
    static let secretChanged = Notification.Name("hf.secretChanged")
    let port: Int
    let dataDir: URL
    private let secretLock = NSLock()
    private var secretValue = ""
    var secret: String { secretLock.withLock { secretValue } }
    private var child: Process?
    /// 켤 때 이미 떠 있던 서버가 이 앱이 띄웠을 실행 파일이면 (pid, 실행 파일): 앱이 비정상 종료돼 남은 서버라 이 앱이 띄운 것으로 친다
    private var adopted: (pid: pid_t, bin: String)?
    var base: URL { URL(string: "http://127.0.0.1:\(port)")! }
    var origin: String { "http://127.0.0.1:\(port)" }

    private init() {
        let env = ProcessInfo.processInfo.environment
        port = Int(env["HUDSON_FLEET_APP_PORT"] ?? "") ?? 8770
        dataDir = env["HUDSON_FLEET_APP_DATA"].map { URL(fileURLWithPath: $0) }
            ?? FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent(".hudson-fleet-app")
    }

    /// secret 파일을 다시 읽는다. 읽던 값이 있었는데 바뀌었으면 secretChanged 를 알린다
    func readSecret() {
        let v = (try? String(contentsOf: dataDir.appendingPathComponent("secret"), encoding: .utf8))?
            .trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        let old = secretLock.withLock { () -> String in
            let o = secretValue
            secretValue = v
            return o
        }
        if !old.isEmpty, !v.isEmpty, old != v {
            DispatchQueue.main.async { NotificationCenter.default.post(name: Server.secretChanged, object: nil) }
        }
    }

    func alive() async -> Bool {
        var req = URLRequest(url: base.appendingPathComponent("api/status"))
        req.timeoutInterval = 1.5
        guard let (_, resp) = try? await URLSession.shared.data(for: req) else { return false }
        return (resp as? HTTPURLResponse)?.statusCode == 200
    }

    /// 이 앱이 띄운 서버의 기록 파일
    var logFile: URL { dataDir.appendingPathComponent("logs/native-server.log") }

    /// 서버를 찾거나 띄운다 → 실패하면 까닭
    func ensure() async -> String? {
        if await alive() {
            readSecret()
            let a = leftover()
            secretLock.withLock { adopted = a }
            return secret.isEmpty ? "앱 비밀 값을 읽지 못했어요 (\(dataDir.path)/secret)" : nil
        }
        secretLock.withLock { adopted = nil }
        guard let bin = serverBinary() else { return "서버 실행 파일을 찾지 못했어요" }
        let p = Process()
        p.executableURL = bin
        p.arguments = ["serve", "--port", "\(port)", "--data-dir", dataDir.path]
        p.environment = ProcessInfo.processInfo.environment
        let log = logFile
        try? FileManager.default.createDirectory(at: log.deletingLastPathComponent(), withIntermediateDirectories: true)
        FileManager.default.createFile(atPath: log.path, contents: nil)
        if let h = try? FileHandle(forWritingTo: log) { p.standardOutput = h; p.standardError = h }
        do { try p.run() } catch { return "서버를 띄우지 못했어요: \(error.localizedDescription)" }
        child = p
        for _ in 0..<40 {
            try? await Task.sleep(nanoseconds: 250_000_000)
            if await alive() { readSecret(); return nil }
        }
        return "서버가 켜지지 않았어요 (기록: \(log.path))"
    }

    /// 이 앱이 띄운 서버에 붙어 있나 (업데이트 때 이 앱이 스스로 꺼져야 하는지).
    /// 남아 있던 이 앱의 서버에 붙었으면 그것도 (아니면 업데이트가 앱이 꺼지기를 기다리다 늘 실패했다)
    var owns: Bool { (child?.isRunning ?? false) || adoptedAlive != nil }

    /// 앱을 끝낼 때: 이 앱이 띄운 서버만 끈다 (앱 터미널은 터미널 지기가 들고 있어 그대로 남는다)
    func stopOwned() {
        if let c = child, c.isRunning { c.terminate() }
        else if let p = adoptedAlive { kill(p, SIGTERM) }
    }

    /// 붙어 있는 남은 서버가 아직 그 실행 파일로 살아 있으면 그 pid (pid 가 다른 프로그램에 다시 쓰였으면 nil)
    private var adoptedAlive: pid_t? {
        guard let a = secretLock.withLock({ adopted }), Self.exePath(a.pid) == a.bin else { return nil }
        return a.pid
    }

    /// 이 포트에서 듣는 서버가 이 앱이 띄웠을 실행 파일(앱 묶음의 bin/hudson-fleet)이면 그 pid 와 실행 파일
    private func leftover() -> (pid: pid_t, bin: String)? {
        guard let bin = serverBinary()?.resolvingSymlinksInPath().path else { return nil }
        let p = Process()
        p.executableURL = URL(fileURLWithPath: "/usr/sbin/lsof")
        p.arguments = ["-nP", "-t", "-iTCP:\(port)", "-sTCP:LISTEN"]
        let out = Pipe()
        p.standardOutput = out
        p.standardError = FileHandle.nullDevice
        guard (try? p.run()) != nil else { return nil }
        let data = out.fileHandleForReading.readDataToEndOfFile()
        p.waitUntilExit()
        let pids = String(decoding: data, as: UTF8.self).split(whereSeparator: \.isNewline).compactMap { pid_t($0) }
        return pids.first { Self.exePath($0) == bin }.map { ($0, bin) }
    }

    /// 그 프로세스의 실행 파일 경로
    private static func exePath(_ pid: pid_t) -> String? {
        var buf = [CChar](repeating: 0, count: 4 * Int(MAXPATHLEN))
        guard proc_pidpath(pid, &buf, UInt32(buf.count)) > 0 else { return nil }
        let path = buf.withUnsafeBufferPointer { String(cString: $0.baseAddress!) }
        return URL(fileURLWithPath: path).resolvingSymlinksInPath().path
    }

    private func serverBinary() -> URL? {
        let fm = FileManager.default
        var tries: [URL] = []
        if let p = ProcessInfo.processInfo.environment["HUDSON_FLEET_BIN"] { tries.append(URL(fileURLWithPath: p)) }
        if let r = Bundle.main.resourceURL { tries.append(r.appendingPathComponent("bin/hudson-fleet")) }
        return tries.first { fm.isExecutableFile(atPath: $0.path) }
    }

    // ── 요청 ──

    // ── 다른 Mac (연결한 기기) ──
    // 그 Mac 의 것은 이 앱 서버가 /api/peer/<id>/… 로 넘겨 준다 (터미널은 /api/peer/<id>/term/ws).
    // 시험: HF_FAKE_PEER="<id>|<포트>|<secret 파일>" 이면 그 id 는 이 컴퓨터의 다른 서버로 바로 보낸다
    private lazy var fakePeer: (id: String, port: Int, secret: String)? = {
        guard let v = ProcessInfo.processInfo.environment["HF_FAKE_PEER"] else { return nil }
        let p = v.split(separator: "|").map(String.init)
        guard p.count == 3, let port = Int(p[1]) else { return nil }
        let sec = (try? String(contentsOfFile: p[2], encoding: .utf8))?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        return (p[0], port, sec)
    }()

    /// 요청 주소·비밀 값·Origin (device 가 있으면 그 Mac 으로)
    func target(_ path: String, device: String?) -> (url: URL, secret: String, origin: String) {
        guard let d = device, path.hasPrefix("/api/") else { return (URL(string: path, relativeTo: base)!, secret, origin) }
        if let f = fakePeer, f.id == d {
            let o = "http://127.0.0.1:\(f.port)"
            return (URL(string: path, relativeTo: URL(string: o)!)!, f.secret, o)
        }
        let enc = d.addingPercentEncoding(withAllowedCharacters: .alphanumerics) ?? d
        return (URL(string: "/api/peer/\(enc)" + path.dropFirst(4), relativeTo: base)!, secret, origin)
    }
    func originFor(_ device: String?) -> String { target("/api/status", device: device).origin }

    func request(_ path: String, method: String = "GET", body: Any? = nil, timeout: TimeInterval = 20, device: String? = nil) -> URLRequest {
        let t = target(path, device: device)
        var req = URLRequest(url: t.url)
        req.httpMethod = method
        req.timeoutInterval = timeout
        req.setValue(t.secret, forHTTPHeaderField: "X-HF-Key")
        req.setValue(t.origin, forHTTPHeaderField: "Origin")
        if let body {
            req.setValue("application/json", forHTTPHeaderField: "Content-Type")
            req.httpBody = try? JSONSerialization.data(withJSONObject: body)
        }
        return req
    }

    /// 보내고 받는다. 비밀 값이 맞지 않다(401)고 하면 secret 파일을 다시 읽어, 값이 바뀌었으면 한 번 더 보낸다
    /// (서버가 다른 곳에서 다시 켜지면 새 값을 만드는데, 상태 묻기는 값 없이도 되어 앱이 알아채지 못했다)
    private func send(_ make: () -> URLRequest) async throws -> (Data, URLResponse) {
        let req = make()
        let (data, resp) = try await URLSession.shared.data(for: req)
        guard (resp as? HTTPURLResponse)?.statusCode == 401 else { return (data, resp) }
        readSecret()
        let again = make()
        guard again.value(forHTTPHeaderField: "X-HF-Key") != req.value(forHTTPHeaderField: "X-HF-Key") else { return (data, resp) }
        return try await URLSession.shared.data(for: again)
    }

    func get<T: Decodable>(_ path: String, as: T.Type, timeout: TimeInterval = 20, device: String? = nil) async throws -> T {
        // 알림 통로로 받아 둔 답이 있으면 그것 (LiveFeed)
        if let d = LiveFeed.shared.get(path, device: device), let v = try? JSONDecoder().decode(T.self, from: d) { return v }
        let (data, resp) = try await send { request(path, timeout: timeout, device: device) }
        try check(resp, data)
        return try JSONDecoder().decode(T.self, from: data)
    }

    func raw(_ path: String, timeout: TimeInterval = 20, device: String? = nil) async throws -> Data {
        if let d = LiveFeed.shared.get(path, device: device) { return d }
        let (data, resp) = try await send { request(path, timeout: timeout, device: device) }
        try check(resp, data)
        return data
    }

    @discardableResult
    func post(_ path: String, _ body: [String: Any], timeout: TimeInterval = 60, device: String? = nil) async throws -> [String: Any] {
        let (data, resp) = try await send { request(path, method: "POST", body: body, timeout: timeout, device: device) }
        // 쓴 뒤 바로 묻는 것은 서버에서 새로 (받아 둔 답은 바뀌기 전 것일 수 있다)
        LiveFeed.shared.dirty(device)
        try check(resp, data)
        return (try? JSONSerialization.jsonObject(with: data) as? [String: Any]) ?? [:]
    }

    private func check(_ resp: URLResponse, _ data: Data) throws {
        guard let h = resp as? HTTPURLResponse else { return }
        if !(200..<300).contains(h.statusCode) {
            let msg = ((try? JSONSerialization.jsonObject(with: data)) as? [String: Any])?["error"] as? String
            throw NSError(domain: "hudson-fleet", code: h.statusCode, userInfo: [NSLocalizedDescriptionKey: msg ?? "요청 실패 (\(h.statusCode))"])
        }
    }

    /// 웹 화면 주소 (칸 안에 넣는 화면: ?embed=1)
    /// head: 세션 탭의 머리줄만 · body: 세션 탭의 본문(대화·입력창)만 (머리줄은 앱이 그림)
    func webURL(_ hash: String, head: Bool = false, body: Bool = false, feed: Bool = false, device: String? = nil) -> URL {
        var c = URLComponents(url: base, resolvingAgainstBaseURL: false)!
        var key = secret
        var dev = device
        if let d = device, let f = fakePeer, f.id == d { c.port = f.port; key = f.secret; dev = nil }
        c.path = "/"
        // dev: 그 Mac 의 화면 (웹 화면이 API 를 /api/peer/<id>/… 로 보냄)
        c.queryItems = [URLQueryItem(name: "k", value: key), URLQueryItem(name: "embed", value: "1")] + (head ? [URLQueryItem(name: "head", value: "1")] : []) + (body ? [URLQueryItem(name: "body", value: "1")] : []) + (feed ? [URLQueryItem(name: "feed", value: "1")] : []) + (dev.map { [URLQueryItem(name: "dev", value: $0)] } ?? [])
        c.fragment = hash.hasPrefix("#") ? String(hash.dropFirst()) : hash
        return c.url!
    }

    /// 알림 통로 주소 (다른 Mac 이면 이 앱 서버가 그 Mac 으로 이어 준다)
    func streamURL(device: String? = nil) -> URL {
        var c = URLComponents()
        c.scheme = "ws"; c.host = "127.0.0.1"; c.port = port; c.path = "/api/stream"
        var key = secret
        if let d = device {
            if let f = fakePeer, f.id == d { c.port = f.port; key = f.secret } else { c.path = "/api/peer/\(d)/stream" }
        }
        c.queryItems = [URLQueryItem(name: "k", value: key)]
        return c.url!
    }

    func termSocketURL(_ term: String, device: String? = nil) -> URL {
        var c = URLComponents()
        c.scheme = "ws"; c.host = "127.0.0.1"; c.port = port; c.path = "/api/term/ws"
        var key = secret
        if let d = device {
            if let f = fakePeer, f.id == d { c.port = f.port; key = f.secret } else { c.path = "/api/peer/\(d)/term/ws" }
        }
        c.queryItems = [URLQueryItem(name: "id", value: term), URLQueryItem(name: "k", value: key)]
        return c.url!
    }
}
