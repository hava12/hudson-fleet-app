// 서버 잇기: 127.0.0.1:<포트> 에 hudson-fleet 서버가 켜져 있으면(지금 Tauri 앱이 켠 것 등) 그것을 쓰고,
// 아니면 앱 안에 묶은 서버 실행 파일(Contents/Resources/bin/hudson-fleet serve)을 띄운다.
// 앱 비밀 값은 기록 폴더의 secret 파일 (모든 /api 요청에 X-HF-Key 로).
import Foundation

final class Server: @unchecked Sendable {
    static let shared = Server()
    let port: Int
    let dataDir: URL
    private(set) var secret = ""
    private var child: Process?
    var base: URL { URL(string: "http://127.0.0.1:\(port)")! }
    var origin: String { "http://127.0.0.1:\(port)" }

    private init() {
        let env = ProcessInfo.processInfo.environment
        port = Int(env["HUDSON_FLEET_APP_PORT"] ?? "") ?? 8770
        dataDir = env["HUDSON_FLEET_APP_DATA"].map { URL(fileURLWithPath: $0) }
            ?? FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent(".hudson-fleet-app")
    }

    func readSecret() {
        secret = (try? String(contentsOf: dataDir.appendingPathComponent("secret"), encoding: .utf8))?
            .trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
    }

    func alive() async -> Bool {
        var req = URLRequest(url: base.appendingPathComponent("api/status"))
        req.timeoutInterval = 1.5
        guard let (_, resp) = try? await URLSession.shared.data(for: req) else { return false }
        return (resp as? HTTPURLResponse)?.statusCode == 200
    }

    /// 서버를 찾거나 띄운다 → 실패하면 까닭
    func ensure() async -> String? {
        if await alive() { readSecret(); return secret.isEmpty ? "앱 비밀 값을 읽지 못했어요 (\(dataDir.path)/secret)" : nil }
        guard let bin = serverBinary() else { return "서버 실행 파일을 찾지 못했어요" }
        let p = Process()
        p.executableURL = bin
        p.arguments = ["serve", "--port", "\(port)", "--data-dir", dataDir.path]
        p.environment = ProcessInfo.processInfo.environment
        let log = dataDir.appendingPathComponent("logs/native-server.log")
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

    /// 이 앱이 띄운 서버에 붙어 있나 (업데이트 때 이 앱이 스스로 꺼져야 하는지)
    var owns: Bool { child?.isRunning ?? false }

    /// 앱을 끝낼 때: 이 앱이 띄운 서버만 끈다 (앱 터미널은 터미널 지기가 들고 있어 그대로 남는다)
    func stopOwned() {
        if let c = child, c.isRunning { c.terminate() }
    }

    private func serverBinary() -> URL? {
        let fm = FileManager.default
        var tries: [URL] = []
        if let p = ProcessInfo.processInfo.environment["HUDSON_FLEET_BIN"] { tries.append(URL(fileURLWithPath: p)) }
        if let r = Bundle.main.resourceURL { tries.append(r.appendingPathComponent("bin/hudson-fleet")) }
        return tries.first { fm.isExecutableFile(atPath: $0.path) }
    }

    // ── 요청 ──

    func request(_ path: String, method: String = "GET", body: Any? = nil, timeout: TimeInterval = 20) -> URLRequest {
        var req = URLRequest(url: URL(string: path, relativeTo: base)!)
        req.httpMethod = method
        req.timeoutInterval = timeout
        req.setValue(secret, forHTTPHeaderField: "X-HF-Key")
        req.setValue(origin, forHTTPHeaderField: "Origin")
        if let body {
            req.setValue("application/json", forHTTPHeaderField: "Content-Type")
            req.httpBody = try? JSONSerialization.data(withJSONObject: body)
        }
        return req
    }

    func get<T: Decodable>(_ path: String, as: T.Type, timeout: TimeInterval = 20) async throws -> T {
        let (data, resp) = try await URLSession.shared.data(for: request(path, timeout: timeout))
        try check(resp, data)
        return try JSONDecoder().decode(T.self, from: data)
    }

    func raw(_ path: String, timeout: TimeInterval = 20) async throws -> Data {
        let (data, resp) = try await URLSession.shared.data(for: request(path, timeout: timeout))
        try check(resp, data)
        return data
    }

    @discardableResult
    func post(_ path: String, _ body: [String: Any], timeout: TimeInterval = 60) async throws -> [String: Any] {
        let (data, resp) = try await URLSession.shared.data(for: request(path, method: "POST", body: body, timeout: timeout))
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
    func webURL(_ hash: String, head: Bool = false, body: Bool = false, feed: Bool = false) -> URL {
        var c = URLComponents(url: base, resolvingAgainstBaseURL: false)!
        c.path = "/"
        c.queryItems = [URLQueryItem(name: "k", value: secret), URLQueryItem(name: "embed", value: "1")] + (head ? [URLQueryItem(name: "head", value: "1")] : []) + (body ? [URLQueryItem(name: "body", value: "1")] : []) + (feed ? [URLQueryItem(name: "feed", value: "1")] : [])
        c.fragment = hash.hasPrefix("#") ? String(hash.dropFirst()) : hash
        return c.url!
    }

    func termSocketURL(_ term: String) -> URL {
        var c = URLComponents()
        c.scheme = "ws"; c.host = "127.0.0.1"; c.port = port; c.path = "/api/term/ws"
        c.queryItems = [URLQueryItem(name: "id", value: term), URLQueryItem(name: "k", value: secret)]
        return c.url!
    }
}
