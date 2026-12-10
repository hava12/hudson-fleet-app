// 설정 (네이티브): 웹 #settings 와 같은 항목 — 화면(테마) · 업데이트 · macOS 권한 · Claude Code MCP 연결 · 도우미 알림 · 터미널 글자(Ghostty) ·
// 터미널로 옮기기 · 다른 컴퓨터(요약, 잇기는 웹 화면) · 기록 보관 · 폴더. 묻는 말은 웹과 같다.
import AppKit
import SwiftUI

struct UpdateView: Decodable, Equatable {
    let current: String?
    let latest: String?
    let newer: Bool?
    let phase: String?
    let error: String?
    let check_error: String?
    let blocked: String?
    let notes: String?
    let page: String?
    let published: String?
    let checked_at: Double?
}
struct McpView: Decodable, Equatable { let state: String; let name: String?; let command: String?; let current: String?; let check: String?; let healthy: Bool?; let scope: String?; let message: String? }
struct HookView: Decodable, Equatable { let state: String; let command: String?; let current: String?; let file: String? }
struct KeepLast: Decodable, Equatable { let at: Double?; let runs: Int?; let bytes: Double? }
struct KeepView: Decodable, Equatable { let retention_days: Int; let choices: [Int]; let usage_bytes: Double?; let last: KeepLast? }
struct DirsView: Decodable, Equatable { let jobs_dir: String?; let data_dir: String?; let version: String?; let home: String? }
struct TermApp: Decodable, Hashable { let id: String; let name: String }
struct TermApps: Decodable { let apps: [TermApp]? }

@MainActor final class SettingsModel: ObservableObject {
    @Published var update: UpdateView?
    @Published var mcp: McpView?
    @Published var hook: HookView?
    @Published var keep: KeepView?
    @Published var dirs: DirsView?
    @Published var apps: [TermApp] = []
    @Published var remote: [String: Any] = [:]
    @Published var busy: String?
    @Published var toast: String?
    @Published var fontSize = TermLook.size
    @Published var font = TermLook.font
    @Published var ko = TermLook.ko
    @Published var termTheme = TermLook.themeId
    @Published var outTerm = (livePref("hf.outTerm") as? String) ?? "default"
    let asker = Asker()
    weak var wb: WB?
    private var toastClear: DispatchWorkItem?
    private var slowAt = Date.distantPast

    func refresh() async {
        let s = Server.shared
        if let u = try? await s.get("/api/update", as: UpdateView.self, timeout: 10), u != update { update = u }
        if let k = try? await s.get("/api/settings", as: KeepView.self), k != keep { keep = k }
        if let h = try? await s.get("/api/hook", as: HookView.self), h != hook { hook = h }
        if let d = try? await s.raw("/api/remote"), let v = try? JSONSerialization.jsonObject(with: d) as? [String: Any] { remote = v }
        // 느린 것(MCP 확인은 Claude Code 를 한 번 띄움)·변하지 않는 것은 30초에 한 번
        if Date().timeIntervalSince(slowAt) > 30 {
            slowAt = Date()
            if dirs == nil, let d = try? await s.get("/api/status", as: DirsView.self) { dirs = d }
            if apps.isEmpty, let a = try? await s.get("/api/terminal-apps", as: TermApps.self) { apps = a.apps ?? [] }
            if let m = try? await s.get("/api/mcp", as: McpView.self, timeout: 30), m != mcp { mcp = m }
        }
    }

    func say(_ t: String) {
        toast = t
        toastClear?.cancel()
        let w = DispatchWorkItem { [weak self] in self?.toast = nil }
        toastClear = w
        DispatchQueue.main.asyncAfter(deadline: .now() + 4, execute: w)
    }

    func run(_ key: String, _ f: () async throws -> Void) async {
        busy = key
        do { try await f() } catch { say(error.localizedDescription) }
        busy = nil
        await refresh()
    }

    /// 터미널 글자·색을 바꾸고 열린 터미널에 바로
    func applyLook() {
        prefs.set(fontSize, forKey: "hf.termSize")
        prefs.set(font, forKey: "hf.termFont")
        prefs.set(ko, forKey: "hf.termKo")
        prefs.set(termTheme, forKey: "hf.termTheme")
        prefs.synchronize()
        wb?.applyTermLook()
    }
}

/// 이 Mac 의 글꼴: 고정폭 · 한글이 들어 있는 것
enum FontLists {
    static let mono: [String] = NSFontManager.shared.availableFontFamilies.filter { fam in
        guard let f = NSFont(name: fam, size: 13) ?? NSFontManager.shared.font(withFamily: fam, traits: [], weight: 5, size: 13) else { return false }
        return f.isFixedPitch || f.fontDescriptor.symbolicTraits.contains(.monoSpace)
    }.filter { !$0.hasPrefix(".") }
    static let korean: [String] = NSFontManager.shared.availableFontFamilies.filter { fam in
        guard let f = NSFontManager.shared.font(withFamily: fam, traits: [], weight: 5, size: 13) else { return false }
        let cs = f.coveredCharacterSet
        return cs.contains(Unicode.Scalar(0xAC00)!) && cs.contains(Unicode.Scalar(0xD7A3)!)
    }.filter { !$0.hasPrefix(".") }
}

private func bytes(_ b: Double?) -> String { ByteCountFormatter.string(fromByteCount: Int64(b ?? 0), countStyle: .file) }
private func when(_ t: Double?) -> String {
    guard let t else { return "" }
    let d = Date(timeIntervalSince1970: t)
    let f = DateFormatter()
    f.dateFormat = Calendar.current.isDateInToday(d) ? "'오늘' HH:mm" : "M/d HH:mm"
    return f.string(from: d)
}

struct SettingsView: View {
    @EnvironmentObject var wb: WB
    @StateObject private var m = SettingsModel()
    /// 설정 창의 오른쪽 칸: 고른 항목 하나만 (nil 이면 예전처럼 전부 — 탭으로 열린 것)
    var pane: SetPane? = nil

    @ViewBuilder func paneView(_ p: SetPane) -> some View {
        switch p {
        case .look: appearance
        case .term:
            VStack(alignment: .leading, spacing: 22) {
                section("글자") { termCard }
                Divider()
                section("색") { termColorCard }
            }
        case .mcp: mcpCard
        case .hook: hookCard
        case .out: outCard
        case .remote: remoteCard
        case .update: updateCard
        case .perm: permCard
        case .keep: keepCard
        case .dirs: dirsCard
        }
    }

    var body: some View {
        ScrollViewReader { sv in
        ScrollView {
            if let p = pane {
                paneView(p)
                    .padding(.horizontal, 26).padding(.top, 18).padding(.bottom, 24)
                    .frame(maxWidth: 820, alignment: .leading)
                    .frame(maxWidth: .infinity, alignment: .leading)
            } else {
            VStack(alignment: .leading, spacing: 14) {
                VStack(alignment: .leading, spacing: 4) {
                    Text("설정").font(.system(size: 24, weight: .bold)).foregroundStyle(Color.uiInk)
                    Text("Claude Code 연결, 기록 보관, 이 앱이 쓰는 폴더").font(.system(size: 13)).foregroundStyle(Color.uiInk3)
                }
                appearance
                updateCard
                permCard
                mcpCard
                hookCard
                termCard.id("term")
                termColorCard
                outCard
                remoteCard
                keepCard
                dirsCard
            }
            .padding(.horizontal, 22).padding(.top, 18).padding(.bottom, 24)
            .frame(maxWidth: 900, alignment: .leading)
            .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
        // 시험: HF_SETTINGS_AT=term 이면 그 카드로 내려 둔다
        .onAppear { if let at = ProcessInfo.processInfo.environment["HF_SETTINGS_AT"] { DispatchQueue.main.asyncAfter(deadline: .now() + 2) { sv.scrollTo(at, anchor: .top) } } }
        }
        .background(Color.uiGround)
        .overlay(alignment: .bottom) {
            if let t = m.toast {
                Text(t).font(.system(size: 12.5)).padding(.horizontal, 14).padding(.vertical, 8)
                    .background(.regularMaterial, in: Capsule()).padding(.bottom, 18)
            }
        }
        .asker(m.asker)
        .task {
            m.wb = wb
            while !Task.isCancelled {
                await m.refresh()
                try? await Task.sleep(nanoseconds: 3_000_000_000)
            }
        }
    }

    // ── 공통 모양 ──

    @ViewBuilder func card<C: View>(_ title: String, pill: (String, String)? = nil, @ViewBuilder _ c: () -> C) -> some View {
        if pane != nil {
            // 설정 창: 제목은 위 머리줄(경로)에 있으니 상태 표와 내용만, 상자 없이
            VStack(alignment: .leading, spacing: 14) {
                if let p = pill { statePill(p.0, p.1) }
                c()
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        } else {
        VStack(alignment: .leading, spacing: 12) {
            HStack(spacing: 8) {
                Text(title).font(.system(size: 16, weight: .semibold)).foregroundStyle(Color.uiInk)
                if let p = pill { statePill(p.0, p.1) }
                Spacer(minLength: 0)
            }
            c()
        }
        .padding(18)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color.uiPanel, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 14, style: .continuous).strokeBorder(Color.uiLine))
        }
    }

    func statePill(_ tone: String, _ label: String) -> some View {
        let (dot, bg, ink): (Color, Color, Color) = switch tone {
        case "on": (Color(nsColor: NSColor(hex: 0x16A34A)), .dyn(0xE9F7EE, 0x16A34A, 1, 0.16), .dyn(0x15803D, 0x86EFAC))
        case "warn": (.waitC, .waitBg, .waitInk)
        default: (.idleC, .idleBg, .idleInk)
        }
        return HStack(spacing: 5) { Circle().fill(dot).frame(width: 6, height: 6); Text(label).font(.system(size: 11.5, weight: .semibold)) }
            .foregroundStyle(ink).padding(.horizontal, 8).padding(.vertical, 2).background(bg, in: Capsule())
    }

    /// 설정 창의 한 항목 안 작은 묶음 제목 (터미널 → 글자 · 색)
    func section<C: View>(_ title: String, @ViewBuilder _ c: () -> C) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(title).font(.system(size: 14, weight: .semibold)).foregroundStyle(Color.uiInk)
            c()
        }
    }
    func text(_ s: String) -> some View { Text(s).font(.system(size: 13)).foregroundStyle(Color.uiInk2).fixedSize(horizontal: false, vertical: true) }
    func sub(_ s: String) -> some View { Text(s).font(.system(size: 12)).foregroundStyle(Color.uiInk3).fixedSize(horizontal: false, vertical: true) }

    func row<C: View>(_ k: String, @ViewBuilder _ v: () -> C) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 12) {
            Text(k).font(.system(size: 12.5)).foregroundStyle(Color.uiInk3).frame(width: 150, alignment: .leading)
            v()
            Spacer(minLength: 0)
        }
    }
    func mono(_ s: String?) -> some View { Text(s ?? "").font(.system(size: 12, design: .monospaced)).foregroundStyle(Color.uiInk).textSelection(.enabled).lineLimit(2).truncationMode(.middle) }

    func more(_ items: [String], title: String = "무엇을 하나요") -> some View {
        DisclosureGroup(title) {
            VStack(alignment: .leading, spacing: 4) { ForEach(items, id: \.self) { i in sub("• \(i)") } }.padding(.top, 4)
        }
        .font(.system(size: 12.5)).foregroundStyle(Color.uiInk2)
    }

    // ── 화면 ──

    var appearance: some View {
        card("화면") {
            row("테마") {
                Picker("", selection: Binding(get: { wb.theme }, set: { wb.setTheme($0) })) {
                    ForEach(WB.themes, id: \.0) { t in Text(t.1).tag(t.0) }
                }
                .pickerStyle(.segmented).labelsHidden().fixedSize()
            }
        }
    }

    // ── 업데이트 ──

    @ViewBuilder var updateCard: some View {
        let u = m.update
        let ph = ["downloading": "새 버전을 받는 중…", "verifying": "받은 앱을 확인하는 중… (확인 값·서명)", "installing": "새 앱을 놓는 중…", "restarting": "앱을 다시 켜는 중… 잠시 뒤 새 창이 떠요", "done": "바꿔 끼웠어요"]
        let working = ["downloading", "verifying", "installing", "restarting"].contains(u?.phase ?? "")
        let pill: (String, String) = working ? ("warn", "업데이트하는 중") : (u?.newer ?? false) ? ("warn", "새 버전 \(u?.latest ?? "")") : u?.latest != nil ? ("on", "최신 버전이에요") : ("off", "확인 전")
        card("업데이트", pill: u == nil ? nil : pill) {
            if let u {
                text(u.newer == true ? "새 버전이 나왔어요 (v\(u.latest ?? "")\(u.published.map { " · \($0.prefix(10))" } ?? "")). [업데이트] 를 누르면 받아서 확인한 뒤 바꿔 끼우고 앱을 다시 켜요. 앱 터미널 세션은 그대로 이어져요."
                     : "6시간마다 GitHub 에서 새 버전을 확인해요. 새 버전이 나오면 여기와 상태 줄에 알려요.")
                VStack(alignment: .leading, spacing: 6) {
                    row("지금 버전") { mono("v\(u.current ?? "")") }
                    if let l = u.latest { row("최신 버전") { mono("v\(l)") } }
                    if let c = u.checked_at { row("마지막 확인") { Text(when(c)).font(.system(size: 12.5)) } }
                }
                if working || u.phase == "done", let p = ph[u.phase ?? ""] { Text(p).font(.system(size: 13, weight: .semibold)).foregroundStyle(Color.waitInk) }
                if let e = u.error { Text(e).font(.system(size: 12.5)).foregroundStyle(.red) }
                if u.latest == nil, let e = u.check_error { Text(e).font(.system(size: 12.5)).foregroundStyle(.red) }
                if u.newer == true, let b = u.blocked { Text(b).font(.system(size: 12.5)).foregroundStyle(.red) }
                HStack(spacing: 8) {
                    if u.newer == true && u.blocked == nil {
                        Button(working ? "업데이트하는 중…" : "업데이트") {
                            Task {
                                guard await m.asker.ask("v\(u.latest ?? "") 버전으로 업데이트할까요?", "새 버전을 받아 확인 값과 서명을 확인한 뒤, 앱을 껐다가 새 앱으로 다시 켜요. 앱 터미널 세션은 끊기지 않아요.", ok: "업데이트") != nil else { return }
                                await m.run("upd") { try await Server.shared.post("/api/update", ["op": "install"], timeout: 30) }
                            }
                        }
                        .buttonStyle(.borderedProminent).disabled(m.busy != nil || working)
                    }
                    Button(m.busy == "chk" ? "확인하는 중…" : "다시 확인") { Task { await m.run("chk") { try await Server.shared.post("/api/update", ["op": "check"], timeout: 30) } } }
                        .disabled(m.busy != nil || working)
                    if let p = u.page, let url = URL(string: p) { Button("릴리스 페이지") { NSWorkspace.shared.open(url) } }
                }
                if u.newer == true, let n = u.notes, !n.isEmpty {
                    DisclosureGroup("v\(u.latest ?? "") 에서 바뀐 것") { BriefView(text: n) { _ in }.padding(.top, 4) }.font(.system(size: 12.5))
                }
            } else { sub("확인 중…") }
        }
    }

    // ── macOS 권한 ──

    var permCard: some View {
        card("macOS 권한") {
            text("터미널이 문서·데스크탑·다운로드 폴더를 처음 건드리면 macOS 가 hudson-fleet 이름으로 허용할지 물어요. 한 번 허용하면 다시 묻지 않아요. 0.5.25 부터는 앱이 늘 같은 서명이라 업데이트해도 허용한 것이 그대로예요.")
            DisclosureGroup("아예 묻지 않게 하려면 (선택)") {
                VStack(alignment: .leading, spacing: 8) {
                    sub("시스템 설정 → 개인정보 보호 및 보안 → 전체 디스크 접근 권한에서 hudson-fleet 을 켜면 폴더마다 묻지 않아요. 대신 이 앱과 터미널에서 도는 에이전트(Claude Code·Codex), 그리고 그들이 실행하는 명령이 메일·메시지·사파리 기록까지 모든 파일을 묻지 않고 읽을 수 있게 돼요. 꼭 필요할 때만 켜 주세요.")
                    sub("목록에 hudson-fleet 이 없으면 [+] 를 눌러 응용 프로그램 폴더의 hudson-fleet 을 더하고, 켠 뒤 앱을 다시 켜요.")
                    Button("전체 디스크 접근 설정 열기") { if let u = URL(string: "x-apple.systempreferences:com.apple.preference.security?Privacy_AllFiles") { NSWorkspace.shared.open(u) } }
                }
                .padding(.top, 4)
            }
            .font(.system(size: 12.5)).foregroundStyle(Color.uiInk2)
        }
    }

    // ── MCP ──

    @ViewBuilder var mcpCard: some View {
        let states: [String: (String, String, String)] = [
            "connected": ("on", "연결됨", "새로 여는 Claude Code 세션마다 이 앱의 작업 기록 도구가 함께 떠요."),
            "elsewhere": ("warn", "다른 곳을 가리킴", "같은 이름(hudson-fleet)이 다른 실행 파일로 등록돼 있어요. 앱을 옮겼거나 개발용으로 등록한 것일 수 있어요. [다시 연결]을 누르면 이 앱으로 바꿔요."),
            "none": ("off", "연결 안 됨", "연결하면 Claude Code 세션이 일을 시작하고 끝낼 때마다 이 앱에 기록해요. 현황의 최근 작업, 남은 작업, 프로젝트 흐름이 여기서 채워져요."),
            "no_claude": ("off", "Claude Code 를 찾지 못함", ""),
        ]
        let s = m.mcp.flatMap { states[$0.state] }
        card("Claude Code MCP 연결", pill: s.map { ($0.0, $0.1) }) {
            if let c = m.mcp {
                text(c.state == "no_claude" ? (c.message ?? "") : (s?.2 ?? ""))
                VStack(alignment: .leading, spacing: 6) {
                    row("등록 이름") { mono(c.name) }
                    row("이 앱의 명령") { mono(c.command) }
                    if let cur = c.current, cur != c.command { row("지금 등록된 명령") { mono(cur) } }
                    if let ch = c.check { row("Claude Code 확인") { Text(c.healthy == true ? "실행 확인됨 (\(ch))" : ch).font(.system(size: 12.5)) } }
                    if let sc = c.scope { row("범위") { Text(sc).font(.system(size: 12.5)) } }
                }
                HStack(spacing: 8) {
                    if c.state == "connected" || c.state == "elsewhere" {
                        Button(m.busy == "mcp" ? "처리 중…" : "다시 연결") { Task { await mcpAction("connect") } }.disabled(m.busy != nil || c.state == "no_claude")
                        Button("연결 끊기") { Task { await mcpAction("disconnect") } }.disabled(m.busy != nil)
                    } else {
                        Button(m.busy == "mcp" ? "처리 중…" : "MCP 연결") { Task { await mcpAction("connect") } }.buttonStyle(.borderedProminent).disabled(m.busy != nil || c.state == "no_claude")
                    }
                }
                more(["앱을 깔거나 올린 뒤 켤 때 저절로 연결해요 (등록이 없거나 지워진 앱을 가리킬 때). [연결 끊기] 를 누르면 그 뒤로는 저절로 다시 연결하지 않아요.",
                      "Antigravity(agy)가 깔려 있으면 그 전역 MCP 설정(~/.gemini/config/mcp_config.json)에도 같이 등록해요. Codex 는 앱에서 띄울 때마다 붙여서 등록할 것이 없어요.",
                      "연결: claude mcp add --scope user hudson-fleet -- (이 앱) mcp. 같은 이름이 있으면 먼저 지우고 다시 등록해요.",
                      "그 뒤 Claude Code 가 세션마다 이 앱을 창 없이 기록 도구로 띄워요 (표준 입출력). 기록은 이 Mac 의 앱 DB 에만 쌓여요.",
                      "연결 끊기: claude mcp remove --scope user hudson-fleet. 쌓인 기록은 지우지 않아요."])
            } else { sub("확인 중…") }
        }
    }

    func mcpAction(_ action: String) async {
        let ok: Bool
        if action == "disconnect" {
            ok = await m.asker.ask("MCP 연결을 끊을까요?", "새로 여는 Claude Code 세션부터 작업 기록 도구가 빠져요. 이미 쌓인 기록은 그대로 남아요.\n실행할 명령: claude mcp remove --scope user hudson-fleet", ok: "연결 끊기", danger: true) != nil
        } else {
            ok = await m.asker.ask("Claude Code 에 MCP 를 등록할까요?", "Claude Code 사용자 설정(~/.claude.json)의 MCP 목록에 한 줄을 더해요. 다른 설정은 바꾸지 않아요.\n실행할 명령: claude mcp add --scope user hudson-fleet -- \(m.mcp?.command ?? "<이 앱> mcp")", ok: m.mcp?.state == "elsewhere" ? "다시 연결" : "MCP 연결") != nil
        }
        guard ok else { return }
        await m.run("mcp") {
            let r = try await Server.shared.post("/api/mcp", ["action": action], timeout: 60)
            if let d = try? JSONSerialization.data(withJSONObject: r), let v = try? JSONDecoder().decode(McpView.self, from: d) { m.mcp = v }
            m.say(action == "connect" ? "MCP 를 연결했어요. 이미 열린 세션은 /mcp 에서 다시 연결하거나 새로 열면 기록돼요." : "MCP 연결을 끊었어요")
        }
    }

    // ── 도우미 알림 ──

    @ViewBuilder var hookCard: some View {
        let states: [String: (String, String, String)] = [
            "on": ("on", "켜짐", "사람이 말을 보낼 때마다, 그 세션에 연결된 도우미가 있으면 Claude 에게 알려요. 방금 연결한 도우미도 다음 말부터 바로 써요."),
            "elsewhere": ("warn", "다른 곳을 가리킴", "다른 위치의 이 앱이 훅으로 등록돼 있어요. 앱을 옮겼거나 개발용으로 넣은 것일 수 있어요. [다시 켜기]를 누르면 이 앱으로 바꿔요."),
            "off": ("off", "꺼짐", "켜면 사람이 말을 보낼 때마다, 그 세션에 도우미가 연결돼 있을 때만 \"연결된 도우미: 그림 그리기 → Codex\" 같은 한 줄을 Claude 에게 덧붙여요. 꺼져 있어도 세션이 시작될 때는 작업 기록 도구가 알려요."),
        ]
        let s = m.hook.flatMap { states[$0.state] }
        card("도우미 알림 (Claude Code 훅)", pill: s.map { ($0.0, $0.1) }) {
            if let h = m.hook {
                text(s?.2 ?? "")
                VStack(alignment: .leading, spacing: 6) {
                    row("이 앱의 명령") { mono(h.command) }
                    if let cur = h.current, cur != h.command { row("지금 등록된 명령") { mono(cur) } }
                    row("설정 파일") { mono(h.file?.replacingOccurrences(of: NSHomeDirectory(), with: "~")) }
                }
                HStack(spacing: 8) {
                    if h.state == "on" {
                        Button(m.busy == "hook" ? "처리 중…" : "끄기") { Task { await hookAction("off") } }.disabled(m.busy != nil)
                    } else {
                        Button(m.busy == "hook" ? "처리 중…" : h.state == "elsewhere" ? "다시 켜기" : "켜기") { Task { await hookAction("on") } }.buttonStyle(.borderedProminent).disabled(m.busy != nil)
                        if h.state == "elsewhere" { Button("끄기") { Task { await hookAction("off") } }.disabled(m.busy != nil) }
                    }
                }
                more(["켜기: Claude Code 사용자 설정의 hooks.UserPromptSubmit 에 \"(이 앱) hook prompt\" 를 더해요. 같은 것이 있으면 바꿔요.",
                      "사람이 말을 보낼 때마다 Claude Code 가 이 명령을 불러, 그 세션에 연결된 도우미가 있으면 한 줄을 Claude 에게 덧붙여요. 도우미가 없거나 앱이 꺼져 있으면 아무것도 덧붙이지 않아요.",
                      "끄기: 이 앱의 한 줄만 빼요. 바꾸기 전 설정은 앱 기록 폴더의 claude-settings.before-hook.json 에 남아요."])
            } else { sub("확인 중…") }
        }
    }

    func hookAction(_ action: String) async {
        let file = m.hook?.file?.replacingOccurrences(of: NSHomeDirectory(), with: "~") ?? "~/.claude/settings.json"
        let ok = action == "off"
            ? await m.asker.ask("도우미 알림을 끌까요?", "Claude Code 사용자 설정(\(file))에서 이 앱의 훅 한 줄만 빼요. 다른 설정은 그대로예요.", ok: "끄기", danger: true) != nil
            : await m.asker.ask("Claude Code 에 도우미 알림 훅을 넣을까요?", "Claude Code 사용자 설정(\(file))의 hooks.UserPromptSubmit 에 한 줄을 더해요. 다른 설정은 글자 그대로 두고, 바꾸기 전 설정은 앱 기록 폴더에 복사해 둬요.\n넣을 명령: \(m.hook?.command ?? "(이 앱) hook prompt")", ok: m.hook?.state == "elsewhere" ? "다시 켜기" : "켜기") != nil
        guard ok else { return }
        await m.run("hook") {
            try await Server.shared.post("/api/hook", ["action": action])
            m.say(action == "on" ? "도우미 알림을 켰어요. 열려 있는 세션도 다음 말부터 알려요." : "도우미 알림을 껐어요")
        }
    }

    // ── 터미널 글자 (Ghostty) ──

    var termCard: some View {
        card("터미널 글자") {
            text("앱 터미널(Claude Code·Codex) 화면의 글자예요. 바꾸면 열린 터미널에 바로 적용돼요.")
            VStack(alignment: .leading, spacing: 10) {
                row("글자 크기") {
                    Stepper(value: Binding(get: { m.fontSize }, set: { m.fontSize = min(22, max(10, $0)); m.applyLook() }), in: 10...22, step: 1) {
                        Text("\(Int(m.fontSize))pt").font(.system(size: 12.5)).monospacedDigit()
                    }
                    .fixedSize()
                }
                row("글꼴") {
                    Picker("", selection: Binding(get: { m.font }, set: { m.font = $0; m.applyLook() })) {
                        Text("시스템 고정폭 (SF Mono)").tag("")
                        ForEach(FontLists.mono, id: \.self) { f in Text(f).tag(f) }
                    }
                    .labelsHidden().frame(maxWidth: 280)
                }
                row("한글 글꼴") {
                    Picker("", selection: Binding(get: { m.ko }, set: { m.ko = $0; m.applyLook() })) {
                        ForEach(FontLists.korean.contains(m.ko) ? FontLists.korean : [m.ko] + FontLists.korean, id: \.self) { f in Text(f).tag(f) }
                    }
                    .labelsHidden().frame(maxWidth: 280)
                }
            }
            HStack(spacing: 8) {
                Button("처음대로") {
                    m.fontSize = TermLook.defaultSize; m.font = ""; m.ko = TermLook.defaultKo
                    m.applyLook()
                }
                .disabled(m.fontSize == TermLook.defaultSize && m.font.isEmpty && m.ko == TermLook.defaultKo)
            }
            sub("한글은 한글 글꼴로 두 칸에 맞춰 그려요. 글꼴에 따라 한글 사이가 넓어 보이면 다른 한글 글꼴을 골라 보세요.")
        }
    }

    // ── 터미널 색 ──

    var termColorCard: some View {
        card("터미널 색") {
            text("앱 터미널 화면의 바탕·글자·16색이에요. 앱 모양(밝게·어둡게)과 따로 정하고, 고르면 열린 터미널에 바로 적용돼요.")
            LazyVGrid(columns: [GridItem(.adaptive(minimum: 150, maximum: 220), spacing: 12)], alignment: .leading, spacing: 12) {
                ForEach(TermTheme.all) { th in
                    TermThemeTile(theme: th, on: m.termTheme == th.id) {
                        m.termTheme = th.id
                        m.applyLook()
                    }
                }
            }
            sub(TermLook.theme.light
                ? "밝은 바탕에서는 어두운 화면에 맞춘 색도 읽히게 글자 대비를 올려요. Claude Code 화면 색은 Claude Code 의 /theme 에서 밝은 쪽으로 맞추면 더 또렷해요."
                : "처음 값은 기본 어둡게예요 (지금까지 앱 터미널의 어두운 색).")
        }
    }

    // ── 터미널로 옮기기 ──

    var outCard: some View {
        card("터미널로 옮기기") {
            text("앱 터미널 세션의 [터미널로 옮기기] 를 누르면 앱 터미널을 닫고 같은 세션을 이 앱에서 이어 열어요. 옮긴 세션도 앱의 세션 목록·대화·작업 기록에서 계속 보여요.")
            row("열 앱") {
                Picker("", selection: Binding(get: { m.apps.contains { $0.id == m.outTerm } ? m.outTerm : "default" }, set: { v in
                    m.outTerm = v
                    prefs.set(v, forKey: "hf.outTerm")
                    prefs.synchronize()
                    wb.applyTheme()
                })) {
                    if m.apps.isEmpty { Text("기본 터미널").tag("default") }
                    ForEach(m.apps, id: \.id) { a in Text(a.name).tag(a.id) }
                }
                .labelsHidden().frame(maxWidth: 280)
            }
            sub(m.outTerm == "ghostty" ? "Mac 의 Ghostty 는 명령으로 기존 창에 새 창을 열 수 없어, 옮길 때마다 Ghostty 를 하나씩 새로 띄워요."
                : "기본 터미널은 .command 파일을 여는 앱이에요 (보통 Terminal). Finder 에서 .command 파일의 [다음으로 열기]를 바꾸면 그 앱으로 열려요.")
        }
    }

    // ── 다른 컴퓨터 (요약) ──

    @ViewBuilder var remoteCard: some View {
        let v = m.remote
        let peers = (v["peers"] as? [[String: Any]]) ?? []
        let allowed = (v["allowed"] as? [[String: Any]]) ?? []
        let visits = (v["visits"] as? [[String: Any]]) ?? []
        let gate = (v["gate"] as? [String: Any]) ?? [:]
        let relay = v["relay"] as? [String: Any]
        let awake = (v["awake"] as? [String: Any]) ?? [:]
        let devices = allowed.count + visits.count
        let gateOn = gate["state"] as? String == "on"
        let relayOn = relay?["on"] as? Bool == true
        let pill: (String, String) = devices > 0 && (gateOn || relayOn || v["remote_login"] as? Bool == true)
            ? ("on", "기기 \(devices) · " + ([gateOn ? "같은 망" : nil, relayOn ? "중계" : nil].compactMap { $0 }.joined(separator: " · ").nilIfEmpty ?? "직접 SSH"))
            : ("off", "이 Mac 에 연결한 기기 없음")
        card("다른 컴퓨터", pill: v.isEmpty ? nil : pill) {
            text("다른 Mac 의 hudson-fleet 을 이 앱 창으로 열거나, 다른 기기가 이 Mac 을 열게 해요. 잇는 일은 연결 코드 하나로 해요.")
            if !v.isEmpty {
                VStack(alignment: .leading, spacing: 6) {
                    row("붙는 컴퓨터") {
                        Text(peers.isEmpty ? "없음" : peers.map { p in
                            // 중계로 붙는데 예전 코드면 중계 서버 안에서 평문 → 새 코드가 필요
                            let old = p["via"] as? String == "relay" && p["e2e"] as? Bool != true
                            return "\(p["name"] as? String ?? "")\((p["connected"] as? Bool ?? false) ? " (연결됨)" : "")\(old ? " · 예전 코드, 새 연결 코드 필요" : "")"
                        }.joined(separator: ", ")).font(.system(size: 12.5))
                    }
                    row("이 Mac 에 연결한 기기") {
                        Text(devices == 0 ? "없음" : (allowed.compactMap { $0["name"] as? String } + visits.compactMap { $0["name"] as? String }).joined(separator: ", ")).font(.system(size: 12.5))
                    }
                    row("같은 망") { Text(gateOn ? "켜짐" : gate["state"] as? String == "retry" ? "다시 켜는 중" : "꺼짐").font(.system(size: 12.5)) }
                    row("중계 서버") {
                        Text(relay.map { r in "\((r["on"] as? Bool ?? false) ? "켜짐" : "꺼짐") · \(((r["target"] as? String) ?? "").split(separator: "@").last.map(String.init) ?? "")\((r["e2e_only"] as? Bool ?? false) ? " · 종단 간 암호화만 받음" : "")" } ?? "쓰지 않음").font(.system(size: 12.5))
                    }
                    if !awake.isEmpty {
                        // 원격을 켜 둔 동안 이 Mac 이 잠들면 밖에서 붙을 수 없다
                        let on = awake["on"] as? Bool ?? true
                        row("잠자기 막기") {
                            HStack(spacing: 8) {
                                Toggle("", isOn: Binding(get: { on }, set: { want in
                                    Task { await m.run("awake") { _ = try await Server.shared.post("/api/remote/op", ["op": want ? "awake_on" : "awake_off"]) } }
                                }))
                                .labelsHidden().toggleStyle(.switch).controlSize(.small).disabled(m.busy == "awake")
                                Text(!on ? "꺼짐 · 원격을 켜 둬도 이 Mac 이 잠들 수 있어요"
                                     : awake["held"] as? Bool == true ? "막는 중 · 원격을 켜 둔 동안 이 Mac 이 잠들지 않아요 (화면은 꺼져요)"
                                     : "켜짐 · 중계나 같은 망을 켜면 이 Mac 이 잠들지 않게 해요")
                                    .font(.system(size: 12.5))
                            }
                        }
                    }
                }
            }
            HStack(spacing: 8) {
                Button("다른 컴퓨터 설정 열기") {
                    wb.openWeb("#settings-remote")
                    // 설정 창에서 눌렀으면 그 화면이 열린 작업대 창을 앞으로
                    if pane != nil { NSApp.windows.first { $0.title != "설정" && $0.isVisible && $0.sheetParent == nil && $0.canBecomeMain }?.makeKeyAndOrderFront(nil) }
                }.buttonStyle(.borderedProminent)
                sub("다른 Mac 더하기·기기 연결하기·거두기는 이 화면에서 해요")
            }
        }
    }

    // ── 기록 보관 ──

    @ViewBuilder var keepCard: some View {
        let labels: [Int: String] = [0: "지우지 않음 (모두 보관)", 7: "7일", 30: "30일", 90: "90일", 180: "180일", 365: "1년"]
        card("기록 보관") {
            text("Job·워크플로우 실행의 진행 기록과 결과물 사본을 얼마나 둘지 정해요. 기간이 지나면 지우고, 실행 목록의 줄(언제·결과 한 줄·비용)은 남아요. 작업 기록(Tasks)과 Claude Code·Codex 의 대화 기록은 지우지 않아요.")
            if let k = m.keep {
                VStack(alignment: .leading, spacing: 6) {
                    row("보관 기간") {
                        Picker("", selection: Binding(get: { k.retention_days }, set: { d in Task { await changeKeep(d, labels) } })) {
                            ForEach(k.choices, id: \.self) { d in Text(labels[d] ?? "\(d)일").tag(d) }
                        }
                        .labelsHidden().fixedSize().disabled(m.busy == "keep")
                    }
                    row("지금 쌓인 양") { Text(bytes(k.usage_bytes)).font(.system(size: 12.5)) }
                    if let l = k.last, let at = l.at { row("마지막 정리") { Text("\(when(at)) · 실행 \(l.runs ?? 0)개 · \(bytes(l.bytes))").font(.system(size: 12.5)) } }
                }
                if k.retention_days == 0 { sub("지금은 지우지 않아요. 예약을 자주 돌리면 기록이 계속 쌓이니 기간을 정해 두는 게 좋아요.") }
            } else { sub("확인 중…") }
        }
    }

    func changeKeep(_ days: Int, _ labels: [Int: String]) async {
        guard let k = m.keep, days != k.retention_days else { return }
        if days > 0 {
            guard let d = try? await Server.shared.raw("/api/retention/preview?days=\(days)"), let pv = try? JSONSerialization.jsonObject(with: d) as? [String: Any] else { m.say("확인하지 못했어요"); return }
            let runs = pv["runs"] as? Int ?? 0
            if runs > 0 {
                guard await m.asker.ask("\(labels[days] ?? "\(days)일")보다 오래된 기록을 지울까요?", "지금 기준으로 실행 \(runs)개의 진행 기록과 결과물 사본(\(bytes(pv["bytes"] as? Double)))이 바로 지워져요. 되돌릴 수 없어요.\n실행 목록의 줄(언제·결과 한 줄·비용)은 남고, 그 뒤로는 한 시간마다 정리해요.", ok: "바꾸고 지우기", danger: true) != nil else { return }
            }
        }
        await m.run("keep") {
            let r = try await Server.shared.post("/api/settings", ["retention_days": days])
            if let p = r["pruned"] as? [String: Any] { m.say("실행 \(p["runs"] as? Int ?? 0)개의 기록(\(bytes(p["bytes"] as? Double)))을 지웠어요") }
            else { m.say(days > 0 ? "기록을 \(labels[days] ?? "\(days)일") 보관하게 바꿨어요" : "기록을 지우지 않게 바꿨어요") }
        }
    }

    // ── 폴더 ──

    @ViewBuilder var dirsCard: some View {
        card("폴더") {
            if let d = m.dirs {
                VStack(alignment: .leading, spacing: 6) {
                    folderRow("Job·워크플로우 저장 위치", d.jobs_dir)
                    folderRow("기록·결과물·설정 저장 위치", d.data_dir)
                    row("버전") { mono(d.version) }
                }
            } else { sub("확인 중…") }
        }
    }

    func folderRow(_ k: String, _ p: String?) -> some View {
        row(k) {
            mono(p?.replacingOccurrences(of: NSHomeDirectory(), with: "~"))
            if let p { Button("Finder") { NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: p)]) }.controlSize(.small) }
        }
    }
}

extension String { var nilIfEmpty: String? { isEmpty ? nil : self } }

/// 터미널 색 고르기 타일: 그 테마의 바탕에 Claude Code 화면처럼 몇 줄을 그려 보인다
struct TermThemeTile: View {
    let theme: TermTheme
    let on: Bool
    let pick: () -> Void

    var body: some View {
        let p = theme.palette.map(Color.hex)
        let fg = Color.hex(theme.fg)
        Button(action: pick) {
            VStack(alignment: .leading, spacing: 8) {
                VStack(alignment: .leading, spacing: 3) {
                    (Text("❯ ").foregroundColor(p[4]) + Text("claude").foregroundColor(fg))
                    (Text("● ").foregroundColor(p[2]) + Text("고친 파일 2개").foregroundColor(fg))
                    Text("+ 더한 줄").foregroundColor(p[2])
                    Text("- 지운 줄").foregroundColor(p[1])
                    HStack(spacing: 0) {
                        Text("! 확인 ").foregroundColor(p[3])
                        Rectangle().fill(Color.hex(theme.cursor)).frame(width: 6, height: 12)
                    }
                }
                .font(.system(size: 11, design: .monospaced))
                .lineLimit(1)
                .padding(.horizontal, 10).padding(.vertical, 9)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(Color.hex(theme.bg), in: RoundedRectangle(cornerRadius: 7, style: .continuous))
                .overlay(RoundedRectangle(cornerRadius: 7, style: .continuous).strokeBorder(Color.uiLine.opacity(theme.light ? 1 : 0.4)))
                // 16색 띠
                HStack(spacing: 0) {
                    ForEach(0..<16, id: \.self) { i in p[i].frame(height: 6) }
                }
                .clipShape(RoundedRectangle(cornerRadius: 2))
                HStack(spacing: 5) {
                    Text(theme.name).font(.system(size: 12.5, weight: on ? .semibold : .regular)).foregroundStyle(Color.uiInk)
                    if theme.id == TermTheme.defaultId { Text("처음 값").font(.system(size: 11)).foregroundStyle(Color.uiInk3) }
                    Spacer(minLength: 0)
                    if on { Image(systemName: "checkmark.circle.fill").font(.system(size: 12.5)).foregroundStyle(Color.accentColor) }
                }
            }
            .padding(8)
            .background(on ? Color.accentColor.opacity(0.08) : Color.clear, in: RoundedRectangle(cornerRadius: 10, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).strokeBorder(on ? Color.accentColor : Color.uiLine, lineWidth: on ? 2 : 1))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .help("터미널 색: \(theme.name)")
    }
}

extension Color {
    /// "#rrggbb" → 색 (터미널 테마 미리보기)
    static func hex(_ s: String) -> Color { Color(nsColor: NSColor(hex: UInt32(s.dropFirst(), radix: 16) ?? 0)) }
}

/// 도우미를 붙였는데 [도우미 알림] 훅이 꺼져 있으면 켤지 묻는다. 앱을 켤 때마다 한 번까지, "다시 묻지 않기" 를 고르면 다시 안 묻는다.
/// (훅은 Claude Code 사용자 설정을 고치므로 묻지 않고 켜지 않는다. 꺼져 있어도 Claude 가 일을 시작할 때 task_start 답으로 도우미를 알린다)
/// 시험: HF_HOOK_NUDGE=on|skip 이면 창을 띄우지 않고 그 답을 고른 것처럼
@MainActor enum HookNudge {
    static var askedThisRun = false
    static let offKey = "hf.hookNudgeOff"

    static func maybeAsk(_ head: WebLink?) async {
        guard !askedThisRun, (pref(offKey) as? Bool) != true else { return }
        guard let h = try? await Server.shared.get("/api/hook", as: HookView.self), h.state == "off" else { return }
        askedThisRun = true
        let on: Bool
        if let t = ProcessInfo.processInfo.environment["HF_HOOK_NUDGE"] {
            on = t == "on"
        } else {
            let file = h.file?.replacingOccurrences(of: NSHomeDirectory(), with: "~") ?? "~/.claude/settings.json"
            let a = NSAlert()
            a.messageText = "도우미 알림을 켤까요?"
            a.informativeText = "방금 세션에 도우미를 붙였어요. 도우미 알림을 켜면 사람이 말을 보낼 때마다 그 세션에 연결된 도우미를 Claude 에게 알려서, \"도우미를 불러\" 라고 하지 않아도 역할에 맞는 일을 도우미에게 맡겨요. 꺼 둬도 Claude 가 일을 시작할 때는 알려요.\n\n켜면 Claude Code 사용자 설정(\(file))의 hooks.UserPromptSubmit 에 한 줄을 더해요. 다른 설정은 그대로 두고, 바꾸기 전 설정은 앱 기록 폴더에 복사해 둬요. 설정 → 도우미 알림에서 언제든 끌 수 있어요."
            a.addButton(withTitle: "켜기")
            a.addButton(withTitle: "그냥 두기")
            a.showsSuppressionButton = true
            a.suppressionButton?.title = "다시 묻지 않기"
            let r = a.runModal()
            if a.suppressionButton?.state == .on { prefs.set(true, forKey: offKey) }
            on = r == .alertFirstButtonReturn
        }
        guard on else { return }
        do {
            try await Server.shared.post("/api/hook", ["action": "on"])
            head?.flash("도우미 알림을 켰어요. 열려 있는 세션도 다음 말부터 연결된 도우미를 알아요.")
        } catch {
            head?.flash("도우미 알림을 켜지 못했어요: \(error.localizedDescription) — 설정 → 도우미 알림에서 다시 해 봐요")
        }
    }
}
