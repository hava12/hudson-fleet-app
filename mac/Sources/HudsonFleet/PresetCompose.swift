// 도우미 트리 캔버스 (네이티브): 프리셋 화면의 [캔버스] 와 새 세션 창의 도우미 칸이 같이 쓴다.
// - 노드 오른쪽 점을 끌어 빈 곳에 놓으면 그 아래 새 도우미가 생기고, 다른 노드에 놓으면 그 노드를 이 아래로 옮긴다
// - 판에는 고른 구성 하나의 트리만 그린다. 왼쪽 "구성" 목록에서 누르면 그 구성으로 바뀐다
// - 왼쪽 칸의 새 도우미(Claude Code·Codex·Antigravity)·구성을 노드에 놓으면 그 아래 도우미로 (구성은 사본), 빈 곳에 놓으면 새 구성
//   (새 세션 창은 빈 곳에 놓으면 "이 세션" 아래). 새 도우미 칩은 누르기만 해도 고른 노드(없으면 맨 위) 아래에 더한다
// - 놓기는 노드마다·배경 버튼에 직접 단다: 판 전체에만 달면 버튼(노드·배경) 위에 놓은 것이 판까지 오지 않는다
// - 노드를 끌어 다른 노드에 놓으면 그 아래로 옮긴다
// - 노드를 누르면 오른쪽 칸에서 바로 고친다 (편집 창 없음). 선을 누르면 그 도우미의 관계(보이게·뒤에서, 대화, worktree, 기다림)로
// - 고친 것은 commit 으로 넘긴다: 프리셋 화면은 저장 안 한 초안으로 담아 두고 [저장] 때 서버로 (manualSave), 새 세션 창은 창 안에 바로
// 자기 아래로 옮기기·4단계 넘기기는 놓기 전에 막고 까닭을 알린다 (서버도 단계와 겹친 역할 이름을 검사한다).
// - 저장한 구성을 노드에 놓으면 그 구성을 따르는 줄(follow)이 된다: 일하는 방식과 아래 도우미는 원본의 지금 값(흐리게, 여기서 못 고침),
//   줄에는 역할 이름·관계만. 옆 칸에서 [원본 열기]·[사본으로 떼기]. 원본을 지우면 따르던 줄은 그때 값의 사본으로 바뀐다
// - 위가 "부탁마다 새로" 인데 아래가 "이어 가기" 면 선에 "위 부탁 동안" (위가 닫히면 아래도 닫혀서). 뒤에서 도는 줄 아래로는 붙이지 않는다
// 시험: HF_PRESET_DROP="끌어 온 것>놓은 노드;…" — 끌어 온 것은 a:<에이전트> · p:<프리셋id> · n:<노드> · port:<노드> · sel:<노드>(고르기만) · here:<에이전트>(칩 누르기), 놓은 노드는 "프리셋id:자리", 비면 빈 곳
import AppKit
import Combine
import SwiftUI

func treeKey(_ rid: String, _ path: [Int]) -> String { "\(rid):\(path.map(String.init).joined(separator: "."))" }

/// 도우미 줄이 스스로 담는 값 (그 아래 도우미 빼고) — 옆 칸에서 고친 것은 이것만 저장한다 (그 사이 캔버스에서 바뀐 아래 도우미를 덮지 않게)
let nodeOwnKeys = ["name", "agent", "model", "effort", "mode", "tools", "deny", "sandbox", "approval", "desc", "run", "workspace", "once", "wait_min"]

/// 캔버스 위 노드 하나 (구성 하나의 맨 위, 또는 그 안의 도우미 한 줄)
struct TreeNode: Identifiable {
    let id: String
    let rootId: String
    let path: [Int]
    let p: [String: Any]
    let parentKey: String?
    var row: CGFloat = 0
    /// 이 줄이 따르는 프리셋 id
    var follow: String? = nil
    /// 따르는 줄 아래 (원본의 도우미 — 여기서 못 고침)
    var virtual = false
    var depth: Int { path.count }
}

@MainActor final class TreeCanvasModel: ObservableObject {
    /// 나무들 (맨 위 노드마다 "id")
    @Published var roots: [[String: Any]] = []
    @Published var agents: [AgentInfo] = []
    /// 왼쪽 칸의 저장한 구성 (끌어 놓으면 사본)
    @Published var library: [[String: Any]] = []
    /// 고른 노드 (다른 구성의 노드를 고르면 판도 그 구성으로)
    @Published var sel: String? {
        didSet {
            if let k = sel, let rid = k.split(separator: ":", maxSplits: 1, omittingEmptySubsequences: false).first.map(String.init), rid != focusRoot { focusRoot = rid }
        }
    }
    /// 판에 그리는 구성 (맨 위 노드 id). 없거나 지워졌으면 첫 구성
    @Published var focusRoot: String? {
        didSet { if let k = focusPref, let v = focusRoot { prefs.set(v, forKey: k) } }
    }
    /// 고른 구성을 기억할 설정 이름 (프리셋 화면만)
    var focusPref: String? {
        didSet { if let k = focusPref, focusRoot == nil { focusRoot = pref(k) as? String } }
    }
    /// 판에 그리는 구성
    var shown: [String: Any]? { roots.first { $0["id"] as? String == focusRoot } ?? roots.first }
    /// 선을 눌러 고른 때: 옆 칸이 관계 칸으로 내려간다
    @Published var focusRel = 0
    @Published var linkDrag: (from: String, to: CGPoint)?
    @Published var moveDrag: (key: String, to: CGPoint)?
    @Published var over: String?
    /// 칩을 끌어 판의 빈 곳 위에 있는 동안 (놓으면 무엇이 되는지 보여 줌)
    @Published var dropEmpty = false
    @Published var toast: String?
    /// 저장 중이거나 저장하지 못한 까닭 (옆 칸 위에 보임)
    @Published var status = ""
    let asker = Asker()
    /// [저장] 을 눌러야 반영되나 (프리셋 화면). 아니면 고친 것이 바로 반영 (새 세션 창)
    var manualSave = false
    /// 저장 안 한 구성들 (맨 위 노드 id)
    @Published var unsaved: Set<String> = []
    /// 옆 칸에서 고치고 아직 넘기지 않은 것을 지금 넘긴다 ([저장] 직전)
    var flush: (() async -> Void)?
    var flushKey: String?
    var newNote: String { manualSave ? "새 구성을 만들었어요. 이름과 일하는 방식을 정하고 [저장] 을 눌러요" : "새 구성을 만들었어요. 오른쪽에서 이름과 일하는 방식을 정해요" }
    /// 맨 위 노드를 고칠 수 있나 (새 세션 창의 "이 세션" 은 고른 프리셋 그대로)
    var rootEditable = true
    /// 맨 위 노드 설명 (고칠 수 없을 때 옆 칸에 보임)
    var rootNote = ""
    /// 나무 하나를 저장 (프리셋 화면은 서버, 새 세션 창은 창 안) → 안 되면 까닭
    var commit: (String, [String: Any]) async -> String? = { _, _ in "저장할 곳이 없어요" }
    var createRoot: (([String: Any]) async -> String?)?
    var deleteRoot: ((String) async -> Void)?
    var startSession: ((String) -> Void)?
    private var toastClear: DispatchWorkItem?

    func say(_ t: String) {
        toast = t
        toastClear?.cancel()
        let w = DispatchWorkItem { [weak self] in self?.toast = nil }
        toastClear = w
        DispatchQueue.main.asyncAfter(deadline: .now() + 4, execute: w)
    }

    func parse(_ k: String) -> (String, [Int])? {
        let parts = k.split(separator: ":", maxSplits: 1, omittingEmptySubsequences: false).map(String.init)
        guard let rid = parts.first, root(rid) != nil else { return nil }
        return (rid, (parts.count > 1 ? parts[1] : "").split(separator: ".").compactMap { Int($0) })
    }
    func root(_ id: String) -> [String: Any]? { roots.first { $0["id"] as? String == id } }
    func node(_ k: String) -> [String: Any]? { parse(k).flatMap { r, p in root(r).flatMap { PresetsModel.node($0, p) } } }
    func agentName(_ a: String) -> String { agents.first { $0.id == a }?.name ?? (a == "codex" ? "Codex" : a == "agy" ? "Antigravity" : "Claude Code") }

    /// 같은 자리의 역할 이름과 겹치지 않게 (겹치면 뒤에 숫자)
    func uniqueName(_ name: String, among: [[String: Any]]) -> String {
        let used = Set(among.compactMap { $0["name"] as? String })
        if !used.contains(name) { return name }
        return (2...99).map { "\(name) \($0)" }.first { !used.contains($0) } ?? name
    }
    // ── 따르는 줄 (다른 프리셋을 따름) ──
    /// 일하는 방식 칸 (따르는 줄은 원본에서)
    nonisolated static let workKeys = ["agent", "model", "effort", "mode", "tools", "deny", "sandbox", "approval", "desc"]
    /// 줄마다 따로인 칸 (역할 이름·관계)
    nonisolated static let relKeys = ["name", "run", "workspace", "once", "wait_min"]
    func preset(_ id: String) -> [String: Any]? { library.first { $0["id"] as? String == id } }
    func followId(_ n: [String: Any]) -> String? { (n["follow"] as? String).flatMap { $0.isEmpty ? nil : $0 } }
    func presetName(_ id: String) -> String { preset(id)?["name"] as? String ?? "원본" }
    func lockedNote(_ f: String) -> String { "\"\(presetName(f))\" 프리셋의 도우미예요. 원본 \"\(presetName(f))\" 에서 고쳐요" }
    /// 따르는 줄을 지금 원본 값으로 (원본의 일하는 방식·아래 도우미 + 이 줄의 역할 이름·관계). 원본이 없거나 돌면 그대로
    func resolved(_ n: [String: Any], chain: [String] = []) -> [String: Any] {
        guard let f = followId(n), !chain.contains(f), let src = preset(f) else { return n }
        var o = src
        o["id"] = ""
        o.removeValue(forKey: "subs")
        for k in Self.relKeys { if let v = n[k] { o[k] = v } else { o.removeValue(forKey: k) } }
        o["follow"] = f
        return o
    }
    /// 옆 칸에 보일 줄: 따르는 줄이면 일하는 방식 칸을 원본의 지금 값으로
    func displayNode(_ k: String) -> [String: Any]? {
        guard var n = node(k) else { return nil }
        if followId(n) != nil {
            let r = resolved(n)
            for key in Self.workKeys { if let v = r[key] { n[key] = v } else { n.removeValue(forKey: key) } }
        }
        return n
    }
    /// 풀어 쓴 아래 단계 수 (따르는 줄은 원본의 도우미까지)
    func rheight(_ n: [String: Any], chain: [String] = []) -> Int {
        let r = resolved(n, chain: chain)
        let next = followId(n).map { chain + [$0] } ?? chain
        let kids = r["helpers"] as? [[String: Any]] ?? []
        return kids.isEmpty ? 0 : 1 + (kids.map { rheight($0, chain: next) }.max() ?? 0)
    }
    /// 이 노드 위에 따르는 줄이 있으면 그 원본 id (원본의 도우미라 여기서 못 고침)
    func followAbove(_ key: String) -> String? {
        guard let (rid, path) = parse(key), var cur = root(rid) else { return nil }
        for i in path {
            if let f = followId(cur) { return f }
            guard let kids = cur["helpers"] as? [[String: Any]], i < kids.count else { return nil }
            cur = kids[i]
        }
        return nil
    }
    /// 이 노드 아래에 도우미를 붙일 수 없으면 까닭
    func cannotHold(_ key: String) -> String? {
        if let f = followAbove(key) { return lockedNote(f) }
        guard let n = node(key) else { return nil }
        if let f = followId(n) { return "\"\(n["name"] as? String ?? "")\" 은 \"\(presetName(f))\" 을 따르는 줄이라 아래 도우미는 원본에서 정해요. 옆 칸의 [사본으로 떼기] 를 하면 여기서 더할 수 있어요" }
        if (n["run"] as? String) == "background" { return "뒤에서 도는 도우미는 아래 도우미를 쓰지 않아요 (띄우는 방식을 보이는 세션으로 바꾸면 붙일 수 있어요)" }
        return nil
    }
    /// 저장한 구성을 따르는 줄로 (일하는 방식은 넣는 때의 사본으로도 담아 둠)
    func followNode(_ src: [String: Any]) -> [String: Any] {
        var n: [String: Any] = ["name": src["name"] as? String ?? "도우미", "follow": src["id"] as? String ?? "", "helpers": [[String: Any]]()]
        for k in Self.workKeys { if let v = src[k] { n[k] = v } }
        return n
    }
    func allFollows(_ nodes: [[String: Any]]) -> [String] {
        nodes.flatMap { n in (followId(n).map { [$0] } ?? []) + allFollows(n["helpers"] as? [[String: Any]] ?? []) }
    }
    /// src 를 따르면 rid 구성이 자기 자신을 따라 돌게 되나
    func wouldLoop(_ src: String, in rid: String) -> Bool {
        var seen: Set<String> = []
        func walk(_ id: String) -> Bool {
            if id == rid { return true }
            guard seen.insert(id).inserted, let p = preset(id) else { return false }
            return allFollows(p["helpers"] as? [[String: Any]] ?? []).contains { walk($0) }
        }
        return walk(src)
    }
    /// 이 프리셋을 따르는 줄이 있는 다른 구성 이름들
    func users(of id: String) -> [String] {
        library.filter { ($0["id"] as? String) != id && allFollows($0["helpers"] as? [[String: Any]] ?? []).contains(id) }.compactMap { $0["name"] as? String }
    }

    /// 놓을 수 없으면 까닭. depth: 놓을 노드의 단계(맨 위 0), height: 옮길 것의 아래 단계 수
    func whyNot(depth: Int, height: Int) -> String? {
        depth + 1 + height > 3 ? "도우미는 4단계까지예요 — 여기 놓으면 \(depth + 2 + height)단계가 돼요" : nil
    }

    func save(_ rid: String, _ r: [String: Any]) async -> Bool {
        status = "저장하는 중…"
        if let e = await commit(rid, r) { status = "저장하지 못했어요: \(e)"; say(status); return false }
        status = ""
        return true
    }

    /// key 아래에 도우미 n 을 더하고 고른다
    @discardableResult
    func addChild(_ key: String, _ n0: [String: Any]) async -> Bool {
        if let why = cannotHold(key) { say(why); return false }
        guard let (rid, path) = parse(key), let r = root(rid), let parent = PresetsModel.node(r, path) else { return false }
        var n = n0
        n["id"] = ""
        n.removeValue(forKey: "subs")
        if let f = followId(n), wouldLoop(f, in: rid) { say("\"\(presetName(f))\" 을 따르면 이 구성이 자기 자신을 따라 돌게 돼요"); return false }
        if let why = whyNot(depth: path.count, height: rheight(n)) { say(why); return false }
        let siblings = parent["helpers"] as? [[String: Any]] ?? []
        n["name"] = uniqueName(n["name"] as? String ?? "도우미", among: siblings)
        guard await save(rid, PresetsModel.appending(r, path, n)) else { return false }
        sel = treeKey(rid, path + [siblings.count])
        say("\"\(parent["name"] as? String ?? "")\" 아래에 \"\(n["name"] as? String ?? "")\" 도우미를 넣었어요")
        return true
    }
    /// 칩을 누른 때: 고른 노드 아래에 (고른 것이 없으면 판의 맨 위 아래에)
    func addHere(_ n: [String: Any]) async {
        let target = sel.flatMap { node($0) != nil ? $0 : nil } ?? shown.map { treeKey($0["id"] as? String ?? "", []) }
        guard let target else { say("먼저 [새 구성] 으로 구성을 만들어요"); return }
        await addChild(target, n)
    }
    func blank(_ agent: String) -> [String: Any] {
        ["name": "\(agentName(agent)) 도우미", "agent": agent, "helpers": [[String: Any]]()]
    }

    /// 도우미를 옮긴다 (같은 구성 안이면 자리만, 다른 구성이면 사본을 넣고 원래 자리에서 뺀다)
    func move(_ sKey: String, to tKey: String) async {
        if let f = followAbove(sKey) { say(lockedNote(f)); return }
        if let why = cannotHold(tKey) { say(why); return }
        guard let (sr, sp) = parse(sKey), let (tr, tp) = parse(tKey), let sroot = root(sr), let n = PresetsModel.node(sroot, sp),
              let troot = root(tr), let target = PresetsModel.node(troot, tp) else { return }
        // 맨 위 노드(구성 하나)를 놓으면 그 구성의 사본을 도우미로
        if sp.isEmpty {
            if sr == tr { say("구성을 자기 안에 넣을 수는 없어요"); return }
            await addChild(tKey, n)
            return
        }
        let name = n["name"] as? String ?? ""
        if sr == tr {
            if tp.starts(with: sp) { say("\"\(name)\" 자기 아래로는 옮길 수 없어요"); return }
            if Array(sp.dropLast()) == tp { say("이미 \"\(target["name"] as? String ?? "")\" 아래에 있어요"); return }
            if let why = whyNot(depth: tp.count, height: rheight(n)) { say(why); return }
            var moved = n
            moved["name"] = uniqueName(name, among: target["helpers"] as? [[String: Any]] ?? [])
            let without = PresetsModel.replacing(sroot, sp, nil)
            // 빼낸 자리보다 뒤에 있던 형제 아래로 가면 자리 번호가 하나 당겨진다
            var t = tp
            let k = sp.count - 1
            if t.count > k, Array(t.prefix(k)) == Array(sp.prefix(k)), t[k] > sp[k] { t[k] -= 1 }
            let count = (PresetsModel.node(without, t)?["helpers"] as? [[String: Any]] ?? []).count
            guard await save(sr, PresetsModel.appending(without, t, moved)) else { return }
            sel = treeKey(sr, t + [count])
            say("\"\(name)\" 을 \"\(target["name"] as? String ?? "")\" 아래로 옮겼어요")
        } else {
            if let why = whyNot(depth: tp.count, height: rheight(n)) { say(why); return }
            var copy = n
            copy["name"] = uniqueName(name, among: target["helpers"] as? [[String: Any]] ?? [])
            let count = (target["helpers"] as? [[String: Any]] ?? []).count
            guard await save(tr, PresetsModel.appending(troot, tp, copy)), let cur = root(sr) else { return }
            guard await save(sr, PresetsModel.replacing(cur, sp, nil)) else { return }
            sel = treeKey(tr, tp + [count])
            say("\"\(name)\" 을 \"\(troot["name"] as? String ?? "")\" 구성으로 옮겼어요")
        }
    }

    /// 빼기 (맨 위면 구성 지우기). 아래 도우미가 있으면 묻는다
    func remove(_ key: String) async {
        if let f = followAbove(key) { say(lockedNote(f)); return }
        guard let (rid, path) = parse(key), let r = root(rid), let n = PresetsModel.node(r, path) else { return }
        if path.isEmpty {
            guard let del = deleteRoot else { return }
            let us = users(of: rid)
            let extra = us.isEmpty ? "" : "\n\n이 구성을 따르는 줄이 \(us.count)곳(\(us.joined(separator: ", ")))에 있어요. 그 줄들은 지금 값의 사본으로 바뀌어 그대로 남아요."
            guard await asker.ask("프리셋을 지울까요?", "\"\(n["name"] as? String ?? "")\" 구성을 지워요. 이 구성으로 만든 세션·Job 은 그대로예요.\(extra)", ok: "지우기", danger: true) != nil else { return }
            await del(rid)
            sel = nil
            focusRoot = roots.first.flatMap { $0["id"] as? String }
            return
        }
        let below = presetCount(n["helpers"] as? [[String: Any]] ?? [])
        if below > 0 {
            guard await asker.ask("도우미를 뺄까요?", "\"\(n["name"] as? String ?? "")\" 와 그 아래 도우미 \(below)개를 빼요.", ok: "빼기", danger: true) != nil else { return }
        }
        guard await save(rid, PresetsModel.replacing(r, path, nil)) else { return }
        sel = treeKey(rid, Array(path.dropLast()))
        say("\"\(n["name"] as? String ?? "")\" 을 뺐어요")
    }

    /// 옆 칸에서 고친 값을 그 줄에 담아 저장 (그 줄 자기 값만, 아래 도우미는 지금 것 그대로. 비어 있으면 가져온 구성의 아래 도우미)
    func update(_ key: String, _ d: [String: Any]) async {
        guard let (rid, path) = parse(key), let r = root(rid), var n = PresetsModel.node(r, path) else { return }
        if path.isEmpty && !rootEditable { return }
        if followAbove(key) != nil { return }
        let was = followId(n)
        let now = (d["follow"] as? String).flatMap { $0.isEmpty ? nil : $0 }
        if let now, now == was {
            // 같은 원본을 따르는 채: 역할 이름·관계만 (일하는 방식은 원본에서)
            for k in Self.relKeys { if let v = d[k] { n[k] = v } else { n.removeValue(forKey: k) } }
        } else {
            for k in nodeOwnKeys { if let v = d[k] { n[k] = v } else { n.removeValue(forKey: k) } }
            if let now {
                if wouldLoop(now, in: rid) { say("\"\(presetName(now))\" 을 따르면 이 구성이 자기 자신을 따라 돌게 돼요"); return }
                n["follow"] = now
                n["helpers"] = [[String: Any]]()
            } else {
                n.removeValue(forKey: "follow")
                if was != nil {
                    // 사본으로 떼기: 원본의 아래 도우미까지 사본으로
                    n["helpers"] = d["helpers"] as? [[String: Any]] ?? []
                } else if (n["helpers"] as? [[String: Any]] ?? []).isEmpty, let h = d["helpers"] as? [[String: Any]], !h.isEmpty {
                    n["helpers"] = h
                }
            }
        }
        _ = await save(rid, PresetsModel.replacing(r, path, n))
    }

    /// 끌어 놓기 한 번. payload: a:<에이전트> · p:<프리셋id> · n:<노드> · port:<노드> · sel:<노드>. target: 놓은 노드 (nil 이면 빈 곳)
    func dropped(_ payload: String, on target: String?) async {
        let parts = payload.split(separator: ":", maxSplits: 1, omittingEmptySubsequences: false).map(String.init)
        guard parts.count == 2 else { return }
        let what = parts[0], arg = parts[1]
        switch what {
        case "sel": sel = arg
        case "here": await addHere(blank(arg))   // 칩 누르기와 같은 처리 (시험용)
        case "a":
            if let target { await addChild(target, blank(arg)) }
            else if let make = createRoot { if let id = await make(["name": "새 구성", "agent": arg]) { sel = treeKey(id, []); say(newNote) } }
            else if let r = shown { await addChild(treeKey(r["id"] as? String ?? "", []), blank(arg)) }
        case "p":
            guard let src = library.first(where: { $0["id"] as? String == arg }) else { return }
            if let target { await addChild(target, followNode(src)) }
            else if createRoot == nil, let r = shown { await addChild(treeKey(r["id"] as? String ?? "", []), followNode(src)) }
            else if let make = createRoot {
                var copy = src
                copy["id"] = ""
                copy["name"] = "\(src["name"] as? String ?? "구성") 사본"
                if let id = await make(copy) { sel = treeKey(id, []); say("\"\(src["name"] as? String ?? "")\" 의 사본을 새 구성으로 만들었어요") }
            }
        case "port":
            if let target { if target != arg { await move(target, to: arg) } }
            else { await addChild(arg, blank("claude")) }
        case "n":
            guard let target, target != arg else { return }
            await move(arg, to: target)
        default: break
        }
    }

    /// 고른 구성의 나무를 자리 잡는다: 잎은 한 줄씩, 부모는 자식들의 가운데 (4단계까지)
    var layout: (nodes: [TreeNode], rows: CGFloat, depth: Int) {
        var out: [TreeNode] = []
        var leaf: CGFloat = 0
        var deepest = 0
        func walk(_ rid: String, _ n: [String: Any], _ path: [Int], _ parentKey: String?, _ inFollow: Bool, _ chain: [String]) -> CGFloat {
            let key = treeKey(rid, path)
            let at = out.count
            let f = followId(n)
            let shownNode = resolved(n, chain: chain)
            out.append(TreeNode(id: key, rootId: rid, path: path, p: shownNode, parentKey: parentKey, follow: f, virtual: inFollow))
            deepest = max(deepest, path.count)
            var rows: [CGFloat] = []
            if path.count < 3 {
                let next = f.map { chain + [$0] } ?? chain
                for (i, c) in (shownNode["helpers"] as? [[String: Any]] ?? []).enumerated() { rows.append(walk(rid, c, path + [i], key, inFollow || f != nil, next)) }
            }
            let row: CGFloat
            if rows.isEmpty { row = leaf; leaf += 1 } else { row = ((rows.first ?? 0) + (rows.last ?? 0)) / 2 }
            out[at].row = row
            return row
        }
        if let r = shown { _ = walk(r["id"] as? String ?? "", r, [], nil, false, [r["id"] as? String ?? ""]) }
        return (out, leaf, deepest)
    }
}

/// 선의 관계 요약 (짧게). parentOnce: 위 줄이 "부탁마다 새로" 면 이어 가기는 그 부탁 동안만 (위가 닫히면 아래도 닫혀서)
func relShort(_ p: [String: Any], parentOnce: Bool = false) -> String {
    let wait = (p["wait_min"] as? Int).flatMap { $0 > 0 && $0 != 30 ? " · \(waitLabel($0))" : nil } ?? ""
    if (p["run"] as? String) == "background" { return "뒤에서\(wait)" }
    let once = p["once"] as? Bool ?? false
    return "\(once ? "부탁마다 새로" : parentOnce ? "이어 가기 (위 부탁 동안)" : "이어 가기")\((p["workspace"] as? Bool ?? false) ? " · worktree" : "")\(wait)"
}
/// 위가 "부탁마다 새로" 인 줄인가 (맨 위 세션은 아님. 뒤에서 도는 줄은 늘 부탁마다 새로)
func treeOnce(_ n: TreeNode) -> Bool {
    n.depth > 0 && ((n.p["once"] as? Bool ?? false) || (n.p["run"] as? String) == "background")
}

/// 한 줄 요약: "Codex · 기본 모델 · 샌드박스 read-only"
func treeLine(_ p: [String: Any], _ agents: [AgentInfo]) -> String {
    let agent = p["agent"] as? String ?? "claude"
    let a = agents.first { $0.id == agent }
    let model = (p["model"] as? String).flatMap { m in m.isEmpty ? nil : (a?.models?.first { $0.id == m }?.name ?? m) } ?? "기본 모델"
    let s = { (k: String) in (p[k] as? String).flatMap { $0.isEmpty ? nil : $0 } }
    let perm: [String?] = agent == "codex" ? [s("sandbox").map { "샌드박스 \($0)" }, s("approval").map { "승인 \($0)" }]
        : [s("mode") == "bypassPermissions" ? "모든 도구 허용" : s("mode").map { "권한 \($0)" }]
    return ([a?.name ?? agent, model, s("effort")] + perm).compactMap { $0 }.joined(separator: " · ")
}

/// 캔버스 (왼쪽 칸 + 판 + 오른쪽 옆 칸). compact: 새 세션 창 (왼쪽 칸이 위쪽 줄로, 판이 낮게)
struct TreeCanvas: View {
    @ObservedObject var m: TreeCanvasModel
    var compact = false

    var nodeW: CGFloat { compact ? 196 : 224 }
    var nodeH: CGFloat { compact ? 58 : 66 }
    var gapX: CGFloat { compact ? 64 : 84 }
    var rowH: CGFloat { compact ? 72 : 84 }
    let pad: CGFloat = 18

    var body: some View {
        let lay = m.layout
        Group {
            if compact {
                HStack(alignment: .top, spacing: 10) {
                    VStack(alignment: .leading, spacing: 6) {
                        chipRow
                        board(lay).frame(height: 250)
                    }
                    inspector.frame(width: 270).frame(height: 290)
                }
            } else {
                HStack(alignment: .top, spacing: 12) {
                    palette.frame(width: 200)
                    board(lay)
                    inspector.frame(width: 300)
                }
            }
        }
        .asker(m.asker)
        .overlay(alignment: .bottom) {
            if let t = m.toast { Text(t).font(.system(size: 12.5)).padding(.horizontal, 14).padding(.vertical, 8).background(.regularMaterial, in: Capsule()).padding(.bottom, 12).allowsHitTesting(false) }
        }
    }

    func origin(_ n: TreeNode) -> CGPoint { CGPoint(x: pad + CGFloat(n.depth) * (nodeW + gapX), y: pad + n.row * rowH) }
    func rect(_ n: TreeNode) -> CGRect { CGRect(origin: origin(n), size: CGSize(width: nodeW, height: nodeH)) }
    func hit(_ p: CGPoint, _ nodes: [TreeNode]) -> TreeNode? { nodes.first { rect($0).insetBy(dx: -6, dy: -6).contains(p) } }

    func curve(_ p1: CGPoint, _ p2: CGPoint) -> Path {
        let dx = max(30, abs(p2.x - p1.x) / 2)
        var p = Path()
        p.move(to: p1)
        p.addCurve(to: p2, control1: CGPoint(x: p1.x + dx, y: p1.y), control2: CGPoint(x: p2.x - dx, y: p2.y))
        return p
    }

    // ── 판 ──
    func board(_ lay: (nodes: [TreeNode], rows: CGFloat, depth: Int)) -> some View {
        let byKey = Dictionary(uniqueKeysWithValues: lay.nodes.map { ($0.id, $0) })
        let w = max(compact ? 380 : 520, pad * 2 + CGFloat(lay.depth + 2) * (nodeW + gapX))
        let h = max(compact ? 230 : 300, pad * 2 + max(1, lay.rows) * rowH + 40)
        return ScrollView([.horizontal, .vertical]) {
            ZStack(alignment: .topLeading) {
                Button { m.sel = nil } label: { Color.primary.opacity(0.012).frame(width: w, height: h).contentShape(Rectangle()) }
                    .buttonStyle(.plain)
                    .dropDestination(for: String.self) { items, _ in
                        m.dropEmpty = false
                        guard let s = items.first, s.hasPrefix("a:") || s.hasPrefix("p:") else { return false }
                        Task { await m.dropped(s, on: nil) }
                        return true
                    } isTargeted: { on in m.dropEmpty = on }
                ForEach(lay.nodes.filter { $0.parentKey != nil }) { n in if let pk = n.parentKey, let pn = byKey[pk] { edge(pn, n) } }
                if let l = m.linkDrag, let a = byKey[l.from] {
                    let o = origin(a)
                    curve(CGPoint(x: o.x + nodeW, y: o.y + nodeH / 2), l.to).stroke(Color.accentColor, style: StrokeStyle(lineWidth: 1.6, dash: [5, 4])).allowsHitTesting(false)
                    if hit(l.to, lay.nodes) == nil, a.depth < 3 {
                        Text("놓으면 새 도우미").font(.system(size: 11)).padding(.horizontal, 7).padding(.vertical, 3)
                            .background(.regularMaterial, in: Capsule()).position(x: l.to.x + 52, y: l.to.y - 14).allowsHitTesting(false)
                    }
                }
                ForEach(lay.nodes) { n in node(n, lay.nodes) }
                ForEach(lay.nodes.filter { $0.depth < 3 && !$0.virtual && $0.follow == nil && ($0.p["run"] as? String) != "background" }) { n in port(n, lay.nodes) }
                if let d = m.moveDrag, let n = byKey[d.key] {
                    chip(n.p).position(x: d.to.x, y: d.to.y).allowsHitTesting(false)
                }
                if m.dropEmpty {
                    Text(m.createRoot != nil ? "놓으면 새 구성" : "놓으면 맨 위 아래에 도우미").font(.system(size: 12, weight: .medium)).foregroundStyle(Color.accentColor)
                        .padding(.horizontal, 10).padding(.vertical, 5).background(.regularMaterial, in: Capsule())
                        .position(x: w / 2, y: 22).allowsHitTesting(false)
                }
                if m.roots.isEmpty && !compact {
                    Text("왼쪽에서 Claude Code·Codex 를 끌어 여기에 놓으면 새 구성이 생겨요").font(.system(size: 13)).foregroundStyle(.secondary).padding(30).allowsHitTesting(false)
                }
            }
            .frame(width: w, height: h, alignment: .topLeading)
            .coordinateSpace(name: "pc")
        }
        .defaultScrollAnchor(.topLeading)
        .background(Color.dyn(0xFAFAFA, 0x1B1C1F), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(Color.uiLine))
        .focusable()
        .onDeleteCommand { if let k = m.sel { Task { await m.remove(k) } } }
    }

    func edge(_ a: TreeNode, _ b: TreeNode) -> some View {
        let oa = origin(a), ob = origin(b)
        let p1 = CGPoint(x: oa.x + nodeW, y: oa.y + nodeH / 2), p2 = CGPoint(x: ob.x, y: ob.y + nodeH / 2)
        let path = curve(p1, p2)
        let on = m.sel == b.id
        let mid = CGPoint(x: (p1.x + p2.x) / 2, y: (p1.y + p2.y) / 2)
        let pick = { m.sel = b.id; m.focusRel += 1 }
        return ZStack(alignment: .topLeading) {
            Button(action: pick) {
                path.stroke(on ? Color.accentColor : Color.uiInk3.opacity(b.virtual ? 0.4 : 0.6), style: StrokeStyle(lineWidth: on ? 2.4 : 1.5, dash: b.virtual ? [4, 3] : [])).contentShape(path.strokedPath(StrokeStyle(lineWidth: 12)))
            }
            .buttonStyle(.plain)
            .contentShape(path.strokedPath(StrokeStyle(lineWidth: 12)))
            Button(action: pick) {
                Text(relShort(b.p, parentOnce: treeOnce(a))).font(.system(size: 10.5, weight: .medium)).foregroundStyle(on ? Color.accentColor : Color.uiInk2)
                    .padding(.horizontal, 6).padding(.vertical, 2)
                    .background(Color.uiPanel, in: Capsule())
                    .overlay(Capsule().strokeBorder(on ? Color.accentColor : Color.uiLine))
            }
            .buttonStyle(.plain)
            .help("누르면 이 도우미의 관계(보이게·뒤에서, 대화, worktree, 기다림)를 고쳐요")
            .position(x: mid.x, y: mid.y)
        }
    }

    func node(_ n: TreeNode, _ all: [TreeNode]) -> some View {
        let agent = n.p["agent"] as? String ?? "claude"
        let on = m.sel == n.id
        let target = m.over == n.id
        return Button { m.sel = n.id } label: {
            HStack(spacing: 0) {
                Rectangle().fill(Color.agent(agent)).frame(width: 4)
                VStack(alignment: .leading, spacing: 3) {
                    HStack(spacing: 5) {
                        Text(n.p["name"] as? String ?? "").font(.system(size: 12.5, weight: .semibold)).foregroundStyle(Color.uiInk).lineLimit(1)
                        Spacer(minLength: 0)
                        Text(n.depth == 0 ? (compact ? "이 세션" : "구성") : "\(n.depth + 1)단계").font(.system(size: 10)).foregroundStyle(Color.uiInk3)
                    }
                    Text(treeLine(n.p, m.agents)).font(.system(size: 10.5)).foregroundStyle(Color.uiInk3).lineLimit(1)
                    if let f = n.follow {
                        Text("↗ \(m.presetName(f)) 따름").font(.system(size: 10.5, weight: .medium)).foregroundStyle(Color.accentColor).lineLimit(1)
                    } else if let d = n.p["desc"] as? String, !d.isEmpty, !compact { Text(d).font(.system(size: 10.5)).foregroundStyle(Color.uiInk3).lineLimit(1) }
                }
                .padding(.horizontal, 9).padding(.vertical, 6)
            }
            .frame(width: nodeW, height: nodeH, alignment: .leading)
            .background(Color.uiPanel, in: RoundedRectangle(cornerRadius: 9, style: .continuous))
            .clipShape(RoundedRectangle(cornerRadius: 9, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 9, style: .continuous).strokeBorder(on || target ? Color.accentColor : Color.uiLine, style: StrokeStyle(lineWidth: on || target ? 2 : 1, dash: n.virtual && !(on || target) ? [4, 3] : [])))
            .opacity(n.virtual ? 0.62 : 1)
            .contentShape(RoundedRectangle(cornerRadius: 9))
        }
        .buttonStyle(.plain)
        .help(n.virtual ? m.lockedNote(m.followAbove(n.id) ?? "") : n.follow.map { "\"\(m.presetName($0))\" 프리셋을 따르는 줄 — 일하는 방식과 아래 도우미는 원본을 따라요" } ?? "")
        .simultaneousGesture(
            DragGesture(minimumDistance: 6, coordinateSpace: .named("pc"))
                .onChanged { g in
                    if (n.depth == 0 && compact) || n.virtual { return }
                    m.moveDrag = (n.id, g.location)
                    let t = hit(g.location, all)?.id
                    m.over = t == n.id ? nil : t
                }
                .onEnded { g in
                    let was = m.moveDrag != nil
                    m.moveDrag = nil; m.over = nil
                    guard was, let t = hit(g.location, all), t.id != n.id else { return }
                    Task { await m.dropped("n:\(n.id)", on: t.id) }
                }
        )
        .dropDestination(for: String.self) { items, _ in
            if m.over == n.id { m.over = nil }
            guard let s = items.first, s.hasPrefix("a:") || s.hasPrefix("p:") else { return false }
            Task { await m.dropped(s, on: n.id) }
            return true
        } isTargeted: { on in m.over = on ? n.id : (m.over == n.id ? nil : m.over) }
        .contextMenu {
            if n.depth < 3 && m.cannotHold(n.id) == nil { Button("아래에 도우미 더하기") { Task { await m.addChild(n.id, m.blank("claude")) } } }
            if let f = n.follow ?? (n.virtual ? m.followAbove(n.id) : nil), m.createRoot != nil, m.preset(f) != nil { Button("원본 \"\(m.presetName(f))\" 열기") { m.sel = treeKey(f, []) } }
            if n.depth == 0, let start = m.startSession { Button("이 구성으로 새 세션") { start(n.rootId) } }
            Divider()
            if n.depth == 0 { if m.deleteRoot != nil { Button("구성 지우기…", role: .destructive) { Task { await m.remove(n.id) } } } }
            else if !n.virtual { Button("이 도우미 빼기", role: .destructive) { Task { await m.remove(n.id) } } }
        }
        .position(x: origin(n).x + nodeW / 2, y: origin(n).y + nodeH / 2)
    }

    /// 노드 오른쪽 점: 끌어서 빈 곳에 놓으면 새 도우미, 다른 노드에 놓으면 그 노드를 이 아래로
    func port(_ n: TreeNode, _ all: [TreeNode]) -> some View {
        // 버튼으로 감싸야 macOS 에서 마우스를 받는다 (FlowEditView 와 같은 까닭)
        Button { Task { await m.addChild(n.id, m.blank("claude")) } } label: {
            ZStack {
                Circle().fill(Color.accentColor).frame(width: 13, height: 13)
                Image(systemName: "plus").font(.system(size: 7, weight: .bold)).foregroundStyle(.white)
            }
            .frame(width: 24, height: 24).contentShape(Circle())
        }
        .buttonStyle(.plain)
        .help("끌어서 빈 곳에 놓으면 새 도우미, 다른 노드에 놓으면 그 노드를 이 아래로 옮겨요 (누르면 바로 새 도우미)")
        .simultaneousGesture(
            DragGesture(minimumDistance: 2, coordinateSpace: .named("pc"))
                .onChanged { g in
                    m.linkDrag = (n.id, g.location)
                    let t = hit(g.location, all)?.id
                    m.over = t == n.id ? nil : t
                }
                .onEnded { g in
                    m.linkDrag = nil; m.over = nil
                    let t = hit(g.location, all)
                    if t?.id == n.id { return }
                    Task { await m.dropped("port:\(n.id)", on: t?.id) }
                }
        )
        .position(x: origin(n).x + nodeW, y: origin(n).y + nodeH / 2)
    }

    func chip(_ p: [String: Any]) -> some View {
        HStack(spacing: 6) {
            Circle().fill(Color.agent(p["agent"] as? String ?? "claude")).frame(width: 7, height: 7)
            Text(p["name"] as? String ?? "").font(.system(size: 12, weight: .medium)).lineLimit(1)
        }
        .padding(.horizontal, 10).padding(.vertical, 5)
        .background(Color.uiPanel, in: Capsule())
        .overlay(Capsule().strokeBorder(Color.accentColor))
    }

    var agentList: [(String, String)] {
        let list = m.agents.filter { $0.ok != false }.map { ($0.id, $0.name) }
        return list.isEmpty ? [("claude", "Claude Code"), ("codex", "Codex")] : list
    }

    func paletteItem(_ payload: String, _ agent: String, _ title: String, _ sub: String, help: String, on: Bool = false, tap: (() -> Void)? = nil) -> some View {
        HStack(spacing: 7) {
            Circle().fill(Color.agent(agent)).frame(width: 7, height: 7)
            VStack(alignment: .leading, spacing: 1) {
                Text(title).font(.system(size: 12.5, weight: .medium)).foregroundStyle(Color.uiInk).lineLimit(1)
                if !sub.isEmpty { Text(sub).font(.system(size: 10.5)).foregroundStyle(Color.uiInk3).lineLimit(1) }
            }
            Spacer(minLength: 0)
            Image(systemName: "line.3.horizontal").font(.system(size: 9)).foregroundStyle(Color.uiInk3)
        }
        .padding(.horizontal, 8).padding(.vertical, 6)
        .background(on ? Color.accentColor.opacity(0.12) : Color.uiPanel, in: RoundedRectangle(cornerRadius: 8, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 8, style: .continuous).strokeBorder(on ? Color.accentColor : Color.uiLine, lineWidth: on ? 1.5 : 1))
        .contentShape(Rectangle())
        .onTapGesture { tap?() }
        .draggable(payload) { chip(["name": title, "agent": agent]) }
        .help(help)
    }

    /// 왼쪽 칸 (프리셋 화면)
    var palette: some View {
        VStack(alignment: .leading, spacing: 6) {
            if let make = m.createRoot {
                Button {
                    Task { if let id = await make(["name": "새 구성", "agent": "claude"]) { m.sel = treeKey(id, []); m.say(m.newNote) } }
                } label: { Label("새 구성", systemImage: "plus").frame(maxWidth: .infinity) }
                .controlSize(.regular)
            }
            Text("새 도우미").font(.system(size: 11.5, weight: .semibold)).foregroundStyle(Color.uiInk2).padding(.top, 4)
            ForEach(agentList, id: \.0) { a in
                paletteItem("a:\(a.0)", a.0, a.1, "", help: "누르면 고른 노드 아래에 \(a.1) 도우미. 끌어서 노드에 놓으면 그 아래, 빈 곳에 놓으면 새 구성",
                            tap: { Task { await m.addHere(m.blank(a.0)) } })
            }
            Text("구성").font(.system(size: 11.5, weight: .semibold)).foregroundStyle(Color.uiInk2).padding(.top, 6)
            ScrollView {
                VStack(alignment: .leading, spacing: 4) {
                    if m.library.isEmpty { Text("아직 없어요").font(.system(size: 11.5)).foregroundStyle(Color.uiInk3) }
                    let shownId = m.shown?["id"] as? String
                    ForEach(m.library.indices, id: \.self) { i in
                        let p = m.library[i]
                        let id = p["id"] as? String ?? ""
                        let n = presetCount(p["helpers"] as? [[String: Any]] ?? [])
                        paletteItem("p:\(id)", p["agent"] as? String ?? "claude", p["name"] as? String ?? "", (m.unsaved.contains(id) ? "저장 안 함 · " : "") + (n > 0 ? "도우미 \(n)" : "도우미 없음"),
                                    help: "누르면 판에 이 구성만 보여요. 끌어서 노드에 놓으면 이 구성을 따르는 도우미로 (원본을 고치면 따라 바뀜), 빈 곳에 놓으면 사본 구성",
                                    on: id == shownId, tap: { m.sel = treeKey(id, []) })
                    }
                }
            }
            Text("구성을 누르면 판에 그 구성만 보여요. 노드 오른쪽 점을 끌어 빈 곳에 놓으면 새 도우미, 다른 노드에 놓으면 그 노드를 이 아래로 옮겨요.")
                .font(.system(size: 11)).foregroundStyle(Color.uiInk3).fixedSize(horizontal: false, vertical: true)
        }
        .padding(10)
        .background(Color.uiPanel.opacity(0.5), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(Color.uiLine))
    }

    /// 위쪽 줄 (새 세션 창): 끌어서 노드에 놓는 칩들
    var chipRow: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 6) {
                Text("누르거나 끌어 놓기").font(.system(size: 11)).foregroundStyle(Color.uiInk3)
                ForEach(agentList, id: \.0) { a in
                    paletteItem("a:\(a.0)", a.0, a.1, "", help: "누르면 고른 노드 아래에 \(a.1) 도우미. 끌어서 노드에 놓으면 그 아래", tap: { Task { await m.addHere(m.blank(a.0)) } }).fixedSize()
                }
                ForEach(m.library.indices, id: \.self) { i in
                    let p = m.library[i]
                    let n = presetCount(p["helpers"] as? [[String: Any]] ?? [])
                    paletteItem("p:\(p["id"] as? String ?? "")", p["agent"] as? String ?? "claude", p["name"] as? String ?? "", n > 0 ? "도우미 \(n)" : "",
                                help: "누르면 고른 노드 아래에 이 구성을 따르는 도우미로. 끌어서 노드에 놓아도 돼요", tap: { Task { await m.addHere(m.followNode(p)) } }).fixedSize()
                }
            }
        }
    }

    // ── 오른쪽 옆 칸 ──
    var inspector: some View {
        VStack(alignment: .leading, spacing: 8) {
            if let k = m.sel, let f = m.followAbove(k), let shown = m.layout.nodes.first(where: { $0.id == k }) {
                // 따르는 줄 아래: 원본의 도우미라 여기서는 읽기만
                VStack(alignment: .leading, spacing: 8) {
                    Text("\(shown.depth + 1)단계 도우미 · 원본 \"\(m.presetName(f))\"").font(.system(size: 11.5, weight: .semibold)).foregroundStyle(.secondary)
                    Text(shown.p["name"] as? String ?? "").font(.system(size: 14, weight: .semibold))
                    Text(treeLine(shown.p, m.agents)).font(.system(size: 12)).foregroundStyle(.secondary)
                    if let d = shown.p["desc"] as? String, !d.isEmpty { Text("맡는 일: \(d)").font(.system(size: 12)).foregroundStyle(.secondary) }
                    Text(relShort(shown.p)).font(.system(size: 12)).foregroundStyle(.secondary)
                    Text("\(m.lockedNote(f)). 이 구성에서 바꾸려면 따르는 줄을 골라 [사본으로 떼기] 를 해요.").font(.system(size: 11.5)).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    if m.createRoot != nil, m.preset(f) != nil { Button("원본 열기") { m.sel = treeKey(f, []) }.controlSize(.small) }
                }
                Spacer(minLength: 0)
            } else if let k = m.sel, let n = m.displayNode(k), let (_, path) = m.parse(k) {
                if path.isEmpty && !m.rootEditable {
                    VStack(alignment: .leading, spacing: 6) {
                        Text(n["name"] as? String ?? "이 세션").font(.system(size: 14, weight: .semibold))
                        Text(treeLine(n, m.agents)).font(.system(size: 12)).foregroundStyle(.secondary)
                        Text(m.rootNote).font(.system(size: 11.5)).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                        Button("+ 아래에 도우미") { Task { await m.addChild(k, m.blank("claude")) } }.controlSize(.small)
                    }
                    Spacer(minLength: 0)
                } else {
                    NodeInspector(m: m, key: k, node: n, depth: path.count, compact: compact).id(k)
                }
            } else {
                VStack(alignment: .leading, spacing: 8) {
                    Text("노드를 누르면 여기서 바로 고쳐요").font(.system(size: 13, weight: .semibold))
                    Text("\(m.manualSave ? "고친 것은 위쪽 [저장] 을 눌러야 프리셋에 반영돼요." : "고친 것은 잠시 뒤 저절로 저장돼요.") 선 위의 관계 이름표를 누르면 그 도우미를 어떻게 부를지 — 보이게·뒤에서, 대화 이어 가기·부탁마다 새로, 기다리는 시간 — 를 고쳐요.")
                        .font(.system(size: 12)).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    Text("노드 오른쪽 점을 끌어 빈 곳에 놓으면 새 도우미가 생기고, 고른 도우미는 Delete 키로 빼요. 저장한 구성을 노드에 놓으면 그 구성을 따르는 줄이 돼요 (원본을 고치면 따라 바뀜).")
                        .font(.system(size: 12)).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                }
                Spacer(minLength: 0)
            }
        }
        .padding(12)
        .frame(maxHeight: .infinity, alignment: .top)
        .background(Color.uiPanel.opacity(0.5), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(Color.uiLine))
    }
}

/// 옆 칸에서 고친 것 넘기기: 고칠 때마다 잠시 기다렸다 한 번 (구독은 한 번만 — 화면을 다시 그려도 기다리던 저장이 끊기지 않게)
final class InspectorMemo: ObservableObject {
    /// 마지막으로 저장하려 한 값 (같은 값을 되풀이해 저장하지 않게)
    var lastTried = ""
    private var sub: AnyCancellable?
    func start(_ draft: PresetDraft, _ action: @escaping () -> Void) {
        guard sub == nil else { return }
        sub = draft.objectWillChange.debounce(for: .milliseconds(350), scheduler: DispatchQueue.main).sink { _ in action() }
    }
}

/// 고른 노드를 바로 고치는 옆 칸: 고칠 때마다 잠시 뒤 그 줄만 저장한다
struct NodeInspector: View {
    @ObservedObject var m: TreeCanvasModel
    let key: String
    let depth: Int
    var compact: Bool
    @StateObject private var draft: PresetDraft
    @StateObject private var memo = InspectorMemo()

    init(m: TreeCanvasModel, key: String, node: [String: Any], depth: Int, compact: Bool) {
        self.m = m; self.key = key; self.depth = depth; self.compact = compact
        _draft = StateObject(wrappedValue: PresetDraft(node))
    }

    /// 비교용: 따르는 줄이면 역할 이름·관계·따르는 원본만 (일하는 방식은 원본에서 와서 잠김)
    func signature(_ d: [String: Any]) -> String {
        let fol = d["follow"] as? String ?? ""
        var own: [String: Any] = ["follow": fol]
        for k in fol.isEmpty ? nodeOwnKeys : TreeCanvasModel.relKeys { if let v = d[k] { own[k] = v } }
        return (try? JSONSerialization.data(withJSONObject: own, options: [.sortedKeys])).flatMap { String(data: $0, encoding: .utf8) } ?? ""
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 6) {
                Circle().fill(Color.agent(draft.agent)).frame(width: 8, height: 8)
                Text(depth == 0 ? "구성" : "\(depth + 1)단계 도우미").font(.system(size: 11.5, weight: .semibold)).foregroundStyle(.secondary)
                Spacer()
                let pending = m.manualSave && m.unsaved.contains(m.parse(key)?.0 ?? "")
                Text(!m.status.isEmpty ? m.status : !m.manualSave ? "저절로 저장" : pending ? "저장 안 함" : "저장됨")
                    .font(.system(size: 11)).foregroundStyle(m.status.hasPrefix("저장하지") ? Color.red : pending ? Color.orange : Color.secondary).lineLimit(2)
            }
            if !draft.follow.isEmpty {
                VStack(alignment: .leading, spacing: 5) {
                    Text("↗ \"\(m.presetName(draft.follow))\" 프리셋을 따라요").font(.system(size: 12.5, weight: .semibold)).foregroundStyle(Color.accentColor)
                    Text("일하는 방식과 아래 도우미는 원본을 따르고, 여기서는 역할 이름과 관계만 정해요. 원본을 고치면 다음에 띄울 때부터 반영돼요.")
                        .font(.system(size: 11.5)).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    HStack(spacing: 6) {
                        if m.createRoot != nil, m.preset(draft.follow) != nil { Button("원본 열기") { m.sel = treeKey(draft.follow, []) }.controlSize(.small) }
                        Button("사본으로 떼기") {
                            if let src = m.preset(draft.follow) { draft.base["helpers"] = src["helpers"] ?? [[String: Any]]() }
                            draft.follow = ""
                        }
                        .controlSize(.small).help("원본과 끊고 지금 값(아래 도우미까지)을 이 구성 안의 사본으로 만들어 여기서 고쳐요")
                    }
                }
                .padding(8)
                .background(Color.accentColor.opacity(0.08), in: RoundedRectangle(cornerRadius: 8))
            }
            ScrollViewReader { proxy in
                ScrollView {
                    PresetFields(draft: draft, agents: m.agents, node: depth > 0, presets: m.library.filter { ($0["id"] as? String) != m.parse(key)?.0 }, compact: true)
                        .padding(.trailing, 6)
                }
                .onAppear { if m.focusRel > 0, depth > 0 { DispatchQueue.main.async { withAnimation { proxy.scrollTo("rel", anchor: .top) } } } }
                .onChange(of: m.focusRel) { _, _ in if depth > 0 { withAnimation { proxy.scrollTo("rel", anchor: .top) } } }
            }
            HStack {
                if depth < 3 && draft.follow.isEmpty && draft.run != "background" { Button("+ 아래에 도우미") { Task { await m.addChild(key, m.blank("claude")) } }.controlSize(.small) }
                Spacer()
                if depth == 0, let start = m.startSession, let rid = m.parse(key)?.0 { Button("새 세션") { start(rid) }.controlSize(.small) }
                if depth > 0 || m.deleteRoot != nil {
                    Button(depth == 0 ? "지우기" : "빼기") { Task { await m.remove(key) } }.controlSize(.small)
                }
            }
        }
        .onAppear {
            memo.lastTried = signature(draft.result)
            let (m, key, draft, memo) = (m, key, draft, memo)
            let sig = signature
            // 고친 값을 그 줄에 넘긴다 (프리셋 화면은 저장 안 한 초안에, [저장] 때 서버로)
            let apply: () async -> Void = {
                let d = draft.result
                guard !(d["name"] as? String ?? "").isEmpty else { m.status = "이름을 적어 주세요"; return }
                let s = sig(d)
                guard s != memo.lastTried else { return }
                // 지금 값과 같으면 넘기지 않는다
                if let cur = m.node(key), sig(cur) == s { memo.lastTried = s; return }
                memo.lastTried = s
                await m.update(key, d)
            }
            memo.start(draft) { Task { await apply() } }
            m.flushKey = key
            m.flush = apply
            // 시험: HF_INSPECT_SET="desc=…" 면 옆 칸이 열리고 1초 뒤 그 칸을 고친다 (사람이 고친 것과 같은 길로 저장되는지)
            if let set = ProcessInfo.processInfo.environment["HF_INSPECT_SET"], let eq = set.firstIndex(of: "=") {
                let k = String(set[..<eq]), v = String(set[set.index(after: eq)...])
                DispatchQueue.main.asyncAfter(deadline: .now() + 1) {
                    switch k {
                    case "desc": draft.desc = v
                    case "name": draft.name = v
                    case "wait": draft.waitMin = Int(v) ?? 30
                    case "once": draft.once = v == "1"
                    default: break
                    }
                }
            }
        }
        .onDisappear { if m.flushKey == key { m.flush = nil; m.flushKey = nil } }
    }
}
