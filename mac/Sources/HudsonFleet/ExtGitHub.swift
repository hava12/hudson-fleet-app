// 확장 · GitHub (네이티브): 웹 #extensions · #github 와 같은 정보와 동작.
// 확장: 에이전트마다 들인 플러그인·스킬·MCP (켜기·끄기·지우기·SKILL.md 보기·Finder). GitHub: 앱 안 로그인(기기 코드)·저장소마다 열린 PR·이슈·이슈를 작업으로.
import AppKit
import SwiftUI

// ── 공통: 화면 머리 띠 (영역 색 네모 + 이름 + 요약 + 단추) ──

struct BandHeader<Trailing: View>: View {
    let icon: String
    let title: String
    let summary: String
    let color: Color
    let bg: Color
    let line: Color
    @ViewBuilder let trailing: () -> Trailing
    var body: some View {
        HStack(spacing: 10) {
            HFIcon(name: icon, size: 14).foregroundStyle(.white)
                .frame(width: 30, height: 30).background(color, in: RoundedRectangle(cornerRadius: 9, style: .continuous))
            Text(title).font(.system(size: 18, weight: .bold)).foregroundStyle(Color.uiInk)
            Text(summary).font(.system(size: 13)).foregroundStyle(Color.uiInk2).lineLimit(1).truncationMode(.tail)
            Spacer(minLength: 8)
            trailing()
        }
        .padding(.horizontal, 14).padding(.vertical, 10)
        .background(bg, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(line))
    }
}

func uiCard<C: View>(@ViewBuilder _ c: () -> C) -> some View {
    VStack(alignment: .leading, spacing: 10) { c() }
        .padding(18)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color.uiPanel, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 14, style: .continuous).strokeBorder(Color.uiLine))
}

func countBadge(_ n: Int) -> some View {
    Text("\(n)").font(.system(size: 11.5, weight: .semibold)).monospacedDigit()
        .padding(.horizontal, 6).padding(.vertical, 1).background(Color.uiChip, in: Capsule()).foregroundStyle(Color.uiInk2)
}

func smallChip(_ t: String) -> some View {
    Text(t).font(.system(size: 11.5)).lineLimit(1).padding(.horizontal, 7).padding(.vertical, 2)
        .background(Color.uiChip, in: RoundedRectangle(cornerRadius: 6)).foregroundStyle(Color.uiInk2)
}

func onPill(_ on: Bool?, _ label: String) -> some View {
    let (dot, bg, ink): (Color, Color, Color) = on == true
        ? (Color(nsColor: NSColor(hex: 0x16A34A)), .dyn(0xE9F7EE, 0x16A34A, 1, 0.16), .dyn(0x15803D, 0x86EFAC))
        : on == false ? (.idleC, .idleBg, .idleInk) : (.waitC, .waitBg, .waitInk)
    return HStack(spacing: 5) { Circle().fill(dot).frame(width: 6, height: 6); Text(label).font(.system(size: 11.5, weight: .semibold)) }
        .foregroundStyle(ink).padding(.horizontal, 8).padding(.vertical, 2).background(bg, in: Capsule())
}

final class TextSheet: Identifiable { let id = UUID(); let title: String; let sub: String; let text: String; init(_ t: String, _ s: String, _ x: String) { title = t; sub = s; text = x } }

// ── 확장 ──

struct ExtPlugin: Decodable, Hashable { let id: String?; let name: String; let enabled: Bool?; let source: String?; let version: String?; let summary: String? }
struct ExtSkill: Decodable, Hashable { let name: String; let desc: String?; let source: String?; let path: String?; let folder: String? }
struct ExtMcp: Decodable, Hashable { let name: String; let target: String?; let ok: Bool?; let status: String? }
struct ExtAgent: Decodable, Hashable { let ok: Bool; let note: String?; let plugins: [ExtPlugin]?; let skills: [ExtSkill]?; let mcp: [ExtMcp]?; let errors: [String]? }
struct ExtData: Decodable { let claude: ExtAgent?; let codex: ExtAgent?; let agy: ExtAgent? }

@MainActor final class ExtModel: ObservableObject {
    @Published var data: ExtData?
    @Published var at: Date?
    @Published var busy = false
    @Published var tab = (pref("hf.extTab") as? String) ?? "claude" { didSet { prefs.set(tab, forKey: "hf.extTab") } }
    @Published var toast: String?
    @Published var sheet: TextSheet?
    let asker = Asker()
    private var toastClear: DispatchWorkItem?

    func load(_ fresh: Bool) async {
        guard !busy else { return }
        busy = true
        do { data = try await Server.shared.get("/api/extensions\(fresh ? "?fresh=1" : "")", as: ExtData.self, timeout: 120); at = Date() } catch { say(error.localizedDescription) }
        busy = false
    }
    func say(_ t: String) {
        toast = t
        toastClear?.cancel()
        let w = DispatchWorkItem { [weak self] in self?.toast = nil }
        toastClear = w
        DispatchQueue.main.asyncAfter(deadline: .now() + 4, execute: w)
    }
    func agent(_ k: String) -> ExtAgent? { k == "codex" ? data?.codex : k == "agy" ? data?.agy : data?.claude }
    func act(_ op: String, id: String?, path: String?) async {
        var body: [String: Any] = ["agent": tab, "op": op]
        if let id { body["id"] = id }
        if let path { body["path"] = path }
        do {
            try await Server.shared.post("/api/extensions/action", body, timeout: 60)
            if op != "reveal" { say("바꿨어요"); await load(true) }
        } catch { say(error.localizedDescription) }
    }
}

struct ExtensionsView: View {
    @StateObject private var m = ExtModel()
    let tabs = [("claude", "Claude Code"), ("codex", "Codex"), ("agy", "Antigravity")]

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 14) {
                BandHeader(icon: "puzzlepiece.extension", title: "확장", summary: summary, color: .hex6(0x52525B), bg: .dyn(0xF4F4F5, 0xA1A1AA, 1, 0.12), line: .dyn(0xE4E4E7, 0xA1A1AA, 1, 0.26)) {
                    Button(m.busy ? "읽는 중…" : "새로 읽기") { Task { await m.load(true) } }.controlSize(.small).disabled(m.busy)
                }
                tabBar
                content
            }
            .padding(.horizontal, 22).padding(.top, 18).padding(.bottom, 24)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .background(Color.uiGround)
        .overlay(alignment: .bottom) { if let t = m.toast { Text(t).font(.system(size: 12.5)).padding(.horizontal, 14).padding(.vertical, 8).background(.regularMaterial, in: Capsule()).padding(.bottom, 18) } }
        .asker(m.asker)
        .sheet(item: $m.sheet) { s in
            VStack(alignment: .leading, spacing: 10) {
                Text(s.title).font(.system(size: 15, weight: .semibold))
                Text(s.sub).font(.system(size: 11.5, design: .monospaced)).foregroundStyle(.secondary).textSelection(.enabled)
                ScrollView { Text(s.text).font(.system(size: 12, design: .monospaced)).frame(maxWidth: .infinity, alignment: .leading).textSelection(.enabled) }
                    .frame(minHeight: 360).padding(10).background(Color.uiGround, in: RoundedRectangle(cornerRadius: 8))
                HStack { Spacer(); Button("닫기") { m.sheet = nil }.keyboardShortcut(.defaultAction) }
            }
            .padding(20).frame(width: 720)
        }
        .task {
            await m.load(false)
            while !Task.isCancelled {
                try? await Task.sleep(nanoseconds: 60_000_000_000)
                if m.sheet == nil && m.asker.current == nil { await m.load(false) }
            }
        }
    }

    var summary: String {
        guard m.data != nil else { return "에이전트마다 들인 플러그인·스킬·MCP 서버 (처음부터 들어 있는 것은 빼고)" }
        return tabs.map { k, name in
            if let a = m.agent(k), a.ok { return "\(name) \(a.plugins?.count ?? 0)·\(a.skills?.count ?? 0)·\(a.mcp?.count ?? 0)" }
            return "\(name) 없음"
        }.joined(separator: "  ·  ") + "  (플러그인·스킬·MCP)"
    }

    var tabBar: some View {
        HStack(spacing: 6) {
            ForEach(tabs, id: \.0) { k, name in
                let a = m.agent(k)
                let n = a?.ok == true ? (a?.plugins?.count ?? 0) + (a?.skills?.count ?? 0) + (a?.mcp?.count ?? 0) : 0
                Button { m.tab = k } label: {
                    HStack(spacing: 6) {
                        Circle().fill(Color.agent(k)).frame(width: 7, height: 7)
                        Text(name).font(.system(size: 13, weight: m.tab == k ? .semibold : .regular))
                        if m.data != nil { countBadge(n) }
                    }
                    .padding(.horizontal, 12).padding(.vertical, 6)
                    .foregroundStyle(Color.uiInk)
                    .background(m.tab == k ? Color.uiPanel : Color.clear, in: RoundedRectangle(cornerRadius: 8))
                    .overlay(RoundedRectangle(cornerRadius: 8).strokeBorder(m.tab == k ? Color.uiLine : Color.clear))
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
            }
        }
    }

    @ViewBuilder var content: some View {
        if m.data == nil {
            Text(m.busy ? "에이전트마다 목록을 모으는 중… (몇 초 걸려요)" : "불러오지 못했어요. [새로 읽기] 를 눌러 주세요.").font(.system(size: 13)).foregroundStyle(Color.uiInk3)
        } else if let a = m.agent(m.tab), a.ok {
            uiCard {
                HStack(spacing: 7) { Text("플러그인").font(.system(size: 15, weight: .semibold)); countBadge(a.plugins?.count ?? 0) }
                if (a.plugins ?? []).isEmpty { Text("들인 플러그인이 없어요.").font(.system(size: 12.5)).foregroundStyle(Color.uiInk3) }
                ForEach(a.plugins ?? [], id: \.self) { x in
                    row {
                        onPill(x.enabled ?? false, (x.enabled ?? false) ? "켜짐" : "꺼짐")
                        VStack(alignment: .leading, spacing: 2) {
                            Text(x.name).font(.system(size: 13.5, weight: .semibold))
                            if let s = x.summary, !s.isEmpty { Text(s).font(.system(size: 12)).foregroundStyle(Color.uiInk3).lineLimit(1) }
                        }
                        Spacer(minLength: 6)
                        if let s = x.source, !s.isEmpty { smallChip(s) }
                        if let v = x.version, !v.isEmpty { Text("v\(v)").font(.system(size: 11.5, design: .monospaced)).foregroundStyle(Color.uiInk3) }
                        if m.tab == "claude" {
                            Button((x.enabled ?? false) ? "끄기" : "켜기") { Task { await m.act((x.enabled ?? false) ? "disable" : "enable", id: x.id, path: nil) } }.controlSize(.small)
                        }
                        if m.tab == "claude" || m.tab == "codex" {
                            Button("지우기") {
                                Task {
                                    if await m.asker.ask("플러그인을 지울까요?", "\"\(x.name)\" 플러그인을 이 Mac 의 \(m.tab == "codex" ? "Codex" : "Claude Code") 에서 지워요. 다시 쓰려면 다시 깔아야 해요.", ok: "지우기", danger: true) != nil {
                                        await m.act(m.tab == "codex" ? "remove" : "uninstall", id: x.id, path: nil)
                                    }
                                }
                            }
                            .controlSize(.small)
                        }
                    }
                }
            }
            uiCard {
                HStack(spacing: 7) { Text("스킬").font(.system(size: 15, weight: .semibold)); countBadge(a.skills?.count ?? 0) }
                if (a.skills ?? []).isEmpty { Text("들인 스킬이 없어요.").font(.system(size: 12.5)).foregroundStyle(Color.uiInk3) }
                ForEach(a.skills ?? [], id: \.self) { x in
                    row {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(x.name).font(.system(size: 13.5, weight: .semibold))
                            if let d = x.desc, !d.isEmpty { Text(d).font(.system(size: 12)).foregroundStyle(Color.uiInk3).lineLimit(1).help(d) }
                        }
                        Spacer(minLength: 6)
                        if let s = x.source, !s.isEmpty { smallChip(s) }
                        Button("보기") {
                            Task {
                                guard let p = x.path else { return }
                                let q = p.addingPercentEncoding(withAllowedCharacters: .urlQueryAllowed.subtracting(CharacterSet(charactersIn: "&+="))) ?? p
                                do {
                                    let d = try await Server.shared.raw("/api/extensions/skill?path=\(q)")
                                    let t = ((try? JSONSerialization.jsonObject(with: d)) as? [String: Any])?["text"] as? String ?? ""
                                    m.sheet = TextSheet(x.name, p, t)
                                } catch { m.say(error.localizedDescription) }
                            }
                        }
                        .controlSize(.small)
                        Button("Finder") { Task { await m.act("reveal", id: nil, path: x.folder) } }.controlSize(.small).help("Finder 에서 이 스킬 폴더 보기")
                    }
                }
            }
            uiCard {
                HStack(spacing: 7) { Text("MCP 서버").font(.system(size: 15, weight: .semibold)); countBadge(a.mcp?.count ?? 0) }
                if (a.mcp ?? []).isEmpty { Text("등록한 MCP 서버가 없어요.").font(.system(size: 12.5)).foregroundStyle(Color.uiInk3) }
                ForEach(a.mcp ?? [], id: \.self) { x in
                    row {
                        onPill(x.ok == true ? true : nil, x.ok == true ? "연결됨" : (x.status ?? "확인 필요"))
                        VStack(alignment: .leading, spacing: 2) {
                            Text(x.name).font(.system(size: 13.5, weight: .semibold))
                            if let t = x.target { Text(t).font(.system(size: 11.5, design: .monospaced)).foregroundStyle(Color.uiInk3).lineLimit(1).truncationMode(.middle).help(t) }
                        }
                        Spacer(minLength: 0)
                    }
                }
            }
            if let e = a.errors, !e.isEmpty { Text("일부를 읽지 못했어요: \(e.joined(separator: " · "))").font(.system(size: 12)).foregroundStyle(.red) }
            Text("처음부터 들어 있는 플러그인·스킬(Claude Code 기본, Anthropic 기본 스킬, Codex 기본)은 빼고 보여요.\(m.at.map { " \(DateFormatter.localizedString(from: $0, dateStyle: .none, timeStyle: .short)) 에 읽음" } ?? "")")
                .font(.system(size: 12)).foregroundStyle(Color.uiInk3)
        } else {
            uiCard { Text(m.agent(m.tab)?.note ?? "없어요").font(.system(size: 12.5)).foregroundStyle(Color.uiInk3) }
        }
    }

    func row<C: View>(@ViewBuilder _ c: () -> C) -> some View {
        HStack(spacing: 10) { c() }
            .padding(.vertical, 8).padding(.horizontal, 2)
            .overlay(alignment: .top) { Rectangle().fill(Color.uiLine2).frame(height: 1) }
    }
}

extension Color { static func hex6(_ v: UInt32) -> Color { Color(nsColor: NSColor(hex: v)) } }

// ── GitHub ──

struct GhPR: Decodable, Hashable { let number: Int; let title: String; let author: String?; let branch: String?; let draft: Bool?; let review: String?; let checks: String?; let updated: String?; let url: String? }
struct GhIssue: Decodable, Hashable { let number: Int; let title: String; let author: String?; let labels: [String]?; let assignees: [String]?; let updated: String?; let url: String? }
struct GhProject: Decodable, Hashable { let id: Int; let name: String }
struct GhRepo: Decodable, Hashable { let repo: String; let url: String; let folders: [String]; let project: GhProject?; let prs: [GhPR]; let issues: [GhIssue]; let errors: [String]? }
struct GhFlow: Decodable, Hashable { let phase: String; let code: String?; let uri: String?; let left: Int?; let note: String?; let login: String? }
struct GhData: Decodable { let login: String?; let source: String?; let can_login: Bool?; let note: String?; let expired: Bool?; let repos: [GhRepo]; let flow: GhFlow? }

func agoText(_ iso: String?) -> String {
    guard let iso, let d = ISO8601DateFormatter().date(from: iso) else { return "" }
    let m = Int(Date().timeIntervalSince(d) / 60)
    return m < 60 ? "\(max(m, 1))분 전" : m < 1440 ? "\(m / 60)시간 전" : "\(m / 1440)일 전"
}

@MainActor final class GhModel: ObservableObject {
    @Published var data: GhData?
    @Published var at: Date?
    @Published var busy = false
    @Published var flow: GhFlow?
    @Published var toast: String?
    @Published var taken: [String: Int] = [:]
    let asker = Asker()
    private var toastClear: DispatchWorkItem?
    private var watching = false

    func load(_ fresh: Bool) async {
        guard !busy else { return }
        busy = true
        do {
            let d = try await Server.shared.get("/api/github\(fresh ? "?fresh=1" : "")", as: GhData.self, timeout: 120)
            data = d; at = Date()
            if d.flow?.phase == "wait", flow?.phase != "wait" { flow = d.flow; watch() }
        } catch { say(error.localizedDescription) }
        busy = false
    }
    func say(_ t: String) {
        toast = t
        toastClear?.cancel()
        let w = DispatchWorkItem { [weak self] in self?.toast = nil }
        toastClear = w
        DispatchQueue.main.asyncAfter(deadline: .now() + 4, execute: w)
    }
    func login() async {
        do {
            let r = try await Server.shared.post("/api/github/login", [:], timeout: 30)
            if let d = try? JSONSerialization.data(withJSONObject: r) { flow = try? JSONDecoder().decode(GhFlow.self, from: d) }
            watch()
        } catch { say(error.localizedDescription) }
    }
    /// 코드를 넣기를 기다리는 동안 2초마다
    func watch() {
        guard !watching else { return }
        watching = true
        Task {
            defer { watching = false }
            while flow?.phase == "wait" {
                try? await Task.sleep(nanoseconds: 2_000_000_000)
                if let f = try? await Server.shared.get("/api/github/login", as: GhFlow.self) { flow = f }
            }
            if flow?.phase == "done" {
                say("\(flow?.login ?? "") 로 GitHub 에 로그인했어요")
                flow = nil
                await load(true)
            }
        }
    }
    func cancel() async {
        _ = try? await Server.shared.post("/api/github/login/cancel", [:])
        flow = nil
    }
    func logout() async {
        guard await asker.ask("GitHub 로그아웃", "이 Mac 의 키체인에 둔 GitHub 토큰을 지워요. GitHub 쪽 권한까지 거두려면 github.com → Settings → Applications 에서 hudson-fleet 을 지워 주세요.", ok: "로그아웃", danger: true) != nil else { return }
        do { try await Server.shared.post("/api/github/logout", [:]); say("GitHub 에서 로그아웃했어요"); await load(true) } catch { say(error.localizedDescription) }
    }
    func take(_ r: GhRepo, _ i: GhIssue) async {
        var body: [String: Any] = ["repo": r.repo, "number": i.number, "title": i.title, "labels": i.labels ?? [], "url": i.url ?? ""]
        if let p = r.project { body["project"] = p.id }
        do {
            let q = try await Server.shared.post("/api/github/issue-task", body)
            let id = q["id"] as? Int ?? 0
            taken["\(r.repo)#\(i.number)"] = id
            say(q["existed"] as? Bool == true ? "이미 가져온 작업 #\(id) 이에요" : "작업 #\(id) 로 가져왔어요 (Tasks 의 남은 일)")
        } catch { say(error.localizedDescription) }
    }
}

struct GitHubView: View {
    @StateObject private var m = GhModel()

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 14) {
                BandHeader(icon: "hf.github", title: "GitHub", summary: summary, color: .hex6(0x24292F), bg: .dyn(0xF3F4F6, 0x6E7681, 1, 0.16), line: .dyn(0xE5E7EB, 0x6E7681, 1, 0.32)) {
                    if m.data?.login != nil, m.data?.source == "app", m.flow?.phase != "wait" { Button("로그아웃") { Task { await m.logout() } }.controlSize(.small) }
                    Button(m.busy ? "읽는 중…" : "새로 읽기") { Task { await m.load(true) } }.controlSize(.small).disabled(m.busy)
                }
                content
            }
            .padding(.horizontal, 22).padding(.top, 18).padding(.bottom, 24)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .background(Color.uiGround)
        .overlay(alignment: .bottom) { if let t = m.toast { Text(t).font(.system(size: 12.5)).padding(.horizontal, 14).padding(.vertical, 8).background(.regularMaterial, in: Capsule()).padding(.bottom, 18) } }
        .asker(m.asker)
        .task {
            await m.load(false)
            while !Task.isCancelled {
                try? await Task.sleep(nanoseconds: 90_000_000_000)
                await m.load(false)
            }
        }
    }

    var summary: String {
        guard let d = m.data else { return "프로젝트·세션 폴더의 저장소마다 열린 PR·이슈" }
        guard let l = d.login else { return "GitHub 에 로그인되어 있지 않아요" }
        return "\(l) · 저장소 \(d.repos.count) · 열린 PR \(d.repos.reduce(0) { $0 + $1.prs.count }) · 열린 이슈 \(d.repos.reduce(0) { $0 + $1.issues.count })"
    }

    @ViewBuilder var content: some View {
        if let f = m.flow, f.phase == "wait" {
            codeCard(f)
        } else if let d = m.data {
            if d.login == nil {
                uiCard {
                    Text("GitHub 계정 연결").font(.system(size: 15, weight: .semibold))
                    Text(d.note ?? "").font(.system(size: 13)).foregroundStyle(Color.uiInk2)
                    if let f = m.flow, f.phase == "fail", let n = f.note { Text(n).font(.system(size: 12.5)).foregroundStyle(.red) }
                    Button("GitHub 로 로그인") { Task { await m.login() } }.buttonStyle(.borderedProminent).disabled(d.can_login != true)
                    Text(d.can_login == true ? "누르면 8자리 코드가 나와요. GitHub 페이지에 그 코드를 넣으면 연결돼요. 비밀번호는 이 앱에 넣지 않고, 받은 열쇠(토큰)는 이 Mac 의 키체인에만 둬요. 이 화면은 읽기만 하고 GitHub 에 아무것도 올리지 않아요."
                         : "이 판에는 GitHub 앱 등록 정보가 없어 앱으로 로그인할 수 없어요. gh 가 깔려 있으면 터미널에서 gh auth login 으로 로그인해도 돼요.")
                        .font(.system(size: 12)).foregroundStyle(Color.uiInk3).fixedSize(horizontal: false, vertical: true)
                }
                .frame(maxWidth: 640, alignment: .leading)
            } else if d.repos.isEmpty {
                uiCard { Text("프로젝트·세션 폴더에서 GitHub 저장소를 찾지 못했어요. 프로젝트에 코드 폴더를 정하거나, 저장소 폴더에서 세션을 열면 여기에 보여요.").font(.system(size: 12.5)).foregroundStyle(Color.uiInk3) }
            } else {
                ForEach(d.repos, id: \.repo) { r in repoCard(r) }
                Text("이 화면은 읽기만 하고 GitHub 에 아무것도 올리지 않아요.\(m.at.map { " \(DateFormatter.localizedString(from: $0, dateStyle: .none, timeStyle: .short)) 에 읽음" } ?? "")")
                    .font(.system(size: 12)).foregroundStyle(Color.uiInk3)
            }
        } else {
            Text(m.busy ? "저장소를 찾고 PR·이슈를 읽는 중…" : "불러오지 못했어요. [새로 읽기] 를 눌러 주세요.").font(.system(size: 13)).foregroundStyle(Color.uiInk3)
        }
    }

    func codeCard(_ f: GhFlow) -> some View {
        let code = f.code ?? ""
        let copy = { NSPasteboard.general.clearContents(); NSPasteboard.general.setString(code, forType: .string) }
        return uiCard {
            Text("GitHub 에서 이 코드를 넣어 주세요").font(.system(size: 15, weight: .semibold))
            Text(code).font(.system(size: 34, weight: .bold, design: .monospaced)).kerning(4).textSelection(.enabled)
                .frame(maxWidth: .infinity).padding(.vertical, 14)
                .background(Color.uiChip, in: RoundedRectangle(cornerRadius: 12)).overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(Color.uiLine2))
            VStack(alignment: .leading, spacing: 4) {
                Text("1. [코드 복사하고 GitHub 열기] 를 누르면 브라우저에 \((f.uri ?? "").replacingOccurrences(of: "https://", with: "")) 가 열려요.")
                Text("2. 코드를 붙여 넣고 [Continue] → [Authorize hudson-fleet] 을 눌러요.")
                Text("3. 끝나면 이 화면이 저절로 바뀌어요.")
            }
            .font(.system(size: 13)).foregroundStyle(Color.uiInk2)
            HStack(spacing: 8) {
                Button("코드 복사하고 GitHub 열기") { copy(); if let u = URL(string: f.uri ?? "") { NSWorkspace.shared.open(u) } }.buttonStyle(.borderedProminent)
                Button("코드만 복사") { copy(); m.say("복사했어요") }
                Button("그만두기") { Task { await m.cancel() } }
            }
            HStack(spacing: 8) {
                ProgressView().controlSize(.small)
                Text("GitHub 에서 코드를 넣기를 기다리는 중 · \(max(1, Int(ceil(Double(f.left ?? 0) / 60))))분 안에 넣어 주세요").font(.system(size: 12)).foregroundStyle(Color.uiInk3)
            }
        }
        .frame(maxWidth: 640, alignment: .leading)
    }

    func repoCard(_ r: GhRepo) -> some View {
        uiCard {
            HStack(spacing: 12) {
                Button { if let u = URL(string: r.url) { NSWorkspace.shared.open(u) } } label: { Text(r.repo).font(.system(size: 15, weight: .bold)).foregroundStyle(Color.uiInk) }.buttonStyle(.plain)
                if let p = r.project { Text(p.name).font(.system(size: 12)).padding(.horizontal, 8).padding(.vertical, 2).background(Color.projBg, in: RoundedRectangle(cornerRadius: 6)).foregroundStyle(Color.projInk) }
                Text(r.folders.first?.replacingOccurrences(of: NSHomeDirectory(), with: "~") ?? "").font(.system(size: 12, design: .monospaced)).foregroundStyle(Color.uiInk3).lineLimit(1).help(r.folders.joined(separator: "\n"))
                Spacer()
                Button("PR 전체") { if let u = URL(string: "\(r.url)/pulls") { NSWorkspace.shared.open(u) } }.buttonStyle(.link).font(.system(size: 12.5))
                Button("이슈 전체") { if let u = URL(string: "\(r.url)/issues") { NSWorkspace.shared.open(u) } }.buttonStyle(.link).font(.system(size: 12.5))
            }
            HStack(alignment: .top, spacing: 16) {
                VStack(alignment: .leading, spacing: 0) {
                    HStack(spacing: 7) { Text("열린 PR").font(.system(size: 13.5, weight: .semibold)).foregroundStyle(Color.uiInk2); countBadge(r.prs.count) }.padding(.bottom, 4)
                    if r.prs.isEmpty { Text("열린 PR 이 없어요.").font(.system(size: 12.5)).foregroundStyle(Color.uiInk3) }
                    ForEach(r.prs, id: \.number) { p in prRow(p) }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                VStack(alignment: .leading, spacing: 0) {
                    HStack(spacing: 7) { Text("열린 이슈").font(.system(size: 13.5, weight: .semibold)).foregroundStyle(Color.uiInk2); countBadge(r.issues.count) }.padding(.bottom, 4)
                    if r.issues.isEmpty { Text("열린 이슈가 없어요.").font(.system(size: 12.5)).foregroundStyle(Color.uiInk3) }
                    ForEach(r.issues, id: \.number) { i in issueRow(r, i) }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            if let e = r.errors, !e.isEmpty { Text(e.joined(separator: " · ")).font(.system(size: 12)).foregroundStyle(.red) }
        }
    }

    func prRow(_ p: GhPR) -> some View {
        let review = ["APPROVED": "승인됨", "CHANGES_REQUESTED": "고칠 것 요청", "REVIEW_REQUIRED": "리뷰 기다림"]
        return HStack(spacing: 8) {
            Text("#\(p.number)").font(.system(size: 12, weight: .semibold, design: .monospaced)).foregroundStyle(Color.uiInk3).frame(minWidth: 40, alignment: .leading)
            VStack(alignment: .leading, spacing: 2) {
                Button { if let u = URL(string: p.url ?? "") { NSWorkspace.shared.open(u) } } label: { Text(p.title).font(.system(size: 13.5, weight: .semibold)).foregroundStyle(Color.uiInk).lineLimit(1) }.buttonStyle(.plain)
                Text([p.author, p.branch, agoText(p.updated)].compactMap { $0 }.filter { !$0.isEmpty }.joined(separator: " · ")).font(.system(size: 12)).foregroundStyle(Color.uiInk3)
            }
            Spacer(minLength: 4)
            if p.draft == true { smallChip("초안") }
            if let rv = p.review, let t = review[rv] { smallChip(t) }
            if let c = p.checks {
                onPill(c == "pass" ? true : c == "fail" ? false : nil, c == "pass" ? "통과" : c == "fail" ? "실패" : "도는 중")
            }
        }
        .padding(.vertical, 8)
        .overlay(alignment: .top) { Rectangle().fill(Color.uiLine2).frame(height: 1) }
    }

    func issueRow(_ r: GhRepo, _ i: GhIssue) -> some View {
        let key = "\(r.repo)#\(i.number)"
        return HStack(spacing: 8) {
            Text("#\(i.number)").font(.system(size: 12, weight: .semibold, design: .monospaced)).foregroundStyle(Color.uiInk3).frame(minWidth: 40, alignment: .leading)
            VStack(alignment: .leading, spacing: 2) {
                Button { if let u = URL(string: i.url ?? "") { NSWorkspace.shared.open(u) } } label: { Text(i.title).font(.system(size: 13.5, weight: .semibold)).foregroundStyle(Color.uiInk).lineLimit(1) }.buttonStyle(.plain)
                Text([i.author, (i.assignees ?? []).isEmpty ? nil : "맡음 \((i.assignees ?? []).joined(separator: ", "))", agoText(i.updated)].compactMap { $0 }.filter { !$0.isEmpty }.joined(separator: " · ")).font(.system(size: 12)).foregroundStyle(Color.uiInk3)
            }
            Spacer(minLength: 4)
            ForEach((i.labels ?? []).prefix(3), id: \.self) { l in smallChip(l) }
            if let id = m.taken[key] {
                Text("작업 #\(id)").font(.system(size: 12)).foregroundStyle(Color.uiInk3)
            } else {
                Button("작업으로") { Task { await m.take(r, i) } }.controlSize(.small).help("이 이슈를 Tasks 의 남은 일로 가져와요 (GitHub 에는 아무것도 올리지 않아요)")
            }
        }
        .padding(.vertical, 8)
        .overlay(alignment: .top) { Rectangle().fill(Color.uiLine2).frame(height: 1) }
    }
}
