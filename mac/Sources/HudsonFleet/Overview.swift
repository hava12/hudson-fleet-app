// 현황 (네이티브): 웹 #live 와 같은 정보를 같은 모양으로 — 머리 띠 · 숫자 칸 셋 · 남은 사용량 · 세션 카드(바로 답하기) · 남은 작업.
// 데이터: /api/live(세션 그래프) · /api/todo(남은 작업) · /api/waiting(승인·확인·실패 수) · 사용량은 Store 의 것.
// 카드를 누르면 그 세션 탭, 작업 줄을 누르면 Tasks 의 그 작업.
import AppKit
import SwiftUI

// ── 색 (ui/style.css 의 토큰과 같은 값, 밝게·어둡게) ──

extension NSColor {
    convenience init(hex v: UInt32, alpha: CGFloat = 1) {
        self.init(srgbRed: CGFloat((v >> 16) & 0xff) / 255, green: CGFloat((v >> 8) & 0xff) / 255, blue: CGFloat(v & 0xff) / 255, alpha: alpha)
    }
}

extension Color {
    /// 밝은 테마 · 어두운 테마 색
    static func dyn(_ light: UInt32, _ dark: UInt32, _ la: CGFloat = 1, _ da: CGFloat = 1) -> Color {
        Color(nsColor: NSColor(name: nil) { ap in
            ap.bestMatch(from: [.aqua, .darkAqua]) == .darkAqua ? NSColor(hex: dark, alpha: da) : NSColor(hex: light, alpha: la)
        })
    }
    static let uiGround = dyn(0xEBECEE, 0x17181B)
    static let uiPanel = dyn(0xFFFFFF, 0x202125)
    static let uiLine = dyn(0xDCDFE3, 0x34363C)
    static let uiLine2 = dyn(0xE3E5E8, 0x2D2F34)
    static let uiInk = dyn(0x111214, 0xE9EAEC)
    static let uiInk2 = dyn(0x4A4E55, 0xB9BDC4)
    static let uiInk3 = dyn(0x5F636A, 0x9AA0A8)
    static let uiChip = dyn(0xF1F2F4, 0x2A2C31)
    // 영역 색: 현황(쪽빛) · Tasks(청록) · 프로젝트(호박)
    static let liveC = Color(nsColor: NSColor(hex: 0x4F46E5))
    static let liveBg = dyn(0xEEF2FF, 0x4F46E5, 1, 0.16)
    static let liveLine = dyn(0xE0E7FF, 0x818CF8, 1, 0.3)
    static let liveInk = dyn(0x3730A3, 0xC7D2FE)
    static let tasksC = dyn(0x0F766E, 0x2DD4BF)
    static let projBg = dyn(0xFEF3E2, 0xF59E0B, 1, 0.16)
    static let projInk = dyn(0x92400E, 0xFCD34D)
    // 상태 색: 답 기다림(주황) · 일하는 중(파랑) · 쉬는 중(회색)
    static let waitC = Color(nsColor: NSColor(hex: 0xEA580C))
    static let waitBg = dyn(0xFFF1E6, 0xEA580C, 1, 0.16)
    static let waitInk = dyn(0xC2410C, 0xFDBA74)
    static let waitLine = dyn(0xEA580C, 0xEA580C, 0.35, 0.45)
    static let workC = Color(nsColor: NSColor(hex: 0x0284C7))
    static let workBg = dyn(0xE6F4FB, 0x0284C7, 1, 0.18)
    static let workInk = dyn(0x0369A1, 0x7DD3FC)
    static let idleC = Color(nsColor: NSColor(hex: 0xA1A1AA))
    static let idleBg = dyn(0xF4F4F5, 0xA1A1AA, 1, 0.14)
    static let idleInk = dyn(0x52525B, 0xD4D4D8)
}

// ── 데이터 ──

struct LiveTask: Decodable, Hashable { let status: String?; let text: String? }
struct LiveNode: Decodable, Hashable {
    let type: String?
    let sessionId: String?
    let sid: String?
    let status: String?
    let kind: String?
    let app: String?
    let agent: String?
    let task: LiveTask?
    let menu: WaitMenu?
    let ctx: Double?
    let ctxMax: Double?
    let model: String?
    let effort: String?
    let cwd: String?
    let title: String?
    let label: String?
}
struct LiveGraph: Decodable { let nodes: [LiveNode]; let home: String? }
/// 맡긴 일 (작업마다 하나): 도는 중 · 확인 대기 · 답이 필요함
struct Assignment: Decodable, Hashable {
    let id: Int
    let task_id: Int
    let state: String?
    var asks = false
    enum CodingKeys: String, CodingKey { case id, task_id, state, questions }
    init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        id = try c.decode(Int.self, forKey: .id)
        task_id = try c.decode(Int.self, forKey: .task_id)
        state = try c.decodeIfPresent(String.self, forKey: .state)
        // questions: 배열이거나 JSON 글
        if let a = try? c.decodeIfPresent([String].self, forKey: .questions) { asks = !a.isEmpty }
        else if let t = try? c.decodeIfPresent(String.self, forKey: .questions), let data = t.data(using: .utf8), let a = try? JSONSerialization.jsonObject(with: data) as? [Any] { asks = !a.isEmpty }
    }
    var label: String { state == "review" ? (asks ? "답이 필요해요" : "확인 대기") : "맡김: 도는 중" }
}
struct TodoRow: Decodable, Identifiable, Hashable {
    let id: Int
    let text: String
    let tag: String?
    let sid: String?
    let title: String?
    let name: String?
    let project_id: Int?
}

/// 세션 상태 → 칸 (웹의 grp 와 같다)
func liveGroup(_ s: String?) -> String {
    switch s ?? "" {
    case "busy", "running": return "work"
    case "blocked", "waiting", "needs_input": return "wait"
    default: return "idle"
    }
}
private let deadStatus: Set<String> = ["stopped", "completed", "done", "failed"]

@MainActor final class OverviewModel: ObservableObject {
    @Published var nodes: [LiveNode] = []
    @Published var home = ""
    @Published var todo: [TodoRow]?
    @Published var approve = 0
    @Published var review = 0
    @Published var fail = 0
    @Published var answering: String?
    /// 보기 답하기가 실패한 까닭 (세션 → 서버가 준 글): 그 카드 안에 잠깐 보인다
    @Published var answerError: [String: String] = [:]
    /// 작업 번호 → 맡긴 일
    @Published var assigned: [Int: Assignment] = [:]
    @Published var usageBusy = false
    /// 남은 작업 프로젝트 거르기: nil 전체 · 0 프로젝트 없음 · 그 밖 프로젝트 번호
    @Published var projectFilter: Int? = pref("hf.todoProject") as? Int {
        didSet { if let p = projectFilter { prefs.set(p, forKey: "hf.todoProject") } else { prefs.removeObject(forKey: "hf.todoProject") } }
    }

    var sessions: [LiveNode] {
        nodes.filter { $0.type == "session" && !deadStatus.contains($0.status ?? "") && $0.kind != "auto" }
            .sorted { order(liveGroup($0.status)) < order(liveGroup($1.status)) }
    }
    private func order(_ g: String) -> Int { g == "wait" ? 0 : g == "work" ? 1 : 2 }
    /// 폴더마다 도는 자동 호출 수
    var autos: [(String, Int)] {
        let list = nodes.filter { $0.type == "session" && $0.kind == "auto" && !deadStatus.contains($0.status ?? "") }
        return Dictionary(grouping: list, by: { $0.cwd ?? "" }).map { ($0.key, $0.value.count) }.sorted { $0.0 < $1.0 }
    }
    /// 세션마다 도는 서브에이전트 수
    var agents: [String: Int] {
        var m: [String: Int] = [:]
        for n in nodes where n.type == "agent" && n.status != "done" { if let s = n.sid { m[s, default: 0] += 1 } }
        return m
    }

    func refresh() async {
        let s = Server.shared
        if let g = try? await s.get("/api/live", as: LiveGraph.self), g.nodes != nodes || (g.home ?? "") != home {
            nodes = g.nodes
            home = g.home ?? ""
        }
        if let t = try? await s.get("/api/todo", as: [TodoRow].self), t != todo { todo = t }
        if let a = try? await s.get("/api/assignments", as: [Assignment].self) {
            let map = Dictionary(a.map { ($0.task_id, $0) }, uniquingKeysWith: { x, _ in x })
            if map != assigned { assigned = map }
        }
        if let data = try? await s.raw("/api/waiting"), let v = try? JSONSerialization.jsonObject(with: data) as? [String: Any] {
            let n = { (k: String) in (v[k] as? [Any])?.count ?? 0 }
            if n("waiting") != approve { approve = n("waiting") }
            if n("reviews") != review { review = n("reviews") }
            if n("failures") != fail { fail = n("failures") }
        }
    }

    /// 질문 묶음을 한 번에 답한다
    func answerAll(_ sid: String, _ m: WaitMenu, _ answers: [String: String]) {
        send(sid, ["sid": sid, "sig": m.sig, "pick": 0, "answers": answers])
    }

    func answer(_ sid: String, _ m: WaitMenu, _ i: Int) {
        send(sid, ["sid": sid, "sig": m.sig, "pick": i + 1])
    }

    /// 답을 보낸다. 실패하면 서버가 준 까닭(그새 질문이 바뀜 등)을 그 카드 안에 12초 보인다
    private func send(_ sid: String, _ body: [String: Any]) {
        answering = sid
        answerError[sid] = nil
        Task {
            do { _ = try await Server.shared.post("/api/session/answer", body) } catch { failed(sid, error.localizedDescription) }
            answering = nil
            await refresh()
        }
    }
    private func failed(_ sid: String, _ t: String) {
        answerError[sid] = t
        DispatchQueue.main.asyncAfter(deadline: .now() + 12) { [weak self] in if self?.answerError[sid] == t { self?.answerError[sid] = nil } }
    }

    func tilde(_ p: String?) -> String {
        guard let p else { return "" }
        let h = home.isEmpty ? NSHomeDirectory() : home
        return p.hasPrefix(h) ? "~" + p.dropFirst(h.count) : p
    }
    /// 긴 경로는 끝 두 칸만
    func shortPath(_ p: String?) -> String {
        let t = tilde(p)
        if t.count <= 34 { return t }
        return "…/" + t.split(separator: "/").suffix(2).joined(separator: "/")
    }
}

/// claude-opus-5-5 → Opus 5.5
func modelLabel(_ m: String?) -> String {
    guard var s = m, !s.isEmpty else { return "" }
    if s.hasPrefix("claude-") { s.removeFirst(7) }
    if let r = s.range(of: "-(\\d+)-(\\d+).*$", options: .regularExpression) {
        let nums = s[r].split(separator: "-").prefix(3).dropFirst()
        s = String(s[..<r.lowerBound]) + " " + nums.joined(separator: ".")
    }
    return s.prefix(1).uppercased() + s.dropFirst()
}

private func tokens(_ n: Double) -> String { n >= 1e6 ? String(format: "%.1fM", n / 1e6) : n >= 1e3 ? "\(Int((n / 1e3).rounded()))K" : "\(Int(n))" }

// ── 화면 ──

struct OverviewView: View {
    @EnvironmentObject var wb: WB
    @EnvironmentObject var store: Store
    @StateObject private var m = OverviewModel()

    var body: some View {
        let sessions = m.sessions
        let count = { (g: String) in sessions.filter { liveGroup($0.status) == g }.count }
        ScrollView {
            VStack(alignment: .leading, spacing: 14) {
                band(sessions: sessions, count: count)
                OnboardCard()
                tiles(sessions: sessions, count: count)
                usage
                cards(sessions)
                ForEach(m.autos, id: \.0) { a in Text("자동 호출 \(a.1)개 실행 중, \(m.tilde(a.0))").font(.system(size: 12.5)).foregroundStyle(Color.uiInk3) }
                todoSection
            }
            .padding(.horizontal, 22).padding(.top, 18).padding(.bottom, 24)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .background(Color.uiGround)
        .task { await OnboardModel.shared.watch() }
        .task {
            while !Task.isCancelled {
                await m.refresh()
                try? await Task.sleep(nanoseconds: 2_500_000_000)
            }
        }
    }

    // 머리 띠: 영역 색 + 한 줄 요약
    func band(sessions: [LiveNode], count: (String) -> Int) -> some View {
        let sum = ["열린 세션 \(sessions.count)", count("wait") > 0 ? "답 기다림 \(count("wait"))" : nil, "일하는 중 \(count("work"))", m.todo.map { "남은 작업 \($0.count)" }].compactMap { $0 }.joined(separator: " · ")
        return HStack(spacing: 10) {
            Image(systemName: "square.grid.2x2").font(.system(size: 14, weight: .semibold)).foregroundStyle(.white)
                .frame(width: 30, height: 30).background(Color.liveC, in: RoundedRectangle(cornerRadius: 9, style: .continuous))
            Text("현황").font(.system(size: 18, weight: .bold)).foregroundStyle(Color.liveInk)
            Text(sum).font(.system(size: 13)).foregroundStyle(Color.liveInk.opacity(0.85)).lineLimit(1)
            Spacer(minLength: 0)
        }
        .padding(.horizontal, 14).padding(.vertical, 10)
        .background(Color.liveBg, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(Color.liveLine))
    }

    // 숫자 칸 셋: 나를 기다리는 일 · 일하는 중 · 남은 작업
    func tiles(sessions: [LiveNode], count: (String) -> Int) -> some View {
        let waitN = count("wait") + m.approve + m.review + m.fail
        let waitSub = [count("wait") > 0 ? "답 기다림 \(count("wait"))" : nil, m.approve > 0 ? "승인 \(m.approve)" : nil, m.review > 0 ? "맡긴 일 확인 \(m.review)" : nil, m.fail > 0 ? "실패 \(m.fail)" : nil].compactMap { $0 }.joined(separator: " · ")
        let working = sessions.filter { liveGroup($0.status) == "work" }.map { $0.title ?? $0.label ?? String(($0.sessionId ?? "").prefix(8)) }
        let workSub = working.isEmpty ? "일하는 세션이 없어요" : working.prefix(2).joined(separator: " · ") + (working.count > 2 ? " 외 \(working.count - 2)" : "")
        let todo = m.todo ?? []
        let projects = Set(todo.compactMap(\.project_id)).count
        let subs = m.agents.values.reduce(0, +)
        let todoSub = todo.isEmpty ? (subs > 0 ? "서브에이전트 \(subs)" : "남은 일이 없어요") : "\(projects)개 프로젝트" + (subs > 0 ? " · 서브에이전트 \(subs)" : "")
        return HStack(spacing: 12) {
            tile("나를 기다리는 일", waitN, waitSub.isEmpty ? "없어요" : waitSub, dot: .waitC, ink: .waitInk, hot: waitN > 0)
            tile("일하는 중", working.count, workSub, dot: .workC, ink: .workInk, hot: false)
            tile("남은 작업", m.todo?.count, todoSub, dot: .tasksC, ink: .tasksC, hot: false)
        }
    }

    func tile(_ name: String, _ n: Int?, _ sub: String, dot: Color, ink: Color, hot: Bool) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 6) {
                Circle().fill(dot).frame(width: 8, height: 8)
                Text(name).font(.system(size: 12.5, weight: .bold)).foregroundStyle(ink)
            }
            Text(n.map(String.init) ?? "–").font(.system(size: 30, weight: .bold)).monospacedDigit().foregroundStyle(hot ? ink : Color.uiInk)
            Text(sub).font(.system(size: 12)).foregroundStyle(Color.uiInk3).lineLimit(1).truncationMode(.tail).help(sub)
        }
        .padding(.horizontal, 14).padding(.vertical, 12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(hot ? Color.waitBg : Color.uiPanel, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(hot ? Color.waitLine : Color.uiLine))
    }

    // 남은 사용량: 한도마다 막대 · 남은 % · 초기화 시각
    var usage: some View {
        HStack(alignment: .top, spacing: 18) {
            if let u = store.usage {
                usageRow("Claude Code", u.claude)
                usageRow("Codex", u.codex)
                usageRow("Antigravity", u.antigravity)
            } else {
                Text("사용량을 읽는 중…").font(.system(size: 12.5)).foregroundStyle(Color.uiInk3)
            }
            Spacer(minLength: 0)
            Button(m.usageBusy ? "읽는 중…" : "새로 읽기") {
                m.usageBusy = true
                Task {
                    if let u = try? await Server.shared.get("/api/usage?fresh=1", as: Usage.self, timeout: 40) { store.usage = u }
                    m.usageBusy = false
                }
            }
            .controlSize(.small).disabled(m.usageBusy)
        }
        .padding(.horizontal, 14).padding(.vertical, 10)
        .background(Color.uiPanel, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(Color.uiLine))
    }

    @ViewBuilder func usageRow(_ name: String, _ u: AgentUsage?) -> some View {
        if let u, let limits = u.limits, !limits.isEmpty {
            VStack(alignment: .leading, spacing: 5) {
                HStack(spacing: 6) {
                    Text(name).font(.system(size: 12.5, weight: .semibold)).foregroundStyle(Color.uiInk)
                    if let p = u.plan, !p.isEmpty { Text(p.prefix(1).uppercased() + p.dropFirst()).font(.system(size: 11.5)).foregroundStyle(Color.uiInk3) }
                }
                ForEach(limits, id: \.label) { l in
                    let hot = l.used >= 90
                    HStack(spacing: 6) {
                        Text(l.label).font(.system(size: 11.5)).foregroundStyle(Color.uiInk2).frame(minWidth: 34, alignment: .leading)
                        ZStack(alignment: .leading) {
                            Capsule().fill(Color.uiChip)
                            Capsule().fill(hot ? Color.waitC : Color.workC).frame(width: 70 * min(max(l.used, 0), 100) / 100)
                        }
                        .frame(width: 70, height: 5)
                        Text("\(Int(100 - l.used))% 남음").font(.system(size: 11.5, weight: .semibold)).monospacedDigit().foregroundStyle(hot ? Color.waitInk : Color.uiInk)
                        if let w = resetText(l) { Text("\(w) 초기화").font(.system(size: 11)).foregroundStyle(Color.uiInk3) }
                    }
                    .help("\(l.label): \(Int(l.used))% 씀")
                }
            }
        }
    }

    func resetText(_ l: Limit) -> String? {
        if let r = l.resets, !r.isEmpty { return r }
        guard let at = l.resets_at else { return nil }
        let d = Date(timeIntervalSince1970: at)
        let f = DateFormatter()
        f.dateFormat = Calendar.current.isDateInToday(d) ? "'오늘' HH:mm" : "M/d HH:mm"
        return f.string(from: d)
    }

    // 세션 카드
    @ViewBuilder func cards(_ sessions: [LiveNode]) -> some View {
        if sessions.isEmpty {
            HStack(spacing: 10) {
                Text("열린 세션이 없어요.").font(.system(size: 13)).foregroundStyle(Color.uiInk3)
                Button("새 세션…") { wb.newSession = true }.controlSize(.small).help("폴더를 골라 Claude Code·Codex·Antigravity·터미널을 열어요 (⌘N)")
            }
        } else {
            LazyVGrid(columns: [GridItem(.adaptive(minimum: 290), spacing: 12, alignment: .top)], alignment: .leading, spacing: 12) {
                ForEach(sessions, id: \.sessionId) { n in card(n) }
            }
        }
    }

    func card(_ n: LiveNode) -> some View {
        let g = liveGroup(n.status)
        let sid = n.sessionId ?? ""
        let title = n.title ?? n.label ?? String(sid.prefix(8))
        let app = n.kind == "background" ? "뒤에서 도는 세션" : (n.app ?? "?")
        let model = n.model.map { modelLabel($0) + (n.effort.map { " \($0)" } ?? "") } ?? ""
        let meta = [app, model, m.shortPath(n.cwd)].filter { !$0.isEmpty }.joined(separator: " · ")
        let ctx = (n.ctx ?? 0) > 0 ? (n.ctx ?? 0) / max(n.ctxMax ?? 1_000_000, 1) : 0
        let subs = m.agents[sid] ?? 0
        return VStack(alignment: .leading, spacing: 0) {
            Button { wb.openSession(sid, title: title) } label: {
                VStack(alignment: .leading, spacing: 10) {
                    HStack(spacing: 6) {
                        statusChip(g)
                        Spacer(minLength: 0)
                        if subs > 0 { Text("서브에이전트 \(subs)").font(.system(size: 12)).foregroundStyle(Color.uiInk2) }
                        Circle().fill(Color.agent(n.agent)).frame(width: 7, height: 7).help(n.agent == "codex" ? "Codex" : n.agent == "agy" ? "Antigravity" : "Claude Code")
                    }
                    VStack(alignment: .leading, spacing: 2) {
                        Text(title).font(.system(size: 15.5, weight: .semibold)).foregroundStyle(Color.uiInk).lineLimit(2).multilineTextAlignment(.leading)
                        if let l = n.label, let t = n.title, l != t { Text(l).font(.system(size: 12)).foregroundStyle(Color.uiInk3).lineLimit(1) }
                    }
                    if let t = n.task, let text = t.text {
                        let now = t.status == "todo"
                        VStack(alignment: .leading, spacing: 3) {
                            Text(now ? "지금 하는 일" : "마지막 작업 (\(taskStatus(t.status)))").font(.system(size: 11.5, weight: .semibold)).foregroundStyle(now ? Color.workInk : Color.uiInk3)
                            Text(text).font(.system(size: 13)).foregroundStyle(Color.uiInk).lineLimit(3).multilineTextAlignment(.leading)
                        }
                        .padding(.horizontal, 10).padding(.vertical, 8)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .background(now ? Color.workBg : Color.uiChip, in: RoundedRectangle(cornerRadius: 8, style: .continuous))
                    } else {
                        Text("아직 기록한 작업이 없어요").font(.system(size: 12.5)).foregroundStyle(Color.uiInk3)
                    }
                    HStack(spacing: 8) {
                        Text(meta).font(.system(size: 11.5)).foregroundStyle(Color.uiInk3).lineLimit(1).truncationMode(.middle).help("\(app)\(model.isEmpty ? "" : ", \(model)") · \(m.tilde(n.cwd))")
                        Spacer(minLength: 0)
                        if ctx > 0 {
                            let pct = Int((ctx * 100).rounded())
                            ZStack(alignment: .leading) {
                                Capsule().fill(Color.uiChip)
                                Capsule().fill(ctx > 0.8 ? Color.waitC : Color.uiInk3).frame(width: 44 * min(ctx, 1))
                            }
                            .frame(width: 44, height: 4)
                            Text("\(pct)%").font(.system(size: 11)).monospacedDigit().foregroundStyle(Color.uiInk3)
                                .help("컨텍스트 \(pct)%, \(tokens(n.ctx ?? 0)) / \(tokens(n.ctxMax ?? 1_000_000))")
                        }
                    }
                }
                .padding(16)
                .frame(maxWidth: .infinity, alignment: .leading)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .help("눌러서 세션 열기")
            // 바로 답하기: 허락·보기 질문
            if let menu = n.menu, let qs = menu.questions, !qs.isEmpty {
                VStack(alignment: .leading, spacing: 8) {
                    if let q = menu.question, !q.isEmpty { Text(q).font(.system(size: 12.5)).foregroundStyle(Color.uiInk).lineLimit(2) }
                    QuestionsForm(questions: qs, busy: m.answering == sid) { ans in m.answerAll(sid, menu, ans) }
                    AnswerError(text: m.answerError[sid])
                }
                .padding(.horizontal, 16).padding(.bottom, 14)
            } else if let menu = n.menu, let opts = menu.options, !opts.isEmpty {
                VStack(alignment: .leading, spacing: 8) {
                    if let q = menu.question, !q.isEmpty { Text(q).font(.system(size: 12.5)).foregroundStyle(Color.uiInk).lineLimit(4) }
                    FlowButtons(options: opts.map(\.label), busy: m.answering == sid) { i in m.answer(sid, menu, i) }
                    AnswerError(text: m.answerError[sid])
                }
                .padding(.horizontal, 16).padding(.bottom, 14)
            }
        }
        .background(Color.uiPanel, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 14, style: .continuous).strokeBorder(g == "wait" ? Color.waitC : Color.uiLine, lineWidth: g == "wait" ? 2 : 1))
        .contextMenu {
            Button("열기") { wb.openSession(sid, title: title) }
            Button("오른쪽에 나란히 열기") { wb.openSession(sid, title: title, side: true) }
            if let c = n.cwd { Button("Finder 에서 폴더 보기") { NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: c)]) } }
        }
    }

    func taskStatus(_ s: String?) -> String { ["todo": "남은 일", "done": "완료", "stopped": "중단", "rejected": "반려"][s ?? ""] ?? (s ?? "") }

    func statusChip(_ g: String) -> some View {
        let (label, dot, bg, ink): (String, Color, Color, Color) = switch g {
        case "wait": ("입력 대기", .waitC, .waitBg, .waitInk)
        case "work": ("작업 중", .workC, .workBg, .workInk)
        default: ("쉬는 중", .idleC, .idleBg, .idleInk)
        }
        return HStack(spacing: 5) {
            Circle().fill(dot).frame(width: 6, height: 6)
            Text(label).font(.system(size: 11.5, weight: g == "idle" ? .medium : .bold))
        }
        .foregroundStyle(ink)
        .padding(.horizontal, 8).padding(.vertical, 3)
        .background(bg, in: Capsule())
    }

    // 남은 작업: 프로젝트별로 묶어 한 줄씩 (번호 · 글 · 종류 · 세션)
    var todoSection: some View {
        let rows = m.todo ?? []
        let names = Dictionary(store.projects.map { ($0.id, $0.name) }, uniquingKeysWith: { a, _ in a })
        let key = { (r: TodoRow) -> Int in r.project_id.flatMap { names[$0] != nil ? $0 : nil } ?? 0 }
        let shown = rows.filter { r in m.projectFilter == nil || key(r) == m.projectFilter }
        let groups = Dictionary(grouping: shown, by: key)
        let keys = groups.keys.sorted { a, b in a == 0 ? false : b == 0 ? true : (names[a] ?? "") < (names[b] ?? "") }
        let counts = Dictionary(grouping: rows, by: key).mapValues(\.count)
        let liveIds = Set(m.sessions.compactMap(\.sessionId))
        return VStack(alignment: .leading, spacing: 12) {
            HStack(alignment: .firstTextBaseline, spacing: 10) {
                VStack(alignment: .leading, spacing: 2) {
                    HStack(spacing: 7) {
                        RoundedRectangle(cornerRadius: 2).fill(Color.tasksC).frame(width: 9, height: 9)
                        Text("남은 작업 \(shown.count)").font(.system(size: 16, weight: .semibold)).foregroundStyle(Color.uiInk)
                    }
                    Text("누르면 Tasks 에서 자세히 보고 세션에 요청하거나 맡길 수 있어요.").font(.system(size: 12)).foregroundStyle(Color.uiInk3)
                }
                Spacer(minLength: 0)
                Picker("", selection: $m.projectFilter) {
                    Text("전체 \(rows.count)").tag(Int?.none)
                    if let n = counts[0] { Text("프로젝트 없음 \(n)").tag(Int?.some(0)) }
                    ForEach(counts.keys.filter { $0 != 0 }.sorted { (names[$0] ?? "") < (names[$1] ?? "") }, id: \.self) { k in
                        Text("\(names[k] ?? "") \(counts[k] ?? 0)").tag(Int?.some(k))
                    }
                }
                .labelsHidden().fixedSize().controlSize(.small)
            }
            if m.todo == nil {
                Text("불러오는 중…").font(.system(size: 13)).foregroundStyle(Color.uiInk3)
            } else if shown.isEmpty {
                Text("남은 일이 없어요.").font(.system(size: 13)).foregroundStyle(Color.uiInk3)
            } else {
                ForEach(keys, id: \.self) { k in
                    VStack(alignment: .leading, spacing: 0) {
                        HStack(spacing: 7) {
                            RoundedRectangle(cornerRadius: 2).fill(Color.projInk).frame(width: 8, height: 8)
                            Text(k == 0 ? "프로젝트 없음" : names[k] ?? "").font(.system(size: 13, weight: .semibold)).foregroundStyle(Color.uiInk2)
                            Text("\(groups[k]?.count ?? 0)").font(.system(size: 11.5, weight: .semibold)).padding(.horizontal, 6).padding(.vertical, 1).background(Color.uiChip, in: Capsule()).foregroundStyle(Color.uiInk2)
                        }
                        .padding(.bottom, 4)
                        ForEach(groups[k] ?? []) { r in todoRow(r, live: r.sid.map { liveIds.contains($0) } ?? false) }
                    }
                }
            }
        }
        .padding(20)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color.uiPanel, in: RoundedRectangle(cornerRadius: 16, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 16, style: .continuous).strokeBorder(Color.uiLine))
    }

    func todoRow(_ r: TodoRow, live: Bool) -> some View {
        let sess = (r.title ?? r.name ?? String((r.sid ?? "").prefix(8)))
        let sessText = (sess.count > 28 ? String(sess.prefix(28)) + "…" : sess) + (live ? " (열림)" : "")
        return HoverBox { hover in
            Button { wb.openWeb("#task-\(r.id)") } label: {
                HStack(spacing: 10) {
                    Text("#\(r.id)").font(.system(size: 12, weight: .semibold, design: .monospaced)).foregroundStyle(Color.tasksC).frame(minWidth: 40, alignment: .leading)
                    Text(r.text).font(.system(size: 13.5)).foregroundStyle(Color.uiInk).lineLimit(1).truncationMode(.tail).help(r.text)
                    Spacer(minLength: 8)
                    if let t = r.tag, !t.isEmpty {
                        Text(t).font(.system(size: 11.5)).padding(.horizontal, 7).padding(.vertical, 2).background(Color.uiChip, in: RoundedRectangle(cornerRadius: 6)).foregroundStyle(Color.uiInk2)
                    }
                    Text(sessText).font(.system(size: 12)).foregroundStyle(Color.uiInk3).lineLimit(1).frame(maxWidth: 220, alignment: .trailing).help("세션 \(sess)")
                    if let a = m.assigned[r.id] {
                        // 맡긴 일: 확인·답이 필요하면 주황, 도는 중이면 파랑 — 누르면 그 맡긴 일
                        let hot = a.state == "review"
                        Button { wb.openWeb("#assign-\(a.id)") } label: {
                            HStack(spacing: 4) {
                                Circle().fill(hot ? Color.waitC : Color.workC).frame(width: 6, height: 6)
                                Text(a.label).font(.system(size: 11.5, weight: .semibold))
                            }
                            .foregroundStyle(hot ? Color.waitInk : Color.workInk)
                            .padding(.horizontal, 8).padding(.vertical, 2)
                            .background(hot ? Color.waitBg : Color.workBg, in: Capsule())
                        }
                        .buttonStyle(.plain).help("맡긴 일 보기")
                    } else {
                        Text("열기 ›").font(.system(size: 12)).foregroundStyle(Color.uiInk3).opacity(hover ? 1 : 0)
                    }
                }
                .padding(.vertical, 8).padding(.horizontal, 6)
                .background(hover ? Color.uiChip.opacity(0.6) : Color.clear, in: RoundedRectangle(cornerRadius: 8))
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .help("Tasks 에서 열기")
        }
    }
}
