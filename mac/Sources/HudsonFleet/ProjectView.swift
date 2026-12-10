// 프로젝트 화면(#para-N) — 네이티브. 웹 Projects 의 펼친 프로젝트와 같은 내용.
// 머리(영역·상태·기간·남은 일·고치기·숨기기·지우기) · 완료 조건 · 구조도(기능 지도·시스템 구성도·데이터 구조·보안 점검, 고르면 오른쪽 자세히) ·
// 프로젝트 흐름(세션 차례와 이어받음) · 작업 목록.
// 구조도는 서버(/api/project-map)의 마지막 그림과 상자마다 지금 상태. 그리는 동안은 3초마다 다시 읽는다.
import AppKit
import SwiftUI

let mapStatusName = ["done": "끝남", "doing": "하는 중", "todo": "남은 일", "stopped": "멈춤", "none": "기록 없음"]
let taskColName = ["todo": "남은 일", "doing": "하는 중", "review": "확인 대기", "stopped": "멈춤", "done": "끝남", "rejected": "반려"]
let sevName = ["high": "높음", "medium": "보통", "low": "낮음"]

/// 기능 묶음 영역 색 (웹 .mzone.z0~7): 진한 색 · 바탕 · 테두리
let zoneTints: [(Color, Color, Color)] = [
    (.dyn(0x5B7FD6, 0x7C98DE), .dyn(0xF1F5FF, 0x182032), .dyn(0xDBE4FB, 0x22293C)),
    (.dyn(0x3F9C6D, 0x4DB781), .dyn(0xEFFAF4, 0x202F27), .dyn(0xD4EFE0, 0x2D3F35)),
    (.dyn(0xC7902E, 0xD5A349), .dyn(0xFFF8EC, 0x352B19), .dyn(0xF6E5C4, 0x483E2B)),
    (.dyn(0x8A63C9, 0xA181D3), .dyn(0xF6F1FF, 0x211832), .dyn(0xE5DBF8, 0x2C253B)),
    (.dyn(0x2F9AA0, 0x38B8C0), .dyn(0xEEFAFA, 0x203030), .dyn(0xCDECED, 0x304243)),
    (.dyn(0xC75B7A, 0xD17993), .dyn(0xFDF1F5, 0x301C23), .dyn(0xF5D6E0, 0x3E282F)),
    (.dyn(0x66707C, 0x89929E), .dyn(0xF3F4F6, 0x24272B), .dyn(0xDDE0E4, 0x33363B)),
    (.dyn(0x7D8D2F, 0x98AC39), .dyn(0xF7F9EC, 0x2E3122), .dyn(0xE3E9C3, 0x464934)),
]

/// 작업 상태 점 (끝남 채움 · 하는 중 파랑 · 남은 일 빈 원 · 멈춤 회색 · 기록 없음 점선)
@ViewBuilder func mapDot(_ st: String?, size: CGFloat = 8) -> some View {
    switch st ?? "none" {
    case "done": Circle().fill(Color.uiInk).frame(width: size, height: size)
    case "doing": Circle().fill(Color.workC).frame(width: size, height: size)
    case "todo": Circle().strokeBorder(Color.dyn(0x8D9299, 0x6B7077), lineWidth: 1.5).frame(width: size, height: size)
    case "stopped": Circle().fill(Color.dyn(0x8D9299, 0x6B7077)).frame(width: size, height: size)
    default: Circle().strokeBorder(Color.dyn(0xA3A8AF, 0x555A61), style: StrokeStyle(lineWidth: 1.5, dash: [2, 2])).frame(width: size, height: size)
    }
}

func sevPill(_ s: String) -> some View {
    let (bg, ink): (Color, Color) = s == "high" ? (.dyn(0xFEECEC, 0xDC2626, 1, 0.18), .dyn(0xB91C1C, 0xFCA5A5)) : s == "medium" ? (.waitBg, .waitInk) : (.idleBg, .idleInk)
    return Text(sevName[s] ?? s).font(.system(size: 11.5, weight: .semibold)).padding(.horizontal, 7).padding(.vertical, 1).background(bg, in: Capsule()).foregroundStyle(ink)
}

/// 이리저리 누르면 다른 곳으로 가는 작은 알약
func jumpPill(_ t: String, _ action: @escaping () -> Void) -> some View {
    Button(action: action) { Text(t).font(.system(size: 12)).padding(.horizontal, 8).padding(.vertical, 2).background(Color.workBg, in: Capsule()).foregroundStyle(Color.workInk) }
        .buttonStyle(.plain)
}

/// 암호화 정리의 도구 종류: 이름과 색 (설명 페이지와 같은 색)
let cryptoKinds: [String: (String, Color)] = [
    "symmetric": ("대칭 암호", .dyn(0x2449D8, 0x86A0FF)),
    "hash": ("해시", .dyn(0x7A3FD1, 0xB892FF)),
    "public-key": ("공개 키", .dyn(0xA35F00, 0xF0AE4C)),
    "signature": ("서명·확인", .dyn(0xC92F3B, 0xFF7D86)),
    "key-exchange": ("키 교환", .dyn(0x16805A, 0x4FD29B)),
    "kdf": ("비밀번호→열쇠", .dyn(0x565D70, 0xA2AABF)),
    "random": ("무작위 값", .dyn(0x0E7490, 0x67E8F9)),
]

func cryptoChip(_ k: String) -> some View {
    let (name, c) = cryptoKinds[k] ?? (k, Color.uiInk2)
    return HStack(spacing: 4) { Circle().fill(c).frame(width: 7, height: 7); Text(name) }
        .font(.system(size: 11.5)).foregroundStyle(Color.uiInk2)
        .padding(.horizontal, 6).padding(.vertical, 1).overlay(Capsule().strokeBorder(Color.uiLine))
}

func fileChip(_ t: String) -> some View {
    Text(t).font(.system(size: 11.5, design: .monospaced)).lineLimit(1).truncationMode(.middle).padding(.horizontal, 6).padding(.vertical, 2)
        .background(Color.uiChip, in: RoundedRectangle(cornerRadius: 5)).foregroundStyle(Color.uiInk2)
}

// MARK: - 모델

@MainActor final class ProjectModel: ObservableObject {
    @Published var project: [String: Any]?
    @Published var areas: [[String: Any]] = []
    @Published var map: [String: Any]?
    @Published var flow: [String: Any]?
    /// 커밋 기록: {folder, pushes, graph}
    @Published var commits: [String: Any]?
    /// 커밋 기록에서 보는 것: tree 나무 그림 · push 세션이 올린 push
    @Published var commitTab = (pref("hf.commitTab") as? String) == "push" ? "push" : "tree" { didSet { prefs.set(commitTab, forKey: "hf.commitTab") } }
    /// 같은 저장소를 여러 프로젝트가 쓸 때 push 목록: mine 이 프로젝트 것 · all 저장소 전체
    @Published var commitScope = (pref("hf.commitScope") as? String) == "all" ? "all" : "mine" { didSet { prefs.set(commitScope, forKey: "hf.commitScope") } }
    /// 나무 그림 걸러 보기: all 모두 · mine 이 프로젝트 · outside 세션 밖 (안 맞는 줄은 흐리게)
    @Published var treeFilter = (pref("hf.treeFilter") as? String).flatMap { ["all", "mine", "outside"].contains($0) ? $0 : nil } ?? "all" { didSet { prefs.set(treeFilter, forKey: "hf.treeFilter") } }
    @Published var agents: [AgentInfo] = []
    @Published var error: String?
    @Published var toast: String?
    @Published var tab = (pref("hf.mapTab") as? String).flatMap { ["plan", "dev", "erd", "sec"].contains($0) ? $0 : nil } ?? "plan" { didSet { prefs.set(tab, forKey: "hf.mapTab") } }
    @Published var sel: String?
    @Published var model = "sonnet"
    @Published var filter: String?
    @Published var allFlows = false
    @Published var flowSel: String?
    @Published var erdKeys = (pref("hf.erdKeys") as? Bool) ?? false { didSet { prefs.set(erdKeys, forKey: "hf.erdKeys") } }
    @Published var saved: String?
    @Published var showDone = false
    /// 다른 Mac 의 프로젝트면 그 기기 id (모든 요청을 그 Mac 으로)
    var device: String?
    var modelSet = false
    let asker = Asker()
    private var sigs: [String: String] = [:]

    func changed(_ k: String, _ d: Data) -> Bool {
        let s = String(decoding: d, as: UTF8.self)
        if sigs[k] == s { return false }
        sigs[k] = s
        return true
    }

    func load(_ id: Int) async {
        if agents.isEmpty, let a = try? await Server.shared.get("/api/agents", as: [AgentInfo].self, device: device) { agents = a }
        if let d = try? await Server.shared.raw("/api/para", device: device), changed("para", d), let o = try? JSONSerialization.jsonObject(with: d) as? [String: Any] {
            areas = o.list("areas")
            project = o.list("projects").first { $0.int("id") == id }
            if project == nil { error = "그런 프로젝트가 없어요 (지웠거나 숨겼어요)" }
        }
        await loadMap(id)
        if let d = try? await Server.shared.raw("/api/project-flow?id=\(id)", device: device), changed("flow", d), let o = try? JSONSerialization.jsonObject(with: d) as? [String: Any] { flow = o }
        if let d = try? await Server.shared.raw("/api/project-commits?id=\(id)", timeout: 20, device: device), changed("commits", d), let o = try? JSONSerialization.jsonObject(with: d) as? [String: Any] { commits = o }
    }
    func loadMap(_ id: Int) async {
        guard let d = try? await Server.shared.raw("/api/project-map?id=\(id)", timeout: 30, device: device), changed("map", d), let o = try? JSONSerialization.jsonObject(with: d) as? [String: Any] else { return }
        if o["error"] == nil { map = o }
        if !modelSet, let m = o.dict("map")?.str("model") { model = m; modelSet = true }
    }
    var busy: Bool { map?["running"] is [String: Any] || map?.dict("security")?["running"] is [String: Any] || map?.dict("erd")?["running"] is [String: Any] }

    func say(_ t: String) { toast = t; DispatchQueue.main.asyncAfter(deadline: .now() + 4) { [weak self] in if self?.toast == t { self?.toast = nil } } }

    func post(_ path: String, _ body: [String: Any], id: Int) async -> Bool {
        do { try await Server.shared.post(path, body, device: device); sigs = [:]; await load(id); return true } catch { say(error.localizedDescription); return false }
    }

    /// 그리기·점검 시작 (kind: nil 구조도 · erd · security)
    func draw(_ id: Int, kind: String?) async {
        var b: [String: Any] = ["id": id, "model": model]
        if let kind { b["kind"] = kind }
        do { try await Server.shared.post("/api/project-map", b, device: device) } catch { say(error.localizedDescription); return }
        sigs["map"] = nil
        await loadMap(id)
    }

    /// 구조도에 쓸 모델: Claude Code (sonnet·opus·haiku·fable), Codex·Antigravity 는 "codex:모델"·"agy:모델"
    var modelGroups: [(name: String, ok: Bool, opts: [(String, String)])] {
        let claude = agents.first { $0.id == "claude" }
        let cms = (claude?.models ?? []).filter { ["sonnet", "opus", "haiku", "fable"].contains($0.id) }
        var out: [(String, Bool, [(String, String)])] = [("Claude Code", true, (cms.isEmpty ? [AgentModel(id: "sonnet", name: "Sonnet", desc: nil, efforts: nil, default_effort: nil), AgentModel(id: "opus", name: "Opus", desc: nil, efforts: nil, default_effort: nil)] : cms).map { ($0.id, $0.id == "opus" ? "Opus (꼼꼼, 비쌈)" : $0.name) })]
        for aid in ["codex", "agy"] {
            if let x = agents.first(where: { $0.id == aid }), let ms = x.models, !ms.isEmpty { out.append((x.name, x.ok ?? false, ms.map { ("\(aid):\($0.id)", $0.name) })) }
        }
        return out.map { (name: $0.0, ok: $0.1, opts: $0.2) }
    }
    func modelName(_ spec: String?) -> String {
        guard let spec, !spec.isEmpty else { return "Sonnet" }
        for g in modelGroups { for (v, n) in g.opts where v == spec { return g.name == "Claude Code" ? n.replacingOccurrences(of: " (꼼꼼, 비쌈)", with: "") : "\(g.name) \(n)" } }
        let parts = spec.split(separator: ":", maxSplits: 1).map(String.init)
        if parts.count == 2 { return "\(parts[0] == "agy" ? "Antigravity" : parts[0] == "codex" ? "Codex" : parts[0]) \(parts[1])" }
        return spec.prefix(1).uppercased() + spec.dropFirst()
    }

    // 구조도 데이터 꺼내기
    var mm: [String: Any]? { map?.dict("map") }
    var features: [[String: Any]] { (mm?.dict("plan")?.list("groups") ?? []).flatMap { g in g.list("features").map { var f = $0; f["group"] = g.str("name") ?? ""; return f } } }
    var comps: [[String: Any]] { (mm?.dict("dev")?.list("layers") ?? []).flatMap { l in l.list("components").map { var c = $0; c["layer"] = l.str("name") ?? ""; return c } } }
    func status(_ id: String) -> String { (mm?.dict("status")?[id] as? String) ?? "none" }
    func isNew(_ id: String) -> Bool { (mm?["new"] as? [String] ?? []).contains(id) }
    var findings: [[String: Any]] { map?.dict("security")?.dict("check")?.list("findings") ?? [] }

    /// 고르기: tab 이 있으면 그 탭으로 옮겨 가서 고른다
    func pick(_ id: String?, tab t: String? = nil) {
        sel = (sel == id && t == nil) ? nil : id
        if let t { tab = t }
    }
}

// MARK: - 화면

struct ProjectView: View {
    @EnvironmentObject var wb: WB
    let id: Int
    var device: String? = nil
    @StateObject private var m = ProjectModel()

    var body: some View {
        HStack(alignment: .top, spacing: 0) {
            ScrollView {
                VStack(alignment: .leading, spacing: 16) {
                    Button("← Projects") { wb.openWeb(tagDevice("#para", m.device)) }.buttonStyle(.link).font(.system(size: 12.5))
                    if let e = m.error, m.project == nil { Text(e).foregroundStyle(.red).font(.system(size: 13)) }
                    if let p = m.project { header(p) }
                    if m.project != nil {
                        detailSection("구조도") { MapSection(m: m, id: id) }
                        detailSection("프로젝트 흐름") { ProjectFlowView(m: m) }
                        detailSection("커밋 기록") { CommitsView(m: m) }
                        tasksSection
                    } else if m.error == nil { Text("불러오는 중…").font(.system(size: 13)).foregroundStyle(Color.uiInk3) }
                }
                .padding(.horizontal, 22).padding(.vertical, 18)
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            if m.sel != nil {
                Divider()
                MapDetailPanel(m: m).frame(width: 380)
            }
        }
        .background(Color.uiGround)
        .overlay(alignment: .bottom) { if let t = m.toast { Text(t).font(.system(size: 12.5)).padding(.horizontal, 14).padding(.vertical, 8).background(.regularMaterial, in: Capsule()).padding(.bottom, 18) } }
        .asker(m.asker)
        .task(id: id) {
            m.device = device
            await m.load(id)
            // 시험: HF_MAP_TAB=plan|dev|erd|sec, HF_MAP_SEL=<상자 id>
            let env = ProcessInfo.processInfo.environment
            if let t = env["HF_MAP_TAB"] { m.tab = t }
            if let s = env["HF_MAP_SEL"] { m.sel = s }
            while !Task.isCancelled {
                try? await Task.sleep(nanoseconds: (m.busy ? 3 : 20) * 1_000_000_000)
                if m.busy { await m.loadMap(id) } else { await m.load(id) }
            }
        }
        .onExitCommand { if m.sel != nil { m.sel = nil } }
    }

    func body(_ p: [String: Any]) -> [String: Any] {
        ["id": id, "name": p.str("name") ?? "", "done_when": p.str("done_when") ?? "", "area_id": p.int("area_id").map { $0 as Any } ?? NSNull(), "status": p.str("status") ?? "active"]
    }

    @ViewBuilder func header(_ p: [String: Any]) -> some View {
        let tasks = p.list("tasks")
        let todo = tasks.filter { $0.str("status") == "todo" }.count
        let sessions = Set(tasks.compactMap { $0.str("sid") }).count
        HStack(alignment: .firstTextBaseline, spacing: 10) {
            Image(systemName: "folder").foregroundStyle(Color.projInk)
            Text(p.str("name") ?? "").font(.system(size: 22, weight: .bold)).foregroundStyle(Color.uiInk)
            Text("#\(id)").font(.system(size: 12)).foregroundStyle(Color.uiInk3)
            Picker("", selection: Binding(get: { p.int("area_id") ?? 0 }, set: { v in
                var b = body(p); b["area_id"] = v == 0 ? NSNull() : v as Any
                Task { _ = await m.post("/api/project", b, id: id) }
            })) {
                Text("영역 없음").tag(0)
                ForEach(m.areas.indices, id: \.self) { i in
                    let a = m.areas[i]
                    if a.str("archived_at") == nil || a.int("id") == p.int("area_id") { Text(a.str("name") ?? "").tag(a.int("id") ?? 0) }
                }
            }
            .labelsHidden().fixedSize().controlSize(.small)
            Picker("", selection: Binding(get: { p.str("status") ?? "active" }, set: { v in Task { await setStatus(p, v, todo: todo) } })) {
                ForEach(["pending", "active", "done"], id: \.self) { k in Text(projectStatusName[k] ?? k).tag(k) }
            }
            .labelsHidden().fixedSize().controlSize(.small)
            Text([p.str("start"), p.str("end").map { "~ \($0)" }].compactMap { $0 }.joined(separator: " ")).font(.system(size: 12)).foregroundStyle(Color.uiInk3)
            Text("남은 일 \(todo), 세션 \(sessions)개").font(.system(size: 12)).foregroundStyle(Color.uiInk3)
            Spacer(minLength: 6)
            Button("고치기") { Task { await edit(p) } }.controlSize(.small)
            Button("숨기기") {
                Task { if await m.asker.ask("\"\(p.str("name") ?? "")\" 을 숨길까요?", "그 작업이 화면에서 빠지고, 에이전트는 계속 기록합니다.", ok: "숨기기") != nil, await m.post("/api/project", ["id": id, "hidden": true], id: id) { wb.openWeb(tagDevice("#para", m.device)) } }
            }.controlSize(.small)
            Button("지우기") {
                Task { if await m.asker.ask("\"\(p.str("name") ?? "")\" 을 지울까요?", "작업과 남긴 정리는 프로젝트 없음으로 남습니다.", ok: "지우기", danger: true) != nil, await m.post("/api/project", ["id": id, "delete": true], id: id) { wb.openWeb(tagDevice("#para", m.device)) } }
            }.controlSize(.small)
        }
        (Text("완료 조건 ").foregroundColor(Color.uiInk3) + Text(p.str("done_when") ?? "").foregroundColor(Color.uiInk)).font(.system(size: 13))
    }

    func setStatus(_ p: [String: Any], _ v: String, todo: Int) async {
        if v == p.str("status") { return }
        if v == "done", todo > 0, await m.asker.ask("\"\(p.str("name") ?? "")\" 을 끝낼까요?", "남은 일 \(todo)건은 반려(비고: 프로젝트 끝남)로 정리돼요. 다른 프로젝트로 옮길 일이 있으면 취소하고, Tasks 에서 그 작업의 프로젝트를 바꾸세요.", ok: "끝내기") == nil { return }
        var b = body(p); b["status"] = v
        _ = await m.post("/api/project", b, id: id)
    }

    func edit(_ p: [String: Any]) async {
        guard let r = await m.asker.ask("프로젝트 고치기", ok: "저장", fields: [AskField(label: "이름", value: p.str("name") ?? ""), AskField(label: "완료 조건 (한 줄)", value: p.str("done_when") ?? "")]) else { return }
        var b = body(p); b["name"] = r[0]; b["done_when"] = r[1]
        _ = await m.post("/api/project", b, id: id)
    }

    /// 작업 목록: 남은 일·중단은 펼쳐 두고, 완료·반려는 접어 둔다. 줄을 누르면 Tasks 에서 그 작업
    @ViewBuilder var tasksSection: some View {
        let tasks = m.project?.list("tasks") ?? []
        detailSection("작업 \(tasks.count)개") {
            if tasks.isEmpty { Text("아직 이 프로젝트로 기록한 작업이 없어요.").font(.system(size: 12.5)).foregroundStyle(Color.uiInk3) }
            let open = tasks.filter { ["todo", "stopped"].contains($0.str("status") ?? "") }
            let closed = tasks.filter { !["todo", "stopped"].contains($0.str("status") ?? "") }
            VStack(spacing: 0) { ForEach(open.indices, id: \.self) { i in taskRow(open[i]) } }
            if !closed.isEmpty {
                DisclosureGroup("완료·반려 \(closed.count)", isExpanded: $m.showDone) {
                    VStack(spacing: 0) { ForEach(closed.indices, id: \.self) { i in taskRow(closed[i]) } }
                }
                .font(.system(size: 12.5))
            }
        }
    }

    func taskRow(_ t: [String: Any]) -> some View {
        let tid = t.int("id") ?? 0
        return HStack(spacing: 10) {
            Button { wb.openWeb(tagDevice("#task-\(tid)", m.device)) } label: {
                HStack(spacing: 6) {
                    Text(t.str("text") ?? "").font(.system(size: 13)).foregroundStyle(t.str("status") == "todo" || t.str("status") == "stopped" ? Color.uiInk : Color.uiInk2).lineLimit(2).multilineTextAlignment(.leading)
                    Text("#\(tid)\(t.str("tag").map { ", \($0)" } ?? "")").font(.system(size: 11.5)).foregroundStyle(Color.uiInk3)
                    Spacer(minLength: 0)
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain).help("Tasks 에서 보기")
            Picker("", selection: Binding(get: { t.str("status") ?? "todo" }, set: { v in Task { _ = await m.post("/api/task", ["id": tid, "status": v], id: id) } })) {
                ForEach(["todo", "done", "stopped", "rejected"], id: \.self) { k in Text(taskStatusName[k] ?? k).tag(k) }
            }
            .labelsHidden().fixedSize().controlSize(.small)
        }
        .padding(.vertical, 6).padding(.horizontal, 4)
        .overlay(alignment: .bottom) { Rectangle().fill(Color.uiLine2).frame(height: 1) }
    }
}

// MARK: - 구조도 칸

struct MapSection: View {
    @EnvironmentObject var wb: WB
    @ObservedObject var m: ProjectModel
    let id: Int

    var body: some View {
        if let map = m.map { content(map) } else { Text("불러오는 중…").font(.system(size: 12.5)).foregroundStyle(Color.uiInk3) }
    }

    func when(_ s: Double?) -> String { whenSec(s) }

    @ViewBuilder func content(_ map: [String: Any]) -> some View {
        let proj = map.dict("project") ?? [:]
        let folder = proj.str("folder"), eff = proj.str("effective")
        let canRun = folder != nil || eff != nil
        let sec = map.dict("security") ?? [:]
        let erd = map.dict("erd") ?? [:]
        let ed = erd.dict("data")
        let chk = sec.dict("check")
        let running: [String: Any]? = m.tab == "sec" ? sec.dict("running") : m.tab == "erd" ? erd.dict("running") : map.dict("running")
        let failed: [String: Any]? = m.tab == "sec" ? sec.dict("failed") : m.tab == "erd" ? erd.dict("failed") : map.dict("failed")
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 8) {
                Text("코드 폴더").font(.system(size: 12)).foregroundStyle(Color.uiInk3)
                if let f = folder ?? eff { Text(f.replacingOccurrences(of: NSHomeDirectory(), with: "~")).font(.system(size: 12, design: .monospaced)) } else { Text("정하지 않음").font(.system(size: 12)) }
                if folder == nil, eff != nil { Text("(작업한 세션의 폴더를 쓰는 중)").font(.system(size: 11.5)).foregroundStyle(Color.uiInk3) }
                if m.device == nil { Button(folder != nil ? "바꾸기" : "정하기") { Task { await pickRoot(folder ?? eff) } }.controlSize(.small) }
                else { remoteNote }
                Spacer()
                if let s = m.saved {
                    Text("저장함: \(s.replacingOccurrences(of: NSHomeDirectory(), with: "~"))").font(.system(size: 11.5)).foregroundStyle(Color.uiInk3)
                    Button("열기") { Task { do { try await Server.shared.post("/api/project-map/export", ["id": id, "open": true], device: m.device) } catch { m.say(error.localizedDescription) } } }.controlSize(.small)
                }
                if m.mm != nil || !(ed?.list("tables").isEmpty ?? true) {
                    Button("HTML로 저장") { Task { await exportHTML() } }.controlSize(.small)
                        .help("시스템 구성도·데이터 구조·기능을 한 장의 HTML 로 \((folder ?? eff ?? "").replacingOccurrences(of: NSHomeDirectory(), with: "~"))/docs/architecture.html 에 저장해요")
                }
            }
            HStack(spacing: 10) {
                Picker("", selection: Binding(get: { m.tab }, set: { m.tab = $0 })) {
                    Text("기능 지도").tag("plan")
                    Text("시스템 구성도").tag("dev")
                    Text((ed?.list("tables").count ?? 0) > 0 ? "데이터 구조 \(ed?.list("tables").count ?? 0)" : "데이터 구조").tag("erd")
                    Text((chk?.list("findings").count ?? 0) > 0 ? "보안 점검 \(chk?.list("findings").count ?? 0)" : "보안 점검").tag("sec")
                }
                .pickerStyle(.segmented).labelsHidden().fixedSize()
                statusText(map, ed: ed, chk: chk).font(.system(size: 12)).foregroundStyle(Color.uiInk3).lineLimit(1)
                Spacer(minLength: 6)
                Picker("", selection: Binding(get: { m.model }, set: { m.model = $0; m.modelSet = true })) {
                    ForEach(m.modelGroups.indices, id: \.self) { gi in
                        let g = m.modelGroups[gi]
                        Section(g.ok ? g.name : "\(g.name) (설치 안 됨)") { ForEach(g.opts, id: \.0) { o in Text(o.1).tag(o.0) } }
                    }
                }
                .labelsHidden().fixedSize().controlSize(.small).disabled(running != nil)
                actionButton(map, ed: ed, chk: chk, canRun: canRun, running: running != nil)
            }
            if let r = running, let rid = r.int("run_id") {
                Button("진행 기록 보기") { wb.openWeb(tagDevice("#run-\(rid)", m.device)) }.buttonStyle(.link).font(.system(size: 12))
            }
            if let f = failed {
                HStack(spacing: 6) {
                    Text("지난번 \(m.tab == "sec" ? "점검" : "그리기")가 실패했어요: \(f.str("error") ?? "")").font(.system(size: 12.5)).foregroundStyle(Color.dyn(0xB91C1C, 0xFCA5A5))
                    if let rid = f.int("run_id") { Button("진행 기록") { wb.openWeb(tagDevice("#run-\(rid)", m.device)) }.buttonStyle(.link).font(.system(size: 12)) }
                }
            }
            tabBody(map)
        }
    }

    /// 다른 Mac 의 프로젝트: 코드 폴더는 그 Mac 에서 정한다
    var remoteNote: some View {
        HStack(spacing: 3) { Image(systemName: "network").font(.system(size: 9, weight: .semibold)); Text("다른 Mac 의 폴더 — 바꾸기는 그 Mac 에서").font(.system(size: 11.5)) }
            .foregroundStyle(Color.accentColor)
    }

    func statusText(_ map: [String: Any], ed: [String: Any]?, chk: [String: Any]?) -> Text {
        switch m.tab {
        case "erd":
            if map.dict("erd")?.dict("running") != nil { return Text("그리는 중…") }
            guard let ed else { return Text("아직 그리지 않았어요") }
            let n = ed.list("tables").count
            return Text("\(when(ed.num("created_at")))에 그림 · \(m.modelName(ed.str("model"))) · \(n > 0 ? "테이블 \(n)개" : "데이터베이스 없음")")
        case "sec":
            if map.dict("security")?.dict("running") != nil { return Text("점검하는 중…") }
            guard let chk else { return Text("아직 점검하지 않았어요") }
            let fs = chk.list("findings")
            let counts = ["high", "medium", "low"].compactMap { k -> String? in let n = fs.filter { $0.str("severity") == k }.count; return n > 0 ? "\(sevName[k] ?? k) \(n)" : nil }
            return Text("\(when(chk.num("created_at")))에 점검 · \(chk.str("model") == "opus" ? "Opus" : "Sonnet") · \(fs.isEmpty ? "찾은 문제 없음" : counts.joined(separator: " · "))")
        default:
            if map.dict("running") != nil { return Text("그리는 중…") }
            guard let mm = m.mm else { return Text("아직 그리지 않았어요") }
            let since = mm.int("since") ?? 0
            return Text("\(when(mm.num("created_at")))에 그림 · \(m.modelName(mm.str("model")))\(since > 0 ? " · 그 뒤로 바뀐 작업 \(since)개" : "")")
        }
    }

    @ViewBuilder func actionButton(_ map: [String: Any], ed: [String: Any]?, chk: [String: Any]?, canRun: Bool, running: Bool) -> some View {
        let (label, kind): (String, String?) = switch m.tab {
        case "erd": (running ? "그리는 중…" : ed != nil ? "다시 그리기" : "데이터 구조 그리기", "erd")
        case "sec": (running ? "점검하는 중…" : chk != nil ? "다시 점검" : "보안 점검", "security")
        default: (running ? "그리는 중…" : m.mm != nil ? "다시 그리기" : "구조도 그리기", nil)
        }
        Button(label) { Task { await m.draw(id, kind: kind) } }
            .buttonStyle(.borderedProminent).controlSize(.small)
            .disabled(running || !canRun).help(canRun ? "" : "코드 폴더를 먼저 정해 주세요")
    }

    @ViewBuilder func tabBody(_ map: [String: Any]) -> some View {
        switch m.tab {
        case "sec": SecurityView(m: m, id: id)
        case "erd": ErdView(m: m)
        default:
            if let mm = m.mm {
                if m.tab == "plan" { PlanMapView(m: m) } else { SysDiagramView(m: m) }
                let gone = mm["gone"] as? [String] ?? []
                if !gone.isEmpty { Text("지난 그림에서 빠진 것: \(gone.joined(separator: ", "))").font(.system(size: 12)).foregroundStyle(Color.uiInk3) }
            } else {
                Text("[구조도 그리기]를 누르면 Claude 가 코드 폴더를 읽고(고치지 않아요) 이 프로젝트의 작업 기록과 함께 기능 지도와 시스템 구성도를 그려요. 그릴 때마다 Claude 를 한 번 써요.")
                    .font(.system(size: 12.5)).foregroundStyle(Color.uiInk3).fixedSize(horizontal: false, vertical: true)
            }
        }
    }

    func pickRoot(_ start: String?) async {
        let panel = NSOpenPanel()
        panel.canChooseDirectories = true; panel.canChooseFiles = false; panel.allowsMultipleSelection = false
        panel.message = "이 프로젝트의 코드가 있는 폴더"
        if let s = start { panel.directoryURL = URL(fileURLWithPath: (s as NSString).expandingTildeInPath) }
        guard panel.runModal() == .OK, let u = panel.url else { return }
        if await m.post("/api/project", ["id": id, "folder": u.path], id: id) { m.say("코드 폴더를 바꿨어요") }
    }

    /// HTML 로 저장: 웹 화면과 같은 문서를 만들기 위해, 보이지 않는 웹 화면에서 그 그림을 만들어 저장한다
    func exportHTML() async {
        do {
            let path = try await MapExporter.shared.export(id, device: m.device)
            m.saved = path
            m.say("HTML 로 저장했어요: \(path.replacingOccurrences(of: NSHomeDirectory(), with: "~"))")
        } catch {
            let msg = error.localizedDescription
            if msg.contains("이미 있어요") {
                if await m.asker.ask("docs/architecture.html 이 이미 있어요", "이 앱이 만든 문서가 아니에요 (직접 만든 파일 같아요). 덮어쓸까요?", ok: "덮어쓰기", danger: true) != nil {
                    if let p = try? await MapExporter.shared.export(id, force: true, device: m.device) { m.saved = p; m.say("HTML 로 저장했어요") }
                }
            } else { m.say(msg) }
        }
    }
}

// MARK: - 기능 지도

/// 12칸 격자에서 기능 수로 영역 폭을 정하고, 줄 끝이 비지 않게 남는 칸을 기능이 많은 영역부터 나눠 준다
func zoneSpans(_ counts: [Int]) -> [Int] {
    var spans = counts.map { $0 >= 7 ? 8 : $0 >= 5 ? 6 : $0 >= 3 ? 4 : 3 }
    var rows: [[Int]] = []
    var row: [Int] = []
    var sum = 0
    for (i, w) in spans.enumerated() {
        if sum + w > 12, !row.isEmpty { rows.append(row); row = []; sum = 0 }
        row.append(i); sum += w
    }
    if !row.isEmpty { rows.append(row) }
    for r in rows {
        var left = 12 - r.reduce(0) { $0 + spans[$1] }
        let byMany = r.sorted { counts[$0] > counts[$1] }
        var k = 0
        while left > 0 { spans[byMany[k]] += 1; k = (k + 1) % byMany.count; left -= 1 }
    }
    return spans
}

struct PlanMapView: View {
    @ObservedObject var m: ProjectModel
    let order = ["done", "doing", "todo", "stopped", "none"]

    var body: some View {
        let mm = m.mm ?? [:]
        let groups = mm.dict("plan")?.list("groups") ?? []
        let all = groups.flatMap { $0.list("features") }
        let count = { (k: String) in all.filter { m.status($0.str("id") ?? "") == k }.count }
        let filt = m.filter.flatMap { count($0) > 0 ? $0 : nil }
        let flows = m.features.filter { $0.dict("flow") != nil }
        VStack(alignment: .leading, spacing: 12) {
            HStack(alignment: .top) {
                if let s = mm.dict("plan")?.str("summary") { Text(s).font(.system(size: 13)).foregroundStyle(Color.uiInk2).fixedSize(horizontal: false, vertical: true) }
                Spacer()
                if !flows.isEmpty { Button(m.allFlows ? "모아 보기 닫기" : "플로우차트 모아 보기 \(flows.count)") { m.allFlows.toggle() }.controlSize(.small) }
            }
            HStack(spacing: 12) {
                Text("기능 \(all.count)").font(.system(size: 14, weight: .bold))
                GeometryReader { g in
                    HStack(spacing: 2) {
                        ForEach(order.filter { count($0) > 0 }, id: \.self) { k in
                            Rectangle().fill(barColor(k)).frame(width: max(2, g.size.width * CGFloat(count(k)) / CGFloat(max(all.count, 1)) - 2))
                        }
                    }
                    .clipShape(Capsule())
                }
                .frame(height: 8).frame(maxWidth: 360)
                ForEach(order.filter { count($0) > 0 }, id: \.self) { k in
                    Button { m.filter = filt == k ? nil : k } label: {
                        HStack(spacing: 5) { mapDot(k); Text(mapStatusName[k] ?? k).font(.system(size: 12)); Text("\(count(k))").font(.system(size: 12, weight: .bold)) }
                            .padding(.horizontal, 8).padding(.vertical, 3)
                            .background(filt == k ? Color.uiChip : Color.clear, in: Capsule())
                            .overlay(Capsule().strokeBorder(Color.uiLine))
                    }
                    .buttonStyle(.plain).help(filt == k ? "모두 보기" : "\(mapStatusName[k] ?? k)만 도드라지게")
                }
            }
            zonesGrid(groups, filt: filt)
            if m.allFlows {
                ForEach(flows.indices, id: \.self) { i in
                    let f = flows[i]
                    uiCard {
                        HStack(spacing: 6) {
                            mapDot(m.status(f.str("id") ?? ""))
                            Text(f.str("name") ?? "").font(.system(size: 13.5, weight: .semibold))
                            Text(f.str("group") ?? "").font(.system(size: 12)).foregroundStyle(Color.uiInk3)
                            if let d = f.str("desc") { Text("· \(d)").font(.system(size: 12)).foregroundStyle(Color.uiInk3).lineLimit(1) }
                        }
                        if let fl = f.dict("flow") { FlowChartView(m: m, flow: fl) }
                    }
                }
            }
        }
    }

    func barColor(_ k: String) -> Color {
        switch k {
        case "done": return .uiInk
        case "doing": return .workC
        case "todo": return .dyn(0xC4C8CE, 0x363A41)
        case "stopped": return .dyn(0x8D9299, 0x6B7077)
        default: return .dyn(0xB8BCC2, 0x42464C).opacity(0.5)
        }
    }

    /// 영역을 12칸 격자의 줄로 나눠 놓는다 (같은 줄은 폭 비율대로, 높이는 그 줄에서 가장 긴 영역에 맞춤)
    func zonesGrid(_ groups: [[String: Any]], filt: String?) -> some View {
        let spans = zoneSpans(groups.map { $0.list("features").count })
        var rows: [[Int]] = []
        var row: [Int] = []
        var sum = 0
        for (i, w) in spans.enumerated() {
            if sum + w > 12, !row.isEmpty { rows.append(row); row = []; sum = 0 }
            row.append(i); sum += w
        }
        if !row.isEmpty { rows.append(row) }
        return VStack(alignment: .leading, spacing: 10) {
            ForEach(rows.indices, id: \.self) { ri in
                SpanRow(spans: rows[ri].map { spans[$0] }) {
                    ForEach(rows[ri], id: \.self) { gi in zone(groups[gi], gi, filt: filt) }
                }
            }
        }
    }

    func zone(_ g: [String: Any], _ gi: Int, filt: String?) -> some View {
        let tint = zoneTints[gi % zoneTints.count]
        let fs = g.list("features")
        let done = fs.filter { m.status($0.str("id") ?? "") == "done" }.count
        let selComp = m.comps.first { $0.str("id") == m.sel }
        return VStack(alignment: .leading, spacing: 8) {
            HStack(alignment: .firstTextBaseline, spacing: 6) {
                Text(g.str("name") ?? "").font(.system(size: 15, weight: .bold)).foregroundStyle(Color.uiInk)
                if m.isNew(g.str("id") ?? "") { newTag }
                Spacer()
                Text("\(done)/\(fs.count)").font(.system(size: 12, weight: .semibold)).padding(.horizontal, 8).padding(.vertical, 1).background(Color.uiPanel, in: Capsule()).foregroundStyle(Color.uiInk2)
            }
            if let d = g.str("desc") { Text(d).font(.system(size: 12.5)).foregroundStyle(Color.uiInk2).lineLimit(2) }
            LazyVGrid(columns: [GridItem(.adaptive(minimum: 132), spacing: 8)], alignment: .leading, spacing: 8) {
                ForEach(fs.indices, id: \.self) { i in tile(fs[i], filt: filt, rel: (selComp?.strs("features") ?? []).contains(fs[i].str("id") ?? "")) }
            }
        }
        .padding(12)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .background(tint.1, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 14, style: .continuous).strokeBorder(tint.2))
        .overlay(alignment: .top) { Rectangle().fill(tint.0).frame(height: 3).clipShape(RoundedRectangle(cornerRadius: 2)).padding(.horizontal, 14) }
    }

    var newTag: some View { Text("새로").font(.system(size: 10.5, weight: .bold)).padding(.horizontal, 5).padding(.vertical, 1).background(Color.waitBg, in: Capsule()).foregroundStyle(Color.waitInk) }

    func tile(_ f: [String: Any], filt: String?, rel: Bool) -> some View {
        let fid = f.str("id") ?? ""
        let st = m.status(fid)
        let on = m.sel == fid
        let n = f.strs("tasks").count + ((f["tasks"] as? [Int])?.count ?? 0)
        let (bg, border, dash, width): (Color, Color, [CGFloat], CGFloat) = switch st {
        case "doing": (.dyn(0xF2F6FF, 0x182032), .workC, [], 1.5)
        case "todo": (Color.uiPanel.opacity(0.55), .dyn(0x9AA0A8, 0x5C626A), [4, 3], 1.5)
        case "stopped": (.dyn(0xECEEF0, 0x292D30), .dyn(0xD5D8DC, 0x393C40), [], 1)
        case "none": (Color.uiPanel.opacity(0.7), .dyn(0xB8BCC2, 0x42464C), [1.5, 2.5], 1.5)
        default: (Color.uiPanel, .dyn(0xD5D8DC, 0x393C40), [], 1)
        }
        return Button { m.pick(fid) } label: {
            VStack(alignment: .leading, spacing: 4) {
                HStack(alignment: .top, spacing: 6) {
                    mapDot(st).padding(.top, 4)
                    Text(f.str("name") ?? "").font(.system(size: 13, weight: .semibold)).foregroundStyle(st == "none" ? Color.uiInk2 : Color.uiInk).multilineTextAlignment(.leading).lineLimit(2)
                }
                HStack(spacing: 4) {
                    Text(n > 0 ? "작업 \(n)" : "작업 기록 없음").font(.system(size: 11.5)).foregroundStyle(Color.uiInk3)
                    if m.isNew(fid) { newTag }
                }
            }
            .padding(.horizontal, 10).padding(.vertical, 8)
            .frame(maxWidth: .infinity, minHeight: 58, alignment: .topLeading)
            .background(bg, in: RoundedRectangle(cornerRadius: 10, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).strokeBorder(on ? Color.uiInk : rel ? Color.workC : border, style: StrokeStyle(lineWidth: on || rel ? 2 : width, dash: on || rel ? [] : dash)))
            .opacity(filt != nil && st != filt ? 0.3 : 1)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .help([f.str("desc"), mapStatusName[st]].compactMap { $0 }.joined(separator: " · "))
    }
}

// MARK: - 플로우차트 (세로: 시작 → 단계 → 결과, 갈림길은 옆으로)

struct FlowChartView: View {
    @ObservedObject var m: ProjectModel
    let flow: [String: Any]

    var body: some View {
        let steps = flow.list("steps")
        VStack(alignment: .leading, spacing: 0) {
            term("시작", flow.str("trigger") ?? "—", end: false)
            ForEach(steps.indices, id: \.self) { i in
                arrow
                step(steps[i], i)
                if let b = steps[i].str("branch") { branch(b) }
            }
            arrow
            term("결과", (flow["outputs"] as? [String] ?? []).joined(separator: " · ").nilIfEmpty ?? "—", end: true)
        }
    }

    var arrow: some View {
        VStack(spacing: 0) {
            Rectangle().fill(Color.uiInk3.opacity(0.6)).frame(width: 1.5, height: 12)
            Image(systemName: "arrowtriangle.down.fill").font(.system(size: 7)).foregroundStyle(Color.uiInk3.opacity(0.8))
        }
        .frame(width: 30)
        .padding(.leading, 14)
    }

    func term(_ k: String, _ v: String, end: Bool) -> some View {
        HStack(spacing: 8) {
            Text(k).font(.system(size: 12, weight: .bold))
            Text(v).font(.system(size: 12.5)).fixedSize(horizontal: false, vertical: true)
        }
        .padding(.horizontal, 14).padding(.vertical, 7)
        .background(end ? Color.dyn(0xE9F7EE, 0x16A34A, 1, 0.14) : Color.uiChip, in: Capsule())
    }

    func step(_ st: [String: Any], _ i: Int) -> some View {
        let c = m.comps.first { $0.str("id") == st.str("comp") }
        return HStack(alignment: .top, spacing: 10) {
            HStack(alignment: .top, spacing: 8) {
                Text("\(i + 1)").font(.system(size: 11, weight: .bold)).frame(width: 20, height: 20).background(Color.uiInk, in: Circle()).foregroundStyle(Color.uiGround)
                VStack(alignment: .leading, spacing: 2) {
                    Text(st.str("title") ?? "").font(.system(size: 13, weight: .semibold))
                    if let d = st.str("detail") { Text(d).font(.system(size: 12)).foregroundStyle(Color.uiInk3).fixedSize(horizontal: false, vertical: true) }
                }
            }
            .padding(10)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(Color.uiPanel, in: RoundedRectangle(cornerRadius: 10, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).strokeBorder(Color.uiLine))
            if let c { jumpPill(c.str("name") ?? "") { m.pick(c.str("id"), tab: "dev") }.help("시스템 구성도에서 보기") }
        }
    }

    func branch(_ b: String) -> some View {
        let parts = b.components(separatedBy: "→").flatMap { $0.components(separatedBy: "->") }.map { $0.trimmingCharacters(in: .whitespaces) }
        return HStack(spacing: 6) {
            Image(systemName: "diamond").font(.system(size: 10)).foregroundStyle(Color.waitInk)
            Text(parts.first ?? b).font(.system(size: 12))
            if parts.count > 1 { Text("→").foregroundStyle(Color.uiInk3); Text(parts[1]).font(.system(size: 12, weight: .medium)).foregroundStyle(Color.waitInk) }
        }
        .padding(.leading, 40).padding(.top, 4)
    }
}


// MARK: - 오른쪽 자세히

struct MapDetailPanel: View {
    @EnvironmentObject var wb: WB
    @ObservedObject var m: ProjectModel

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 10) {
                if m.tab == "erd" { ErdDetail(m: m) } else { featureOrComp }
            }
            .padding(16)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .background(Color.uiPanel)
    }

    func head(_ title: String, sub: String, st: String?) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 6) {
            if let st { mapDot(st) }
            Text(title).font(.system(size: 15, weight: .bold)).foregroundStyle(Color.uiInk)
            Spacer()
            Button("닫기") { m.sel = nil }.controlSize(.small).keyboardShortcut(.cancelAction)
        }
        .overlay(alignment: .bottomLeading) { EmptyView() }
    }

    func h4(_ t: String) -> some View { Text(t).font(.system(size: 12.5, weight: .semibold)).foregroundStyle(Color.uiInk2).padding(.top, 6) }

    @ViewBuilder var featureOrComp: some View {
        let f = m.features.first { $0.str("id") == m.sel }
        let c = m.comps.first { $0.str("id") == m.sel }
        if let it = f ?? c, let mm = m.mm {
            let iid = it.str("id") ?? ""
            let st = m.status(iid)
            head(it.str("name") ?? "", sub: "", st: st)
            Text(f != nil ? "기능 · \(f?.str("group") ?? "")" : "구성요소 · \(c?.str("layer") ?? "")\(c?.str("tech").map { " · \($0)" } ?? "") · \(mapStatusName[st] ?? "")")
                .font(.system(size: 12)).foregroundStyle(Color.uiInk3)
            if let d = it.str("desc") { Text(d).font(.system(size: 13)).fixedSize(horizontal: false, vertical: true) }
            if let f {
                h4("흐름")
                if let fl = f.dict("flow") { FlowChartView(m: m, flow: fl) }
                else { Text("플로우차트가 없어요 (아직 코드가 없는 기능이거나, 플로우차트를 넣기 전에 그린 그림이에요. [다시 그리기]를 누르면 생겨요).").font(.system(size: 12)).foregroundStyle(Color.uiInk3).fixedSize(horizontal: false, vertical: true) }
            }
            h4("작업")
            let tids: [String] = (it["tasks"] as? [Int])?.map(String.init) ?? it.strs("tasks")
            if tids.isEmpty { Text("연결된 작업이 없어요 (코드에만 있거나 기록 전에 만든 것).").font(.system(size: 12)).foregroundStyle(Color.uiInk3) }
            ForEach(tids, id: \.self) { t in
                let info = mm.dict("tasks")?.dict(t) ?? [:]
                Button { wb.openWeb(tagDevice("#task-\(t)", m.device)) } label: {
                    HStack(alignment: .firstTextBaseline, spacing: 6) {
                        smallChip(taskColName[info.str("col") ?? "done"] ?? "—")
                        Text("#\(t)").font(.system(size: 12, weight: .bold)).foregroundStyle(Color.tasksC)
                        Text(info.str("text") ?? "").font(.system(size: 12)).foregroundStyle(Color.uiInk).lineLimit(2).multilineTextAlignment(.leading)
                    }
                }
                .buttonStyle(.plain)
            }
            let files = it.strs("files")
            if !files.isEmpty { h4("파일"); FlowLayout(spacing: 4) { ForEach(files, id: \.self) { fileChip($0) } } }
            let rel: [[String: Any]] = f != nil ? m.comps.filter { $0.strs("features").contains(iid) } : (c?.strs("features") ?? []).compactMap { fid in m.features.first { $0.str("id") == fid } }
            if !rel.isEmpty {
                h4(f != nil ? "맡은 구성요소" : "맡은 기능")
                FlowLayout(spacing: 4) { ForEach(rel.indices, id: \.self) { i in jumpPill(rel[i].str("name") ?? "") { m.pick(rel[i].str("id"), tab: f != nil ? "dev" : "plan") } } }
            }
            if c != nil {
                let iss = m.findings.filter { $0.str("comp") == iid }
                if !iss.isEmpty {
                    h4("보안 점검")
                    ForEach(iss.indices, id: \.self) { i in HStack(spacing: 6) { sevPill(iss[i].str("severity") ?? ""); Text(iss[i].str("title") ?? "").font(.system(size: 12.5)) } }
                }
                let links = (mm.dict("dev")?.list("links") ?? []).filter { $0.str("from") == iid || $0.str("to") == iid }
                if !links.isEmpty {
                    h4("연결")
                    ForEach(links.indices, id: \.self) { i in
                        let k = links[i]
                        let out = k.str("from") == iid
                        let other = out ? k.str("to") : k.str("from")
                        let name = m.features.first { $0.str("id") == other }?.str("name") ?? m.comps.first { $0.str("id") == other }?.str("name") ?? other ?? ""
                        (Text(out ? "→ \(name)" : "← \(name)") + Text(k.str("label").map { "  \($0)" } ?? "").foregroundColor(Color.uiInk3)).font(.system(size: 12.5))
                    }
                }
            }
        } else {
            Text("고른 것이 그림에 없어요.").font(.system(size: 12.5)).foregroundStyle(Color.uiInk3)
            Button("닫기") { m.sel = nil }.controlSize(.small)
        }
    }
}

// MARK: - 보안 점검

struct SecurityView: View {
    @EnvironmentObject var wb: WB
    @ObservedObject var m: ProjectModel
    let id: Int

    var body: some View {
        if let chk = m.map?.dict("security")?.dict("check") {
            VStack(alignment: .leading, spacing: 10) {
                // 맨 위: 암호화 정리 (문제가 아니라 지금 모습)
                if let cr = chk.dict("crypto"), !(cr.str("summary") ?? "").isEmpty || !cr.list("uses").isEmpty { cryptoCard(cr) }
                if let s = chk.str("summary") { Text(s).font(.system(size: 13)).foregroundStyle(Color.uiInk2).fixedSize(horizontal: false, vertical: true) }
                let checked = chk["checked"] as? [String] ?? []
                if !checked.isEmpty { Text("살펴본 것: \(checked.joined(separator: " · "))").font(.system(size: 12)).foregroundStyle(Color.uiInk3) }
                let fs = chk.list("findings")
                if fs.isEmpty { Text("찾은 문제가 없어요.").font(.system(size: 13, weight: .semibold)).foregroundStyle(Color.dyn(0x15803D, 0x86EFAC)) }
                ForEach(fs.indices, id: \.self) { i in finding(fs[i], check: chk.int("id") ?? 0) }
                Text("자동 점검이라 놓친 것이 있을 수 있어요. 돈·개인 정보가 오가는 곳은 사람이 한 번 더 봐 주세요.").font(.system(size: 12)).foregroundStyle(Color.uiInk3)
            }
        } else {
            Text("[보안 점검]을 누르면 Claude 가 코드 폴더를 읽고(고치지 않아요) 비밀 값 노출, 권한 검사 빠짐, 입력 검사, 외부 명령·파일, 네트워크 노출 같은 문제를 근거 파일과 함께 찾아요. 결과 맨 위에는 이 프로젝트가 암호·서명·열쇠를 어디에 어떻게 쓰는지 정리해 보여 줘요. 구조도를 먼저 그려 두면 문제를 구성요소에 이어 보여 줘요. 점검할 때마다 Claude 를 한 번 써요.")
                .font(.system(size: 12.5)).foregroundStyle(Color.uiInk3).fixedSize(horizontal: false, vertical: true)
        }
    }

    /// 암호화 정리: 한두 줄 요약, 쓰는 곳마다(무엇을 지키나·방식·도구 종류·근거), 알아 둘 것
    func cryptoCard(_ cr: [String: Any]) -> some View {
        let uses = cr.list("uses")
        let notes = cr.strs("notes")
        return VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 6) {
                Image(systemName: "lock.shield").foregroundStyle(Color.uiInk2)
                Text("암호화 정리").font(.system(size: 13.5, weight: .semibold))
                Text("문제가 아니라 지금 모습").font(.system(size: 11.5)).foregroundStyle(Color.uiInk3)
            }
            if let s = cr.str("summary"), !s.isEmpty { Text(s).font(.system(size: 13)).fixedSize(horizontal: false, vertical: true) }
            ForEach(uses.indices, id: \.self) { i in
                let u = uses[i]
                VStack(alignment: .leading, spacing: 3) {
                    HStack(alignment: .firstTextBaseline, spacing: 8) {
                        Text(u.str("place") ?? "").font(.system(size: 13, weight: .semibold))
                        FlowLayout(spacing: 4) { ForEach(u.strs("kinds"), id: \.self) { cryptoChip($0) } }
                    }
                    if let p = u.str("protects"), !p.isEmpty { Text(p).font(.system(size: 12.5)).foregroundStyle(Color.uiInk2).fixedSize(horizontal: false, vertical: true) }
                    if let h = u.str("how"), !h.isEmpty { Text(h).font(.system(size: 12, design: .monospaced)).textSelection(.enabled).fixedSize(horizontal: false, vertical: true) }
                    let fs = u.strs("files")
                    if !fs.isEmpty { FlowLayout(spacing: 4) { ForEach(fs, id: \.self) { fileChip($0) } } }
                }
                .padding(.top, 6)
                .frame(maxWidth: .infinity, alignment: .leading)
                .overlay(alignment: .top) { Rectangle().fill(Color.uiLine).frame(height: 1) }
            }
            if !notes.isEmpty {
                VStack(alignment: .leading, spacing: 3) {
                    ForEach(notes, id: \.self) { n in
                        HStack(alignment: .firstTextBaseline, spacing: 6) { Text("·"); Text(n).fixedSize(horizontal: false, vertical: true) }
                    }
                }
                .font(.system(size: 12)).foregroundStyle(Color.uiInk2).padding(.top, 4)
            }
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color.uiPanel, in: RoundedRectangle(cornerRadius: 10, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).strokeBorder(Color.uiLine))
    }

    func finding(_ f: [String: Any], check: Int) -> some View {
        let sev = f.str("severity") ?? "low"
        let c = m.comps.first { $0.str("id") == f.str("comp") }
        let edge: Color = sev == "high" ? .dyn(0xDC2626, 0xF87171) : sev == "medium" ? .waitC : .idleC
        return VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 8) {
                sevPill(sev)
                Text(f.str("title") ?? "").font(.system(size: 13.5, weight: .semibold))
                if let cat = f.str("category") { Text(cat).font(.system(size: 12)).foregroundStyle(Color.uiInk3) }
                if let c { jumpPill(c.str("name") ?? "") { m.pick(c.str("id"), tab: "dev") }.help("시스템 구성도에서 보기") }
            }
            if let w = f.str("why") { Text(w).font(.system(size: 12.5)).fixedSize(horizontal: false, vertical: true) }
            if let fx = f.str("fix") { (Text("고치는 법 ").bold() + Text(fx)).font(.system(size: 12.5)).fixedSize(horizontal: false, vertical: true) }
            HStack(alignment: .bottom) {
                FlowLayout(spacing: 4) { ForEach(f.strs("files"), id: \.self) { fileChip($0) } }
                Spacer()
                if let t = f.int("task") { Button("남은 일 #\(t) 보기") { wb.openWeb(tagDevice("#task-\(t)", m.device)) }.controlSize(.small) }
                else { Button("남은 일로 남기기") { Task { await toTask(check, f.str("id") ?? "") } }.controlSize(.small) }
            }
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color.uiPanel, in: RoundedRectangle(cornerRadius: 10, style: .continuous))
        .overlay(alignment: .leading) { Rectangle().fill(edge).frame(width: 3) }
        .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).strokeBorder(Color.uiLine))
    }

    func toTask(_ check: Int, _ finding: String) async {
        do {
            let r = try await Server.shared.post("/api/project-map/task", ["id": id, "check": check, "finding": finding], device: m.device)
            m.say("남은 일 #\(r["task"] as? Int ?? 0) 로 남겼어요 (Tasks 에서 맡기거나 세션에 요청할 수 있어요)")
            await m.loadMap(id)
        } catch { m.say(error.localizedDescription) }
    }
}

// MARK: - 프로젝트 흐름 (세션 차례: 이어받음 · /clear·/resume · 시간 순서)

struct ProjectFlowView: View {
    @EnvironmentObject var wb: WB
    @ObservedObject var m: ProjectModel
    let W: CGFloat = 210, H: CGFloat = 84, GX: CGFloat = 70, P: CGFloat = 24, ARC: CGFloat = 34

    var body: some View {
        let ss = m.flow?.list("sessions") ?? []
        let edges = m.flow?.list("edges") ?? []
        if m.flow == nil { Text("불러오는 중…").font(.system(size: 12.5)).foregroundStyle(Color.uiInk3) }
        else if ss.isEmpty { Text("이 프로젝트로 기록한 세션이 아직 없어요.").font(.system(size: 12.5)).foregroundStyle(Color.uiInk3) }
        else {
            let idx = Dictionary(ss.enumerated().map { ($1.str("sid") ?? "", $0) }, uniquingKeysWith: { a, _ in a })
            let longest = edges.reduce(1) { mx, e in max(mx, abs((idx[e.str("to") ?? ""] ?? 0) - (idx[e.str("from") ?? ""] ?? 0))) }
            let top = P + (longest > 1 ? ARC + 18 : 18)
            let width = P * 2 + CGFloat(ss.count) * W + CGFloat(ss.count - 1) * GX
            let height = top + H + P
            VStack(alignment: .leading, spacing: 8) {
                ScrollView(.horizontal) {
                    ZStack(alignment: .topLeading) {
                        ForEach(["handoff", "switched", "next"], id: \.self) { kind in
                            let segs = edges.filter { ($0.str("kind") ?? "next") == kind || (kind == "next" && !["handoff", "switched"].contains($0.str("kind") ?? "")) }
                            ProjectFlowEdges(segs: segs.compactMap { e in geo(e, idx: idx, top: top) }).stroke(edgeColor(kind), style: StrokeStyle(lineWidth: kind == "next" ? 1.3 : 1.8, dash: kind == "next" ? [4, 4] : []))
                        }
                        ForEach(edges.indices, id: \.self) { i in
                            if let l = edges[i].str("label"), let g = geo(edges[i], idx: idx, top: top) {
                                Text(l).font(.system(size: 11)).foregroundStyle(edgeColor(edges[i].str("kind") ?? "next")).position(x: g.label.x, y: g.label.y)
                            }
                        }
                        ForEach(ss.indices, id: \.self) { i in node(ss[i]).frame(width: W, height: H).position(x: P + CGFloat(i) * (W + GX) + W / 2, y: top + H / 2) }
                    }
                    .frame(width: width, height: height, alignment: .topLeading)
                }
                HStack(spacing: 14) {
                    legend("— 남은 일을 이어받음", edgeColor("handoff"))
                    legend("— /clear·/resume 으로 이어짐", edgeColor("switched"))
                    legend("- - 시간 순서", edgeColor("next"))
                }
                if let s = m.flowSel, let picked = ss.first(where: { $0.str("sid") == s }) { pickedTasks(picked) }
            }
        }
    }

    func legend(_ t: String, _ c: Color) -> some View { Text(t).font(.system(size: 11.5)).foregroundStyle(c) }

    func edgeColor(_ k: String) -> Color { k == "handoff" ? Color.uiInk : k == "switched" ? Color.workC : Color.uiInk3.opacity(0.7) }

    struct Geo { let path: (CGPoint, CGPoint, CGPoint?, CGPoint?); let label: CGPoint }

    func geo(_ e: [String: Any], idx: [String: Int], top: CGFloat) -> Geo? {
        guard let a = idx[e.str("from") ?? ""], let b = idx[e.str("to") ?? ""], a != b else { return nil }
        let x = { (i: Int) in P + CGFloat(i) * (W + GX) }
        if abs(b - a) == 1, b > a {
            let y = top + H / 2
            return Geo(path: (CGPoint(x: x(a) + W, y: y), CGPoint(x: x(b) - 3, y: y), nil, nil), label: CGPoint(x: (x(a) + W + x(b)) / 2, y: y - 8))
        }
        let x1 = x(a) + W / 2, x2 = x(b) + W / 2, y = top - 2
        let lift = min(ARC + 10, 18 + CGFloat(abs(b - a)) * 10)
        return Geo(path: (CGPoint(x: x1, y: y), CGPoint(x: x2, y: y - 2), CGPoint(x: x1, y: y - lift), CGPoint(x: x2, y: y - lift)), label: CGPoint(x: (x1 + x2) / 2, y: y - lift + 4))
    }

    func node(_ n: [String: Any]) -> some View {
        let sid = n.str("sid") ?? ""
        let on = m.flowSel == sid
        let st = n.str("status")
        let stName = ["work": "일하는 중", "wait": "나를 기다림", "idle": "쉬는 중"][st ?? ""]
        let first = String((n.str("first") ?? "").dropFirst(5).prefix(5)).replacingOccurrences(of: "-", with: "/")
        return Button { m.flowSel = on ? nil : sid } label: {
            VStack(alignment: .leading, spacing: 3) {
                Text(n.str("name") ?? n.str("title") ?? String(sid.prefix(8))).font(.system(size: 13, weight: .semibold)).foregroundStyle(Color.uiInk).lineLimit(1)
                Text("\(first)\(stName.map { ", \($0)" } ?? "")").font(.system(size: 11.5)).foregroundStyle(Color.uiInk3)
                Text("완료 \(n.int("done") ?? 0)\((n.int("todo") ?? 0) > 0 ? ", 남은 일 \(n.int("todo") ?? 0)" : "")\((n.int("stopped") ?? 0) > 0 ? ", 중단 \(n.int("stopped") ?? 0)" : "")").font(.system(size: 11.5)).foregroundStyle(Color.uiInk2)
            }
            .padding(10)
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            .background(Color.uiPanel, in: RoundedRectangle(cornerRadius: 10, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).strokeBorder(on ? Color.uiInk : (n.int("todo") ?? 0) > 0 ? Color.waitC : Color.uiLine, lineWidth: on ? 2 : 1))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .contextMenu { Button("대화로 이동") { wb.openSession(sid) } }
    }

    func pickedTasks(_ n: [String: Any]) -> some View {
        let tasks = n.list("tasks")
        return uiCard {
            HStack {
                Text("\(n.str("name") ?? String((n.str("sid") ?? "").prefix(8))) 세션이 이 프로젝트에서 한 일").font(.system(size: 13.5, weight: .semibold))
                Spacer()
                Button("대화로 이동") { wb.openSession(n.str("sid") ?? "") }.controlSize(.small)
            }
            ForEach(tasks.indices, id: \.self) { i in
                let t = tasks[i]
                Button { wb.openWeb(tagDevice("#task-\(t.int("id") ?? 0)", m.device)) } label: {
                    HStack(alignment: .firstTextBaseline, spacing: 6) {
                        smallChip(taskStatusName[t.str("status") ?? ""] ?? (t.str("status") ?? ""))
                        Text(t.str("text") ?? "").font(.system(size: 12.5)).foregroundStyle(Color.uiInk).lineLimit(2).multilineTextAlignment(.leading)
                        Text("#\(t.int("id") ?? 0)").font(.system(size: 11.5)).foregroundStyle(Color.uiInk3)
                    }
                }
                .buttonStyle(.plain)
            }
        }
    }
}

struct ProjectFlowEdges: Shape {
    let segs: [ProjectFlowView.Geo]
    func path(in rect: CGRect) -> Path {
        var p = Path()
        for g in segs {
            let (a, b, c1, c2) = g.path
            p.move(to: a)
            if let c1, let c2 { p.addCurve(to: b, control1: c1, control2: c2) } else { p.addLine(to: b) }
        }
        return p
    }
}

/// 한 줄에 칸들을 폭 비율(spans)대로 놓고, 줄 높이는 가장 긴 칸에 맞춘다 (모든 칸이 그 높이로 늘어남)
struct SpanRow: Layout {
    let spans: [Int]
    var spacing: CGFloat = 10
    func widths(_ total: CGFloat, _ n: Int) -> [CGFloat] {
        let sum = CGFloat(max(spans.reduce(0, +), 1))
        let unit = (total - spacing * CGFloat(max(n - 1, 0))) / sum
        return (0..<n).map { unit * CGFloat(spans.indices.contains($0) ? spans[$0] : 1) }
    }
    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let W = proposal.width ?? 1000
        let ws = widths(W, subviews.count)
        let h = subviews.indices.map { subviews[$0].sizeThatFits(ProposedViewSize(width: ws[$0], height: nil)).height }.max() ?? 0
        return CGSize(width: W, height: h)
    }
    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        let ws = widths(bounds.width, subviews.count)
        var x = bounds.minX
        for i in subviews.indices {
            subviews[i].place(at: CGPoint(x: x, y: bounds.minY), proposal: ProposedViewSize(width: ws[i], height: bounds.height))
            x += ws[i] + spacing
        }
    }
}
