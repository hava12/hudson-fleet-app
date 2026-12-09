// 프리셋 (네이티브): 웹 #presets 와 같은 나무와 편집 — 하위 프리셋을 그 아래에 들여 쓰고(4단계까지), 줄마다 [+ 하위]·[새 세션]·[고치기]·[하위에서 빼기]·[지우기].
// 주소 #presets-new · #presets-sub-<id> · #presets-edit-<id> · #presets-run-<id> 로 그 동작을 바로 연다 (탐색의 우클릭·[새 프리셋] 이 쓴다).
// 편집 창은 에이전트마다 보이는 칸이 다르다: Claude Code 권한 모드·도구, Codex 샌드박스·승인, Antigravity 권한 모드만 (effort 는 모델 이름에 들어 있음).
import AppKit
import SwiftUI

struct AgentModel: Decodable, Hashable { let id: String; let name: String; let desc: String?; let efforts: [String]?; let default_effort: String? }
struct AgentInfo: Decodable, Hashable { let id: String; let name: String; let ok: Bool?; let models: [AgentModel]?; let efforts: [String]? }

let presetModeOpts: [(String, String)] = [("", "기본값 (그때그때 물어봄)"), ("auto", "auto — 위험한 것만 묻고 알아서 진행"), ("acceptEdits", "acceptEdits — 파일 고치기는 묻지 않음"), ("plan", "plan — 계획만 세우고 고치지 않음"), ("bypassPermissions", "bypassPermissions — 아무것도 묻지 않음 (위험)")]
let presetAgyModeOpts: [(String, String)] = [("", "기본값"), ("accept-edits", "accept-edits — 파일 고치기는 묻지 않고 명령은 물어봄"), ("auto", "auto — 파일 고치기·안전한 명령은 묻지 않음"), ("plan", "plan — 계획만 세우고 고치지 않음")]
let presetSandboxOpts: [(String, String)] = [("", "기본값"), ("read-only", "read-only — 읽기만"), ("workspace-write", "workspace-write — 그 폴더 안에서만 쓰기"), ("danger-full-access", "danger-full-access — 제한 없음 (위험)")]
let presetApprovalOpts: [(String, String)] = [("", "기본값"), ("on-request", "on-request — 필요할 때 물어봄"), ("never", "never — 묻지 않음")]
let presetRunOpts: [(String, String)] = [("", "보이는 세션 — 앱 터미널에 떠서 들여다보고 끼어들 수 있어요"), ("background", "뒤에서 — 화면 없이 부탁마다 새로 돌고 답만 돌려줘요 (Codex·Antigravity 는 읽기만)")]
let effortNote = ["low": "가볍게", "max": "가장 깊게", "ultra": "가장 깊게 + 일을 나눠 맡김", "minimal": "가장 가볍게"]

/// 편집 중인 프리셋 값
final class PresetDraft: ObservableObject {
    @Published var name: String
    @Published var agent: String
    @Published var model: String
    @Published var effort: String
    @Published var mode: String
    @Published var tools: String
    @Published var deny: String
    @Published var sandbox: String
    @Published var approval: String
    @Published var desc: String
    @Published var subs: Set<String>
    @Published var run: String
    @Published var workspace: Bool
    @Published var once: Bool
    @Published var error = ""
    let base: [String: Any]
    init(_ p: [String: Any]) {
        base = p
        func s(_ k: String) -> String { p[k] as? String ?? "" }
        name = s("name"); agent = s("agent").isEmpty ? "claude" : s("agent"); model = s("model"); effort = s("effort"); mode = s("mode")
        tools = (p["tools"] as? [String] ?? []).joined(separator: ", "); deny = (p["deny"] as? [String] ?? []).joined(separator: ", ")
        sandbox = s("sandbox"); approval = s("approval"); desc = s("desc"); subs = Set(p["subs"] as? [String] ?? []); run = s("run")
        workspace = p["workspace"] as? Bool ?? false; once = p["once"] as? Bool ?? false
    }
    var result: [String: Any] {
        let split = { (t: String) in t.split(whereSeparator: { $0 == "," || $0 == "\n" }).map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty } }
        var p = base
        p["name"] = name; p["agent"] = agent; p["model"] = model; p["effort"] = effort; p["mode"] = mode
        p["tools"] = split(tools); p["deny"] = split(deny); p["sandbox"] = sandbox; p["approval"] = approval; p["desc"] = desc
        let order = (base["subs"] as? [String] ?? []).filter { subs.contains($0) }
        p["subs"] = order + subs.filter { !order.contains($0) }.sorted()
        p["run"] = run
        p["workspace"] = run == "background" ? false : workspace
        p["once"] = run == "background" ? false : once
        return p
    }
}

final class PresetEditRequest: Identifiable {
    let id = UUID()
    let draft: PresetDraft
    let title: String
    let intro: String
    let ok: String
    let others: [[String: Any]]
    var cont: CheckedContinuation<String?, Never>?
    init(draft: PresetDraft, title: String, intro: String, ok: String, others: [[String: Any]]) { self.draft = draft; self.title = title; self.intro = intro; self.ok = ok; self.others = others }
}

@MainActor final class PresetsModel: ObservableObject {
    @Published var list: [[String: Any]] = []
    @Published var agents: [AgentInfo] = []
    @Published var loaded = false
    @Published var editing: PresetEditRequest?
    @Published var toast: String?
    /// 보는 방식: list(목록) · compose(조합 — 노드를 끌어 놓아 하위를 짬)
    @Published var mode = (pref("hf.presetsMode") as? String) ?? "list" { didSet { prefs.set(mode, forKey: "hf.presetsMode") } }
    /// 끌어 놓는 중 위에 있는 노드 (조합)
    @Published var over: String?
    let asker = Asker()
    private var toastClear: DispatchWorkItem?

    func refresh() async {
        if let d = try? await Server.shared.raw("/api/presets"), let a = try? JSONSerialization.jsonObject(with: d) as? [[String: Any]] { list = a; loaded = true }
        if agents.isEmpty, let a = try? await Server.shared.get("/api/agents", as: [AgentInfo].self) { agents = a }
    }
    func say(_ t: String) {
        toast = t
        toastClear?.cancel()
        let w = DispatchWorkItem { [weak self] in self?.toast = nil }
        toastClear = w
        DispatchQueue.main.asyncAfter(deadline: .now() + 4, execute: w)
    }
    func byId(_ id: String) -> [String: Any]? { list.first { $0["id"] as? String == id } }

    /// 편집 창을 띄우고 저장한 프리셋 id 를 받는다 (취소면 nil). 저장하지 못하면 창에 까닭을 보이고 그대로 둔다
    func edit(_ p: [String: Any], intro: String = "", ok: String = "저장") async -> String? {
        await refresh()
        let others = list.filter { ($0["id"] as? String) != (p["id"] as? String) || p["id"] == nil }
        let r = PresetEditRequest(draft: PresetDraft(p), title: (p["id"] != nil) ? "프리셋 고치기: \(p["name"] as? String ?? "")" : "새 프리셋", intro: intro, ok: ok, others: others)
        return await withCheckedContinuation { c in r.cont = c; editing = r }
    }
    func save(_ r: PresetEditRequest) async {
        do {
            let q = try await Server.shared.post("/api/preset/save", ["preset": r.draft.result])
            let id = q["id"] as? String
            await refresh()
            finish(r, id)
        } catch { r.draft.error = error.localizedDescription }
    }
    func finish(_ r: PresetEditRequest, _ id: String?) {
        let c = r.cont
        r.cont = nil
        if editing?.id == r.id { editing = nil }
        c?.resume(returning: id)
    }

    func addSub(_ parent: [String: Any]) async {
        let pname = parent["name"] as? String ?? ""
        guard let id = await edit([:], intro: "\"\(pname)\" 의 하위 프리셋을 만들어요. 만들면 \"\(pname)\" 으로 띄운 세션이 필요할 때 이 프리셋으로 하위 세션을 띄워 일을 맡겨요.", ok: "만들기") else { return }
        guard var cur = byId(parent["id"] as? String ?? "") else { return }
        var subs = cur["subs"] as? [String] ?? []
        if !subs.contains(id) {
            subs.append(id); cur["subs"] = subs
            do { try await Server.shared.post("/api/preset/save", ["preset": cur]) } catch { say("하위로 붙이지 못했어요: \(error.localizedDescription)") }
        }
        await refresh()
    }
    func detach(_ parent: [String: Any], _ p: [String: Any]) async {
        guard var cur = byId(parent["id"] as? String ?? "") else { return }
        cur["subs"] = (cur["subs"] as? [String] ?? []).filter { $0 != (p["id"] as? String) }
        do { try await Server.shared.post("/api/preset/save", ["preset": cur]) } catch { say(error.localizedDescription) }
        await refresh()
    }
    func remove(_ p: [String: Any]) async {
        guard await asker.ask("프리셋을 지울까요?", "\"\(p["name"] as? String ?? "")\" 프리셋을 지워요. 이 프리셋으로 만든 세션·Job 은 그대로예요.", ok: "지우기", danger: true) != nil else { return }
        do { try await Server.shared.post("/api/preset/delete", ["id": p["id"] as? String ?? ""]) } catch { say(error.localizedDescription) }
        await refresh()
    }

    /// 한 줄 요약: "Claude Code · Opus · high · auto · 허용 Read, Edit"
    func line(_ p: [String: Any]) -> String {
        let agent = p["agent"] as? String ?? "claude"
        let a = agents.first { $0.id == agent }
        let model = (p["model"] as? String).flatMap { m in m.isEmpty ? nil : (a?.models?.first { $0.id == m }?.name ?? m) } ?? "기본 모델"
        let s = { (k: String) in (p[k] as? String).flatMap { $0.isEmpty ? nil : $0 } }
        let list = { (k: String) in (p[k] as? [String] ?? []).joined(separator: ", ") }
        let perm: [String?] = agent == "codex" ? [s("sandbox").map { "샌드박스 \($0)" }, s("approval").map { "승인 \($0)" }]
            : agent == "agy" ? [s("mode").map { "권한 \($0)" }]
            : [s("mode").map { "권한 \($0)" }, list("tools").isEmpty ? nil : "허용 \(list("tools").prefix(40))", list("deny").isEmpty ? nil : "막음 \(list("deny").prefix(30))"]
        return ([a?.name ?? agent, model, s("effort")] + perm).compactMap { $0 }.joined(separator: " · ")
    }

    /// 나무: 다른 프리셋의 하위가 아닌 것이 맨 위 (4단계까지, 돌고 도는 것은 끊는다)
    var tree: [(key: String, p: [String: Any], depth: Int, parent: [String: Any]?)] {
        let ids = Set(list.flatMap { $0["subs"] as? [String] ?? [] })
        let roots = list.filter { !ids.contains($0["id"] as? String ?? "") }
        var out: [(key: String, p: [String: Any], depth: Int, parent: [String: Any]?)] = []
        func walk(_ p: [String: Any], _ depth: Int, _ path: [String], _ parent: [String: Any]?) {
            out.append((path.joined(separator: "/"), p, depth, parent))
            guard depth < 3 else { return }
            for id in p["subs"] as? [String] ?? [] where !path.contains(id) { if let c = byId(id) { walk(c, depth + 1, path + [id], p) } }
        }
        for r in roots.isEmpty ? list : roots { walk(r, 0, [r["id"] as? String ?? ""], nil) }
        return out
    }
}

struct PresetsView: View {
    @EnvironmentObject var wb: WB
    @EnvironmentObject var store: Store
    let hash: String
    @StateObject private var m = PresetsModel()
    @StateObject private var acted = ActedHash()

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            VStack(alignment: .leading, spacing: 10) {
                HStack(alignment: .firstTextBaseline, spacing: 12) {
                    Text("프리셋").font(.system(size: 24, weight: .bold)).foregroundStyle(Color.uiInk)
                    Picker("", selection: $m.mode) { Text("목록").tag("list"); Text("조합").tag("compose") }
                        .pickerStyle(.segmented).labelsHidden().frame(width: 140)
                        .help("조합: 하위 프리셋을 노드 그림으로 보고 끌어 놓아 짜요")
                    Spacer()
                    Button("+ 새 프리셋") { Task { _ = await m.edit([:]) } }.buttonStyle(.borderedProminent)
                }
                Text("새 세션·Job 을 만들 때 골라 쓰는 에이전트·모델·effort·권한 묶음이에요. 하위 프리셋을 붙이면 그 프리셋으로 띄운 세션이 필요할 때 하위 세션을 띄워 일을 맡겨요 (4단계까지).")
                    .font(.system(size: 13)).foregroundStyle(Color.uiInk3)
            }
            .padding(.horizontal, 22).padding(.top, 18)
            if m.mode == "compose" {
                PresetComposer(m: m).padding(.horizontal, 22).padding(.bottom, 20)
            } else {
                ScrollView {
                    uiCard {
                        if !m.loaded { Text("불러오는 중…").font(.system(size: 13)).foregroundStyle(Color.uiInk3) }
                        else if m.list.isEmpty { Text("아직 프리셋이 없어요. [+ 새 프리셋] 으로 만들어요.").font(.system(size: 13)).foregroundStyle(Color.uiInk3) }
                        ForEach(m.tree, id: \.key) { item in row(item.p, depth: item.depth, parent: item.parent) }
                    }
                    .padding(.horizontal, 22).padding(.bottom, 24)
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .background(Color.uiGround)
        .overlay(alignment: .bottom) { if let t = m.toast { Text(t).font(.system(size: 12.5)).padding(.horizontal, 14).padding(.vertical, 8).background(.regularMaterial, in: Capsule()).padding(.bottom, 18) } }
        .asker(m.asker)
        .sheet(item: Binding(get: { m.editing }, set: { if $0 == nil, let r = m.editing { m.finish(r, nil) } })) { r in
            PresetEditor(req: r, draft: r.draft, agents: m.agents, save: { Task { await m.save(r) } }, cancel: { m.finish(r, nil) })
        }
        .task {
            await m.refresh()
            act(hash)
            // 시험: HF_PRESET_DROP="끌어 온 것>놓은 노드;…" (끌어 온 것은 "프리셋id|부모id", 놓은 곳이 비면 왼쪽 목록) — 끌어 놓기와 같은 처리를 차례로
            if let steps = ProcessInfo.processInfo.environment["HF_PRESET_DROP"] {
                for st in steps.split(separator: ";") {
                    let kv = st.split(separator: ">", omittingEmptySubsequences: false).map(String.init)
                    await m.dropped(kv[0], on: kv.count > 1 && !kv[1].isEmpty ? kv[1] : nil)
                    try? await Task.sleep(nanoseconds: 600_000_000)
                }
            }
            while !Task.isCancelled {
                try? await Task.sleep(nanoseconds: 15_000_000_000)
                if m.editing == nil { await m.refresh() }
            }
        }
        .onChange(of: hash) { _, h in act(h) }
        // 여기서 바꾸면 탐색의 프리셋 나무도 바로 따라오게
        .onReceive(m.$list.dropFirst()) { _ in Task { await store.loadPresets() } }
    }

    /// 주소의 동작: #presets-new · #presets-sub-<id> · #presets-edit-<id> · #presets-run-<id> (같은 주소는 한 번만)
    func act(_ h: String) {
        guard h != acted.last else { return }
        acted.last = h
        guard let r = h.range(of: "^#presets-(new|sub|edit|run)(?:-(.+))?$", options: .regularExpression) else { return }
        let parts = String(h[r]).dropFirst("#presets-".count).split(separator: "-", maxSplits: 1).map(String.init)
        let what = parts.first ?? ""
        let id = parts.count > 1 ? parts[1].removingPercentEncoding ?? parts[1] : ""
        Task {
            switch what {
            case "new": _ = await m.edit([:])
            case "sub": if let p = m.byId(id) { await m.addSub(p) }
            case "edit": if let p = m.byId(id) { _ = await m.edit(p) }
            case "run": wb.newSession(preset: id)
            default: break
            }
            // 동작을 마치면 주소를 #presets 로 (다시 켜도 그 창이 또 뜨지 않게)
            acted.last = "#presets"
            wb.openWeb("#presets")
        }
    }

    func row(_ p: [String: Any], depth: Int, parent: [String: Any]?) -> some View {
        let agent = p["agent"] as? String ?? "claude"
        let run = p["run"] as? String ?? ""
        let once = p["once"] as? Bool ?? false
        return HStack(alignment: .top, spacing: 10) {
            if depth > 0 { Text("└").font(.system(size: 12)).foregroundStyle(Color.uiInk3).padding(.leading, CGFloat(depth - 1) * 18) }
            Circle().fill(Color.agent(agent)).frame(width: 8, height: 8).padding(.top, 5)
            VStack(alignment: .leading, spacing: 3) {
                HStack(spacing: 6) {
                    Text(p["name"] as? String ?? "").font(.system(size: 14, weight: .semibold)).foregroundStyle(Color.uiInk)
                    if depth > 0 {
                        smallChip("\(depth + 1)단계")
                        smallChip(run == "background" ? "뒤에서 · 일회성" : once ? "일회성" : "지속")
                            .help(run == "background" ? "화면 없이 부탁마다 새로 돌아요" : once ? "부탁 하나를 마치면 닫혀요" : "부탁한 세션이 끝날 때까지 남아 맥락을 이어 써요")
                    }
                    if p["workspace"] as? Bool == true { smallChip("worktree") }
                }
                Text(m.line(p)).font(.system(size: 12)).foregroundStyle(Color.uiInk3)
                if let d = p["desc"] as? String, !d.isEmpty { Text("맡는 일: \(d)").font(.system(size: 12)).foregroundStyle(Color.uiInk3) }
            }
            Spacer(minLength: 6)
            if depth < 3 { Button("+ 하위") { Task { await m.addSub(p) } }.controlSize(.small).help("이 프리셋 아래에 하위 프리셋을 새로 만들어 붙여요") }
            Button("새 세션") { wb.newSession(preset: p["id"] as? String) }.controlSize(.small).help("이 프리셋으로 새 세션")
            Button("고치기") { Task { _ = await m.edit(p) } }.controlSize(.small)
            if let parent { Button("하위에서 빼기") { Task { await m.detach(parent, p) } }.controlSize(.small).help("\"\(parent["name"] as? String ?? "")\" 의 하위에서 빼요 (프리셋은 남아요)") }
            Button("지우기") { Task { await m.remove(p) } }.controlSize(.small)
        }
        .padding(.vertical, 8)
        .overlay(alignment: .top) { Rectangle().fill(Color.uiLine2).frame(height: 1) }
    }
}

/// 같은 주소의 동작을 두 번 하지 않게
final class ActedHash: ObservableObject { var last = "" }

/// 프리셋 편집 창
struct PresetEditor: View {
    let req: PresetEditRequest
    @ObservedObject var draft: PresetDraft
    let agents: [AgentInfo]
    let save: () -> Void
    let cancel: () -> Void

    var agent: AgentInfo? { agents.first { $0.id == draft.agent } }
    var models: [AgentModel] { agent?.models ?? [] }
    var efforts: [String] { models.first { $0.id == draft.model }?.efforts ?? agent?.efforts ?? [] }
    var defaultEffort: String? { models.first { $0.id == draft.model }?.default_effort }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text(req.title).font(.system(size: 15, weight: .semibold))
            if !draft.error.isEmpty { Text("저장하지 못했어요: \(draft.error)").font(.system(size: 12.5)).foregroundStyle(.red) }
            if !req.intro.isEmpty { Text(req.intro).font(.system(size: 12.5)).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true) }
            Text("새 세션이나 Job 을 만들 때 골라 쓰는 에이전트·모델·effort·권한 묶음이에요. 고를 때 값을 복사해 쓰므로, 여기서 고쳐도 이미 만든 세션·Job 은 그대로예요.")
                .font(.system(size: 12)).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            ScrollView {
                VStack(alignment: .leading, spacing: 12) {
                    field("이름") { TextField("예: 검토용 (읽기만), 빠른 수정", text: $draft.name).textFieldStyle(.roundedBorder) }
                    field("에이전트") {
                        Picker("", selection: Binding(get: { draft.agent }, set: { v in draft.agent = v; draft.model = ""; draft.effort = ""; draft.mode = "" })) {
                            ForEach(agents, id: \.id) { a in Text(a.ok == false ? "\(a.name) (설치 안 됨)" : a.name).tag(a.id) }
                        }
                        .labelsHidden()
                    }
                    field("모델") {
                        Picker("", selection: Binding(get: { draft.model }, set: { v in draft.model = v; if !efforts.contains(draft.effort) { draft.effort = "" } })) {
                            Text("기본값").tag("")
                            ForEach(models, id: \.id) { mo in Text(mo.desc.map { "\(mo.name) — \($0.prefix(48))" } ?? mo.name).tag(mo.id) }
                        }
                        .labelsHidden()
                    }
                    if draft.agent != "agy" {
                        field("effort") {
                            Picker("", selection: $draft.effort) {
                                Text(defaultEffort.map { "기본값 (\($0))" } ?? "기본값").tag("")
                                ForEach(efforts, id: \.self) { e in Text(effortNote[e].map { "\(e) (\($0))" } ?? e).tag(e) }
                            }
                            .labelsHidden()
                        }
                    }
                    if draft.agent != "codex" {
                        field("권한 모드") {
                            Picker("", selection: $draft.mode) { ForEach(draft.agent == "agy" ? presetAgyModeOpts : presetModeOpts, id: \.0) { o in Text(o.1).tag(o.0) } }.labelsHidden()
                        }
                    }
                    if draft.agent == "claude" {
                        field("묻지 않고 쓸 도구 (쉼표로)") { TextField("예: Read, Edit, Bash(npm test:*)", text: $draft.tools).textFieldStyle(.roundedBorder) }
                        field("막을 도구 (쉼표로)", note: "세션에서는 이 도구들을 묻지 않거나 막고, Job 에 고르면 허용 도구·막을 도구 칸을 채워요.") { TextField("예: Bash(git push:*)", text: $draft.deny).textFieldStyle(.roundedBorder) }
                    }
                    if draft.agent == "codex" {
                        field("샌드박스 (Codex)") { Picker("", selection: $draft.sandbox) { ForEach(presetSandboxOpts, id: \.0) { o in Text(o.1).tag(o.0) } }.labelsHidden() }
                        field("승인 (Codex)") { Picker("", selection: $draft.approval) { ForEach(presetApprovalOpts, id: \.0) { o in Text(o.1).tag(o.0) } }.labelsHidden() }
                    }
                    field("맡는 일", note: "다른 프리셋이 이 프리셋을 하위로 부를 때 보는 설명이에요. 무엇을 맡기면 좋은지 한 줄로.") { TextField("예: 코드를 고치고 테스트까지 돌림", text: $draft.desc).textFieldStyle(.roundedBorder) }
                    field("하위 프리셋", note: "이 프리셋으로 띄운 세션이 필요할 때 이 프리셋들로 하위 세션을 띄워 일을 맡겨요 (도우미 도구 helper_ask). 하위의 하위까지 4단계.") {
                        if req.others.isEmpty {
                            Text("다른 프리셋이 아직 없어요. 하위로 쓸 프리셋을 먼저 만들어요.").font(.system(size: 12)).foregroundStyle(.secondary)
                        } else {
                            VStack(alignment: .leading, spacing: 4) {
                                ForEach(req.others.indices, id: \.self) { i in
                                    let o = req.others[i]
                                    let id = o["id"] as? String ?? ""
                                    Toggle(isOn: Binding(get: { draft.subs.contains(id) }, set: { on in if on { draft.subs.insert(id) } else { draft.subs.remove(id) } })) {
                                        HStack(spacing: 6) {
                                            Text(o["name"] as? String ?? "").font(.system(size: 12.5))
                                            Text([o["desc"] as? String, (o["run"] as? String) == "background" ? "뒤에서" : "보이는 세션", (o["workspace"] as? Bool ?? false) ? "worktree" : nil].compactMap { $0 }.filter { !$0.isEmpty }.joined(separator: " · "))
                                                .font(.system(size: 11.5)).foregroundStyle(.secondary)
                                        }
                                    }
                                    .toggleStyle(.checkbox)
                                }
                            }
                        }
                    }
                    field("하위로 불릴 때") { Picker("", selection: $draft.run) { ForEach(presetRunOpts, id: \.0) { o in Text(o.1).tag(o.0) } }.labelsHidden() }
                    if draft.run != "background" {
                        Toggle("하위로 불릴 때 worktree로 작업", isOn: $draft.workspace).toggleStyle(.checkbox).font(.system(size: 12.5))
                        Text("보이는 세션일 때만. 원래 폴더는 그대로 두고, 바뀐 것은 그 세션의 [바뀐 내용]에서 넣거나 버려요.").font(.system(size: 11.5)).foregroundStyle(.secondary)
                        Toggle("일회성 — 부탁 하나를 마치면 바로 닫기", isOn: $draft.once).toggleStyle(.checkbox).font(.system(size: 12.5))
                        Text("끄면 지속: 부탁한 세션이 끝날 때까지 남아 지난 부탁의 맥락을 이어 써요. 켜면 부탁마다 새 세션이 떴다가 답을 돌려주고 닫혀요.").font(.system(size: 11.5)).foregroundStyle(.secondary)
                    }
                }
                .padding(.trailing, 8)
            }
            .frame(maxHeight: 480)
            HStack {
                Spacer()
                Button("취소", action: cancel).keyboardShortcut(.cancelAction)
                Button(req.ok, action: save).keyboardShortcut(.defaultAction).disabled(draft.name.trimmingCharacters(in: .whitespaces).isEmpty)
            }
        }
        .padding(20)
        .frame(width: 640)
    }

    func field<C: View>(_ label: String, note: String? = nil, @ViewBuilder _ c: () -> C) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(label).font(.system(size: 12, weight: .medium)).foregroundStyle(.secondary)
            c()
            if let note { Text(note).font(.system(size: 11.5)).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true) }
        }
    }
}
