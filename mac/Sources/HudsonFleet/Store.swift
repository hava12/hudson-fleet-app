// 서버에서 읽어 오는 것: 세션(2초) · 나를 기다리는 일(2초) · 서버 상태·사용량·프로젝트·프리셋(20초)
import Foundation
import SwiftUI

struct HelperOf: Decodable, Hashable { let sid: String; let role: String?; let auto: Bool?; let level: Int? }
struct WaitRef: Decodable, Hashable { let role: String? }
struct WorkspaceRef: Decodable, Hashable { let origin: String? }

struct Session: Decodable, Identifiable, Hashable {
    let sid: String
    let title: String?
    let name: String?
    let live: Bool?
    let group: String?
    let agent: String?
    let term: String?
    let cwd: String?
    let kind: String?
    let model_name: String?
    let helper_of: HelperOf?
    let waiting_on: WaitRef?
    let workspace: WorkspaceRef?
    /// 밖의 터미널(또는 뒤에서) 도는 세션이라 앱 터미널로 옮길 수 있나
    let movable: Bool?
    /// 앱 이름 (밖의 터미널 세션이면 그 터미널 앱)
    let app: String?
    /// 다른 Mac 의 세션이면 그 기기 id (이 Mac 의 것이면 nil) — 앱이 붙인다
    var device: String? = nil
    var id: String { sid }
    var label: String { (title?.isEmpty == false ? title : nil) ?? (name?.isEmpty == false ? name : nil) ?? String(sid.prefix(8)) }
    var isLive: Bool { live ?? false }
}

struct MenuOpt: Decodable, Hashable { let label: String; let kind: String? }
struct WaitMenu: Decodable, Hashable { let kind: String?; let sig: String; let question: String?; let options: [MenuOpt]?; var questions: [WaitQuestion]? = nil }
/// 앱 세션의 보기 질문 묶음 한 개 (여럿이거나 여럿 고르기면 한 번에 답한다)
struct WaitQuestion: Decodable, Hashable { let question: String; let header: String?; let multi: Bool?; let options: [WaitQOpt] }
struct WaitQOpt: Decodable, Hashable { let label: String; let desc: String? }
struct WaitSession: Decodable, Identifiable, Hashable {
    let sid: String
    let title: String?
    let group: String?
    let agent: String?
    let since: Double?
    let menu: WaitMenu?
    let helper: Bool?
    /// 일을 마친 차례를 무엇이 시작했나: human 사람이 시킴 · auto 백그라운드 작업 알림 등으로 스스로
    let by: String?
    /// 다른 Mac 의 세션이면 그 기기 id
    var device: String? = nil
    var id: String { sid }
}
struct Waiting: Decodable { let sessions: [WaitSession]? }
/// 세션 말고 기다리는 일: 워크플로우 승인 · 맡긴 일 확인 · 예약·연계 실행 실패 (누르면 그 화면을 연다)
struct WaitItem: Identifiable, Hashable {
    let id: String; let title: String; let sub: String; let hash: String; var device: String? = nil
    /// 누르면 열 세션 (도우미에게 넘어가지 않은 부탁: 그 도우미)
    var session: String? = nil
    /// [취소] 로 멈출 도우미 부탁 번호
    var cancelAsk: Int? = nil
}

struct Limit: Decodable, Hashable { let label: String; let used: Double; let resets: String?; let resets_at: Double? }
struct AgentUsage: Decodable, Hashable { let limits: [Limit]?; let plan: String? }
struct Usage: Decodable { let claude: AgentUsage?; let codex: AgentUsage?; let antigravity: AgentUsage? }
struct Status: Decodable { let version: String? }
struct UpdateState: Decodable { let phase: String? }
struct Project: Decodable, Identifiable, Hashable {
    let id: Int; let name: String; let status: String?
    /// 다른 Mac 의 프로젝트면 그 기기 id
    var device: String? = nil
    /// 보관한(끝낸) 프로젝트: 서버는 보관하면 상태를 done 으로 둔다 (archived 라는 상태는 없다)
    var archived: Bool { status == "done" }
}
/// 연결한 다른 Mac (설정 → 다른 컴퓨터에서 더한 것)
struct PeerInfo: Decodable, Hashable, Identifiable { let id: String; let name: String; let connected: Bool?; let via: String? }
struct Preset: Decodable, Identifiable, Hashable {
    let id: String
    let name: String
    let agent: String?
    let model: String?
    let effort: String?
    let mode: String?
    let tools: [String]?
    let deny: [String]?
    let sandbox: String?
    let approval: String?
    let subs: [String]?
    let run: String?
    let once: Bool?
    let workspace: Bool?
    let desc: String?
    /// 도우미 트리 (줄마다 일하는 방식과 관계, 그 아래 도우미)
    let helpers: [Preset]?
    /// 도우미로 불릴 때: 뒤에서 · 부탁마다 새로 · 대화 이어 가기
    var life: String { run == "background" ? "뒤에서" : (once ?? false) ? "부탁마다 새로" : "대화 이어 가기" }
    /// 트리 안 도우미 수 (그 아래까지)
    var helperCount: Int { (helpers ?? []).reduce(0) { $0 + 1 + $1.helperCount } }
}

@MainActor
final class Store: ObservableObject {
    @Published var ready = false
    @Published var error: String?
    @Published var sessions: [Session] = []
    @Published var waiting: [WaitSession] = []
    @Published var waitOthers: [WaitItem] = []
    /// 이 앱에서 본 세션 (세션 → 본 때). 일을 마친 뒤 이미 본 세션은 기다리는 일에서 뺀다 (웹 화면과 같은 규칙)
    private var seen: [String: Double] = (pref("hf.seen") as? [String: Double]) ?? [:]
    private var lastSeenSave = 0.0
    private var rawWaiting: [WaitSession] = []
    /// 다른 Mac 의 기다리는 일 (그 Mac 이 닿을 때 4초마다)
    private var remoteWaiting: [String: [WaitSession]] = [:]
    private var remoteOthers: [String: [WaitItem]] = [:]
    private var localOthers: [WaitItem] = []
    /// 지금 보이는 세션 탭들 (앱이 앞에 있을 때 본 것으로 친다)
    var visibleSessions: () -> [String] = { [] }
    @Published var usage: Usage?
    @Published var version = ""
    @Published var projects: [Project] = []
    /// 다른 Mac: 목록과 그 Mac 의 세션·프로젝트 (닿지 않으면 비움)
    @Published var peers: [PeerInfo] = []
    @Published var remote: [String: [Session]] = [:]
    @Published var remoteProjects: [String: [Project]] = [:]
    /// 그 Mac 에 마지막으로 닿은 때 (없으면 닿지 않는 Mac)
    private var peerOK: [String: Double] = [:]
    @Published var presets: [Preset] = []
    @Published var serverOn = false
    /// 서버 문제의 까닭 (다시 띄우지 못함 · 비밀 값을 받지 않음): 상태 줄에 다시 시도·기록 열기와 함께 보인다
    @Published var serverIssue: String?
    /// 세션 목록을 한 번이라도 받았나 · 다른 Mac 들을 한 바퀴 다 물어봤나 (그 뒤에도 없는 세션 탭은 "끝났거나 기록이 없음")
    @Published private(set) var sessionsLoaded = false
    @Published private(set) var remoteChecked = false
    private var loop: Task<Void, Never>?
    /// 다른 Mac 읽기는 따로 돈다 (중계가 느려도 이 Mac 의 목록·기다리는 일이 늦어지지 않게)
    private var remoteLoop: Task<Void, Never>?
    /// 서버가 몇 번 이어서 안 보였나 (붙어 있던 서버가 꺼지면 이 앱이 서버를 다시 띄운다)
    private var missed = 0
    private var reviving = false
    /// 업데이트로 앱을 끄려 했나 (저장하지 않은 편집 탭 때문에 끄지 않기로 했으면 2초마다 다시 묻지 않게)
    private var quitAsked = false

    func connect() {
        error = nil
        Task {
            if let e = await Server.shared.ensure() { self.error = e; return }
            self.ready = true
            self.start()
        }
    }

    /// 알림 통로로 바뀐 답이 오면 바로 다시 읽는다 (2초를 기다리지 않게)
    private var liveWatch: NSObjectProtocol?
    private var liveKick = false

    private func start() {
        if liveWatch == nil {
            liveWatch = NotificationCenter.default.addObserver(forName: LiveFeed.changed, object: nil, queue: .main) { [weak self] n in
                let path = n.userInfo?["path"] as? String ?? ""
                let dev = n.userInfo?["device"] as? String ?? ""
                guard path.hasPrefix("/api/sessions") || path.hasPrefix("/api/waiting") else { return }
                Task { @MainActor [weak self] in
                    guard let self, !self.liveKick else { return }
                    self.liveKick = true
                    if dev.isEmpty { await self.fast() } else { await self.loadRemote(full: false) }
                    self.liveKick = false
                }
            }
        }
        loop?.cancel()
        loop = Task { [weak self] in
            var n = 0
            while !Task.isCancelled {
                guard let self else { return }
                await self.fast()
                if n % 10 == 0 { await self.slow() } else if n % 3 == 0 { await self.loadPresets() }
                n += 1
                try? await Task.sleep(nanoseconds: 2_000_000_000)
            }
        }
        // 다른 Mac: 닿는 Mac 은 4초마다, 20초마다 Mac 목록과 닿지 않던 Mac·그 Mac 의 프로젝트까지
        remoteLoop?.cancel()
        remoteLoop = Task { [weak self] in
            var n = 0
            while !Task.isCancelled {
                guard let self else { return }
                let full = n % 5 == 0
                if full { await self.loadPeers() }
                await self.loadRemote(full: full)
                if full { await self.loadRemoteProjects() }
                if !self.remoteChecked { self.remoteChecked = true }
                n += 1
                try? await Task.sleep(nanoseconds: 4_000_000_000)
            }
        }
    }

    func fast() async {
        let s = Server.shared
        do {
            let list = try await s.get("/api/sessions", as: [Session].self)
            if list != sessions { sessions = list }
            if !sessionsLoaded { sessionsLoaded = true }
            serverOn = true
            missed = 0
            if serverIssue != nil { serverIssue = nil }
        } catch {
            serverOn = await s.alive()
            missed = serverOn ? 0 : missed + 1
            // 켜져 있는데 secret 파일을 다시 읽어도 비밀 값을 받지 않는다: 다른 기록 폴더로 켠 서버일 수 있다
            let e = error as NSError
            if serverOn, e.domain == "hudson-fleet", e.code == 401 {
                serverIssue = "서버가 앱 비밀 값을 받지 않아요. 다른 기록 폴더로 켠 서버일 수 있어요 (이 앱: \(s.dataDir.path))"
            }
            // 붙어 있던 서버(다른 앱이 띄운 것 등)가 꺼졌으면: 이 앱 안의 서버를 띄운다
            if missed >= 3 { await revive() }
        }
        if NSApp.isActive { markSeen(visibleSessions()) }
        if let data = try? await s.raw("/api/waiting"), let w = try? JSONDecoder().decode(Waiting.self, from: data) {
            rawWaiting = w.sessions ?? []
            // 시험: HF_FAKE_WAIT="sid:제목" 이면 일을 마친 세션 하나를 더한다
            if let f = ProcessInfo.processInfo.environment["HF_FAKE_WAIT"], let fake = try? JSONDecoder().decode(WaitSession.self, from: Data("{\"sid\":\"\(f.split(separator: ":")[0])\",\"title\":\"\(f.split(separator: ":").dropFirst().joined())\",\"group\":\"idle\",\"since\":\(Date().timeIntervalSince1970 - 60)}".utf8)) { rawWaiting.append(fake) }
            refilter()
            localOthers = Self.otherItems(data)
            mergeOthers()
            let list = waiting
            // Dock 아이콘: 답을 기다리는 세션 수
            let n = list.filter { $0.group == "wait" }.count
            let label = n > 0 ? "\(n)" : nil
            if NSApp.dockTile.badgeLabel != label { NSApp.dockTile.badgeLabel = label }
        }
        // 알림: 서버의 알림을 앱 이름으로 띄운다 (시험 때는 알림 권한을 묻지 않게 빼 둔다)
        if ProcessInfo.processInfo.environment["HF_PREFS"] == nil || ProcessInfo.processInfo.environment["HF_NOTES"] != nil { await Notifier.shared.poll() }
        // 업데이트: 이 앱이 띄운 서버가 새 앱을 받아 놓고 restarting 이 되면 이 앱이 꺼진다 (도우미가 바꿔 끼우고 다시 켬).
        // 저장하지 않은 편집 탭이 있어 끄지 않기로 했으면 그 업데이트 동안 다시 묻지 않는다
        if s.owns, let u = try? await s.get("/api/update", as: UpdateState.self, timeout: 5) {
            if u.phase == "restarting" {
                if !quitAsked { quitAsked = true; NSApp.terminate(nil) }
            } else {
                quitAsked = false
            }
        }
    }

    /// 서버를 찾거나 다시 띄운다 (붙어 있던 서버가 꺼졌을 때 · 상태 줄의 [다시 시도]). 실패하면 까닭을 상태 줄에
    func revive() async {
        guard !reviving else { return }
        reviving = true
        let e = await Server.shared.ensure()
        reviving = false
        serverIssue = e
        if e == nil { missed = 0; serverOn = true }
    }

    func slow() async {
        let s = Server.shared
        if let st = try? await s.get("/api/status", as: Status.self) { version = st.version ?? "" }
        if let p = try? await s.get("/api/projects", as: [Project].self) { projects = p }
        await loadPresets()
        if let u = try? await s.get("/api/usage", as: Usage.self, timeout: 30) { usage = u }
    }

    func session(_ sid: String) -> Session? { sessions.first { $0.sid == sid } ?? remote.values.lazy.compactMap { $0.first { $0.sid == sid } }.first }
    func peerName(_ id: String?) -> String { id.flatMap { i in peers.first { $0.id == i }?.name } ?? "다른 Mac" }
    /// 그 Mac 에 닿나 (45초 넘게 안 닿으면 그 Mac 의 세션 목록을 뺀다)
    func peerReachable(_ id: String) -> Bool { remote[id] != nil }

    func loadRemoteProjects() async {
        for p in peers where peerOK[p.id] != nil {
            if let list = try? await Server.shared.get("/api/projects", as: [Project].self, timeout: 10, device: p.id) {
                let tagged = list.map { x -> Project in var y = x; y.device = p.id; return y }
                if remoteProjects[p.id] != tagged { remoteProjects[p.id] = tagged }
            }
        }
    }

    /// 다른 Mac 의 세션 (full 이면 닿지 않던 Mac 도 다시 시도 — 그때 터널이 열린다)
    func loadRemote(full: Bool) async {
        for p in peers where p.via != "url" {
            if !full && peerOK[p.id] == nil { continue }
            if let list = try? await Server.shared.get("/api/sessions", as: [Session].self, timeout: 10, device: p.id) {
                let tagged = list.map { x -> Session in var y = x; y.device = p.id; return y }
                if remote[p.id] != tagged { remote[p.id] = tagged }
                peerOK[p.id] = Date().timeIntervalSince1970
                // 그 Mac 의 기다리는 일 (답을 기다림·일을 마침·승인·맡긴 일 확인·실행 실패)
                if let data = try? await Server.shared.raw("/api/waiting", timeout: 10, device: p.id), let w = try? JSONDecoder().decode(Waiting.self, from: data) {
                    remoteWaiting[p.id] = (w.sessions ?? []).map { var y = $0; y.device = p.id; return y }
                    remoteOthers[p.id] = Self.otherItems(data).map { WaitItem(id: "\(p.id):\($0.id)", title: $0.title, sub: $0.sub, hash: tagDevice($0.hash, p.id), device: p.id) }
                }
            } else if Date().timeIntervalSince1970 - (peerOK[p.id] ?? 0) > 45 {
                // 45초 넘게 닿지 않으면 목록에서 뺀다. 그보다 짧게 안 닿은 것(공용 와이파이·중계가 잠깐 느림)은
                // 목록을 그대로 두고 계속 시도한다 (열어 둔 그 Mac 의 세션 탭이 "찾는 중"으로 바뀌지 않게)
                peerOK[p.id] = nil
                if remote[p.id] != nil { remote[p.id] = nil; remoteProjects[p.id] = nil }
                remoteWaiting[p.id] = nil; remoteOthers[p.id] = nil
            }
            refilter(); mergeOthers()
        }
    }
    func loadPeers() async {
        // 시험: HF_FAKE_PEER 의 id 를 다른 Mac 으로 (이름은 "시험 Mac")
        if let f = ProcessInfo.processInfo.environment["HF_FAKE_PEER"]?.split(separator: "|").first {
            let fake = [PeerInfo(id: String(f), name: "시험 Mac", connected: true, via: nil)]
            if peers != fake { peers = fake }
            return
        }
        guard let d = try? await Server.shared.raw("/api/remote"), let o = try? JSONSerialization.jsonObject(with: d) as? [String: Any],
              let arr = o["peers"], let pd = try? JSONSerialization.data(withJSONObject: arr), let list = try? JSONDecoder().decode([PeerInfo].self, from: pd) else { return }
        let keep = list.filter { $0.via != "url" }
        if keep != peers { peers = keep }
        for k in remote.keys where !keep.contains(where: { $0.id == k }) { remote[k] = nil; remoteProjects[k] = nil }
    }

    func loadPresets() async {
        if let p = try? await Server.shared.get("/api/presets", as: [Preset].self), p != presets { presets = p }
    }

    /// 세션을 본 것으로 (탭을 열었을 때, 앱이 앞에 있는 동안 보이는 세션 탭)
    func markSeen(_ sids: [String]) {
        guard !sids.isEmpty else { return }
        let now = Date().timeIntervalSince1970
        var changed = false
        for sid in sids where now - (seen[sid] ?? 0) > 5 { seen[sid] = now; changed = true }
        guard changed else { return }
        refilter()
        if now - lastSeenSave > 20 || sids.count == 1 {
            seen = seen.filter { now - $0.value < 2 * 86400 }
            prefs.set(seen, forKey: "hf.seen")
            lastSeenSave = now
        }
    }

    /// 기다리는 세션: 답을 기다리면 늘, 일을 마쳤으면 그 뒤로 이 앱에서 아직 안 봤을 때만 (12시간 안)
    private func mergeOthers() {
        let all = localOthers + peers.flatMap { remoteOthers[$0.id] ?? [] }
        if all != waitOthers { waitOthers = all }
    }

    private func refilter() {
        let now = Date().timeIntervalSince1970
        // 지금 보고 있는 세션(앱이 앞에 있을 때)은 일을 마쳐도 띄우지 않는다 (봤음 기록은 5초에 한 번이라 그 사이에 잠깐 떴다)
        let looking: Set<String> = NSApp.isActive ? Set(visibleSessions()) : []
        let list = (rawWaiting + peers.flatMap { remoteWaiting[$0.id] ?? [] })
            .filter { $0.group == "wait" || ($0.group == "idle" && !($0.helper ?? false) && session($0.sid)?.helper_of == nil && !looking.contains($0.sid) && now - ($0.since ?? 0) < 12 * 3600 && ($0.since ?? 0) > (seen[$0.sid] ?? 0)) }
            .sorted { ($0.group == "wait" ? 0 : 1, -($0.since ?? 0)) < ($1.group == "wait" ? 0 : 1, -($1.since ?? 0)) }
        if list != waiting { waiting = list }
    }

    static func otherItems(_ data: Data) -> [WaitItem] {
        guard let d = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else { return [] }
        func str(_ v: Any?) -> String { if let s = v as? String { return s }; if let n = v as? NSNumber { return n.stringValue }; return "" }
        var out: [WaitItem] = []
        for a in d["reviews"] as? [[String: Any]] ?? [] {
            let qs = (try? JSONSerialization.jsonObject(with: Data(str(a["questions"]).utf8)) as? [Any])?.count ?? 0
            out.append(WaitItem(id: "r\(str(a["id"]))", title: qs > 0 ? "맡긴 일이 답을 기다려요" : "맡긴 일 확인", sub: str(a["text"]), hash: "#assign-\(str(a["id"]))"))
        }
        for f in d["failures"] as? [[String: Any]] ?? [] {
            out.append(WaitItem(id: "f\(str(f["id"]))", title: "\(str(f["trigger_label"]) == "예약" ? "예약" : "연계") 실행 \(str(f["status"]) == "stopped" ? "멈춤" : "실패")", sub: str(f["flow_name"]), hash: "#flow-\(str(f["id"]))"))
        }
        // 도우미에게 넘어가지 않고 멈춘 부탁 (3분 넘게)
        for s in d["helper_stuck"] as? [[String: Any]] ?? [] {
            let note = str(s["note"])
            let helper = str(s["helper"])
            out.append(WaitItem(id: "h\(str(s["id"]))", title: "도우미에게 부탁이 넘어가지 않아요", sub: "\(str(s["role"])) · \(note.isEmpty ? "도우미가 쉬는데 부탁을 받지 않아요" : note)",
                                hash: "#session-\(helper)", session: helper.isEmpty ? nil : helper, cancelAsk: (s["id"] as? NSNumber)?.intValue))
        }
        for w in d["waiting"] as? [[String: Any]] ?? [] {
            let m = str(w["message"])
            out.append(WaitItem(id: "w\(str(w["flow_run_id"]))", title: str(w["flow_name"]), sub: m.isEmpty ? "승인" : m, hash: "#flow-\(str(w["flow_run_id"]))"))
        }
        return out
    }

    /// 열린 세션을 나무 차례로: (세션, 깊이). 하위·도우미는 부탁한 세션 바로 아래에
    func liveTree(device: String? = nil) -> [(Session, Int)] {
        let live = (device.map { remote[$0] ?? [] } ?? sessions).filter { $0.isLive && $0.kind != "auto" }
        let ids = Set(live.map(\.sid))
        var kids: [String: [Session]] = [:]
        for x in live { if let p = x.helper_of?.sid, ids.contains(p) { kids[p, default: []].append(x) } }
        var out: [(Session, Int)] = []
        var seen = Set<String>()
        func put(_ x: Session, _ d: Int) {
            guard !seen.contains(x.sid) else { return }
            seen.insert(x.sid)
            out.append((x, d))
            for k in kids[x.sid] ?? [] { put(k, d + 1) }
        }
        for x in live where !(x.helper_of.map { ids.contains($0.sid) } ?? false) { put(x, 0) }
        for x in live { put(x, 0) }
        return out
    }
}
