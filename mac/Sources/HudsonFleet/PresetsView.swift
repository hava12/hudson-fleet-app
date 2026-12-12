// 프리셋 (네이티브): 웹 #presets 와 같은 나무와 편집. 프리셋은 "저장해 둔 구성" — 맨 위 세션의 일하는 방식과 그 아래 도우미 트리.
// 도우미 줄마다 일하는 방식(에이전트·모델·권한·맡는 일)과 관계(보이게·뒤에서, worktree, 대화 이어 가기·부탁마다 새로)를 직접 담는다 (4단계까지).
// 맨 위 줄 [+ 도우미]·[새 세션]·[고치기]·[지우기], 도우미 줄 [+ 도우미]·[고치기]·[빼기].
// 주소 #presets-new · #presets-sub-<id> · #presets-edit-<id> · #presets-run-<id> · #presets-pick-<id>:<자리> 로 그 동작을 바로 연다 (탐색의 누르기·우클릭·[새 프리셋] 이 쓴다).
// 캔버스 보기에서는 고치기·고르기가 편집 창 대신 그 구성을 판에 띄우고 그 노드를 골라 옆 칸에서 고치게 한다.
// 편집 창은 에이전트마다 보이는 칸이 다르다: Claude Code 권한 모드·도구, Codex 샌드박스·승인, Antigravity 권한 모드만 (effort 는 모델 이름에 들어 있음).
import AppKit
import SwiftUI

struct AgentModel: Decodable, Hashable { let id: String; let name: String; let desc: String?; let efforts: [String]?; let default_effort: String? }
struct AgentInfo: Decodable, Hashable {
    let id: String; let name: String; let ok: Bool?; let models: [AgentModel]?; let efforts: [String]?
    /// Codex: 쓰는 버전 · 이 Mac 에서 본 가장 새 버전 · 오래됐나 · 올리는 명령
    var version: String? = nil; var latest: String? = nil; var outdated: Bool? = nil; var update: String? = nil
    /// 오래된 Codex 면 모델 칸 아래 안내
    var updateNote: String? {
        guard outdated == true, let v = version, let l = latest else { return nil }
        return "이 Mac 의 \(name) 가 이전 버전(\(v), 최신 \(l))이라 새 모델이 안 보일 수 있어요. " + (update.map { "터미널에서 \($0) 로 업데이트하면 바로 보여요." } ?? "\(name) 를 업데이트하면 바로 보여요.")
    }
}

let presetModeOpts: [(String, String)] = [("", "기본값 (그때그때 물어봄)"), ("auto", "auto — 위험한 것만 묻고 알아서 진행"), ("acceptEdits", "acceptEdits — 파일 고치기는 묻지 않음"), ("plan", "plan — 계획만 세우고 고치지 않음"), ("bypassPermissions", "bypassPermissions — 아무것도 묻지 않음 (위험)")]
let presetAgyModeOpts: [(String, String)] = [("", "기본값 — 도우미는 auto, 직접 연 터미널은 매번 물어봄"), ("accept-edits", "accept-edits — 파일 고치기는 묻지 않고 명령은 물어봄"), ("auto", "auto — 파일 고치기·안전한 명령은 묻지 않음"), ("plan", "plan — 계획만 세우고 고치지 않음")]
let presetSandboxOpts: [(String, String)] = [("", "기본값"), ("read-only", "read-only — 읽기만"), ("workspace-write", "workspace-write — 그 폴더 안에서만 쓰기"), ("danger-full-access", "danger-full-access — 제한 없음 (위험)")]
let presetApprovalOpts: [(String, String)] = [("", "기본값"), ("on-request", "on-request — 필요할 때 물어봄"), ("never", "never — 묻지 않음")]
let presetRunOpts: [(String, String)] = [("", "보이는 세션 — 앱 터미널에 떠서 들여다보고 끼어들 수 있어요"), ("background", "뒤에서 — 화면 없이 부탁마다 새로 돌고 답만 돌려줘요 (Codex·Antigravity 는 읽기만)")]
let presetKeepOpts: [(Bool, String)] = [(false, "대화 이어 가기 — 부탁한 세션이 끝날 때까지 남아 지난 부탁의 맥락을 이어 써요"), (true, "부탁마다 새로 — 부탁 하나를 마치면 닫고, 다음 부탁은 새 세션에서 받아요")]
let effortNote = ["low": "가볍게", "max": "가장 깊게", "ultra": "가장 깊게 + 일을 나눠 맡김", "minimal": "가장 가볍게"]

/// 부탁 하나 기다리는 시간 (분) 보이기
func waitLabel(_ m: Int) -> String { m < 60 ? "\(m)분" : m % 60 == 0 ? "\(m / 60)시간" : "\(m / 60)시간 \(m % 60)분" }
/// 고를 수 있는 기다리는 시간 (분, 30 이 기본)
let presetWaitOpts = [30, 60, 90, 120, 180, 240, 360, 720]
/// 모든 도구 묻지 않고 쓰기 = 권한 모드 bypassPermissions (Claude Code 에는 "모든 도구" 허용 규칙이 없다. 막을 도구는 이 모드에서도 막힘)
let allowAllNote = "권한 모드를 bypassPermissions 로 해요. 묻지 않고 쓸 도구 목록은 필요 없어지고, 막을 도구는 이 모드에서도 그대로 막아요. .git 같은 보호 폴더도 묻지 않고 고치니 믿는 폴더에서만 쓰세요."

/// 도우미 줄의 관계 요약
func presetRel(_ p: [String: Any]) -> String {
    let wait = (p["wait_min"] as? Int).flatMap { $0 > 0 && $0 != 30 ? " · 기다림 \(waitLabel($0))" : nil } ?? ""
    if (p["run"] as? String) == "background" { return "뒤에서 · 부탁마다 새로\(wait)" }
    return "보이는 세션 · \((p["once"] as? Bool ?? false) ? "부탁마다 새로" : "대화 이어 가기")\((p["workspace"] as? Bool ?? false) ? " · worktree" : "")\(wait)"
}
/// 트리 안 도우미 수 (그 아래까지)
func presetCount(_ list: [[String: Any]]) -> Int { list.reduce(0) { $0 + 1 + presetCount($1["helpers"] as? [[String: Any]] ?? []) } }

/// 편집 중인 값 (맨 위 프리셋이거나 도우미 한 줄)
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
    @Published var run: String
    @Published var workspace: Bool
    @Published var once: Bool
    /// 부탁 하나 기다리는 시간 (분, 30 이 기본)
    @Published var waitMin: Int
    /// 프리셋에서 가져오기로 고른 것 (예전)
    @Published var from = ""
    /// 이 줄이 따르는 프리셋 id (비면 이 줄에서 정함)
    @Published var follow: String
    @Published var error = ""
    var base: [String: Any]
    init(_ p: [String: Any]) {
        base = p
        func s(_ k: String) -> String { p[k] as? String ?? "" }
        name = s("name"); agent = s("agent").isEmpty ? "claude" : s("agent"); model = s("model"); effort = s("effort"); mode = s("mode")
        tools = (p["tools"] as? [String] ?? []).joined(separator: ", "); deny = (p["deny"] as? [String] ?? []).joined(separator: ", ")
        sandbox = s("sandbox"); approval = s("approval"); desc = s("desc"); run = s("run")
        workspace = p["workspace"] as? Bool ?? false; once = p["once"] as? Bool ?? false
        waitMin = (p["wait_min"] as? Int).flatMap { $0 > 0 ? $0 : nil } ?? 30
        follow = s("follow")
    }
    /// 다른 구성의 값을 가져온다 (이 줄에 도우미가 없으면 그 아래 도우미까지)
    func fill(_ p: [String: Any]) {
        func s(_ k: String) -> String { p[k] as? String ?? "" }
        if name.trimmingCharacters(in: .whitespaces).isEmpty { name = s("name") }
        agent = s("agent").isEmpty ? "claude" : s("agent"); model = s("model"); effort = s("effort"); mode = s("mode")
        tools = (p["tools"] as? [String] ?? []).joined(separator: ", "); deny = (p["deny"] as? [String] ?? []).joined(separator: ", ")
        sandbox = s("sandbox"); approval = s("approval"); desc = s("desc")
        if let w = p["wait_min"] as? Int, w > 0 { waitMin = w }
        if (base["helpers"] as? [[String: Any]] ?? []).isEmpty, let h = p["helpers"] as? [[String: Any]] { base["helpers"] = h }
    }
    var result: [String: Any] {
        let split = { (t: String) in t.split(whereSeparator: { $0 == "," || $0 == "\n" }).map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty } }
        var p = base
        p.removeValue(forKey: "subs")
        p["name"] = name.trimmingCharacters(in: .whitespaces); p["agent"] = agent; p["model"] = model; p["effort"] = effort; p["mode"] = mode
        p["tools"] = split(tools); p["deny"] = split(deny); p["sandbox"] = sandbox; p["approval"] = approval; p["desc"] = desc
        p["run"] = run
        p["workspace"] = run == "background" ? false : workspace
        p["once"] = run == "background" ? false : once
        if waitMin == 30 { p.removeValue(forKey: "wait_min") } else { p["wait_min"] = waitMin }
        // 따르는 줄: 아래 도우미는 원본에서 오므로 담지 않는다
        if follow.isEmpty { p.removeValue(forKey: "follow") } else { p["follow"] = follow; p["helpers"] = [[String: Any]]() }
        return p
    }
}

final class PresetEditRequest: Identifiable {
    let id = UUID()
    let draft: PresetDraft
    let title: String
    let intro: String
    let ok: String
    /// 도우미 한 줄 편집 (저장하지 않고 고친 줄을 돌려준다). 아니면 맨 위 프리셋 (저장)
    let node: Bool
    /// 도우미 줄일 때 값을 가져올 수 있는 구성들
    let presets: [[String: Any]]
    var cont: CheckedContinuation<[String: Any]?, Never>?
    init(draft: PresetDraft, title: String, intro: String, ok: String, node: Bool, presets: [[String: Any]]) {
        self.draft = draft; self.title = title; self.intro = intro; self.ok = ok; self.node = node; self.presets = presets
    }
}

@MainActor final class PresetsModel: ObservableObject {
    @Published var list: [[String: Any]] = []
    @Published var agents: [AgentInfo] = []
    @Published var loaded = false
    @Published var editing: PresetEditRequest?
    @Published var toast: String?
    /// 보는 방식: list(목록) · compose(캔버스 — 점을 끌어 도우미를 잇고 옆 칸에서 바로 고침)
    @Published var mode = (pref("hf.presetsMode") as? String) ?? "compose" { didSet { prefs.set(mode, forKey: "hf.presetsMode") } }
    let asker = Asker()
    /// 캔버스 (고친 구성은 저장 안 한 초안으로 두고 [저장] 때 서버로)
    let canvas = TreeCanvasModel()
    /// 캔버스에서 고쳤지만 아직 저장하지 않은 구성 (id → 구성). "new-" 로 시작하면 아직 서버에 없는 새 구성
    @Published var drafts: [String: [String: Any]] = [:]
    private var newOrder: [String] = []
    private var newSeq = 0
    private var toastClear: DispatchWorkItem?

    init() {
        canvas.manualSave = true
        canvas.commit = { [weak self] rid, root in await self?.stage(rid, root) }
        canvas.createRoot = { [weak self] p in await self?.createRoot(p) }
        canvas.deleteRoot = { [weak self] id in await self?.deleteRoot(id) }
        canvas.focusPref = "hf.presetsFocus"
    }

    func refresh() async {
        if let d = try? await Server.shared.raw("/api/presets"), let a = try? JSONSerialization.jsonObject(with: d) as? [[String: Any]] { list = a; loaded = true }
        // 늘 다시 받는다 (Codex 를 올리면 새 모델이 보이게), 같으면 그대로
        if let a = try? await Server.shared.get("/api/agents", as: [AgentInfo].self), a != agents { agents = a }
        syncCanvas()
        if canvas.agents != agents { canvas.agents = agents }
    }
    /// 캔버스에 보이는 구성 = 서버의 구성 위에 저장 안 한 초안을 덮고, 새 구성을 끝에
    func syncCanvas() {
        var all = list.map { p in drafts[p["id"] as? String ?? ""] ?? p }
        all += newOrder.compactMap { drafts[$0] }
        canvas.roots = all
        canvas.library = all
        canvas.unsaved = Set(drafts.keys)
    }
    nonisolated static func sig(_ p: [String: Any]) -> String {
        (try? JSONSerialization.data(withJSONObject: p, options: [.sortedKeys])).flatMap { String(data: $0, encoding: .utf8) } ?? ""
    }
    /// 캔버스에서 고친 구성을 초안으로 담아 둔다 (서버에는 [저장] 때). 저장된 것과 같아지면 초안을 뺀다
    func stage(_ rid: String, _ root: [String: Any]) -> String? {
        if !rid.hasPrefix("new-"), let saved = list.first(where: { $0["id"] as? String == rid }), Self.sig(saved) == Self.sig(root) { drafts.removeValue(forKey: rid) }
        else { drafts[rid] = root }
        syncCanvas()
        return nil
    }
    /// 새 구성: 초안으로만 만든다 ([저장] 때 서버가 id 를 줌)
    func createRoot(_ p: [String: Any]) -> String? {
        newSeq += 1
        let id = "new-\(newSeq)"
        var q = p
        q["id"] = id
        drafts[id] = q
        newOrder.append(id)
        syncCanvas()
        return id
    }
    /// 구성 지우기 (묻고 난 뒤): 저장 안 한 새 구성이면 초안만 버리고, 아니면 서버에서 지운다
    func deleteRoot(_ id: String) async {
        // 이 구성을 따르던 초안의 줄은 지금 값의 사본으로 (서버도 저장된 구성에서 같은 일을 한다)
        if let src = canvas.preset(id) { for (k, d) in drafts where k != id { drafts[k] = Self.detached(d, src) } }
        drafts.removeValue(forKey: id)
        if id.hasPrefix("new-") { newOrder.removeAll { $0 == id }; syncCanvas(); return }
        do { try await Server.shared.post("/api/preset/delete", ["id": id, "detach": true]) } catch { canvas.say(error.localizedDescription) }
        await refresh()
    }
    /// src 를 따르던 줄(그 아래까지 찾아서)을 src 의 지금 값의 사본으로
    nonisolated static func detached(_ n: [String: Any], _ src: [String: Any]) -> [String: Any] {
        var o = n
        if (n["follow"] as? String) == (src["id"] as? String) {
            for k in TreeCanvasModel.workKeys { if let v = src[k] { o[k] = v } else { o.removeValue(forKey: k) } }
            o["helpers"] = src["helpers"] ?? [[String: Any]]()
            o.removeValue(forKey: "follow")
            return o
        }
        o["helpers"] = (n["helpers"] as? [[String: Any]] ?? []).map { detached($0, src) }
        return o
    }
    /// [저장]: 저장 안 한 구성을 모두 서버에 올린다 (안 된 것은 초안으로 남고 까닭을 보임)
    func saveDrafts() async {
        await canvas.flush?()
        guard !drafts.isEmpty else { canvas.say("저장할 변경이 없어요"); return }
        canvas.status = "저장하는 중…"
        var failed: [String] = []
        let order = list.compactMap { $0["id"] as? String }.filter { drafts[$0] != nil } + newOrder.filter { drafts[$0] != nil }
        for rid in order {
            guard var p = drafts[rid] else { continue }
            let isNew = rid.hasPrefix("new-")
            if isNew { p["id"] = "" }
            do {
                let r = try await Server.shared.post("/api/preset/save", ["preset": p])
                drafts.removeValue(forKey: rid)
                if isNew {
                    newOrder.removeAll { $0 == rid }
                    if let nid = r["id"] as? String {
                        // 고른 노드·판을 서버가 준 id 로
                        if let s = canvas.sel, s.hasPrefix(rid + ":") { canvas.sel = nid + s.dropFirst(rid.count) }
                        if canvas.focusRoot == rid { canvas.focusRoot = nid }
                    }
                }
            } catch { failed.append("\(p["name"] as? String ?? ""): \(error.localizedDescription)") }
        }
        await refresh()
        canvas.status = failed.isEmpty ? "" : "저장하지 못했어요 — " + failed.joined(separator: " · ")
        canvas.say(failed.isEmpty ? "저장했어요" : canvas.status)
    }
    /// [되돌리기]: 저장 안 한 변경을 모두 버린다 (묻고)
    func discardDrafts() async {
        guard !drafts.isEmpty else { return }
        let names = draftNames.joined(separator: ", ")
        guard await canvas.asker.ask("저장하지 않은 변경을 버릴까요?", "\(names) 의 고친 내용을 버리고 저장된 상태로 돌아가요.", ok: "버리기", danger: true) != nil else { return }
        canvas.sel = nil
        drafts = [:]
        newOrder = []
        syncCanvas()
        canvas.status = ""
        canvas.say("저장된 상태로 돌렸어요")
    }
    /// 저장 안 한 구성 이름들 (보이는 순서)
    var draftNames: [String] {
        (list.compactMap { $0["id"] as? String }.filter { drafts[$0] != nil } + newOrder.filter { drafts[$0] != nil })
            .map { drafts[$0]?["name"] as? String ?? "" }.map { $0.isEmpty ? "(이름 없음)" : "\"\($0)\"" }
    }
    func say(_ t: String) {
        toast = t
        toastClear?.cancel()
        let w = DispatchWorkItem { [weak self] in self?.toast = nil }
        toastClear = w
        DispatchQueue.main.asyncAfter(deadline: .now() + 4, execute: w)
    }
    func byId(_ id: String) -> [String: Any]? { list.first { $0["id"] as? String == id } }

    /// 맨 위 프리셋 편집 창을 띄우고 저장한 id 를 받는다 (취소면 nil). 저장하지 못하면 창에 까닭을 보이고 그대로 둔다
    func edit(_ p: [String: Any], intro: String = "", ok: String = "저장") async -> String? {
        await refresh()
        let r = PresetEditRequest(draft: PresetDraft(p), title: (p["id"] != nil) ? "프리셋 고치기: \(p["name"] as? String ?? "")" : "새 프리셋", intro: intro, ok: ok, node: false, presets: [])
        return await withCheckedContinuation { c in r.cont = c; editing = r }?["id"] as? String
    }
    /// 도우미 한 줄 편집 창 → 고친 줄 (취소면 nil). 저장은 부른 쪽이 트리째로
    func editNode(_ n: [String: Any], title: String, ok: String, presets: [[String: Any]]) async -> [String: Any]? {
        await refresh()
        let r = PresetEditRequest(draft: PresetDraft(n), title: title, intro: "", ok: ok, node: true, presets: presets)
        return await withCheckedContinuation { c in r.cont = c; editing = r }
    }
    func save(_ r: PresetEditRequest) async {
        if r.node {
            var n = r.draft.result
            n["id"] = ""
            finish(r, n)
            return
        }
        do {
            let q = try await Server.shared.post("/api/preset/save", ["preset": r.draft.result])
            await refresh()
            finish(r, ["id": q["id"] as? String ?? ""])
        } catch { r.draft.error = error.localizedDescription }
    }
    func finish(_ r: PresetEditRequest, _ v: [String: Any]?) {
        let c = r.cont
        r.cont = nil
        if editing?.id == r.id { editing = nil }
        c?.resume(returning: v)
    }

    // ── 도우미 트리: path = [i, j, …] (맨 위 프리셋의 helpers 안 자리) ──
    nonisolated static func node(_ root: [String: Any], _ path: [Int]) -> [String: Any]? {
        var n: [String: Any]? = root
        for i in path {
            guard let hs = n?["helpers"] as? [[String: Any]], hs.indices.contains(i) else { return nil }
            n = hs[i]
        }
        return n
    }
    /// path 자리를 바꾼 트리 (new 가 nil 이면 뺀다)
    nonisolated static func replacing(_ root: [String: Any], _ path: [Int], _ new: [String: Any]?) -> [String: Any] {
        guard let i = path.first else { return new ?? root }
        var r = root
        var hs = r["helpers"] as? [[String: Any]] ?? []
        guard hs.indices.contains(i) else { return root }
        if path.count == 1 {
            if let new { hs[i] = new } else { hs.remove(at: i) }
        } else {
            hs[i] = replacing(hs[i], Array(path.dropFirst()), new)
        }
        r["helpers"] = hs
        return r
    }
    /// path 자리 아래에 도우미를 더한 트리
    nonisolated static func appending(_ root: [String: Any], _ path: [Int], _ child: [String: Any]) -> [String: Any] {
        guard var parent = node(root, path) else { return root }
        parent["helpers"] = (parent["helpers"] as? [[String: Any]] ?? []) + [child]
        return replacing(root, path, parent)
    }
    /// 그 줄 아래로 몇 단계 더 있나 (도우미가 없으면 0)
    nonisolated static func height(_ n: [String: Any]) -> Int {
        let hs = n["helpers"] as? [[String: Any]] ?? []
        return hs.isEmpty ? 0 : 1 + (hs.map(height).max() ?? 0)
    }
    func saveRoot(_ root: [String: Any]) async -> Bool {
        do { try await Server.shared.post("/api/preset/save", ["preset": root]); await refresh(); return true } catch {
            say("저장하지 못했어요: \(error.localizedDescription)")
            await refresh()
            return false
        }
    }
    /// 가져올 수 있는 구성들 (자기 자신 빼고)
    func others(_ rootId: String) -> [[String: Any]] { list.filter { ($0["id"] as? String) != rootId } }

    func addHelper(_ rootId: String, _ path: [Int]) async {
        guard let root = byId(rootId), let parent = Self.node(root, path) else { return }
        guard var n = await editNode([:], title: "\"\(parent["name"] as? String ?? "")\" 에 도우미 더하기", ok: "더하기", presets: others(rootId)) else { return }
        n["id"] = ""
        guard let cur = byId(rootId) else { return }
        if await saveRoot(Self.appending(cur, path, n)) { say("\"\(n["name"] as? String ?? "")\" 도우미를 더했어요") }
    }
    func editHelper(_ rootId: String, _ path: [Int]) async {
        guard let root = byId(rootId), let n0 = Self.node(root, path) else { return }
        guard let n = await editNode(n0, title: "도우미 고치기: \(n0["name"] as? String ?? "")", ok: "저장", presets: others(rootId)), let cur = byId(rootId) else { return }
        _ = await saveRoot(Self.replacing(cur, path, n))
    }
    func removeHelper(_ rootId: String, _ path: [Int]) async {
        guard let root = byId(rootId), let n = Self.node(root, path) else { return }
        let below = presetCount(n["helpers"] as? [[String: Any]] ?? [])
        guard await asker.ask("도우미를 뺄까요?", "\"\(root["name"] as? String ?? "")\" 구성에서 \"\(n["name"] as? String ?? "")\" 도우미\(below > 0 ? "와 그 아래 도우미 \(below)개" : "")를 빼요. 이 구성으로 이미 띄운 세션은 그대로예요.", ok: "빼기", danger: true) != nil else { return }
        guard let cur = byId(rootId) else { return }
        _ = await saveRoot(Self.replacing(cur, path, nil))
    }
    func remove(_ p: [String: Any]) async {
        guard await asker.ask("프리셋을 지울까요?", "\"\(p["name"] as? String ?? "")\" 프리셋을 지워요. 이 프리셋으로 만든 세션·Job 은 그대로이고, 다른 구성에 가져간 사본도 그대로예요.", ok: "지우기", danger: true) != nil else { return }
        do { try await Server.shared.post("/api/preset/delete", ["id": p["id"] as? String ?? "", "detach": true]) } catch { say(error.localizedDescription) }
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

    /// 나무: 프리셋마다 그 도우미 트리를 들여 쓴다 (4단계까지)
    var tree: [(key: String, rootId: String, p: [String: Any], path: [Int], depth: Int)] {
        var out: [(key: String, rootId: String, p: [String: Any], path: [Int], depth: Int)] = []
        func walk(_ rid: String, _ n: [String: Any], _ path: [Int]) {
            out.append(("\(rid)/\(path.map(String.init).joined(separator: "."))", rid, n, path, path.count))
            guard path.count < 3 else { return }
            for (i, c) in (n["helpers"] as? [[String: Any]] ?? []).enumerated() { walk(rid, c, path + [i]) }
        }
        for r in list { walk(r["id"] as? String ?? "", r, []) }
        return out
    }
}

struct PresetsView: View {
    @EnvironmentObject var wb: WB
    @EnvironmentObject var store: Store
    let hash: String
    var tabId: String = ""
    @StateObject private var m = PresetsModel()
    @StateObject private var acted = ActedHash()

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            VStack(alignment: .leading, spacing: 10) {
                HStack(alignment: .firstTextBaseline, spacing: 12) {
                    Text("프리셋").font(.system(size: 24, weight: .bold)).foregroundStyle(Color.uiInk)
                    Picker("", selection: $m.mode) { Text("캔버스").tag("compose"); Text("목록").tag("list") }
                        .pickerStyle(.segmented).labelsHidden().frame(width: 140)
                        .help("캔버스: 노드 점을 끌어 도우미를 잇고, 노드를 누르면 옆 칸에서 바로 고쳐요")
                    Spacer()
                    if m.mode == "compose" || !m.drafts.isEmpty { saveBar }
                    if m.mode != "compose" { Button("+ 새 프리셋") { Task { _ = await m.edit([:]) } }.buttonStyle(.borderedProminent) }
                }
                Text("새 세션·Job 을 만들 때 골라 쓰는 저장해 둔 구성이에요: 맨 위 세션의 에이전트·모델·effort·권한과, 그 세션이 필요할 때 띄워 일을 맡길 도우미들 (4단계까지). 도우미 줄마다 띄우는 방식과 관계를 직접 담아요. 캔버스에서는 노드 점을 끌어 도우미를 잇고, 노드를 누르면 오른쪽에서 고쳐요. 고친 것은 [저장] 을 눌러야 프리셋에 반영돼요. 세션에서 도우미를 붙인 뒤 [구성 저장] 으로 남길 수도 있어요.")
                    .font(.system(size: 13)).foregroundStyle(Color.uiInk3).fixedSize(horizontal: false, vertical: true)
            }
            .padding(.horizontal, 22).padding(.top, 18)
            if m.mode == "compose" {
                TreeCanvas(m: m.canvas).padding(.horizontal, 22).padding(.bottom, 20)
            } else {
                ScrollView {
                    uiCard {
                        if !m.loaded { Text("불러오는 중…").font(.system(size: 13)).foregroundStyle(Color.uiInk3) }
                        else if m.list.isEmpty { Text("아직 프리셋이 없어요. [+ 새 프리셋] 으로 만들거나, 세션에서 도우미를 붙인 뒤 [구성 저장] 으로 남겨요.").font(.system(size: 13)).foregroundStyle(Color.uiInk3) }
                        ForEach(m.tree, id: \.key) { item in row(item.rootId, item.p, path: item.path) }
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
            let model = m
            m.canvas.startSession = { [weak model] id in
                if id.hasPrefix("new-") { model?.canvas.say("먼저 [저장] 을 눌러 구성을 남겨요"); return }
                if model?.drafts[id] != nil { model?.canvas.say("저장하지 않은 변경은 빼고, 저장된 설정으로 띄워요") }
                wb.newSession(preset: id)
            }
            // 탭을 닫을 때 저장하지 않은 변경이 있으면 묻는다
            if !tabId.isEmpty {
                wb.closeGuardOwner[tabId] = ObjectIdentifier(model)
                wb.closeGuards[tabId] = { [weak model] in
                    guard let model, !model.drafts.isEmpty else { return true }
                    let a = NSAlert()
                    a.messageText = "저장하지 않고 닫을까요?"
                    a.informativeText = "\(model.draftNames.joined(separator: ", ")) 의 고친 내용이 저장되지 않았어요. 닫으면 버려요."
                    a.addButton(withTitle: "버리고 닫기")
                    a.addButton(withTitle: "취소")
                    return a.runModal() == .alertFirstButtonReturn
                }
            }
            // 시험: HF_PRESET_DROP="끌어 온 것>놓은 노드;…" (PresetCompose.swift 맨 위 설명) — 끌어 놓기와 같은 처리를 차례로
            if let steps = ProcessInfo.processInfo.environment["HF_PRESET_DROP"] {
                for st in steps.split(separator: ";") {
                    let kv = st.split(separator: ">", omittingEmptySubsequences: false).map(String.init)
                    await m.canvas.dropped(kv[0], on: kv.count > 1 && !kv[1].isEmpty ? kv[1] : nil)
                    try? await Task.sleep(nanoseconds: 600_000_000)
                }
            }
            // 시험: HF_PRESET_SEL=<구성 id>:<길> 이면 그 노드를 누른 것처럼 (옆 칸 확인용, 맨 위는 "p1:")
            if let k = ProcessInfo.processInfo.environment["HF_PRESET_SEL"] { m.canvas.sel = k }
            // 시험: HF_PRESET_SAVE=<초> 면 그만큼 뒤에 [저장] 을 누른 것처럼
            if let w = ProcessInfo.processInfo.environment["HF_PRESET_SAVE"].flatMap(Double.init) {
                try? await Task.sleep(nanoseconds: UInt64(w * 1_000_000_000))
                await m.saveDrafts()
            }
            while !Task.isCancelled {
                try? await Task.sleep(nanoseconds: 15_000_000_000)
                if m.editing == nil { await m.refresh() }
            }
        }
        .onChange(of: hash) { _, h in act(h) }
        .onDisappear {
            if wb.closeGuardOwner[tabId] == ObjectIdentifier(m) { wb.closeGuards[tabId] = nil; wb.closeGuardOwner[tabId] = nil }
        }
        // 여기서 바꾸면 탐색의 프리셋 나무도 바로 따라오게
        .onReceive(m.$list.dropFirst()) { _ in Task { await store.loadPresets() } }
    }

    /// 저장 막대: 저장 안 한 구성 · [되돌리기] · [저장] (⌘S)
    var saveBar: some View {
        HStack(spacing: 8) {
            if m.drafts.isEmpty {
                Text("모두 저장됨").font(.system(size: 12)).foregroundStyle(Color.uiInk3)
            } else {
                HStack(spacing: 6) {
                    Circle().fill(Color.orange).frame(width: 7, height: 7)
                    Text("저장 안 함: \(m.draftNames.joined(separator: ", "))").font(.system(size: 12)).foregroundStyle(Color.orange).lineLimit(1).truncationMode(.tail)
                }
            }
            Button("되돌리기") { Task { await m.discardDrafts() } }.disabled(m.drafts.isEmpty)
                .help("저장하지 않은 변경을 모두 버리고 저장된 상태로 돌려요")
            Button("저장") { Task { await m.saveDrafts() } }.buttonStyle(.borderedProminent).disabled(m.drafts.isEmpty)
                .keyboardShortcut("s", modifiers: .command)
                .help("고친 구성을 프리셋에 반영해요 (⌘S)")
        }
    }

    /// 주소의 동작: #presets-new · #presets-sub-<id> · #presets-edit-<id> · #presets-run-<id> · #presets-pick-<id>:<자리> (같은 주소는 한 번만)
    func act(_ h: String) {
        guard h != acted.last else { return }
        acted.last = h
        guard let r = h.range(of: "^#presets-(new|sub|edit|run|pick)(?:-(.+))?$", options: .regularExpression) else { return }
        let parts = String(h[r]).dropFirst("#presets-".count).split(separator: "-", maxSplits: 1).map(String.init)
        let what = parts.first ?? ""
        let id = parts.count > 1 ? parts[1].removingPercentEncoding ?? parts[1] : ""
        Task {
            switch what {
            case "new": _ = await m.edit([:])
            case "sub":
                if m.mode == "compose" { m.canvas.sel = treeKey(id, []); await m.canvas.addChild(treeKey(id, []), m.canvas.blank("claude")) }
                else if m.byId(id) != nil { await m.addHelper(id, []) }
            case "edit":
                if m.mode == "compose" { m.canvas.sel = treeKey(id, []) }
                else if let p = m.byId(id) { _ = await m.edit(p) }
            case "pick": if m.mode == "compose" { m.canvas.sel = id }
            case "run": wb.newSession(preset: id)
            default: break
            }
            // 동작을 마치면 주소를 #presets 로 (다시 켜도 그 창이 또 뜨지 않게)
            acted.last = "#presets"
            wb.openWeb("#presets")
        }
    }

    func row(_ rootId: String, _ p: [String: Any], path: [Int]) -> some View {
        let agent = p["agent"] as? String ?? "claude"
        let depth = path.count
        let once = p["once"] as? Bool ?? false
        return HStack(alignment: .top, spacing: 10) {
            if depth > 0 { Text("└").font(.system(size: 12)).foregroundStyle(Color.uiInk3).padding(.leading, CGFloat(depth - 1) * 18) }
            Circle().fill(Color.agent(agent)).frame(width: 8, height: 8).padding(.top, 5)
            VStack(alignment: .leading, spacing: 3) {
                HStack(spacing: 6) {
                    Text(p["name"] as? String ?? "").font(.system(size: 14, weight: .semibold)).foregroundStyle(Color.uiInk)
                    if depth > 0 {
                        smallChip("도우미 · \(depth + 1)단계")
                        smallChip(presetRel(p))
                            .help((p["run"] as? String) == "background" ? "화면 없이 부탁마다 새로 돌아요" : once ? "부탁 하나를 마치면 닫혀요" : "부탁한 세션이 끝날 때까지 남아 맥락을 이어 써요")
                    }
                }
                Text(m.line(p)).font(.system(size: 12)).foregroundStyle(Color.uiInk3)
                if let f = (p["follow"] as? String).flatMap({ $0.isEmpty ? nil : $0 }) {
                    Text("↗ \(m.list.first { $0["id"] as? String == f }?["name"] as? String ?? "원본") 따름 — 일하는 방식과 아래 도우미는 원본을 따라요").font(.system(size: 12)).foregroundStyle(Color.accentColor)
                } else if let d = p["desc"] as? String, !d.isEmpty { Text("맡는 일: \(d)").font(.system(size: 12)).foregroundStyle(Color.uiInk3) }
            }
            Spacer(minLength: 6)
            if depth < 3 { Button("+ 도우미") { Task { await m.addHelper(rootId, path) } }.controlSize(.small).help("이 줄 아래에 도우미를 더해요") }
            if depth == 0 {
                Button("새 세션") { wb.newSession(preset: rootId) }.controlSize(.small).help("이 구성으로 새 세션")
                Button("고치기") { Task { _ = await m.edit(p) } }.controlSize(.small)
                Button("지우기") { Task { await m.remove(p) } }.controlSize(.small)
            } else {
                Button("고치기") { Task { await m.editHelper(rootId, path) } }.controlSize(.small).help("이 도우미의 일하는 방식·관계를 고쳐요")
                Button("빼기") { Task { await m.removeHelper(rootId, path) } }.controlSize(.small).help("이 구성에서 이 도우미를 빼요")
            }
        }
        .padding(.vertical, 8)
        .overlay(alignment: .top) { Rectangle().fill(Color.uiLine2).frame(height: 1) }
    }
}

/// 같은 주소의 동작을 두 번 하지 않게
final class ActedHash: ObservableObject { var last = "" }

/// 프리셋 편집 창 (맨 위 프리셋 또는 도우미 한 줄)
struct PresetEditor: View {
    let req: PresetEditRequest
    @ObservedObject var draft: PresetDraft
    let agents: [AgentInfo]
    let save: () -> Void
    let cancel: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text(req.title).font(.system(size: 15, weight: .semibold))
            if !draft.error.isEmpty { Text("저장하지 못했어요: \(draft.error)").font(.system(size: 12.5)).foregroundStyle(.red) }
            if !req.intro.isEmpty { Text(req.intro).font(.system(size: 12.5)).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true) }
            Text(req.node
                 ? "도우미가 꺼져 있을 때 띄우는 방식(에이전트·모델·권한)과, 부탁받을 때의 관계(보이게·뒤에서, 대화 이어 가기·부탁마다 새로)를 정해요. 프리셋이 없어도 되고, 있으면 값을 가져와 시작할 수 있어요."
                 : "새 세션이나 Job 을 만들 때 골라 쓰는 저장해 둔 구성이에요. 고를 때 값을 복사해 쓰므로, 여기서 고쳐도 이미 만든 세션·Job 은 그대로예요. 도우미는 프리셋 화면에서 줄마다 더하고 고쳐요.")
                .font(.system(size: 12)).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            ScrollView {
                PresetFields(draft: draft, agents: agents, node: req.node, presets: req.presets)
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

}

/// 프리셋·도우미 한 줄의 칸들 (편집 창과 캔버스 옆 칸이 같이 씀). node: 도우미 줄이면 관계 칸까지, compact: 옆 칸 (좁게)
struct PresetFields: View {
    @ObservedObject var draft: PresetDraft
    let agents: [AgentInfo]
    let node: Bool
    let presets: [[String: Any]]
    var compact = false

    var agent: AgentInfo? { agents.first { $0.id == draft.agent } }
    var models: [AgentModel] { agent?.models ?? [] }
    var efforts: [String] { models.first { $0.id == draft.model }?.efforts ?? agent?.efforts ?? [] }
    var defaultEffort: String? { models.first { $0.id == draft.model }?.default_effort }

    var body: some View {
        VStack(alignment: .leading, spacing: compact ? 10 : 12) {
                    field(node ? "역할 이름 (부탁하는 쪽에 보여요)" : "이름") { TextField(node ? "예: 코드 리뷰, 그림 그리기" : "예: 검토용 (읽기만), 개발 팀", text: $draft.name).textFieldStyle(.roundedBorder) }
                    if node {
                        field("프리셋 따르기", note: "고르면 그 구성을 따라요: 일하는 방식과 아래 도우미는 원본의 지금 값을 쓰고(원본을 고치면 따라 바뀜), 이 줄에서는 역할 이름과 관계만 정해요. \"따르지 않음\" 으로 바꾸면 지금 값의 사본이 돼요.") {
                            Picker("", selection: Binding(get: { draft.follow }, set: { v in
                                // 따르던 것을 끊으면 원본의 아래 도우미까지 사본으로
                                if v.isEmpty, let old = presets.first(where: { ($0["id"] as? String) == draft.follow }) { draft.base["helpers"] = old["helpers"] ?? [[String: Any]]() }
                                draft.follow = v
                                if let p = presets.first(where: { ($0["id"] as? String) == v }) { draft.fill(p) }
                            })) {
                                Text(presets.isEmpty ? "저장해 둔 구성이 없어요" : "따르지 않음 (이 줄에서 정함)").tag("")
                                ForEach(presets.indices, id: \.self) { i in
                                    let p = presets[i]
                                    let n = presetCount(p["helpers"] as? [[String: Any]] ?? [])
                                    Text("\(p["name"] as? String ?? "")\(n > 0 ? " · 도우미 \(n)" : "")").tag(p["id"] as? String ?? "")
                                }
                            }
                            .labelsHidden()
                        }
                    }
                    Group {
                    field("에이전트") {
                        Picker("", selection: Binding(get: { draft.agent }, set: { v in draft.agent = v; draft.model = ""; draft.effort = ""; draft.mode = "" })) {
                            ForEach(agents, id: \.id) { a in Text(a.ok == false ? "\(a.name) (설치 안 됨)" : a.name).tag(a.id) }
                        }
                        .labelsHidden()
                    }
                    field("모델", note: agent?.updateNote) {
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
                        if draft.mode != "bypassPermissions" {
                            field("묻지 않고 쓸 도구 (쉼표로)") { TextField("예: Read, Edit, Bash(npm test:*)", text: $draft.tools).textFieldStyle(.roundedBorder) }
                        }
                        VStack(alignment: .leading, spacing: 3) {
                            Toggle("모든 도구 묻지 않고 쓰기", isOn: Binding(get: { draft.mode == "bypassPermissions" }, set: { on in
                                if on { draft.mode = "bypassPermissions" } else if draft.mode == "bypassPermissions" { draft.mode = "" }
                            }))
                            .toggleStyle(.checkbox).font(.system(size: 12.5))
                            Text(allowAllNote).font(.system(size: 11.5)).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                        }
                        field("막을 도구 (쉼표로)", note: "세션에서는 이 도구들을 묻지 않거나 막고, Job 에 고르면 허용 도구·막을 도구 칸을 채워요.") { TextField("예: Bash(git push:*)", text: $draft.deny).textFieldStyle(.roundedBorder) }
                    }
                    if draft.agent == "codex" {
                        field("샌드박스 (Codex)") { Picker("", selection: $draft.sandbox) { ForEach(presetSandboxOpts, id: \.0) { o in Text(o.1).tag(o.0) } }.labelsHidden() }
                        field("승인 (Codex)") { Picker("", selection: $draft.approval) { ForEach(presetApprovalOpts, id: \.0) { o in Text(o.1).tag(o.0) } }.labelsHidden() }
                    }
                    field("맡는 일", note: node ? "부탁하는 쪽이 무엇을 맡기면 좋을지 보는 한 줄이에요." : "이 구성을 다른 곳의 도우미로 가져갈 때 보는 설명이에요.") {
                        TextField(node ? "예: 바뀐 코드를 읽고 문제를 찾아 알려 줌" : "예: 코드를 고치고 테스트까지 돌림", text: $draft.desc).textFieldStyle(.roundedBorder)
                    }
                    }
                    // 따르는 줄: 일하는 방식은 원본에서 (잠김)
                    .disabled(!draft.follow.isEmpty)
                    .opacity(draft.follow.isEmpty ? 1 : 0.6)
                    if node {
                        Divider().id("rel")
                        field("띄우는 방식", note: compact ? "부탁받을 때의 관계예요. 캔버스의 선을 눌러도 여기로 와요." : nil) { Picker("", selection: $draft.run) { ForEach(presetRunOpts, id: \.0) { o in Text(o.1).tag(o.0) } }.labelsHidden() }
                        if draft.run != "background" {
                            Toggle("worktree로 작업", isOn: $draft.workspace).toggleStyle(.checkbox).font(.system(size: 12.5))
                            Text("보이는 세션일 때만. 원래 폴더는 그대로 두고, 바뀐 것은 그 세션의 [바뀐 내용]에서 넣거나 버려요.").font(.system(size: 11.5)).foregroundStyle(.secondary)
                            field("대화", note: "부탁할 때 Claude 가 \"새로 시작\"을 골라 이번만 새 대화로 받게 할 수도 있어요.") {
                                Picker("", selection: $draft.once) { ForEach(presetKeepOpts, id: \.0) { o in Text(o.1).tag(o.0) } }.labelsHidden()
                            }
                        }
                        field("부탁 하나 기다리는 시간", note: "도우미에게 보낸 뒤 이만큼 지나도 끝나지 않으면 기다리기를 그만둬요(도우미는 하던 일을 계속해요). 차례를 기다리는 시간은 따로 재요. 그림 여러 장처럼 오래 걸리는 일이면 늘려요.") {
                            Picker("", selection: $draft.waitMin) {
                                ForEach(presetWaitOpts, id: \.self) { m in Text("\(waitLabel(m))\(m == 30 ? " (기본)" : "")").tag(m) }
                                if !presetWaitOpts.contains(draft.waitMin) { Text(waitLabel(draft.waitMin)).tag(draft.waitMin) }
                            }
                            .labelsHidden()
                        }
                    }
        }
    }

    func field<C: View>(_ label: String, note: String? = nil, @ViewBuilder _ c: () -> C) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(label).font(.system(size: compact ? 11.5 : 12, weight: .medium)).foregroundStyle(.secondary)
            c()
            if let note { Text(note).font(.system(size: 11.5)).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true) }
        }
    }
}
