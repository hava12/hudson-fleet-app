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
    var id: String { sid }
    var label: String { (title?.isEmpty == false ? title : nil) ?? (name?.isEmpty == false ? name : nil) ?? String(sid.prefix(8)) }
    var isLive: Bool { live ?? false }
}

struct MenuOpt: Decodable, Hashable { let label: String; let kind: String? }
struct WaitMenu: Decodable, Hashable { let kind: String?; let sig: String; let question: String?; let options: [MenuOpt]? }
struct WaitSession: Decodable, Identifiable, Hashable {
    let sid: String
    let title: String?
    let group: String?
    let agent: String?
    let since: Double?
    let menu: WaitMenu?
    var id: String { sid }
}
struct Waiting: Decodable { let sessions: [WaitSession]? }

struct Limit: Decodable, Hashable { let label: String; let used: Double; let resets: String?; let resets_at: Double? }
struct AgentUsage: Decodable, Hashable { let limits: [Limit]?; let plan: String? }
struct Usage: Decodable { let claude: AgentUsage?; let codex: AgentUsage?; let antigravity: AgentUsage? }
struct Status: Decodable { let version: String? }
struct UpdateState: Decodable { let phase: String? }
struct Project: Decodable, Identifiable, Hashable { let id: Int; let name: String; let status: String? }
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
}

@MainActor
final class Store: ObservableObject {
    @Published var ready = false
    @Published var error: String?
    @Published var sessions: [Session] = []
    @Published var waiting: [WaitSession] = []
    @Published var usage: Usage?
    @Published var version = ""
    @Published var projects: [Project] = []
    @Published var presets: [Preset] = []
    @Published var serverOn = false
    private var loop: Task<Void, Never>?
    /// 서버가 몇 번 이어서 안 보였나 (붙어 있던 서버가 꺼지면 이 앱이 서버를 다시 띄운다)
    private var missed = 0
    private var reviving = false

    func connect() {
        error = nil
        Task {
            if let e = await Server.shared.ensure() { self.error = e; return }
            self.ready = true
            self.start()
        }
    }

    private func start() {
        loop?.cancel()
        loop = Task { [weak self] in
            var n = 0
            while !Task.isCancelled {
                guard let self else { return }
                await self.fast()
                if n % 10 == 0 { await self.slow() }
                n += 1
                try? await Task.sleep(nanoseconds: 2_000_000_000)
            }
        }
    }

    func fast() async {
        let s = Server.shared
        if let list = try? await s.get("/api/sessions", as: [Session].self) {
            if list != sessions { sessions = list }
            serverOn = true
            missed = 0
        } else {
            serverOn = await s.alive()
            missed = serverOn ? 0 : missed + 1
            // 붙어 있던 서버(다른 앱이 띄운 것 등)가 꺼졌으면: 이 앱 안의 서버를 띄운다
            if missed >= 3 && !reviving {
                reviving = true
                if await s.ensure() == nil { missed = 0; serverOn = true }
                reviving = false
            }
        }
        if let w = try? await s.get("/api/waiting", as: Waiting.self) {
            let now = Date().timeIntervalSince1970
            let list = (w.sessions ?? []).filter { $0.group == "wait" || ($0.group == "idle" && now - ($0.since ?? 0) < 12 * 3600) }
            if list != waiting { waiting = list }
            // Dock 아이콘: 답을 기다리는 세션 수
            let n = list.filter { $0.group == "wait" }.count
            let label = n > 0 ? "\(n)" : nil
            if NSApp.dockTile.badgeLabel != label { NSApp.dockTile.badgeLabel = label }
        }
        // 업데이트: 이 앱이 띄운 서버가 새 앱을 받아 놓고 restarting 이 되면 이 앱이 꺼진다 (도우미가 바꿔 끼우고 다시 켬)
        if s.owns, let u = try? await s.get("/api/update", as: UpdateState.self, timeout: 5), u.phase == "restarting" {
            NSApp.terminate(nil)
        }
    }

    func slow() async {
        let s = Server.shared
        if let st = try? await s.get("/api/status", as: Status.self) { version = st.version ?? "" }
        if let p = try? await s.get("/api/projects", as: [Project].self) { projects = p }
        if let p = try? await s.get("/api/presets", as: [Preset].self) { presets = p }
        if let u = try? await s.get("/api/usage", as: Usage.self, timeout: 30) { usage = u }
    }

    func session(_ sid: String) -> Session? { sessions.first { $0.sid == sid } }

    /// 열린 세션을 나무 차례로: (세션, 깊이). 하위·도우미는 부탁한 세션 바로 아래에
    func liveTree() -> [(Session, Int)] {
        let live = sessions.filter { $0.isLive && $0.kind != "auto" }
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
