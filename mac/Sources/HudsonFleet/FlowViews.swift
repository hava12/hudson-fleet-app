// 워크플로우 실행(#flow-N)과 워크플로우 자세히(#wf-<id>) — 네이티브. 웹의 단계 그래프와 같은 그림.
// 그래프: 앞 단계가 없는 단계를 왼쪽에, needs 를 따라 오른쪽으로 (같은 줄은 동시에 돈다). 갈림길 조건(실패하면·끝나면·고른 보기)을 줄 위에 적고,
//         앞 단계 결과가 조건에 맞으면 진하게, 끝났는데 안 맞으면 흐리게.
// 실행: 진행 막대, 승인 칸(앞 단계 결과·결과물 미리 보기·메모·승인/거절/보기), 단계를 누르면 그 Job 실행을 아래에.
// 자세히: 실행·고치기(그래프 편집기는 웹 탭)·지우기, 예약, 앞뒤 워크플로우, 최근 30번, 단계 그래프와 고른 단계 설명, 최근 실행.
import SwiftUI

struct GStep: Identifiable {
    let id: String
    let needs: [String]
    let when: [String: String]
    let status: String
    let kind: String
    let title: String
    let sub: String
    let choice: String?
}

/// 단계 상태 아이콘
@ViewBuilder func stepIcon(_ st: String, size: CGFloat = 18) -> some View {
    switch st {
    case "success": Image(systemName: "checkmark.circle.fill").font(.system(size: size)).foregroundStyle(Color.uiInk)
    case "failed": Image(systemName: "xmark.circle.fill").font(.system(size: size)).foregroundStyle(Color.dyn(0xB3261E, 0xF87171))
    case "running": ProgressView().controlSize(.small).frame(width: size, height: size)
    case "waiting": Image(systemName: "hand.raised.circle.fill").font(.system(size: size)).foregroundStyle(Color.waitC)
    case "stopped": Image(systemName: "stop.circle.fill").font(.system(size: size)).foregroundStyle(Color.idleC)
    default: Image(systemName: "circle.dashed").font(.system(size: size)).foregroundStyle(Color.idleC)
    }
}

/// 줄 모음 (부모 → 자식 곡선)
struct GraphEdges: Shape {
    let segs: [(CGPoint, CGPoint)]
    func path(in rect: CGRect) -> Path {
        var p = Path()
        for (a, b) in segs {
            let mx = (a.x + b.x) / 2
            p.move(to: a)
            p.addCurve(to: b, control1: CGPoint(x: mx, y: a.y), control2: CGPoint(x: mx, y: b.y))
        }
        return p
    }
}

/// 화살촉 (오른쪽을 향함)
struct GraphHeads: Shape {
    let at: [CGPoint]
    func path(in rect: CGRect) -> Path {
        var p = Path()
        for b in at {
            p.move(to: CGPoint(x: b.x - 7, y: b.y - 4)); p.addLine(to: b); p.addLine(to: CGPoint(x: b.x - 7, y: b.y + 4)); p.closeSubpath()
        }
        return p
    }
}

struct FlowGraph: View {
    let steps: [GStep]
    var selected: String? = nil
    var def = false
    let pick: (String) -> Void

    let W: CGFloat = 214, H: CGFloat = 76, GX: CGFloat = 64, GY: CGFloat = 18, P: CGFloat = 20

    struct Edge { let a: CGPoint; let b: CGPoint; let state: Int; let label: String?; let tone: Int }  // state 0 아직 1 맞음 2 안 맞음 · tone 0 실패 1 끝나면 2 보기

    var body: some View {
        let (pos, width, height) = layout()
        let edges = edgeList(pos)
        ScrollView(.horizontal, showsIndicators: true) {
            ZStack(alignment: .topLeading) {
                ForEach(0..<3, id: \.self) { k in
                    let es = edges.filter { $0.state == k }
                    let color: Color = k == 1 ? Color.uiInk2 : Color.uiInk3.opacity(k == 2 ? 0.28 : 0.6)
                    GraphEdges(segs: es.map { ($0.a, CGPoint(x: $0.b.x - 4, y: $0.b.y)) })
                        .stroke(color, style: StrokeStyle(lineWidth: k == 1 ? 1.8 : 1.4, lineCap: .round, dash: k == 2 ? [4, 4] : []))
                    GraphHeads(at: es.map(\.b)).fill(color)
                }
                ForEach(edges.indices, id: \.self) { i in
                    if let l = edges[i].label {
                        let e = edges[i]
                        Text(l).font(.system(size: 11, weight: .medium))
                            .foregroundStyle(e.tone == 0 ? Color.dyn(0xB3261E, 0xF87171) : e.tone == 1 ? Color.uiInk3 : Color.workInk)
                            .opacity(e.state == 2 ? 0.45 : 1)
                            .padding(.horizontal, 4)
                            .background(Color.uiGround, in: RoundedRectangle(cornerRadius: 4))
                            .position(x: (e.a.x + e.b.x) / 2, y: (e.a.y + e.b.y) / 2 - 9)
                    }
                }
                ForEach(steps) { st in
                    if let p = pos[st.id] { node(st).frame(width: W, height: H).position(x: p.x + W / 2, y: p.y + H / 2) }
                }
            }
            .frame(width: width, height: height, alignment: .topLeading)
        }
    }

    /// 자리: 단계의 깊이(앞 단계 중 가장 깊은 것 + 1)마다 한 칸, 칸 안에서는 가운데 맞춤
    func layout() -> ([String: CGPoint], CGFloat, CGFloat) {
        let byId = Dictionary(steps.map { ($0.id, $0) }, uniquingKeysWith: { a, _ in a })
        var level: [String: Int] = [:]
        func lv(_ id: String, _ depth: Int) -> Int {
            if let v = level[id] { return v }
            guard let st = byId[id], !st.needs.isEmpty, depth <= steps.count else { level[id] = 0; return 0 }
            let v = 1 + (st.needs.map { lv($0, depth + 1) }.max() ?? 0)
            level[id] = v
            return v
        }
        steps.forEach { _ = lv($0.id, 0) }
        var cols: [[GStep]] = []
        for st in steps {
            let l = level[st.id] ?? 0
            while cols.count <= l { cols.append([]) }
            cols[l].append(st)
        }
        let rows = cols.map(\.count).max() ?? 1
        let width = P * 2 + CGFloat(cols.count) * W + CGFloat(max(cols.count - 1, 0)) * GX
        let height = P * 2 + CGFloat(rows) * H + CGFloat(max(rows - 1, 0)) * GY
        var pos: [String: CGPoint] = [:]
        for (ci, c) in cols.enumerated() {
            let top = P + CGFloat(rows - c.count) * (H + GY) / 2
            for (ri, st) in c.enumerated() { pos[st.id] = CGPoint(x: P + CGFloat(ci) * (W + GX), y: top + CGFloat(ri) * (H + GY)) }
        }
        return (pos, width, height)
    }

    func edgeList(_ pos: [String: CGPoint]) -> [Edge] {
        let byId = Dictionary(steps.map { ($0.id, $0) }, uniquingKeysWith: { a, _ in a })
        var out: [Edge] = []
        for st in steps {
            for n in st.needs {
                guard let a = pos[n], let b = pos[st.id] else { continue }
                let up = byId[n]
                let cond = st.when[n] ?? "success"
                let met: Bool = up?.status == "success" ? (cond == "success" || cond == "always" || (cond != "failure" && up?.choice == cond))
                    : up?.status == "failed" ? (cond == "failure" || cond == "always") : false
                let dead = !met && ["success", "failed", "skipped"].contains(up?.status ?? "")
                let label: String? = cond == "success" ? nil : cond == "failure" ? (up?.kind == "approve" ? "거절하면" : "실패하면") : cond == "always" ? "끝나면" : cond
                out.append(Edge(a: CGPoint(x: a.x + W, y: a.y + H / 2), b: CGPoint(x: b.x, y: b.y + H / 2), state: met ? 1 : dead ? 2 : 0, label: label, tone: cond == "failure" ? 0 : cond == "always" ? 1 : 2))
            }
        }
        return out
    }

    func node(_ st: GStep) -> some View {
        let on = selected == st.id
        let border: Color = on ? Color.uiInk : st.status == "waiting" ? Color.waitC : st.status == "running" ? Color.workC : Color.uiLine
        return Button { pick(st.id) } label: {
            HStack(alignment: .top, spacing: 9) {
                if def {
                    Image(systemName: st.kind == "approve" ? "hand.raised" : "play.fill").font(.system(size: 11, weight: .semibold))
                        .foregroundStyle(st.kind == "approve" ? Color.waitInk : Color.workInk)
                        .frame(width: 22, height: 22)
                        .background(st.kind == "approve" ? Color.waitBg : Color.workBg, in: RoundedRectangle(cornerRadius: 6))
                } else {
                    stepIcon(st.status).frame(width: 22, height: 22)
                }
                VStack(alignment: .leading, spacing: 3) {
                    Text(st.title).font(.system(size: 13, weight: .semibold)).foregroundStyle(Color.uiInk).lineLimit(1)
                    Text(st.sub).font(.system(size: 11.5)).foregroundStyle(Color.uiInk3).lineLimit(2).multilineTextAlignment(.leading)
                }
                Spacer(minLength: 0)
            }
            .padding(10)
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            .background(Color.uiPanel, in: RoundedRectangle(cornerRadius: 10, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).strokeBorder(border, lineWidth: on || st.status == "waiting" || st.status == "running" ? 2 : 1))
            .opacity(st.status == "skipped" ? 0.55 : 1)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .help("\(st.title), \(st.sub)")
    }
}

// MARK: - 워크플로우 실행

func whenMap(_ d: [String: Any]?) -> [String: String] { (d as? [String: String]) ?? [:] }

/// 실행 중 단계 아래 줄 (웹 nodeSub 와 같음)
func runStepSub(_ st: [String: Any]) -> String {
    let status = st.str("status") ?? ""
    if st.str("kind") == "approve" {
        if let c = st.str("choice") { return "고른 것: \(c)" }
        return ["waiting": "나를 기다림", "success": "승인함", "failed": "거절함", "pending": "앞 단계를 기다림", "skipped": "건너뜀", "stopped": "멈춤"][status] ?? status
    }
    if status == "skipped", st.str("note") == "고르지 않은 갈래" { return "건너뜀 (고르지 않은 갈래)" }
    if status == "pending" { return st.str("context") == "fresh" ? "앞 단계를 기다림, 새 대화" : "앞 단계를 기다림" }
    let run = st.dict("run")
    let t = run.map { took($0.num("started_at"), $0.num("ended_at")) } ?? ""
    let extra = [run?["resumed_from"] is NSNumber ? "대화 이어 감" : nil, st.list("artifacts").isEmpty ? nil : "결과물 \(st.list("artifacts").count)"].compactMap { $0 }.joined(separator: ", ")
    return "\(runStatusName[status] ?? status)\(t.isEmpty ? "" : " \(t)")\(extra.isEmpty ? "" : ", \(extra)")"
}

@MainActor final class FlowRunModel: ObservableObject {
    var device: String?
    @Published var fr: [String: Any]?
    @Published var steps: [[String: Any]] = []
    @Published var upstream: String?
    @Published var error: String?
    @Published var toast: String?
    @Published var sel: String?
    @Published var notes: [String: String] = [:]
    private var sig = ""

    func load(_ id: Int) async {
        do {
            let d = try await Server.shared.raw("/api/flow-runs/\(id)", device: device)
            guard let o = try JSONSerialization.jsonObject(with: d) as? [String: Any] else { return }
            if let e = o["error"] as? String { error = e; return }
            let s = String(decoding: d, as: UTF8.self)
            guard s != sig else { return }
            sig = s
            fr = o.dict("flow_run"); steps = o.list("steps"); upstream = o.str("upstream"); error = nil
        } catch { if fr == nil { self.error = error.localizedDescription } }
    }
    func say(_ t: String) { toast = t; DispatchQueue.main.asyncAfter(deadline: .now() + 4) { [weak self] in if self?.toast == t { self?.toast = nil } } }

    func decide(_ id: Int, _ step: String, ok: Bool, choice: String? = nil) async {
        var b: [String: Any] = ["step": step, "ok": ok, "note": notes[step] ?? ""]
        if let choice { b["choice"] = choice }
        do { try await Server.shared.post("/api/flow-runs/\(id)/decide", b, device: device); notes[step] = nil } catch { say(error.localizedDescription) }
        sig = ""
        await load(id)
    }
}

struct FlowRunView: View {
    @EnvironmentObject var wb: WB
    let id: Int
    var device: String? = nil
    @StateObject private var m = FlowRunModel()

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                Button("← Workflows") { wb.openWeb(tagDevice("#flows", device)) }.buttonStyle(.link).font(.system(size: 12.5))
                if let e = m.error { Text(e).foregroundStyle(.red).font(.system(size: 13)) }
                if let fr = m.fr { content(fr) } else if m.error == nil { Text("불러오는 중…").font(.system(size: 13)).foregroundStyle(Color.uiInk3) }
            }
            .padding(.horizontal, 22).padding(.vertical, 18)
            .frame(maxWidth: 1200, alignment: .leading)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .background(Color.uiGround)
        .overlay(alignment: .bottom) { if let t = m.toast { Text(t).font(.system(size: 12.5)).padding(.horizontal, 14).padding(.vertical, 8).background(.regularMaterial, in: Capsule()).padding(.bottom, 18) } }
        .task(id: id) {
            m.device = device
            await m.load(id)
            // 시험: HF_FLOW_STEP=<단계 id> 를 고른 채로 연다
            if let s = ProcessInfo.processInfo.environment["HF_FLOW_STEP"] { m.sel = s }
            while !Task.isCancelled {
                let busy = m.fr?.str("status") == "running"
                try? await Task.sleep(nanoseconds: (busy ? 2 : 15) * 1_000_000_000)
                await m.load(id)
            }
        }
    }

    var gsteps: [GStep] {
        m.steps.map { st in
            GStep(id: st.str("step_id") ?? "", needs: st.strs("needs"), when: whenMap(st.dict("when")), status: st.str("status") ?? "pending",
                  kind: st.str("kind") ?? "job", title: st.str("title") ?? st.str("step_id") ?? "", sub: runStepSub(st), choice: st.str("choice"))
        }
    }

    @ViewBuilder func content(_ fr: [String: Any]) -> some View {
        let waiting = m.steps.filter { $0.str("status") == "waiting" }
        HStack(alignment: .firstTextBaseline, spacing: 10) {
            Text(fr.str("flow_name") ?? "워크플로우").font(.system(size: 22, weight: .bold)).foregroundStyle(Color.uiInk)
            runStatusPill(waiting.isEmpty ? (fr.str("status") ?? "") : "waiting")
            Spacer()
            if fr.str("status") == "running" {
                Button("멈추기") { Task { do { try await Server.shared.post("/api/flow-runs/\(id)/stop", [:], device: device) } catch { m.say(error.localizedDescription) }; await m.load(id) } }
            }
            if let f = fr.str("flow_id") { Button("워크플로우 자세히") { wb.openWeb(tagDevice("#wf-\(f)", device)) } }
        }
        uiCard {
            metaGrid([("실행", "#\(fr.int("id") ?? id)"), ("누가", fr.str("trigger_label") ?? "사람"), ("시작", whenSec(fr.num("started_at"))), ("걸린 시간", took(fr.num("started_at"), fr.num("ended_at")))])
        }
        if let up = m.upstream {
            DisclosureGroup("앞 워크플로우에서 넘어온 것 (첫 단계 지시문 앞에 붙음)") { preBlock(up) }.font(.system(size: 12.5))
        }
        progress
        if let e = fr.str("error") { Text(e).font(.system(size: 13)).foregroundStyle(Color.dyn(0xB91C1C, 0xFCA5A5)) }
        uiCard {
            FlowGraph(steps: gsteps, selected: m.sel) { s in m.sel = m.sel == s ? nil : s }
        }
        ForEach(waiting.indices, id: \.self) { i in approvalCard(waiting[i]) }
        if let s = m.sel, let st = m.steps.first(where: { $0.str("step_id") == s }) {
            if let rid = st.int("run_id") {
                uiCard { RunBody(id: rid, title: "\(st.str("title") ?? s) 단계", device: device).id(rid) }
            } else {
                Text("Job 을 아직 시작하지 않았거나 Job 이 아닌 단계예요.").font(.system(size: 12.5)).foregroundStyle(Color.uiInk3)
            }
        } else {
            Text("단계를 누르면 그 Job 의 진행 기록이 아래에 보여요.").font(.system(size: 12.5)).foregroundStyle(Color.uiInk3)
        }
    }

    var progress: some View {
        let done = m.steps.filter { ["success", "failed", "skipped"].contains($0.str("status") ?? "") }.count
        let skipped = m.steps.filter { $0.str("status") == "skipped" && $0.str("note") == "고르지 않은 갈래" }.count
        return HStack(spacing: 10) {
            HStack(spacing: 3) {
                ForEach(m.steps.indices, id: \.self) { i in
                    let st = m.steps[i].str("status") ?? ""
                    Capsule().fill(segColor(st)).frame(height: 6)
                }
            }
            .frame(maxWidth: 360)
            Text("\(m.steps.count)단계 중 \(done)단계 끝\(skipped > 0 ? " (고르지 않은 갈래 \(skipped)개 건너뜀)" : "")").font(.system(size: 12)).foregroundStyle(Color.uiInk3)
        }
    }

    func segColor(_ st: String) -> Color {
        switch st {
        case "success": return Color.uiInk2
        case "failed": return Color.dyn(0xDC2626, 0xF87171)
        case "running": return Color.workC
        case "waiting": return Color.waitC
        case "skipped": return Color.uiLine
        default: return Color.uiLine2
        }
    }

    /// 승인 칸: 앞 단계 결과를 보여 주고 승인·거절(또는 보기)을 받는다
    func approvalCard(_ st: [String: Any]) -> some View {
        let sid = st.str("step_id") ?? ""
        let before = st.strs("needs").compactMap { n in m.steps.first { $0.str("step_id") == n } }
        let choices = st.strs("choices")
        let rejectGoes = m.steps.contains { $0.strs("needs").contains(sid) && whenMap($0.dict("when"))[sid] == "failure" }
        return VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 8) { runStatusPill("waiting"); Text("\(whenSec(st.num("started_at")))부터").font(.system(size: 12)).foregroundStyle(Color.uiInk3) }
            Text(st.str("message") ?? "다음으로 넘어갈까요?").font(.system(size: 16, weight: .semibold)).foregroundStyle(Color.uiInk)
            ForEach(before.indices, id: \.self) { i in
                let b = before[i]
                HStack(alignment: .top, spacing: 8) {
                    stepIcon(b.str("status") ?? "", size: 16)
                    VStack(alignment: .leading, spacing: 2) {
                        Text(b.str("title") ?? "").font(.system(size: 13, weight: .semibold))
                        Text(String((b.dict("run")?.str("result") ?? b.str("note") ?? runStepSub(b)).prefix(220))).font(.system(size: 12)).foregroundStyle(Color.uiInk3).lineLimit(4)
                    }
                }
            }
            ForEach(before.indices, id: \.self) { i in
                let b = before[i]
                if !b.list("artifacts").isEmpty {
                    DisclosureGroup("\(b.str("title") ?? "") 결과물 미리 보기") { ArtifactsBlock(list: b.list("artifacts"), say: m.say, device: device) }.font(.system(size: 12.5))
                }
            }
            Text("메모").font(.system(size: 12)).foregroundStyle(Color.uiInk3)
            TextField("거절하면 이 메모가 이유로 남아요", text: Binding(get: { m.notes[sid] ?? "" }, set: { m.notes[sid] = $0 }), axis: .vertical)
                .lineLimit(2...4).textFieldStyle(.roundedBorder)
            HStack(spacing: 8) {
                if choices.isEmpty {
                    Button("승인") { Task { await m.decide(id, sid, ok: true) } }.buttonStyle(.borderedProminent)
                    Button("거절") { Task { await m.decide(id, sid, ok: false) } }.help(rejectGoes ? "거절하면 거절 갈래로 가요" : "거절하면 워크플로우가 멈춰요")
                } else {
                    ForEach(choices.indices, id: \.self) { i in
                        if i == 0 { Button(choices[i]) { Task { await m.decide(id, sid, ok: true, choice: choices[i]) } }.buttonStyle(.borderedProminent) }
                        else { Button(choices[i]) { Task { await m.decide(id, sid, ok: true, choice: choices[i]) } } }
                    }
                }
            }
        }
        .padding(16)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color.waitBg.opacity(0.5), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(Color.waitC, lineWidth: 1.5))
    }
}

// MARK: - 워크플로우 자세히

let flowWhenName = ["success": "성공하면", "failure": "실패하면", "always": "끝나면"]

@MainActor final class FlowInfoModel: ObservableObject {
    var device: String?
    @Published var d: [String: Any]?
    @Published var error: String?
    @Published var toast: String?
    @Published var sel: String?
    let asker = Asker()
    private var sig = ""

    func load(_ id: String) async {
        let q = id.addingPercentEncoding(withAllowedCharacters: .alphanumerics) ?? id
        do {
            let data = try await Server.shared.raw("/api/flow/info?id=\(q)", device: device)
            guard let o = try JSONSerialization.jsonObject(with: data) as? [String: Any] else { return }
            if let e = o["error"] as? String { error = e; d = nil; return }
            let s = String(decoding: data, as: UTF8.self)
            guard s != sig else { return }
            sig = s; d = o; error = nil
        } catch { if d == nil { self.error = error.localizedDescription } }
    }
    func say(_ t: String) { toast = t; DispatchQueue.main.asyncAfter(deadline: .now() + 4) { [weak self] in if self?.toast == t { self?.toast = nil } } }
}

struct FlowInfoView: View {
    @EnvironmentObject var wb: WB
    let id: String
    var device: String? = nil
    @StateObject private var m = FlowInfoModel()

    let ovr: [(String, String)] = [("session", "부를 세션"), ("folder", "폴더"), ("model", "모델"), ("effort", "effort")]

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                Button("← Workflows") { wb.openWeb(tagDevice("#flows", device)) }.buttonStyle(.link).font(.system(size: 12.5))
                if let e = m.error { Text(id).font(.system(size: 22, weight: .bold)); Text(e).foregroundStyle(.red).font(.system(size: 13)) }
                if let d = m.d, let f = d.dict("flow") { content(d, f) } else if m.error == nil { Text("불러오는 중…").font(.system(size: 13)).foregroundStyle(Color.uiInk3) }
            }
            .padding(.horizontal, 22).padding(.vertical, 18)
            .frame(maxWidth: 1200, alignment: .leading)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .background(Color.uiGround)
        .overlay(alignment: .bottom) { if let t = m.toast { Text(t).font(.system(size: 12.5)).padding(.horizontal, 14).padding(.vertical, 8).background(.regularMaterial, in: Capsule()).padding(.bottom, 18) } }
        .asker(m.asker)
        .task(id: id) {
            m.device = device
            await m.load(id)
            if let s = ProcessInfo.processInfo.environment["HF_FLOW_STEP"] { m.sel = s }
            while !Task.isCancelled {
                try? await Task.sleep(nanoseconds: 15_000_000_000)
                await m.load(id)
            }
        }
    }

    func jobName(_ s: [String: Any], _ jobs: [String: Any]?) -> String {
        s.str("kind") == "approve" ? "승인" : ((jobs?[s.str("job") ?? ""] as? [String: Any])?.str("name") ?? s.str("job") ?? "")
    }

    func condText(_ s: [String: Any], _ n: String, _ steps: [[String: Any]]) -> String {
        guard let c = whenMap(s.dict("when"))[n] else { return "" }
        let up = steps.first { $0.str("id") == n }
        return c == "failure" ? (up?.str("kind") == "approve" ? " (거절하면)" : " (실패하면)") : c == "always" ? " (끝나면)" : " (\"\(c)\" 고르면)"
    }

    func needsText(_ s: [String: Any], _ steps: [[String: Any]]) -> String { s.strs("needs").map { "\($0)\(condText(s, $0, steps))" }.joined(separator: ", ") }

    func defSub(_ s: [String: Any]) -> String {
        if s.str("kind") == "approve" {
            if !s.strs("choices").isEmpty { return "보기: \(s.strs("choices").joined(separator: " · "))" }
            let msg = s.str("message") ?? "다음으로 넘어갈까요?"
            return msg.count > 40 ? String(msg.prefix(40)) + "…" : msg
        }
        let o = ovr.filter { s.str($0.0) != nil }.map(\.1)
        return [s.str("id"), o.isEmpty ? nil : "이 단계만: \(o.joined(separator: "·"))", s.str("context") == "fresh" ? "새 대화" : nil].compactMap { $0 }.joined(separator: " · ")
    }

    @ViewBuilder func content(_ d: [String: Any], _ f: [String: Any]) -> some View {
        let runs = d.list("runs")
        let steps = f.list("steps")
        let jobs = d.dict("jobs")
        let running = runs.first?.str("status") == "running"
        let name = f.str("name") ?? id
        HStack(alignment: .firstTextBaseline, spacing: 10) {
            Text(name).font(.system(size: 22, weight: .bold)).foregroundStyle(Color.uiInk)
            Text(f.str("id") ?? id).font(.system(size: 12, design: .monospaced)).foregroundStyle(Color.uiInk3)
            if let last = runs.first {
                Button { wb.openWeb(tagDevice("#flow-\(last.int("id") ?? 0)", device)) } label: {
                    HStack(spacing: 6) { runStatusPill(last.bool("waiting") == true ? "waiting" : (last.str("status") ?? "")); Text("마지막 \(whenSec(last.num("started_at")))").font(.system(size: 12)).foregroundStyle(Color.uiInk3) }
                }
                .buttonStyle(.plain)
            } else { Text("아직 안 돌림").font(.system(size: 12)).foregroundStyle(Color.uiInk3) }
            Spacer()
            Button("고치기") { wb.openWeb(tagDevice("#flowedit-\(id)", device)) }.help("그래프 편집기(웹 탭)에서 고쳐요")
            Button("지우기") { Task { await remove(name, d.list("downstream")) } }
            Button(running ? "도는 중" : "실행") { Task { await run() } }.buttonStyle(.borderedProminent).disabled(running)
        }
        if let sc = d.dict("schedule"), let text = sc.str("text") {
            HStack(spacing: 8) {
                HStack(spacing: 4) {
                    Circle().fill(sc.bool("paused") == true ? Color.idleC : Color.workC).frame(width: 6, height: 6)
                    Text("예약 ").font(.system(size: 12)) + Text(text).font(.system(size: 12, weight: .bold))
                }
                .padding(.horizontal, 7).padding(.vertical, 2).background(sc.bool("paused") == true ? Color.idleBg : Color.workBg, in: Capsule())
                Text(sc.bool("paused") == true ? "꺼 둠" : "다음 실행 \(whenSec(sc.num("next")).isEmpty ? "-" : whenSec(sc.num("next")))").font(.system(size: 12)).foregroundStyle(Color.uiInk3)
                Button(sc.bool("paused") == true ? "켜기" : "끄기") {
                    Task {
                        do { try await Server.shared.post("/api/schedule", ["key": sc.str("key") ?? "", "paused": !(sc.bool("paused") ?? false)], device: device) } catch { m.say(error.localizedDescription) }
                        await m.load(id)
                    }
                }
                .controlSize(.mini)
            }
        }
        if let up = d.dict("upstream") {
            HStack(spacing: 4) {
                Text("←").foregroundStyle(Color.uiInk3)
                Button(up.str("name") ?? "") { wb.openWeb(tagDevice("#wf-\(up.str("id") ?? "")", device)) }.buttonStyle(.link)
                Text("이(가) \(flowWhenName[up.str("when") ?? ""] ?? "끝나면") 이어서 시작").foregroundStyle(Color.uiInk3)
            }
            .font(.system(size: 12.5))
        }
        let down = d.list("downstream")
        if !down.isEmpty {
            HStack(spacing: 4) {
                Text("끝나면 →").foregroundStyle(Color.uiInk3)
                ForEach(down.indices, id: \.self) { i in
                    Button(down[i].str("name") ?? "") { wb.openWeb(tagDevice("#wf-\(down[i].str("id") ?? "")", device)) }.buttonStyle(.link)
                    if down[i].str("when") != "success" { Text("(\(flowWhenName[down[i].str("when") ?? ""] ?? ""))").foregroundStyle(Color.uiInk3) }
                }
            }
            .font(.system(size: 12.5))
        }
        detailSection("최근 30번") { statTiles(d.dict("stats")) }
        detailSection("단계 \(steps.count)개") {
            uiCard {
                FlowGraph(steps: steps.map { s in
                    GStep(id: s.str("id") ?? "", needs: s.strs("needs"), when: whenMap(s.dict("when")), status: "pending", kind: s.str("kind") ?? "job", title: jobName(s, jobs), sub: defSub(s), choice: nil)
                }, selected: m.sel, def: true) { s in m.sel = m.sel == s ? nil : s }
            }
            if let s = m.sel, let st = steps.first(where: { $0.str("id") == s }) {
                stepCard(st, steps, jobs)
            } else {
                Text("단계를 누르면 그 단계가 어떻게 도는지(쓰는 Job, 이 단계만 바꾼 설정, 지시문)가 여기에 보여요. 같은 줄의 단계는 동시에 돌아요.")
                    .font(.system(size: 12.5)).foregroundStyle(Color.uiInk3)
            }
        }
        detailSection("최근 실행") {
            if runs.isEmpty { Text("아직 실행한 적이 없어요.").font(.system(size: 12.5)).foregroundStyle(Color.uiInk3) }
            VStack(spacing: 0) {
                ForEach(runs.indices, id: \.self) { i in
                    let r = runs[i]
                    Button { wb.openWeb(tagDevice("#flow-\(r.int("id") ?? 0)", device)) } label: {
                        HStack(spacing: 10) {
                            runStatusPill(r.bool("waiting") == true ? "waiting" : (r.str("status") ?? ""))
                            Text("#\(r.int("id") ?? 0)\(r.str("error").map { " · \($0)" } ?? "")").font(.system(size: 12.5)).foregroundStyle(Color.uiInk).lineLimit(1)
                            Spacer(minLength: 6)
                            if let l = r.str("trigger_label") ?? (r.str("trigger") == "schedule" ? "예약" : nil) { smallChip(l) }
                            if let c = usd(r.num("cost_usd")) { Text(c).font(.system(size: 12)).foregroundStyle(Color.uiInk3) }
                            Text("\(whenSec(r.num("started_at"))), \(took(r.num("started_at"), r.num("ended_at")))").font(.system(size: 12)).foregroundStyle(Color.uiInk3)
                        }
                        .padding(.vertical, 8).padding(.horizontal, 4)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .overlay(alignment: .bottom) { Rectangle().fill(Color.uiLine2).frame(height: 1) }
                }
            }
        }
    }

    /// 고른 단계 설명: Job 단계는 쓰는 Job·이 단계만 바꾼 설정·지시문, 승인 칸은 질문·보기·갈래
    @ViewBuilder func stepCard(_ s: [String: Any], _ steps: [[String: Any]], _ jobs: [String: Any]?) -> some View {
        let sid = s.str("id") ?? ""
        if s.str("kind") == "approve" {
            let out = steps.filter { $0.strs("needs").contains(sid) }
            let choices = s.strs("choices")
            uiCard {
                Label("승인 칸 · \(sid)", systemImage: "hand.raised").font(.system(size: 14, weight: .semibold))
                Text(s.str("message") ?? "다음으로 넘어갈까요?").font(.system(size: 13))
                if !choices.isEmpty { HStack(spacing: 4) { Text("보기 버튼").font(.system(size: 12)).foregroundStyle(Color.uiInk3); ForEach(choices, id: \.self) { smallChip($0) } } }
                ForEach(out.indices, id: \.self) { i in
                    let x = out[i]
                    let cond = condText(x, sid, steps).trimmingCharacters(in: CharacterSet(charactersIn: " ()"))
                    Text("\(cond.isEmpty ? (choices.isEmpty ? "승인하면" : "무엇을 고르든") : cond) → \(jobName(x, jobs)) (\(x.str("id") ?? ""))").font(.system(size: 12.5))
                }
                Text("앞 단계: \(needsText(s, steps).isEmpty ? "없음" : needsText(s, steps)). \(choices.isEmpty ? "승인하면 다음 단계로, 거절하면 (거절 갈래가 없으면) 워크플로우가 멈춰요." : "사람이 고른 보기의 갈래만 돌고 나머지는 건너뛰어요.") 메모와 고른 보기는 다음 단계에 전해져요.")
                    .font(.system(size: 12)).foregroundStyle(Color.uiInk3).fixedSize(horizontal: false, vertical: true)
            }
        } else {
            let j = jobs?[s.str("job") ?? ""] as? [String: Any] ?? [:]
            let mine = { (k: String) -> String? in s.str(k).map { v in (k == "session" && v == "none" ? "부르지 않음" : k == "folder" ? v.replacingOccurrences(of: NSHomeDirectory(), with: "~") : v) + " (이 단계만)" } }
            let baseHow = [j.str("model"), j.str("effort")].compactMap { $0 }.joined(separator: " · ")
            let stepHow = [s.str("model") ?? j.str("model"), s.str("effort") ?? j.str("effort")].compactMap { $0 }.joined(separator: " · ")
            uiCard {
                HStack {
                    Label("\(jobName(s, jobs)) · \(sid)", systemImage: "play").font(.system(size: 14, weight: .semibold))
                    Spacer()
                    Button("Job 자세히") { wb.openWeb(tagDevice("#job-\(s.str("job") ?? "")", device)) }.controlSize(.small)
                }
                metaGrid([
                    ("앞 단계", needsText(s, steps).isEmpty ? "없음 (처음에 시작)" : needsText(s, steps)),
                    ("대화", s.str("context") == "fresh" ? "새 대화로 시작" : s.strs("needs").isEmpty ? "새 대화로 시작" : "앞 단계 대화를 이어 감"),
                    ("부를 세션", mine("session") ?? (j.str("session").map { String($0.prefix(8)) } ?? "없음")),
                    ("폴더", mine("folder") ?? (j.str("folder").map { $0.replacingOccurrences(of: NSHomeDirectory(), with: "~") } ?? "부를 세션의 폴더")),
                    ("모델·effort", s.str("model") != nil || s.str("effort") != nil ? "\(stepHow) (이 단계만)" : (baseHow.isEmpty ? "기본 모델" : baseHow)),
                ])
                if let p = j.str("prompt") { preBlock(p) }
            }
        }
    }

    func run() async {
        do {
            let r = try await Server.shared.post("/api/flow-run", ["flow": id], device: device)
            if let rid = r["id"] as? Int { wb.openWeb(tagDevice("#flow-\(rid)", device)) }
            await m.load(id)
        } catch { m.say(error.localizedDescription) }
    }

    func remove(_ name: String, _ next: [[String: Any]]) async {
        if !next.isEmpty {
            _ = await m.asker.ask("아직 지울 수 없어요", "\"\(next.compactMap { $0.str("name") }.joined(separator: "\", \""))\" 이(가) 이 워크플로우가 끝나면 이어서 시작해요. 그 워크플로우를 열어 [이어서 시작] 을 먼저 풀어 주세요.")
            return
        }
        guard await m.asker.ask("워크플로우를 지울까요?", "\"\(name)\" 워크플로우를 지워요. 단계로 쓰던 Job 과 지난 실행 기록은 남아요.", ok: "지우기", danger: true) != nil else { return }
        do { try await Server.shared.post("/api/flow/delete", ["id": id], device: device); wb.openWeb(tagDevice("#flows", device)) } catch { m.say(error.localizedDescription) }
    }
}
