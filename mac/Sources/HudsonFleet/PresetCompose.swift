// 프리셋 조합 (네이티브): 저장해 둔 구성마다 도우미 트리를 노드 그림으로 보고 끌어 놓아 짠다.
// - 왼쪽 목록의 프리셋을 노드 위에 놓으면 그 구성의 사본이 그 노드의 도우미가 된다 (그 아래 도우미까지)
// - 도우미 노드를 다른 노드 위에 놓으면 그리로 옮겨진다 (다른 구성으로 옮기면 사본이 가고 원래 자리에서 빠짐)
// - 도우미 노드를 왼쪽 목록으로 끌어 오면 빠진다
// 자기 아래로 옮기기·4단계 넘기는 놓기 전에 막고 까닭을 알린다 (서버도 단계와 겹친 역할 이름을 검사한다).
import SwiftUI

extension PresetsModel {
    /// "프리셋id:0.1" → (프리셋 id, 자리)
    func parseKey(_ k: String) -> (String, [Int])? {
        let parts = k.split(separator: ":", maxSplits: 1, omittingEmptySubsequences: false).map(String.init)
        guard let rid = parts.first, byId(rid) != nil else { return nil }
        return (rid, parsePath(parts.count > 1 ? parts[1] : ""))
    }
    func parsePath(_ s: String) -> [Int] { s.split(separator: ".").compactMap { Int($0) } }
    /// 같은 자리의 역할 이름과 겹치지 않게 (겹치면 뒤에 숫자)
    func uniqueName(_ name: String, among: [[String: Any]]) -> String {
        let used = Set(among.compactMap { $0["name"] as? String })
        if !used.contains(name) { return name }
        return (2...99).map { "\(name) \($0)" }.first { !used.contains($0) } ?? name
    }
    /// 놓을 수 없으면 까닭 (놓아도 되면 nil). depth: 놓을 노드의 단계(맨 위 0), height: 옮길 것의 아래 단계 수
    func whyNot(depth: Int, height: Int) -> String? {
        depth + 1 + height > 3 ? "도우미는 4단계까지예요 — 여기 놓으면 \(depth + 2 + height)단계가 돼요" : nil
    }

    /// 구성(src)의 사본을 tRoot 의 tPath 아래 도우미로
    func addCopy(_ src: [String: Any], to tRoot: String, _ tPath: [Int]) async {
        guard let root = byId(tRoot), let parent = Self.node(root, tPath) else { return }
        var n = src
        n["id"] = ""
        n.removeValue(forKey: "subs")
        if let why = whyNot(depth: tPath.count, height: Self.height(n)) { say(why); return }
        n["name"] = uniqueName(n["name"] as? String ?? "도우미", among: parent["helpers"] as? [[String: Any]] ?? [])
        if await saveRoot(Self.appending(root, tPath, n)) { say("\"\(n["name"] as? String ?? "")\" 을 \"\(parent["name"] as? String ?? "")\" 의 도우미로 넣었어요") }
    }

    /// 도우미를 옮긴다 (같은 구성 안이면 자리만, 다른 구성이면 사본을 넣고 원래 자리에서 뺀다)
    func move(_ sRoot: String, _ sPath: [Int], to tRoot: String, _ tPath: [Int]) async {
        guard let root = byId(sRoot), let n = Self.node(root, sPath), let troot = byId(tRoot), let target = Self.node(troot, tPath) else { return }
        let name = n["name"] as? String ?? ""
        if sRoot == tRoot {
            if tPath.starts(with: sPath) { say("\"\(name)\" 자기 아래로는 옮길 수 없어요"); return }
            if Array(sPath.dropLast()) == tPath { say("이미 \"\(target["name"] as? String ?? "")\" 아래에 있어요"); return }
            if let why = whyNot(depth: tPath.count, height: Self.height(n)) { say(why); return }
            var moved = n
            moved["name"] = uniqueName(name, among: target["helpers"] as? [[String: Any]] ?? [])
            let without = Self.replacing(root, sPath, nil)
            // 빼낸 자리보다 뒤에 있던 형제 아래로 가면 자리 번호가 하나 당겨진다
            var t = tPath
            let k = sPath.count - 1
            if t.count > k, Array(t.prefix(k)) == Array(sPath.prefix(k)), t[k] > sPath[k] { t[k] -= 1 }
            if await saveRoot(Self.appending(without, t, moved)) { say("\"\(name)\" 을 \"\(target["name"] as? String ?? "")\" 아래로 옮겼어요") }
        } else {
            if let why = whyNot(depth: tPath.count, height: Self.height(n)) { say(why); return }
            var copy = n
            copy["name"] = uniqueName(name, among: target["helpers"] as? [[String: Any]] ?? [])
            guard await saveRoot(Self.appending(troot, tPath, copy)), let cur = byId(sRoot) else { return }
            if await saveRoot(Self.replacing(cur, sPath, nil)) { say("\"\(name)\" 을 \"\(troot["name"] as? String ?? "")\" 구성으로 옮겼어요") }
        }
    }

    /// 끌어 온 것: "p:프리셋id" (왼쪽 목록) · "n:프리셋id:자리" (노드, 자리가 비면 맨 위 노드). 놓은 곳: "프리셋id:자리", nil 이면 왼쪽 목록
    func dropped(_ payload: String, on target: String?) async {
        let parts = payload.split(separator: ":", maxSplits: 2, omittingEmptySubsequences: false).map(String.init)
        guard parts.count >= 2 else { return }
        switch parts[0] {
        case "p":
            guard let src = byId(parts[1]), let target, let (tr, tp) = parseKey(target) else { return }
            await addCopy(src, to: tr, tp)
        case "n":
            let sr = parts[1], sp = parsePath(parts.count > 2 ? parts[2] : "")
            if sp.isEmpty {
                // 맨 위 노드(구성 하나)를 놓으면 그 구성의 사본을 도우미로
                guard let src = byId(sr), let target, let (tr, tp) = parseKey(target) else { return }
                await addCopy(src, to: tr, tp)
                return
            }
            guard let target else {
                guard let root = byId(sr), Self.node(root, sp) != nil else { return }
                let name = Self.node(root, sp)?["name"] as? String ?? ""
                if await saveRoot(Self.replacing(root, sp, nil)) { say("\"\(name)\" 을 \"\(root["name"] as? String ?? "")\" 구성에서 뺐어요") }
                return
            }
            guard let (tr, tp) = parseKey(target) else { return }
            await move(sr, sp, to: tr, tp)
        default: break
        }
    }
}

/// 그림 위의 노드 하나 (구성 하나의 맨 위, 또는 그 안의 도우미 한 줄)
struct ComposeNode: Identifiable {
    let id: String          // "프리셋id:자리"
    let rootId: String
    let path: [Int]
    let p: [String: Any]
    let parentKey: String?
    var depth: Int { path.count }
    var row: CGFloat = 0
}

/// 노드 사이 줄 (부모 오른쪽 가운데 → 자식 왼쪽 가운데, 부드러운 곡선)
struct ComposeEdges: Shape {
    let segs: [(CGPoint, CGPoint)]
    func path(in rect: CGRect) -> Path {
        var p = Path()
        for (a, b) in segs {
            let mid = (a.x + b.x) / 2
            p.move(to: a)
            p.addCurve(to: b, control1: CGPoint(x: mid, y: a.y), control2: CGPoint(x: mid, y: b.y))
        }
        return p
    }
}

struct PresetComposer: View {
    @EnvironmentObject var wb: WB
    @ObservedObject var m: PresetsModel

    let nodeW: CGFloat = 236
    let nodeH: CGFloat = 74
    let gapX: CGFloat = 56
    let rowH: CGFloat = 90
    let pad: CGFloat = 20

    /// 나무를 자리 잡는다: 잎은 한 줄씩, 부모는 자식들의 가운데 (4단계까지)
    var layout: (nodes: [ComposeNode], rows: CGFloat, depth: Int) {
        var out: [ComposeNode] = []
        var leaf: CGFloat = 0
        var deepest = 0
        func walk(_ rid: String, _ n: [String: Any], _ path: [Int], _ parentKey: String?) -> CGFloat {
            let key = "\(rid):\(path.map(String.init).joined(separator: "."))"
            let at = out.count
            out.append(ComposeNode(id: key, rootId: rid, path: path, p: n, parentKey: parentKey))
            deepest = max(deepest, path.count)
            var rows: [CGFloat] = []
            if path.count < 3 {
                for (i, c) in (n["helpers"] as? [[String: Any]] ?? []).enumerated() { rows.append(walk(rid, c, path + [i], key)) }
            }
            let row: CGFloat
            if rows.isEmpty { row = leaf; leaf += 1 } else { row = ((rows.first ?? 0) + (rows.last ?? 0)) / 2 }
            out[at].row = row
            return row
        }
        for (i, r) in m.list.enumerated() {
            if i > 0 { leaf += 0.25 }   // 나무 사이를 조금 띄운다
            _ = walk(r["id"] as? String ?? "", r, [], nil)
        }
        return (out, leaf, deepest)
    }

    func origin(_ n: ComposeNode) -> CGPoint { CGPoint(x: pad + CGFloat(n.depth) * (nodeW + gapX), y: pad + n.row * rowH) }

    var body: some View {
        let lay = layout
        HStack(alignment: .top, spacing: 14) {
            palette
            VStack(alignment: .leading, spacing: 8) {
                Text("왼쪽 프리셋을 노드 위에 끌어 놓으면 그 구성의 사본이 그 노드의 도우미가 돼요. 도우미 노드를 다른 노드 위로 끌면 옮겨지고, 왼쪽 목록으로 끌어 오면 빠져요. 노드를 두 번 누르면 고쳐요.")
                    .font(.system(size: 12)).foregroundStyle(Color.uiInk3).fixedSize(horizontal: false, vertical: true)
                ScrollView([.horizontal, .vertical]) {
                    canvas(lay)
                }
                .defaultScrollAnchor(.topLeading)
                .background(Color.dyn(0xFAFAFA, 0x1B1C1F), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
                .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(Color.uiLine))
            }
        }
    }

    func canvas(_ lay: (nodes: [ComposeNode], rows: CGFloat, depth: Int)) -> some View {
        let byKey = Dictionary(uniqueKeysWithValues: lay.nodes.map { ($0.id, $0) })
        let segs: [(CGPoint, CGPoint)] = lay.nodes.compactMap { n in
            guard let pk = n.parentKey, let pn = byKey[pk] else { return nil }
            let a = origin(pn), b = origin(n)
            return (CGPoint(x: a.x + nodeW, y: a.y + nodeH / 2), CGPoint(x: b.x, y: b.y + nodeH / 2))
        }
        let w = pad * 2 + CGFloat(lay.depth + 1) * nodeW + CGFloat(lay.depth) * gapX
        let h = pad * 2 + max(1, lay.rows) * rowH - (rowH - nodeH)
        return ZStack(alignment: .topLeading) {
            ComposeEdges(segs: segs).stroke(Color.uiInk3.opacity(0.55), style: StrokeStyle(lineWidth: 1.5, lineCap: .round))
            ForEach(lay.nodes) { n in
                let o = origin(n)
                node(n).frame(width: nodeW, height: nodeH).position(x: o.x + nodeW / 2, y: o.y + nodeH / 2)
            }
            if m.loaded && m.list.isEmpty {
                Text("아직 프리셋이 없어요. 왼쪽 [+ 새 프리셋] 으로 만들어요.").font(.system(size: 13)).foregroundStyle(Color.uiInk3).padding(pad)
            }
        }
        .frame(width: max(w, 400), height: max(h, 160), alignment: .topLeading)
    }

    func edit(_ n: ComposeNode) {
        Task {
            if n.depth == 0 { _ = await m.edit(n.p) } else { await m.editHelper(n.rootId, n.path) }
        }
    }

    func node(_ n: ComposeNode) -> some View {
        let agent = n.p["agent"] as? String ?? "claude"
        let on = m.over == n.id
        return HStack(spacing: 0) {
            Rectangle().fill(Color.agent(agent)).frame(width: 4)
            VStack(alignment: .leading, spacing: 4) {
                HStack(spacing: 6) {
                    Text(n.p["name"] as? String ?? "").font(.system(size: 13, weight: .semibold)).foregroundStyle(Color.uiInk).lineLimit(1)
                    Spacer(minLength: 0)
                    if n.depth < 3 {
                        Button { Task { await m.addHelper(n.rootId, n.path) } } label: { Image(systemName: "plus").font(.system(size: 10, weight: .semibold)).frame(width: 18, height: 18) }
                            .buttonStyle(.borderless).help("이 노드 아래에 도우미를 더해요")
                    }
                }
                Text(m.line(n.p)).font(.system(size: 11)).foregroundStyle(Color.uiInk3).lineLimit(1)
                HStack(spacing: 4) {
                    smallChip(n.depth == 0 ? "구성" : "\(n.depth + 1)단계")
                    if n.depth > 0 { smallChip(presetRel(n.p)) }
                }
            }
            .padding(.horizontal, 10).padding(.vertical, 7)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .leading)
        .background(Color.uiPanel, in: RoundedRectangle(cornerRadius: 10, style: .continuous))
        .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).strokeBorder(on ? Color.accentColor : Color.uiLine, lineWidth: on ? 2 : 1))
        .contentShape(Rectangle())
        .onTapGesture(count: 2) { edit(n) }
        .draggable("n:\(n.rootId):\(n.path.map(String.init).joined(separator: "."))") { dragChip(n.p) }
        .dropDestination(for: String.self) { items, _ in
            guard let s = items.first else { return false }
            Task { await m.dropped(s, on: n.id) }
            return true
        } isTargeted: { t in m.over = t ? n.id : (m.over == n.id ? nil : m.over) }
        .contextMenu {
            Button("고치기") { edit(n) }
            if n.depth == 0 { Button("이 구성으로 새 세션") { wb.newSession(preset: n.rootId) } }
            if n.depth < 3 { Button("도우미 더하기") { Task { await m.addHelper(n.rootId, n.path) } } }
            Divider()
            if n.depth == 0 { Button("지우기") { Task { await m.remove(n.p) } } }
            else { Button("이 구성에서 빼기") { Task { await m.removeHelper(n.rootId, n.path) } } }
        }
    }

    func dragChip(_ p: [String: Any]) -> some View {
        HStack(spacing: 6) {
            Circle().fill(Color.agent(p["agent"] as? String ?? "claude")).frame(width: 7, height: 7)
            Text(p["name"] as? String ?? "").font(.system(size: 12.5, weight: .medium))
        }
        .padding(.horizontal, 10).padding(.vertical, 6)
        .background(Color.uiPanel, in: Capsule())
        .overlay(Capsule().strokeBorder(Color.uiLine))
    }

    /// 왼쪽 목록: 모든 프리셋 (끌어서 노드에 놓으면 사본이 도우미로). 도우미 노드를 여기로 끌어 오면 빠진다
    var palette: some View {
        let on = m.over == "palette"
        return VStack(alignment: .leading, spacing: 6) {
            HStack {
                Text("프리셋").font(.system(size: 12, weight: .semibold)).foregroundStyle(Color.uiInk2)
                Spacer()
                Button("+ 새 프리셋") { Task { _ = await m.edit([:]) } }.controlSize(.small)
            }
            ScrollView {
                VStack(alignment: .leading, spacing: 4) {
                    ForEach(m.list.indices, id: \.self) { i in
                        let p = m.list[i]
                        let id = p["id"] as? String ?? ""
                        let n = presetCount(p["helpers"] as? [[String: Any]] ?? [])
                        HStack(spacing: 7) {
                            Circle().fill(Color.agent(p["agent"] as? String ?? "claude")).frame(width: 7, height: 7)
                            VStack(alignment: .leading, spacing: 1) {
                                Text(p["name"] as? String ?? "").font(.system(size: 12.5, weight: .medium)).foregroundStyle(Color.uiInk).lineLimit(1)
                                Text(n > 0 ? "도우미 \(n)" : "도우미 없음").font(.system(size: 11)).foregroundStyle(Color.uiInk3)
                            }
                            Spacer(minLength: 0)
                            Image(systemName: "line.3.horizontal").font(.system(size: 10)).foregroundStyle(Color.uiInk3)
                        }
                        .padding(.horizontal, 8).padding(.vertical, 6)
                        .background(Color.uiPanel, in: RoundedRectangle(cornerRadius: 8, style: .continuous))
                        .overlay(RoundedRectangle(cornerRadius: 8, style: .continuous).strokeBorder(Color.uiLine))
                        .contentShape(Rectangle())
                        .onTapGesture(count: 2) { Task { _ = await m.edit(p) } }
                        .draggable("p:\(id)") { dragChip(p) }
                        .help("끌어서 노드 위에 놓으면 이 구성의 사본이 그 노드의 도우미가 돼요")
                    }
                }
            }
            Text(on ? "놓으면 그 구성에서 빠져요" : "도우미 노드를 여기로 끌어 오면 그 구성에서 빠져요 (프리셋은 남아요)")
                .font(.system(size: 11)).foregroundStyle(on ? Color.accentColor : Color.uiInk3).fixedSize(horizontal: false, vertical: true)
        }
        .padding(10)
        .frame(width: 236)
        .background(Color.uiPanel.opacity(0.5), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(on ? Color.accentColor : Color.uiLine, lineWidth: on ? 2 : 1))
        .dropDestination(for: String.self) { items, _ in
            guard let s = items.first, s.hasPrefix("n:"), !s.hasSuffix(":") else { return false }
            Task { await m.dropped(s, on: nil) }
            return true
        } isTargeted: { t in m.over = t ? "palette" : (m.over == "palette" ? nil : m.over) }
    }
}
