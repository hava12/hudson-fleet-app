// 워크플로우 그래프 편집기 (#flowedit · #flowedit-<id>, 다른 Mac 이면 "@<기기>"): 웹의 ui/flowedit.js 와 같은 규칙.
// 왼쪽 Job 목록에서 판으로 끌어다 놓거나 누르면 단계 상자가 생기고, 상자 오른쪽 점을 끌어 다음 상자에 놓으면 순서 선(needs)이 생긴다.
// 선으로 이어지지 않은 상자는 동시에 돈다. [승인] 상자는 사람이 승인해야 다음으로. 선을 누르면 갈림길 조건(성공·실패·끝나면·보기).
// 저장하면 flows/<id>.toml 에 상자 자리(pos)까지 적는다 (POST /api/flow/save).
import AppKit
import SwiftUI

let fedW: Double = 196
let fedH: Double = 64
private let fedGrid: Double = 10
/// 시험(HF_FED_LOG): 끌기 기록을 표준 오류로
private let fedLogOn = ProcessInfo.processInfo.environment["HF_FED_LOG"] != nil
func fedLog(_ s: @autoclosure () -> String) { if fedLogOn { FileHandle.standardError.write(Data("fed: \(s())\n".utf8)) } }
private func snap(_ v: Double) -> Double { (max(0, v) / fedGrid).rounded() * fedGrid }

/// 단계 상자 하나
struct FStep: Identifiable, Equatable {
    var id: String
    var kind: String // "job" · "approve"
    var job: String?
    var message = ""
    var needs: [String] = []
    var context: String?
    var x: Double = 0
    var y: Double = 0
    var placed = true
    var choices: [String] = []
    var when: [String: String] = [:]
    var session: String?
    var folder = ""
    var model = ""
    var effort = ""
    var isApprove: Bool { kind == "approve" }
    /// 어떻게 시작하나: prev(앞 단계 대화 이어받기) · job(Job 설정대로) · call(다른 세션 부르기) · new(세션 없이 새로)
    var startMode: String { session == "none" ? "new" : session != nil ? "call" : context == "fresh" ? "job" : "prev" }
}

struct FJob: Identifiable, Equatable { let id: String; let name: String; let folder: String; let prompt: String; let session: String?; let model: String?; let effort: String? }

enum FSel: Equatable { case node(String), edge(String, String) }

@MainActor final class FlowEditModel: ObservableObject {
    var device: String?
    @Published var id: String?
    @Published var name = ""
    @Published var schedule = ""
    @Published var afterFlow = ""
    @Published var afterWhen = "success"
    @Published var steps: [FStep] = []
    @Published var sel: FSel?
    @Published var dirty = false
    @Published var loaded = false
    @Published var loadError: String?
    @Published var toast: String?
    @Published var query = ""
    /// 점을 끌어 잇는 중: (앞 상자, 지금 마우스 자리)
    @Published var linkDrag: (from: String, to: CGPoint)?
    var jobs: [FJob] = []
    var flows: [(id: String, name: String, after: String?)] = []
    var sessions: [[String: Any]] = []
    var claude: AgentInfo?
    var home = ""
    let asker = Asker()
    /// 상자를 끌기 시작한 자리
    var moveStart: (id: String, x: Double, y: Double)?

    func say(_ t: String) { toast = t; DispatchQueue.main.asyncAfter(deadline: .now() + 4) { [weak self] in if self?.toast == t { self?.toast = nil } } }
    func touch() { dirty = true }
    func step(_ id: String) -> FStep? { steps.first { $0.id == id } }
    func index(_ id: String) -> Int? { steps.firstIndex { $0.id == id } }
    func jobName(_ jid: String?) -> String { jobs.first { $0.id == jid }?.name ?? jid ?? "" }
    func title(_ s: FStep) -> String { s.isApprove ? "승인" : jobName(s.job) }

    func loadLists() async {
        if let d = try? await Server.shared.raw("/api/jobs", device: device), let o = try? JSONSerialization.jsonObject(with: d) as? [String: Any] {
            jobs = (o["jobs"] as? [[String: Any]] ?? []).compactMap { $0["job"] as? [String: Any] }.map {
                FJob(id: $0["id"] as? String ?? "", name: $0["name"] as? String ?? "", folder: $0["folder"] as? String ?? "", prompt: $0["prompt"] as? String ?? "",
                     session: $0["session"] as? String, model: $0["model"] as? String, effort: $0["effort"] as? String)
            }
        }
        if let d = try? await Server.shared.raw("/api/flows", device: device), let o = try? JSONSerialization.jsonObject(with: d) as? [String: Any] {
            flows = (o["flows"] as? [[String: Any]] ?? []).compactMap { $0["flow"] as? [String: Any] }.map {
                ($0["id"] as? String ?? "", $0["name"] as? String ?? "", ($0["after"] as? [String: Any])?["flow"] as? String ?? $0["after"] as? String)
            }
        }
        // 단계에서 부를 세션 (Codex·Antigravity·뒤에서 도는 세션은 빼고)
        if let d = try? await Server.shared.raw("/api/sessions", device: device), let a = try? JSONSerialization.jsonObject(with: d) as? [[String: Any]] {
            sessions = a.filter { !["codex", "agy"].contains($0["agent"] as? String ?? "") && ($0["kind"] as? String) != "auto" }
        }
        claude = (try? await Server.shared.get("/api/agents", as: [AgentInfo].self, device: device))?.first { $0.id == "claude" }
        home = (try? await Server.shared.raw("/api/status", device: device)).flatMap { try? JSONSerialization.jsonObject(with: $0) as? [String: Any] }?["home"] as? String ?? ""
        objectWillChange.send()
    }

    func load(_ fid: String?) async {
        id = fid
        await loadLists()
        if let fid {
            do {
                let q = fid.addingPercentEncoding(withAllowedCharacters: .alphanumerics) ?? fid
                let d = try await Server.shared.raw("/api/flow?id=\(q)", device: device)
                guard let o = try JSONSerialization.jsonObject(with: d) as? [String: Any], let f = o["form"] as? [String: Any] else { throw NSError(domain: "hf", code: 0, userInfo: [NSLocalizedDescriptionKey: "워크플로우를 읽지 못했어요"]) }
                name = f["name"] as? String ?? ""
                schedule = f["schedule"] as? String ?? ""
                if let a = f["after"] as? [String: Any] { afterFlow = a["flow"] as? String ?? ""; afterWhen = a["when"] as? String ?? "success" }
                steps = (f["steps"] as? [[String: Any]] ?? []).map { s in
                    let job = s["job"] as? String
                    let pos = s["pos"] as? [Double]
                    return FStep(id: s["id"] as? String ?? job ?? "approve", kind: job != nil ? "job" : "approve", job: job, message: s["approve"] as? String ?? "",
                                 needs: s["needs"] as? [String] ?? [], context: s["context"] as? String, x: pos?.first ?? 0, y: pos?.dropFirst().first ?? 0, placed: pos != nil,
                                 choices: s["choices"] as? [String] ?? [], when: s["when"] as? [String: String] ?? [:], session: s["session"] as? String,
                                 folder: s["folder"] as? String ?? "", model: s["model"] as? String ?? "", effort: s["effort"] as? String ?? "")
                }
                autoLayout()
            } catch { loadError = error.localizedDescription }
        }
        loaded = true
    }

    /// 자리가 없는 단계: 앞 단계가 없는 것을 왼쪽에, needs 를 따라 오른쪽으로
    func autoLayout(all: Bool = false) {
        var depth: [String: Int] = [:]
        func dv(_ id: String, _ n: Int) -> Int {
            if let d = depth[id] { return d }
            guard let s = step(id), !s.needs.isEmpty, n <= steps.count else { depth[id] = 0; return 0 }
            let v = 1 + (s.needs.map { dv($0, n + 1) }.max() ?? 0)
            depth[id] = v
            return v
        }
        var rows: [Int: Int] = [:]
        for i in steps.indices {
            let d = dv(steps[i].id, 0)
            rows[d, default: 0] += 1
            if all || !steps[i].placed {
                steps[i].x = 40 + Double(d) * (fedW + 70)
                steps[i].y = 40 + Double(rows[d]! - 1) * (fedH + 40)
                steps[i].placed = true
            }
        }
    }

    /// from 이 끝나야 to 가 돈다 (to.needs 에 from). 고리가 생기면 false
    func canLink(_ from: String, _ to: String) -> Bool {
        guard from != to, let t = step(to), !t.needs.contains(from) else { return false }
        var seen = Set<String>()
        func walk(_ id: String) -> Bool {
            if id == from { return true }
            if !seen.insert(id).inserted { return false }
            return steps.filter { $0.needs.contains(id) }.contains { walk($0.id) }
        }
        return !walk(to)
    }

    func freshId(_ base: String) -> String {
        var id = base, n = 2
        while step(id) != nil { id = "\(base)-\(n)"; n += 1 }
        return id
    }

    /// 단계 넣기: 자리를 주면 그 자리에, 아니면 고른 상자 오른쪽(그 다음 단계로 이어서), 없으면 빈 자리
    func addStep(job: String?, at p: CGPoint? = nil) {
        var st = job == nil ? FStep(id: freshId("approve"), kind: "approve") : FStep(id: freshId(job!), kind: "job", job: job)
        if let p {
            st.x = snap(p.x - fedW / 2); st.y = snap(p.y - fedH / 2)
        } else if case .node(let pid) = sel, let prev = step(pid) {
            st.x = snap(prev.x + fedW + 70); st.y = snap(prev.y); st.needs = [prev.id]
        } else {
            st.x = 40; st.y = snap(40 + Double(steps.count) * (fedH + 30))
        }
        steps.append(st)
        sel = .node(st.id)
        touch()
    }

    func link(_ from: String, _ to: String) {
        guard canLink(from, to), let i = index(to) else { say("이을 수 없어요 (이미 이어졌거나 서로를 기다리게 돼요)"); return }
        steps[i].needs.append(from)
        sel = .edge(from, to)
        touch()
    }

    func removeSel() {
        guard let s = sel else { return }
        switch s {
        case .edge(let from, let to):
            if let i = index(to) { steps[i].needs.removeAll { $0 == from }; steps[i].when[from] = nil }
        case .node(let id):
            steps.removeAll { $0.id == id }
            for i in steps.indices { steps[i].needs.removeAll { $0 == id }; steps[i].when[id] = nil }
        }
        sel = nil
        touch()
    }

    func duplicate(_ id: String) {
        guard let st = step(id) else { return }
        var c = st
        c.id = freshId(st.isApprove ? "approve" : st.job ?? "step")
        c.x = snap(st.x + 30); c.y = snap(st.y + fedH + 30)
        steps.append(c)
        sel = .node(c.id)
        touch()
    }

    /// 선 조건 바꾸기 (성공이면 지운다)
    func setWhen(_ from: String, _ to: String, _ v: String) {
        guard let i = index(to) else { return }
        steps[i].when[from] = v == "success" ? nil : v
        touch()
    }

    /// 선 조건 고르기 목록: 보기가 있는 승인 칸이면 보기마다, 아니면 성공·실패·끝나면
    func whenOptions(_ from: String) -> [(String, String)] {
        guard let a = step(from) else { return [] }
        if a.isApprove, !a.choices.isEmpty { return a.choices.map { ($0, "\"\($0)\" 을(를) 고르면") } + [("always", "무엇을 고르든")] }
        return [("success", a.isApprove ? "승인하면" : "성공하면"), ("failure", a.isApprove ? "거절하면" : "실패하면"), ("always", "끝나면 (성공·실패 모두)")]
    }
    func condLabel(_ c: String, _ from: FStep?) -> String { c == "failure" ? (from?.isApprove == true ? "거절하면" : "실패하면") : c == "always" ? "끝나면" : c }

    /// 승인 칸의 보기 버튼 바꾸기 (2~6개, 하나면 비움). 없어진 보기를 조건으로 쓰던 선은 기본으로
    func setChoices(_ id: String, _ text: String) {
        guard let i = index(id) else { return }
        var list: [String] = []
        for x in text.split(separator: ",").map({ $0.trimmingCharacters(in: .whitespaces) }) where !x.isEmpty && !list.contains(x) { list.append(x) }
        list = Array(list.prefix(6))
        if list.count == 1 { say("보기는 두 개 이상 적어요") }
        steps[i].choices = list.count >= 2 ? list : []
        let ch = steps[i].choices
        for j in steps.indices {
            if let c = steps[j].when[id], c != "always", !(ch.isEmpty ? ["success", "failure"].contains(c) : ch.contains(c)) { steps[j].when[id] = nil }
        }
        touch()
    }

    func form() -> [String: Any] {
        var f: [String: Any] = ["name": name, "steps": steps.map { s -> [String: Any] in
            var o: [String: Any] = ["id": s.id, "needs": s.needs, "pos": [Int(s.x.rounded()), Int(s.y.rounded())], "choices": s.isApprove ? s.choices : [String]()]
            if s.isApprove { o["approve"] = s.message } else { o["job"] = s.job ?? "" }
            if let c = s.context { o["context"] = c }
            let w = s.when.filter { s.needs.contains($0.key) && !$0.value.isEmpty && $0.value != "success" }
            if !w.isEmpty { o["when"] = w }
            if !s.isApprove {
                if let ses = s.session { o["session"] = ses }
                let fo = s.folder.trimmingCharacters(in: .whitespaces)
                if !fo.isEmpty { o["folder"] = fo }
                if !s.model.isEmpty { o["model"] = s.model }
                if !s.effort.isEmpty { o["effort"] = s.effort }
            }
            return o
        }]
        if !schedule.trimmingCharacters(in: .whitespaces).isEmpty { f["schedule"] = schedule }
        if !afterFlow.isEmpty { f["after"] = ["flow": afterFlow, "when": afterWhen] }
        return f
    }

    @discardableResult
    func save() async -> Bool {
        var body: [String: Any] = ["form": form()]
        if let id { body["id"] = id }
        do {
            let r = try await Server.shared.post("/api/flow/save", body, device: device)
            let wasNew = id == nil
            id = r["id"] as? String ?? id
            dirty = false
            await loadLists()
            say(wasNew ? "워크플로우를 만들었어요" : "저장했어요")
            return true
        } catch {
            say("저장하지 못했어요: \(error.localizedDescription)")
            return false
        }
    }

    func tilde(_ p: String) -> String { !home.isEmpty && p.hasPrefix(home) ? "~" + p.dropFirst(home.count) : p }
    func sessionName(_ sid: String) -> String {
        guard let x = sessions.first(where: { $0["sid"] as? String == sid }) else { return "세션 \(sid.prefix(8))" }
        let t = (x["title"] as? String).flatMap { $0.isEmpty ? nil : $0 } ?? (x["name"] as? String).flatMap { $0.isEmpty ? nil : $0 } ?? String(sid.prefix(8))
        return t.count > 30 ? String(t.prefix(29)) + "…" : t
    }
    var modelOpts: [(String, String)] {
        let ms = claude?.models ?? []
        return ms.isEmpty ? [("opus", "Opus"), ("sonnet", "Sonnet"), ("haiku", "Haiku"), ("fable", "Fable")] : ms.map { ($0.id, $0.name) }
    }
    var effortOpts: [String] { claude?.efforts ?? ["low", "medium", "high", "xhigh", "max"] }
}

struct FlowEditView: View {
    @EnvironmentObject var wb: WB
    let fid: String?
    var device: String? = nil
    let tabId: String
    @StateObject private var m = FlowEditModel()

    var body: some View {
        VStack(spacing: 0) {
            top
            Divider()
            if let e = m.loadError {
                Text(e).foregroundStyle(.red).font(.system(size: 13)).padding(20).frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            } else if !m.loaded {
                Text("불러오는 중…").font(.system(size: 13)).foregroundStyle(Color.uiInk3).padding(20).frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            } else {
                HStack(spacing: 0) {
                    palette.frame(width: 220)
                    Divider()
                    canvas
                    Divider()
                    inspector.frame(width: 300)
                }
            }
        }
        .background(Color.uiGround)
        .overlay(alignment: .bottom) { if let t = m.toast { Text(t).font(.system(size: 12.5)).padding(.horizontal, 14).padding(.vertical, 8).background(.regularMaterial, in: Capsule()).padding(.bottom, 18) } }
        .asker(m.asker)
        .task(id: fid ?? "") {
            m.device = device
            await m.load(fid)
            // 탭을 닫을 때 저장하지 않은 고친 내용이 있으면 묻는다
            wb.closeGuardOwner[tabId] = ObjectIdentifier(m)
            wb.closeGuards[tabId] = { [weak m] in
                guard let m, m.dirty else { return true }
                fedLog("close guard: 저장 안 한 채 닫기 물음")
                let a = NSAlert()
                a.messageText = "저장하지 않고 닫을까요?"
                a.informativeText = "\"\(m.name.isEmpty ? "새 워크플로우" : m.name)\" 의 고친 내용이 저장되지 않았어요. 닫으면 버려요."
                a.addButton(withTitle: "버리고 닫기")
                a.addButton(withTitle: "취소")
                return a.runModal() == .alertFirstButtonReturn
            }
            // 시험: HF_FLOWEDIT_ADD="job1,approve,job2" 면 차례로 넣어 이어 두고, HF_FLOWEDIT_SAVE=<파일> 이면 저장해 id 를 적는다
            let env = ProcessInfo.processInfo.environment
            if let add = env["HF_FLOWEDIT_ADD"] {
                if m.name.isEmpty { m.name = env["HF_FLOWEDIT_NAME"] ?? "시험 워크플로우" }
                for w in add.split(separator: ",") { m.addStep(job: w == "approve" ? nil : String(w)) }
                m.sel = nil
            }
            // 시험: HF_FLOWEDIT_WHEN="앞id>뒤id=failure;…" 면 그 선 조건을 바꾸고 그 선을 고른다
            for w in (env["HF_FLOWEDIT_WHEN"] ?? "").split(separator: ";") {
                let kv = w.split(separator: "="), ft = kv.first?.split(separator: ">") ?? []
                guard kv.count == 2, ft.count == 2 else { continue }
                m.setWhen(String(ft[0]), String(ft[1]), String(kv[1])); m.sel = .edge(String(ft[0]), String(ft[1]))
            }
            if let out = env["HF_FLOWEDIT_SAVE"] {
                try? await Task.sleep(nanoseconds: 800_000_000)
                if await m.save() { try? (m.id ?? "").write(toFile: out, atomically: true, encoding: .utf8) }
            }
            // 시험: HF_FLOWEDIT_CLOSE=1 이면 3초 뒤 이 탭을 닫아 본다 (고친 채면 묻는 창이 떠야 한다)
            if env["HF_FLOWEDIT_CLOSE"] != nil {
                try? await Task.sleep(nanoseconds: 3_000_000_000)
                fedLog("close: 탭 닫기 (dirty=\(m.dirty))")
                wb.close(tabId)
            }
        }
        .onDisappear {
            if wb.closeGuardOwner[tabId] == ObjectIdentifier(m) { wb.closeGuards[tabId] = nil; wb.closeGuardOwner[tabId] = nil }
        }
    }

    // ── 위: 이름 · 예약 · 이어서 시작 · 저장·실행·지우기·닫기 ──

    var top: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 10) {
                TextField("워크플로우 이름", text: Binding(get: { m.name }, set: { m.name = $0; m.touch() }))
                    .textFieldStyle(.plain).font(.system(size: 18, weight: .bold)).frame(maxWidth: 420)
                Text(m.dirty ? "저장 안 함" : m.id != nil ? "저장됨" : "새 워크플로우").font(.system(size: 12)).foregroundStyle(m.dirty ? Color.orange : .secondary)
                Spacer()
                Button("저장") { Task { await m.save() } }.buttonStyle(.borderedProminent).keyboardShortcut("s", modifiers: .command)
                Button("실행") { Task { await run() } }
                if m.id != nil { Button("지우기") { Task { await remove() } }.foregroundStyle(.red) }
                Button("닫기") { Task { await closeEditor() } }
            }
            HStack(spacing: 14) {
                HStack(spacing: 6) {
                    Text("예약").font(.system(size: 12)).foregroundStyle(.secondary)
                    TextField("예약 (선택): 매일 09:00", text: Binding(get: { m.schedule }, set: { m.schedule = $0; m.touch() })).textFieldStyle(.roundedBorder).frame(width: 220)
                }
                HStack(spacing: 6) {
                    Text("이어서 시작").font(.system(size: 12)).foregroundStyle(.secondary)
                    Picker("", selection: Binding(get: { m.afterFlow }, set: { m.afterFlow = $0; m.touch() })) {
                        Text("없음 (직접·예약으로만)").tag("")
                        ForEach(m.flows.filter { $0.id != m.id }, id: \.id) { f in Text("\(f.name) 다음에").tag(f.id) }
                    }
                    .labelsHidden().frame(width: 220)
                    if !m.afterFlow.isEmpty {
                        Picker("", selection: Binding(get: { m.afterWhen }, set: { m.afterWhen = $0; m.touch() })) {
                            Text("성공하면").tag("success"); Text("실패하면").tag("failure"); Text("끝나면").tag("always")
                        }
                        .labelsHidden().frame(width: 110)
                    }
                }
                Spacer()
            }
        }
        .padding(.horizontal, 16).padding(.vertical, 10)
    }

    func run() async {
        if m.dirty || m.id == nil {
            guard await m.asker.ask("저장하고 실행할까요?", "저장하지 않은 고친 내용이 있어요. 저장한 뒤 실행해요.", ok: "저장하고 실행") != nil else { return }
            guard await m.save() else { return }
        }
        do {
            let r = try await Server.shared.post("/api/flow-run", ["flow": m.id ?? ""], device: device)
            if let n = r["id"] as? Int { wb.openWeb(tagDevice("#flow-\(n)", device)) }
        } catch { m.say(error.localizedDescription) }
    }

    func remove() async {
        guard let id = m.id else { return }
        let next = m.flows.filter { $0.after == id }.map(\.name)
        if !next.isEmpty {
            _ = await m.asker.ask("아직 지울 수 없어요", "\"\(next.joined(separator: "\", \""))\" 이(가) 이 워크플로우가 끝나면 이어서 시작해요. 그 워크플로우를 열어 [이어서 시작] 을 먼저 풀어 주세요.")
            return
        }
        guard await m.asker.ask("워크플로우를 지울까요?", "\"\(m.name.isEmpty ? id : m.name)\" 워크플로우를 지워요. 단계로 쓰던 Job 과 지난 실행 기록은 남아요.", ok: "지우기", danger: true) != nil else { return }
        do {
            try await Server.shared.post("/api/flow/delete", ["id": id], device: device)
            m.dirty = false
            wb.openWeb(tagDevice("#flows", device))
            wb.close(tabId)
        } catch { m.say(error.localizedDescription) }
    }

    func closeEditor() async {
        if m.dirty, await m.asker.ask("저장하지 않고 닫을까요?", "고친 내용이 저장되지 않았어요. 닫으면 버려요.", ok: "버리고 닫기", danger: true) == nil { return }
        m.dirty = false
        wb.openWeb(tagDevice("#flows", device))
        wb.close(tabId)
    }

    // ── 왼쪽: 승인 칸 · Job 목록 ──

    var palette: some View {
        let words = m.query.lowercased().split(separator: " ").map(String.init)
        let list = m.jobs.filter { j in words.allSatisfy { "\(j.name) \(j.id) \(j.folder)".lowercased().contains($0) } }
        return VStack(alignment: .leading, spacing: 8) {
            Text("끌어다 판에 놓거나 눌러서 넣어요").font(.system(size: 11.5)).foregroundStyle(.secondary)
            paletteItem("승인 칸", "사람이 확인하고 넘김", payload: "approve", approve: true) { m.addStep(job: nil) }
            TextField("Job 찾기", text: $m.query).textFieldStyle(.roundedBorder)
            ScrollView {
                VStack(spacing: 6) {
                    if list.isEmpty {
                        Text(m.jobs.isEmpty ? "Job 이 없어요. [+ 새 Job] 으로 만들어요" : "찾는 Job 이 없어요").font(.system(size: 12)).foregroundStyle(.secondary)
                    }
                    ForEach(list) { j in paletteItem(j.name, j.id, payload: "job:\(j.id)", approve: false) { m.addStep(job: j.id) }.help("\(j.name)\n\(j.folder)\n\n\(j.prompt.prefix(200))") }
                }
            }
            Button("+ 새 Job") { wb.openWeb(tagDevice("#jobedit", device)) }.controlSize(.small)
            Button("목록 새로 읽기") { Task { await m.loadLists() } }.controlSize(.small).buttonStyle(.link)
        }
        .padding(10)
    }

    func paletteItem(_ title: String, _ sub: String, payload: String, approve: Bool, _ add: @escaping () -> Void) -> some View {
        Button(action: add) {
            VStack(alignment: .leading, spacing: 2) {
                Text(title).font(.system(size: 12.5, weight: .semibold)).lineLimit(1)
                Text(sub).font(.system(size: 11)).foregroundStyle(.secondary).lineLimit(1)
            }
            .padding(.horizontal, 10).padding(.vertical, 7)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(approve ? Color.orange.opacity(0.12) : Color.primary.opacity(0.05), in: RoundedRectangle(cornerRadius: 8))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .draggable(payload)
    }

    // ── 가운데: 판 ──

    var canvasSize: CGSize {
        CGSize(width: max(900, (m.steps.map { $0.x + fedW + 240 }.max() ?? 0)), height: max(520, (m.steps.map { $0.y + fedH + 160 }.max() ?? 0)))
    }

    var canvas: some View {
        let size = canvasSize
        return ScrollView([.horizontal, .vertical]) {
            ZStack(alignment: .topLeading) {
                Button { m.sel = nil } label: {
                    Color.primary.opacity(0.015).frame(width: size.width, height: size.height).contentShape(Rectangle())
                }
                    .buttonStyle(.plain)
                    .contextMenu {
                        Button("여기에 승인 칸 넣기") { m.addStep(job: nil, at: CGPoint(x: 40 + fedW / 2, y: (m.steps.map { $0.y + fedH }.max() ?? 0) + 40 + fedH / 2)) }
                        if !m.steps.isEmpty { Button("상자 자동 정렬") { m.autoLayout(all: true); m.touch() } }
                    }
                ForEach(m.steps) { st in ForEach(st.needs, id: \.self) { n in if let a = m.step(n) { edge(a, st) } } }
                if let l = m.linkDrag, let a = m.step(l.from) {
                    curve(CGPoint(x: a.x + fedW, y: a.y + fedH / 2), l.to).stroke(Color.accentColor, style: StrokeStyle(lineWidth: 1.6, dash: [5, 4])).allowsHitTesting(false)
                }
                ForEach(m.steps) { st in node(st) }
                ForEach(m.steps) { st in port(st) }
                if m.steps.isEmpty {
                    Text("왼쪽에서 Job 을 끌어다 여기에 놓거나 눌러서 넣어요").font(.system(size: 13)).foregroundStyle(.secondary).padding(40).allowsHitTesting(false)
                }
            }
            .frame(width: size.width, height: size.height, alignment: .topLeading)
            .coordinateSpace(name: "fed")
            .dropDestination(for: String.self) { items, loc in
                guard let it = items.first else { return false }
                if it == "approve" { m.addStep(job: nil, at: loc) } else if it.hasPrefix("job:") { m.addStep(job: String(it.dropFirst(4)), at: loc) } else { return false }
                return true
            }
        }
        .focusable()
        .onDeleteCommand { m.removeSel() }
    }

    func curve(_ p1: CGPoint, _ p2: CGPoint) -> Path {
        let dx = max(40, abs(p2.x - p1.x) / 2)
        var p = Path()
        p.move(to: p1)
        p.addCurve(to: p2, control1: CGPoint(x: p1.x + dx, y: p1.y), control2: CGPoint(x: p2.x - dx, y: p2.y))
        return p
    }

    func edge(_ a: FStep, _ b: FStep) -> some View {
        let p1 = CGPoint(x: a.x + fedW, y: a.y + fedH / 2), p2 = CGPoint(x: b.x, y: b.y + fedH / 2)
        let path = curve(p1, p2)
        let on = m.sel == .edge(a.id, b.id)
        let cond = b.when[a.id] ?? "success"
        let color: Color = cond == "success" ? Color.secondary : cond == "failure" ? .red : cond == "always" ? .blue : .purple
        // 화살촉: 끝(뒤 상자 왼쪽)을 향해
        var head = Path()
        head.move(to: p2)
        head.addLine(to: CGPoint(x: p2.x - 8, y: p2.y - 4.5))
        head.addLine(to: CGPoint(x: p2.x - 8, y: p2.y + 4.5))
        head.closeSubpath()
        let mid = CGPoint(x: (p1.x + p2.x) / 2, y: (p1.y + p2.y) / 2)
        return ZStack(alignment: .topLeading) {
            Button { m.sel = .edge(a.id, b.id) } label: {
                path.stroke(on ? Color.accentColor : color, lineWidth: on ? 2.6 : 1.6).contentShape(path.strokedPath(StrokeStyle(lineWidth: 12)))
            }
                .buttonStyle(.plain)
                .contentShape(path.strokedPath(StrokeStyle(lineWidth: 12)))
                .contextMenu { edgeMenu(a.id, b.id) }
            head.fill(on ? Color.accentColor : color).allowsHitTesting(false)
            if cond != "success" {
                Text(m.condLabel(cond, a)).font(.system(size: 11, weight: .medium)).foregroundStyle(color)
                    .padding(.horizontal, 5).padding(.vertical, 1)
                    .background(Color(nsColor: .windowBackgroundColor).opacity(0.9), in: Capsule())
                    .onTapGesture { m.sel = .edge(a.id, b.id) }
                    .position(x: mid.x, y: mid.y - 10)
            }
        }
    }

    @ViewBuilder func edgeMenu(_ from: String, _ to: String) -> some View {
        let cur = m.step(to)?.when[from] ?? "success"
        ForEach(m.whenOptions(from), id: \.0) { o in
            Button(o.0 == cur ? "✓ \(o.1)" : o.1) { m.setWhen(from, to, o.0); m.sel = .edge(from, to) }
        }
        Divider()
        Button("선 지우기", role: .destructive) { m.sel = .edge(from, to); m.removeSel() }
    }

    func subtitle(_ st: FStep) -> String {
        if st.isApprove { return st.choices.isEmpty ? (st.message.isEmpty ? "다음으로 넘어가도 될까요?" : st.message) : "보기: \(st.choices.joined(separator: " · "))" }
        let how = ["prev": "", "job": " · Job 설정", "call": " · \(st.session.map { m.sessionName($0) } ?? "세션") 부름", "new": " · 새로"][st.startMode] ?? ""
        return "\(st.job ?? "")\(how)"
    }

    func node(_ st: FStep) -> some View {
        let on = m.sel == .node(st.id)
        return Button { m.sel = .node(st.id) } label: {
            VStack(alignment: .leading, spacing: 3) {
                Text(m.title(st)).font(.system(size: 12.5, weight: .semibold)).lineLimit(1)
                Text(subtitle(st)).font(.system(size: 11)).foregroundStyle(.secondary).lineLimit(1)
            }
            .padding(.horizontal, 12)
            .frame(width: fedW, height: fedH, alignment: .leading)
            .background(st.isApprove ? Color.orange.opacity(0.14) : Color(nsColor: .controlBackgroundColor), in: RoundedRectangle(cornerRadius: 10))
            .overlay(RoundedRectangle(cornerRadius: 10).stroke(on ? Color.accentColor : Color.primary.opacity(0.15), lineWidth: on ? 2 : 1))
            .contentShape(RoundedRectangle(cornerRadius: 10))
        }
        .buttonStyle(.plain)
        .overlay(alignment: .leading) { Circle().fill(Color.secondary.opacity(0.5)).frame(width: 8, height: 8).offset(x: -4) }
.simultaneousGesture(
            DragGesture(minimumDistance: 4, coordinateSpace: .named("fed"))
                .onChanged { g in
                    fedLog("move \(st.id) \(g.translation)")
                    if m.moveStart?.id != st.id { m.moveStart = (st.id, st.x, st.y) }
                    guard let s0 = m.moveStart, let i = m.index(st.id) else { return }
                    m.steps[i].x = snap(s0.x + g.translation.width)
                    m.steps[i].y = snap(s0.y + g.translation.height)
                }
                .onEnded { _ in m.moveStart = nil; m.sel = .node(st.id); m.touch() }
        )
        .contextMenu {
            Button("설정 보기") { m.sel = .node(st.id) }
            if !st.isApprove, let j = st.job { Button("Job 고치기") { wb.openWeb(tagDevice("#jobedit-\(j)", device)) } }
            Button("복제") { m.duplicate(st.id) }
            Divider()
            Button("단계 빼기", role: .destructive) { m.sel = .node(st.id); m.removeSel() }
        }
        .position(x: st.x + fedW / 2, y: st.y + fedH / 2)
    }

    /// 상자 오른쪽 점: 끌어서 다음 상자에 놓으면 이어진다
    func port(_ st: FStep) -> some View {
        // 상자처럼 버튼으로 감싸야 macOS 에서 마우스를 받는다 (맨 도형에 붙인 끌기는 눌러도 오지 않았다)
        Button { m.sel = .node(st.id) } label: {
            Circle().fill(Color.accentColor).frame(width: 12, height: 12)
                .frame(width: 24, height: 24)
                .contentShape(Circle())
        }
            .buttonStyle(.plain)
            .help("끌어서 다음 단계에 놓으면 이어져요")
            .simultaneousGesture(
                DragGesture(minimumDistance: 1, coordinateSpace: .named("fed"))
                    .onChanged { g in fedLog("link \(st.id) \(g.location)"); m.linkDrag = (st.id, g.location) }
                    .onEnded { g in
                        m.linkDrag = nil
                        if let to = m.steps.first(where: { $0.id != st.id && g.location.x >= $0.x && g.location.x <= $0.x + fedW && g.location.y >= $0.y && g.location.y <= $0.y + fedH }) {
                            m.link(st.id, to.id)
                        }
                    }
            )
            .position(x: st.x + fedW, y: st.y + fedH / 2)
    }

    // ── 오른쪽: 고른 것 설정 ──

    var inspector: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 10) {
                switch m.sel {
                case .none: tips
                case .edge(let from, let to): edgeInspector(from, to)
                case .node(let id): if let st = m.step(id) { nodeInspector(st) } else { tips }
                }
            }
            .padding(14)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    var tips: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("설정").font(.system(size: 14, weight: .semibold))
            Text("상자나 선을 누르면 여기서 고쳐요.").font(.system(size: 12)).foregroundStyle(.secondary)
            ForEach([
                "선으로 이어진 앞 단계가 성공하면 다음 단계가 돌아요. 선을 누르면 \"실패하면\"·\"끝나면\" 갈래로 바꿀 수 있어요.",
                "승인 칸에 보기 버튼(예: 배포, 고쳐 줘)을 적으면 사람이 고른 보기에 따라 갈래가 나뉘어요. 고르지 않은 갈래는 건너뛰어요.",
                "이어지지 않은 상자들은 동시에 돌아요.",
                "왼쪽 Job 을 끌어 판에 놓으면 그 자리에 넣어요. 상자·선·빈 곳을 우클릭하면 복제·지우기·조건 바꾸기·승인 칸 넣기가 나와요. 고른 것은 Delete 키로 지워요.",
                "Job 단계는 앞 단계의 대화를 이어받아요. 단계마다 Job 설정대로·다른 세션 부르기·새로 시작으로 바꾸고, 세션이 없을 때 폴더·모델·effort 도 따로 정할 수 있어요.",
            ], id: \.self) { t in Text("· \(t)").font(.system(size: 11.5)).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true) }
        }
    }

    func edgeInspector(_ from: String, _ to: String) -> some View {
        let a = m.step(from), b = m.step(to)
        let cur = b?.when[from] ?? "success"
        let opts = m.whenOptions(from)
        let shown = opts.contains { $0.0 == cur } ? cur : (opts.first?.0 ?? "success")
        let note = cur == "failure" ? "앞 단계가 실패해도 워크플로우는 멈추지 않고 이 갈래로 가요. 성공하면 이 갈래는 건너뛰어요."
            : cur == "always" ? "앞 단계가 성공해도 실패해도 이 갈래로 가요."
            : (a?.choices.contains(cur) ?? false) ? "승인 칸에서 \"\(cur)\" 을(를) 누르면 이 갈래로 가고, 다른 보기를 누르면 건너뛰어요."
            : "앞 단계가 성공하면 이 갈래로 가요. 실패하면 (실패 갈래가 없으면) 워크플로우가 멈춰요."
        return VStack(alignment: .leading, spacing: 10) {
            Text("선 (갈림길 조건)").font(.system(size: 14, weight: .semibold))
            Text("\"\(a.map { m.title($0) } ?? from)\" 이(가) 어떻게 되면 \"\(b.map { m.title($0) } ?? to)\" 으로 갈까요?").font(.system(size: 12)).fixedSize(horizontal: false, vertical: true)
            Picker("", selection: Binding(get: { shown }, set: { m.setWhen(from, to, $0) })) { ForEach(opts, id: \.0) { o in Text(o.1).tag(o.0) } }.labelsHidden()
            Text(note).font(.system(size: 11.5)).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            Button("선 지우기", role: .destructive) { m.removeSel() }.controlSize(.small)
        }
    }

    /// 고른 단계의 칸 하나를 바꾸는 바인딩 (바꾸면 고친 것으로)
    func bind<T>(_ id: String, _ kp: WritableKeyPath<FStep, T>, _ fallback: T) -> Binding<T> {
        Binding(get: { m.step(id)?[keyPath: kp] ?? fallback }, set: { v in if let i = m.index(id) { m.steps[i][keyPath: kp] = v; m.touch() } })
    }

    @ViewBuilder func nodeInspector(_ st: FStep) -> some View {
        Text(st.isApprove ? "승인 칸" : m.jobName(st.job)).font(.system(size: 14, weight: .semibold))
        if st.isApprove {
            Text("승인할 때 볼 질문").font(.system(size: 12, weight: .medium)).foregroundStyle(.secondary)
            TextEditor(text: bind(st.id, \.message, "")).font(.system(size: 12.5)).frame(height: 70).padding(3)
                .overlay(RoundedRectangle(cornerRadius: 6).stroke(Color.secondary.opacity(0.35)))
            Text("보기 버튼 (쉼표로, 2~6개)").font(.system(size: 12, weight: .medium)).foregroundStyle(.secondary)
            ChoicesField(initial: st.choices.joined(separator: ", ")) { m.setChoices(st.id, $0) }.id("ch-\(st.id)")
            Text(st.choices.isEmpty ? "비워 두면 승인·거절이에요. 나가는 선을 눌러 \"거절하면\" 갈래도 만들 수 있어요." : "이 칸에서 나가는 선을 눌러 어느 보기일 때 갈지 골라요. 아무 선도 없는 보기(예: 그만)를 누르면 거기서 끝나요.")
                .font(.system(size: 11.5)).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
        } else {
            let job = m.jobs.first { $0.id == st.job }
            if let job {
                Text(job.prompt.count > 220 ? String(job.prompt.prefix(220)) + "…" : job.prompt).font(.system(size: 11.5)).foregroundStyle(.secondary)
                    .padding(8).frame(maxWidth: .infinity, alignment: .leading).background(Color.primary.opacity(0.04), in: RoundedRectangle(cornerRadius: 6))
            } else {
                Text("Job \"\(st.job ?? "")\" 이 없어요").font(.system(size: 12)).foregroundStyle(.red)
            }
            startControls(st, job)
            if let j = st.job { Button("Job 고치기") { wb.openWeb(tagDevice("#jobedit-\(j)", device)) }.controlSize(.small) }
        }
        let targets = m.steps.filter { $0.id != st.id && m.canLink(st.id, $0.id) }
        if !targets.isEmpty {
            Text("다음 단계로 잇기").font(.system(size: 12, weight: .medium)).foregroundStyle(.secondary)
            Menu("이을 상자 고르기") { ForEach(targets) { t in Button(t.isApprove ? "승인 (\(t.id))" : "\(m.jobName(t.job)) (\(t.id))") { m.link(st.id, t.id) } } }.fixedSize()
        }
        if !st.needs.isEmpty {
            Text("앞 단계: " + st.needs.map { n in m.step(n).map { m.title($0) } ?? n }.joined(separator: ", ")).font(.system(size: 11.5)).foregroundStyle(.secondary)
        }
        Button("단계 빼기", role: .destructive) { m.removeSel() }.controlSize(.small)
    }

    @ViewBuilder func startControls(_ st: FStep, _ job: FJob?) -> some View {
        let jobHow = job?.session.map { "부를 세션: \(m.sessionName($0))" } ?? "새로 시작"
        Text("어떻게 시작할까요").font(.system(size: 12, weight: .medium)).foregroundStyle(.secondary)
        Picker("", selection: Binding(get: { st.startMode }, set: { v in
            guard let i = m.index(st.id) else { return }
            switch v {
            case "prev": m.steps[i].context = nil; m.steps[i].session = nil
            case "job": m.steps[i].context = "fresh"; m.steps[i].session = nil
            case "new": m.steps[i].context = nil; m.steps[i].session = "none"
            default:
                m.steps[i].context = nil
                let cur = m.steps[i].session
                m.steps[i].session = cur != nil && cur != "none" ? cur : job?.session ?? (m.sessions.first?["sid"] as? String)
            }
            m.touch()
        })) {
            Text("앞 단계 대화를 이어받기").tag("prev")
            Text("Job 설정대로 (\(jobHow))").tag("job")
            Text("다른 세션 부르기").tag("call")
            Text("세션 없이 새로 시작").tag("new")
        }
        .labelsHidden()
        if st.startMode == "call" {
            Text("부를 세션").font(.system(size: 12, weight: .medium)).foregroundStyle(.secondary)
            Picker("", selection: Binding(get: { st.session ?? "" }, set: { v in if let i = m.index(st.id) { m.steps[i].session = v.isEmpty ? nil : v; m.touch() } })) {
                if let s = st.session, !m.sessions.contains(where: { $0["sid"] as? String == s }) { Text("세션 \(s.prefix(8)) (목록에 없음)").tag(s) }
                ForEach(m.sessions.indices, id: \.self) { i in
                    let x = m.sessions[i]
                    let sid = x["sid"] as? String ?? ""
                    Text("\((x["live"] as? Bool ?? false) ? "● " : "")\(m.sessionName(sid))\((x["cwd"] as? String).map { " · \(($0 as NSString).lastPathComponent)" } ?? "")").tag(sid)
                }
            }
            .labelsHidden()
        }
        Text([
            "prev": "앞 단계의 대화를 복사해 이어 가요. 앞 단계가 없거나 폴더가 다르면 Job 설정대로 시작해요.",
            "job": job?.session != nil ? "Job 에 정한 세션의 대화를 복사해 이어 가요. 그 세션의 대화 기록이 없으면 아래 값으로 새로 시작해요. 앞 단계 결과는 지시문 앞에 붙어요." : "아래 값(비우면 Job 설정)으로 새로 시작해요. 앞 단계 결과는 지시문 앞에 붙어요.",
            "call": "이 단계에서만 이 세션의 대화를 복사해 이어 가요 (원래 세션은 그대로). 대화 기록이 없으면 아래 값으로 새로 시작해요. 앞 단계 결과는 지시문 앞에 붙어요.",
            "new": "Job 에 정한 세션도 부르지 않고 아래 값으로 새로 시작해요. 앞 단계 결과는 지시문 앞에 붙어요.",
        ][st.startMode] ?? "").font(.system(size: 11.5)).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
        GroupBox("세션이 없을 때") {
            VStack(alignment: .leading, spacing: 6) {
                Text("일할 폴더").font(.system(size: 11.5)).foregroundStyle(.secondary)
                TextField(job.map { "Job 설정: \($0.folder.isEmpty ? "부를 세션의 폴더" : m.tilde($0.folder))" } ?? "", text: bind(st.id, \.folder, "")).textFieldStyle(.roundedBorder)
                Text("모델").font(.system(size: 11.5)).foregroundStyle(.secondary)
                Picker("", selection: bind(st.id, \.model, "")) {
                    Text("Job 설정 (\(job?.model.flatMap { mid in m.modelOpts.first { $0.0 == mid }?.1 ?? mid } ?? "기본값"))").tag("")
                    ForEach(m.modelOpts, id: \.0) { o in Text(o.1).tag(o.0) }
                }.labelsHidden()
                Text("effort").font(.system(size: 11.5)).foregroundStyle(.secondary)
                Picker("", selection: bind(st.id, \.effort, "")) {
                    Text("Job 설정 (\(job?.effort ?? "기본값"))").tag("")
                    ForEach(m.effortOpts, id: \.self) { e in Text(e).tag(e) }
                }.labelsHidden()
            }
            .padding(4)
        }
    }
}

/// 보기 버튼 칸: 다 적고 나서(엔터·다른 곳 누름) 바꾼다 (한 글자마다 보기를 고치지 않게)
struct ChoicesField: View {
    let initial: String
    let commit: (String) -> Void
    @StateObject private var box = TextBox()
    var body: some View {
        TextField("예: 배포, 고쳐 줘, 그만 (비우면 승인·거절)", text: $box.text, onEditingChanged: { editing in if !editing { commit(box.text) } })
            .textFieldStyle(.roundedBorder)
            .onSubmit { commit(box.text) }
            .onAppear { if !box.started { box.text = initial; box.started = true } }
    }
}

final class TextBox: ObservableObject {
    @Published var text = ""
    var started = false
}
