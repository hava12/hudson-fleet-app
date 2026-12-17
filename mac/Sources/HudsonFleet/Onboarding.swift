// 시작하기: 처음 켠 사람이 한 바퀴(Claude Code·Codex·Antigravity → 작업 기록 도구 → 첫 세션 → 알림)를 돌 수 있게 현황 맨 위에 띄우는 체크리스트.
// 앞의 두 줄은 앱이 확인하고, 나머지는 눌러서 해요. 다 하면 "다 됐어요" 로 바뀌고 [닫기] 로 접어요. 도움말 메뉴 [시작하기 안내] 로 다시 열어요.
// 이미 다 된 사람(쓰던 사람)에게는 저절로 뜨지 않아요.
import AppKit
import SwiftUI
import UserNotifications

/// 보이는 방식 (설정 "hf.onboard"): "" 저절로(덜 됐으면 보임) · "closed" 닫음 · "open" 도움말 메뉴로 다시 엶
let onboardKey = "hf.onboard"

/// 확인한 것. 앱을 켠 동안 한 번 읽고, 누를 때마다 다시 읽는다 (claude mcp get 은 도구를 띄워 보느라 몇 초 걸려서)
@MainActor final class OnboardModel: ObservableObject {
    static let shared = OnboardModel()
    /// 작업 기록 도구 연결: connected · elsewhere · none · no_claude (nil 은 아직 모름)
    @Published var mcp: String?
    @Published var mcpHealthy = false
    @Published var agents: [AgentInfo] = []
    @Published var notify: UNAuthorizationStatus?
    @Published var busy = false
    @Published var error: String?
    /// 이번에 한 번 보였으면 다 해도 "다 됐어요" 로 남긴다 (마지막 줄을 하자마자 사라지지 않게)
    @Published var shown = false

    var loaded: Bool { mcp != nil && notify != nil }
    /// claude 명령이 있나 (에이전트 목록의 Claude Code 는 늘 있다고 나와서 연결 상태로 본다)
    var claude: Bool { mcp != nil && mcp != "no_claude" }
    /// 찾은 에이전트 이름
    var found: [String] { (claude ? ["Claude Code"] : []) + agents.filter { $0.id != "claude" && $0.ok == true }.map(\.name) }

    /// 닫아 두었거나 다 해서 안 보이는 시작하기 안내를 다시 열고 현황으로 (도움말 메뉴·명령 팔레트)
    static func reopen(_ wb: WB) {
        prefs.set("open", forKey: onboardKey)
        wb.openWeb("#live")
        Task { await shared.check() }
    }

    /// 현황이 뜰 때: 닫아 두지 않았으면 서버가 답할 때까지 읽는다
    func watch() async {
        while mcp == nil, !Task.isCancelled, (prefs.string(forKey: onboardKey) ?? "") != "closed" {
            await check()
            if mcp == nil { try? await Task.sleep(nanoseconds: 3_000_000_000) }
        }
    }

    func check() async {
        async let m = try? Server.shared.raw("/api/mcp", timeout: 30)
        async let a = try? Server.shared.get("/api/agents", as: [AgentInfo].self, timeout: 30)
        await checkNotify()
        if let a = await a { agents = a }
        if let d = await m, let v = try? JSONSerialization.jsonObject(with: d) as? [String: Any] { apply(v) }
    }

    func checkNotify() async {
        let s = await UNUserNotificationCenter.current().notificationSettings()
        notify = s.authorizationStatus
    }

    private func apply(_ v: [String: Any]) {
        mcp = v["state"] as? String ?? "none"
        mcpHealthy = v["healthy"] as? Bool ?? false
    }

    /// 이 앱의 작업 기록 도구를 Claude Code 에 등록 (설정의 [MCP 연결] 과 같은 일)
    func connect() {
        busy = true; error = nil
        Task {
            do { apply(try await Server.shared.post("/api/mcp", ["action": "connect"])) } catch { self.error = error.localizedDescription }
            busy = false
        }
    }

    /// 알림: 아직 안 물었으면 묻고, 막혀 있으면 시스템 설정의 알림 화면을 연다
    func turnOnNotify() {
        if notify == .denied {
            let id = Bundle.main.bundleIdentifier ?? ""
            if let u = URL(string: "x-apple.systempreferences:com.apple.Notifications-Settings.extension?id=\(id)") { NSWorkspace.shared.open(u) }
            return
        }
        Task {
            _ = try? await UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .sound])
            await checkNotify()
        }
    }
}

struct OnboardCard: View {
    @EnvironmentObject var wb: WB
    @EnvironmentObject var store: Store
    @ObservedObject private var m = OnboardModel.shared
    @AppStorage(onboardKey, store: prefs) private var onboard = ""

    struct Step: Identifiable {
        let id: String
        let title: String
        let detail: String
        let done: Bool
        var action: (String, () -> Void)? = nil
        var optional = false
    }

    var steps: [Step] {
        [agentStep, recordStep, sessionStep, notifyStep, remoteStep]
    }

    var agentStep: Step {
        let found = m.found
        if found.isEmpty {
            let model = m
            return Step(id: "agent", title: "에이전트 설치", detail: "Claude Code·Codex·Antigravity 중 하나도 찾지 못했어요. 설치한 뒤 [다시 확인] 을 눌러 주세요", done: false,
                        action: ("다시 확인", { Task { await model.check() } }))
        }
        return Step(id: "agent", title: "에이전트 설치", detail: found.joined(separator: " · ") + " 를 찾았어요", done: true)
    }

    var recordStep: Step {
        let title = "작업 기록 도구 연결"
        let connect: () -> Void = { [m] in m.connect() }
        switch m.mcp {
        case "connected" where m.mcpHealthy:
            return Step(id: "record", title: title, detail: "Claude Code 세션이 일하면 작업 기록이 Tasks 에 저절로 쌓여요", done: true)
        case "connected":
            return Step(id: "record", title: title, detail: "등록은 됐는데 Claude Code 가 도구를 실행하지 못했어요", done: false, action: ("다시 연결", connect))
        case "elsewhere":
            return Step(id: "record", title: title, detail: "Claude Code 에 다른 hudson-fleet 이 등록돼 있어요. 이 앱으로 바꿔야 작업 기록이 여기에 쌓여요", done: false, action: ("이 앱으로 연결", connect))
        case "none":
            return Step(id: "record", title: title, detail: "Claude Code 세션이 한 일을 여기에 남기려면 이 앱을 Claude Code 에 등록해야 해요", done: false, action: ("연결", connect))
        default:
            if m.found.isEmpty { return Step(id: "record", title: title, detail: "Claude Code·Codex·Antigravity 중 하나를 설치하면 이어서 할 수 있어요", done: false) }
            return Step(id: "record", title: title, detail: "Codex·Antigravity 세션은 이 앱에서 열면 작업 기록 도구가 자동으로 연결돼요", done: true)
        }
    }

    var sessionStep: Step {
        if store.sessions.isEmpty {
            let w = wb
            return Step(id: "session", title: "첫 세션 열기", detail: "폴더를 골라 Claude Code·Codex·Antigravity 를 띄워요. 프리셋 없이 바로 열 수 있어요", done: false,
                        action: ("새 세션…", { w.newSession = true }))
        }
        return Step(id: "session", title: "첫 세션 열기", detail: "세션을 열었어요. 일하는 중이거나 나를 기다리는 세션이 이 현황에 보여요", done: true)
    }

    var notifyStep: Step {
        let on = m.notify == .authorized || m.notify == .provisional
        let denied = m.notify == .denied
        let turnOn: () -> Void = { [m] in m.turnOnNotify() }
        if on { return Step(id: "notify", title: "알림 켜기", detail: "세션이 나를 기다리거나 일을 마치면 알려 줘요", done: true) }
        return Step(id: "notify", title: "알림 켜기",
                    detail: denied ? "알림이 꺼져 있어요. 시스템 설정에서 이 앱의 알림을 허용해 주세요" : "세션이 나를 기다리거나 일을 마치면 알려 줘요",
                    done: false, action: (denied ? "시스템 설정 열기" : "켜기", turnOn))
    }

    var remoteStep: Step {
        let peers = store.peers.count
        if peers > 0 { return Step(id: "remote", title: "다른 Mac 잇기 (선택)", detail: "다른 Mac \(peers)대와 이어져 있어요", done: true, optional: true) }
        let w = wb
        return Step(id: "remote", title: "다른 Mac 잇기 (선택)", detail: "다른 Mac 의 세션도 이 창에서 지켜보고 답할 수 있어요. 연결 코드 하나로 이을 수 있어요", done: false,
                    action: ("설정 열기", { w.openWeb("#settings-remote") }), optional: true)
    }

    var body: some View {
        let s = steps
        let need = s.filter { !$0.optional }
        let n = need.filter(\.done).count
        let show = m.loaded && store.sessionsLoaded && (onboard == "open" || (onboard == "" && (n < need.count || m.shown)))
        if show {
            card(s, n: n, total: need.count).onAppear { m.shown = true }
                // 시스템 설정에서 알림을 켜고 돌아오면 바로 반영
                .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in Task { await m.checkNotify() } }
        }
    }

    func card(_ s: [Step], n: Int, total: Int) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(alignment: .firstTextBaseline, spacing: 10) {
                Text("시작하기").font(.system(size: 15, weight: .bold)).foregroundStyle(Color.liveInk)
                HStack(spacing: 3) { ForEach(0..<total, id: \.self) { i in Capsule().fill(i < n ? Color.tasksC : Color.uiChip).frame(width: 18, height: 5) } }
                    .alignmentGuide(.firstTextBaseline) { d in d[.bottom] + 2 }
                Text("\(n) / \(total)").font(.system(size: 12.5, weight: .semibold)).monospacedDigit().foregroundStyle(Color.uiInk2)
                Spacer(minLength: 0)
                Button("닫기") { onboard = "closed" }.controlSize(.small).help("닫아도 도움말 메뉴의 [시작하기 안내] 로 다시 열 수 있어요")
            }
            Text(n == total ? "다 됐어요. 이제 세션이 일하면 이 현황에 보이고, 작업 기록은 Tasks 에 쌓여요." : "hudson-fleet 에서는 Claude Code·Codex·Antigravity 세션을 한곳에서 지켜보며 바로 답할 수 있고, 세션에서 한 일은 작업 기록으로 남아요.")
                .font(.system(size: 12.5)).foregroundStyle(Color.uiInk2).padding(.top, 4).padding(.bottom, 8)
            ForEach(Array(s.enumerated()), id: \.element.id) { i, st in
                if i > 0 { Divider().overlay(Color.uiLine2) }
                row(st)
            }
            if let e = m.error { Text(e).font(.system(size: 12)).foregroundStyle(.red).padding(.top, 6).textSelection(.enabled) }
        }
        .padding(.horizontal, 16).padding(.vertical, 12)
        .background(Color.uiPanel, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(Color.liveLine))
    }

    func row(_ st: Step) -> some View {
        HStack(spacing: 10) {
            Image(systemName: st.done ? "checkmark.circle.fill" : "circle")
                .font(.system(size: 15)).foregroundStyle(st.done ? Color.tasksC : Color.uiInk3).frame(width: 18)
            VStack(alignment: .leading, spacing: 2) {
                Text(st.title).font(.system(size: 13, weight: .semibold)).foregroundStyle(st.done ? Color.uiInk2 : Color.uiInk)
                Text(st.detail).font(.system(size: 12)).foregroundStyle(Color.uiInk3).fixedSize(horizontal: false, vertical: true)
            }
            Spacer(minLength: 8)
            if let a = st.action {
                Button(a.0, action: a.1).controlSize(.small).disabled(m.busy)
            }
        }
        .padding(.vertical, 7)
    }
}

/// 도움말 메뉴: 닫아 둔 시작하기 안내를 다시 열고 현황으로
struct OnboardMenuButton: View {
    @Environment(\.openWindow) private var openWindow
    let wb: WB
    var body: some View {
        Button("시작하기 안내") {
            wb.showMain { openWindow(id: "main") }
            OnboardModel.reopen(wb)
        }
    }
}
