// 프리셋 조합 (네이티브): 하위 프리셋 나무를 노드 그림으로 보고 끌어 놓아 짠다.
// - 왼쪽 목록의 프리셋을 노드 위에 놓으면 그 노드의 하위가 된다
// - 노드를 다른 노드 위에 놓으면 그리로 옮겨진다 (원래 부모의 하위에서 빠짐)
// - 노드를 왼쪽 목록으로 끌어 오면 하위에서 빠진다 (프리셋은 남음)
// 돌고 도는 연결·4단계 넘기는 놓기 전에 막고 까닭을 알린다 (서버도 같은 검사를 한다).
import SwiftUI

extension PresetsModel {
    func subsOf(_ id: String) -> [String] { byId(id)?["subs"] as? [String] ?? [] }
    func nameOf(_ id: String) -> String { byId(id)?["name"] as? String ?? id }
    /// 그 프리셋 아래에 달린 모든 프리셋
    func descendants(_ id: String) -> Set<String> {
        var out = Set<String>()
        var stack = subsOf(id)
        while let x = stack.popLast() { if out.insert(x).inserted { stack += subsOf(x) } }
        return out
    }
    /// 아래로 몇 단계 더 있나 (하위가 없으면 0)
    func height(_ id: String, _ seen: Set<String> = []) -> Int {
        let s = subsOf(id).filter { !seen.contains($0) }
        return s.isEmpty ? 0 : 1 + (s.map { height($0, seen.union([id])) }.max() ?? 0)
    }
    /// 맨 위에서 가장 깊게 놓인 자리 (맨 위면 0)
    func maxDepth(_ id: String, _ seen: Set<String> = []) -> Int {
        let parents = list.filter { ($0["subs"] as? [String] ?? []).contains(id) }.compactMap { $0["id"] as? String }.filter { !seen.contains($0) }
        return parents.isEmpty ? 0 : 1 + (parents.map { maxDepth($0, seen.union([id])) }.max() ?? 0)
    }

    /// 놓을 수 없으면 까닭 (놓아도 되면 nil)
    func whyNotAttach(_ id: String, to target: String, from old: String?) -> String? {
        if id == target { return "자기 자신의 하위로는 넣을 수 없어요" }
        if old == target { return "이미 \"\(nameOf(target))\" 의 하위예요" }
        if subsOf(target).contains(id), old == nil { return "\"\(nameOf(id))\" 은 이미 \"\(nameOf(target))\" 의 하위예요" }
        if descendants(id).contains(target) { return "\"\(nameOf(target))\" 은 \"\(nameOf(id))\" 의 아래에 있어서, 그 밑에 넣으면 돌고 돌아요" }
        if maxDepth(target) + 1 + height(id) > 3 { return "하위 프리셋은 4단계까지예요 — \"\(nameOf(target))\" 아래로 넣으면 \(maxDepth(target) + 2 + height(id))단계가 돼요" }
        return nil
    }

    /// id 를 target 의 하위로 붙인다. old 가 있으면 그 부모의 하위에서는 뺀다 (옮기기)
    func attach(_ id: String, to target: String, from old: String?) async {
        if let why = whyNotAttach(id, to: target, from: old) { say(why); return }
        guard var t = byId(target) else { return }
        var subs = t["subs"] as? [String] ?? []
        if !subs.contains(id) {
            subs.append(id)
            t["subs"] = subs
            do { try await Server.shared.post("/api/preset/save", ["preset": t]) } catch {
                say("붙이지 못했어요: \(error.localizedDescription)")
                await refresh()
                return
            }
        }
        if let old, !old.isEmpty, var o = byId(old) {
            o["subs"] = (o["subs"] as? [String] ?? []).filter { $0 != id }
            do { try await Server.shared.post("/api/preset/save", ["preset": o]) } catch { say("원래 자리에서 빼지 못했어요: \(error.localizedDescription)") }
        }
        await refresh()
        say(old == nil ? "\"\(nameOf(id))\" 을 \"\(nameOf(target))\" 의 하위로 붙였어요" : "\"\(nameOf(id))\" 을 \"\(nameOf(target))\" 아래로 옮겼어요")
    }

    /// 부모의 하위에서 뺀다 (프리셋은 남음)
    func detachId(_ id: String, from parent: String) async {
        guard var o = byId(parent) else { return }
        o["subs"] = (o["subs"] as? [String] ?? []).filter { $0 != id }
        do { try await Server.shared.post("/api/preset/save", ["preset": o]) } catch { say(error.localizedDescription); return }
        await refresh()
        say("\"\(nameOf(id))\" 을 \"\(nameOf(parent))\" 의 하위에서 뺐어요")
    }

    /// 끌어 온 것: "프리셋id|부모id" (왼쪽 목록에서 오면 부모가 비어 있음)
    func dropped(_ payload: String, on target: String?) async {
        let parts = payload.split(separator: "|", omittingEmptySubsequences: false).map(String.init)
        guard let id = parts.first, byId(id) != nil else { return }
        let old = parts.count > 1 && !parts[1].isEmpty ? parts[1] : nil
        if let target { await attach(id, to: target, from: old) }
        else if let old { await detachId(id, from: old) }
    }
}

/// 그림 위의 노드 하나 (같은 프리셋이 여러 부모 아래에 있으면 노드도 여럿)
struct ComposeNode: Identifiable {
    let id: String          // 나무 속 자리 (맨 위부터 프리셋 id 를 / 로 이은 것)
    let pid: String
    let p: [String: Any]
    let depth: Int
    let parentKey: String?
    let parentId: String?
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

    /// 나무를 자리 잡는다: 잎은 한 줄씩, 부모는 자식들의 가운데 (4단계까지, 돌고 도는 것은 끊음)
    var layout: (nodes: [ComposeNode], rows: CGFloat, depth: Int) {
        let ids = Set(m.list.flatMap { $0["subs"] as? [String] ?? [] })
        let roots = m.list.filter { !ids.contains($0["id"] as? String ?? "") }
        var out: [ComposeNode] = []
        var leaf: CGFloat = 0
        var deepest = 0
        func walk(_ p: [String: Any], _ depth: Int, _ path: [String], _ parentKey: String?, _ parentId: String?) -> CGFloat {
            let pid = p["id"] as? String ?? ""
            let key = path.joined(separator: "/")
            let at = out.count
            out.append(ComposeNode(id: key, pid: pid, p: p, depth: depth, parentKey: parentKey, parentId: parentId))
            deepest = max(deepest, depth)
            var rows: [CGFloat] = []
            if depth < 3 {
                for id in p["subs"] as? [String] ?? [] where !path.contains(id) {
                    if let c = m.byId(id) { rows.append(walk(c, depth + 1, path + [id], key, pid)) }
                }
            }
            let row: CGFloat
            if rows.isEmpty { row = leaf; leaf += 1 } else { row = ((rows.first ?? 0) + (rows.last ?? 0)) / 2 }
            out[at].row = row
            return row
        }
        for (i, r) in (roots.isEmpty ? m.list : roots).enumerated() {
            if i > 0 { leaf += 0.25 }   // 나무 사이를 조금 띄운다
            _ = walk(r, 0, [r["id"] as? String ?? ""], nil, nil)
        }
        return (out, leaf, deepest)
    }

    func origin(_ n: ComposeNode) -> CGPoint { CGPoint(x: pad + CGFloat(n.depth) * (nodeW + gapX), y: pad + n.row * rowH) }

    var body: some View {
        let lay = layout
        HStack(alignment: .top, spacing: 14) {
            palette
            VStack(alignment: .leading, spacing: 8) {
                Text("왼쪽 프리셋을 노드 위에 끌어 놓으면 그 노드의 하위가 돼요. 노드를 다른 노드 위로 끌면 옮겨지고, 왼쪽 목록으로 끌어 오면 하위에서 빠져요. 노드를 두 번 누르면 고쳐요.")
                    .font(.system(size: 12)).foregroundStyle(Color.uiInk3).fixedSize(horizontal: false, vertical: true)
                ScrollView([.horizontal, .vertical]) {
                    canvas(lay)
                }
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

    func node(_ n: ComposeNode) -> some View {
        let agent = n.p["agent"] as? String ?? "claude"
        let run = n.p["run"] as? String ?? ""
        let once = n.p["once"] as? Bool ?? false
        let on = m.over == n.id
        return HStack(spacing: 0) {
            Rectangle().fill(Color.agent(agent)).frame(width: 4)
            VStack(alignment: .leading, spacing: 4) {
                HStack(spacing: 6) {
                    Text(n.p["name"] as? String ?? "").font(.system(size: 13, weight: .semibold)).foregroundStyle(Color.uiInk).lineLimit(1)
                    Spacer(minLength: 0)
                    if n.depth < 3 {
                        Button { Task { await m.addSub(n.p) } } label: { Image(systemName: "plus").font(.system(size: 10, weight: .semibold)).frame(width: 18, height: 18) }
                            .buttonStyle(.borderless).help("이 노드 아래에 하위 프리셋을 새로 만들어 붙여요")
                    }
                }
                Text(m.line(n.p)).font(.system(size: 11)).foregroundStyle(Color.uiInk3).lineLimit(1)
                HStack(spacing: 4) {
                    smallChip("\(n.depth + 1)단계")
                    if n.depth > 0 { smallChip(run == "background" ? "뒤에서" : once ? "일회성" : "지속") }
                    if n.p["workspace"] as? Bool == true { smallChip("worktree") }
                }
            }
            .padding(.horizontal, 10).padding(.vertical, 7)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .leading)
        .background(Color.uiPanel, in: RoundedRectangle(cornerRadius: 10, style: .continuous))
        .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).strokeBorder(on ? Color.accentColor : Color.uiLine, lineWidth: on ? 2 : 1))
        .contentShape(Rectangle())
        .onTapGesture(count: 2) { Task { _ = await m.edit(n.p) } }
        .draggable("\(n.pid)|\(n.parentId ?? "")") { dragChip(n.p) }
        .dropDestination(for: String.self) { items, _ in
            guard let s = items.first else { return false }
            Task { await m.dropped(s, on: n.pid) }
            return true
        } isTargeted: { t in m.over = t ? n.id : (m.over == n.id ? nil : m.over) }
        .contextMenu {
            Button("고치기") { Task { _ = await m.edit(n.p) } }
            Button("이 프리셋으로 새 세션") { wb.newSession(preset: n.pid) }
            if n.depth < 3 { Button("하위 프리셋 새로 만들기") { Task { await m.addSub(n.p) } } }
            if let par = n.parentId { Button("\"\(m.nameOf(par))\" 의 하위에서 빼기") { Task { await m.detachId(n.pid, from: par) } } }
            Divider()
            Button("지우기") { Task { await m.remove(n.p) } }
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

    /// 왼쪽 목록: 모든 프리셋 (끌어서 노드에 놓는다). 노드를 여기로 끌어 오면 하위에서 뺀다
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
                        let used = m.list.filter { ($0["subs"] as? [String] ?? []).contains(id) }.count
                        HStack(spacing: 7) {
                            Circle().fill(Color.agent(p["agent"] as? String ?? "claude")).frame(width: 7, height: 7)
                            VStack(alignment: .leading, spacing: 1) {
                                Text(p["name"] as? String ?? "").font(.system(size: 12.5, weight: .medium)).foregroundStyle(Color.uiInk).lineLimit(1)
                                Text([used > 0 ? "\(used)곳의 하위" : "맨 위", m.subsOf(id).isEmpty ? nil : "하위 \(m.subsOf(id).count)"].compactMap { $0 }.joined(separator: " · "))
                                    .font(.system(size: 11)).foregroundStyle(Color.uiInk3)
                            }
                            Spacer(minLength: 0)
                            Image(systemName: "line.3.horizontal").font(.system(size: 10)).foregroundStyle(Color.uiInk3)
                        }
                        .padding(.horizontal, 8).padding(.vertical, 6)
                        .background(Color.uiPanel, in: RoundedRectangle(cornerRadius: 8, style: .continuous))
                        .overlay(RoundedRectangle(cornerRadius: 8, style: .continuous).strokeBorder(Color.uiLine))
                        .contentShape(Rectangle())
                        .onTapGesture(count: 2) { Task { _ = await m.edit(p) } }
                        .draggable("\(id)|") { dragChip(p) }
                        .help("끌어서 노드 위에 놓으면 그 노드의 하위가 돼요")
                    }
                }
            }
            Text(on ? "놓으면 하위에서 빠져요" : "노드를 여기로 끌어 오면 하위에서 빠져요 (프리셋은 남아요)")
                .font(.system(size: 11)).foregroundStyle(on ? Color.accentColor : Color.uiInk3).fixedSize(horizontal: false, vertical: true)
        }
        .padding(10)
        .frame(width: 236)
        .background(Color.uiPanel.opacity(0.5), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(on ? Color.accentColor : Color.uiLine, lineWidth: on ? 2 : 1))
        .dropDestination(for: String.self) { items, _ in
            guard let s = items.first, s.split(separator: "|", omittingEmptySubsequences: false).count > 1, !s.hasSuffix("|") else { return false }
            Task { await m.dropped(s, on: nil) }
            return true
        } isTargeted: { t in m.over = t ? "palette" : (m.over == "palette" ? nil : m.over) }
    }
}
