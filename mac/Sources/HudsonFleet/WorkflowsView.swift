// Workflows (네이티브 목록): 웹 #flows · #jobs 와 같은 정보 — 워크플로우 / Job 두 칸, 저장한 것(예약·마지막 실행·이어짐)과 최근 실행.
// 실행·지우기·예약 켜고 끄기는 여기서, 그래프 편집기(#flowedit)는 웹 탭, 자세히(#wf- · #job-)·실행 보기(#flow-N · #run-N)·Job 편집(#jobedit)은 네이티브 탭으로 연다.
import AppKit
import SwiftUI

struct Schedule: Decodable, Hashable { let key: String; let text: String; let next: Double?; let paused: Bool?; let missed: Int?; let missed_at: Double?; let note: String? }
/// 서버가 참·거짓을 0/1 로 보내기도 해서 둘 다 받는다
struct FlexBool: Decodable, Hashable {
    let v: Bool
    init(from decoder: Decoder) throws {
        let c = try decoder.singleValueContainer()
        if let b = try? c.decode(Bool.self) { v = b } else if let i = try? c.decode(Int.self) { v = i != 0 } else { v = false }
    }
}
struct LastRun: Decodable, Hashable { let id: Int; let status: String; let waiting: FlexBool?; let started_at: Double?; let denied: String? }
struct FlowAfter: Decodable, Hashable { let flow: String; let when: String? }
struct FlowDef: Decodable, Hashable { let id: String; let name: String; let steps: [IgnoredStep]; let after: FlowAfter?; let schedule: String? }
struct IgnoredStep: Decodable, Hashable { let id: String? }
struct Downstream: Decodable, Hashable { let id: String; let name: String; let when: String? }
struct FlowItem: Decodable, Hashable { let flow: FlowDef; let last_run: LastRun?; let schedule: Schedule?; let downstream: [Downstream]? }
struct Problem: Decodable, Hashable { let file: String; let message: String }
struct FlowsData: Decodable { let flows: [FlowItem]; let problems: [Problem] }
struct FlowRun: Decodable, Hashable, Identifiable { let id: Int; let status: String; let waiting: FlexBool?; let flow_name: String?; let trigger_label: String?; let started_at: Double?; let ended_at: Double? }
struct FlowRuns: Decodable { let runs: [FlowRun] }
struct JobDef: Decodable, Hashable { let id: String; let name: String; let folder: String?; let artifacts: [String]? }
struct JobItem: Decodable, Hashable { let job: JobDef; let last_run: LastRun?; let schedule: Schedule? }
struct JobsData: Decodable { let jobs: [JobItem]; let problems: [Problem] }
struct JobRun: Decodable, Hashable, Identifiable { let id: Int; let status: String; let job_name: String?; let trigger: String?; let denied: String?; let started_at: Double?; let ended_at: Double? }
struct JobRuns: Decodable { let runs: [JobRun] }

let runStatusName = ["running": "도는 중", "success": "성공", "failed": "실패", "stopped": "멈춤", "pending": "대기", "waiting": "나를 기다림", "skipped": "건너뜀"]
let flowWhen = ["success": "성공하면", "failure": "실패하면", "always": "끝나면"]

func whenSec(_ s: Double?) -> String {
    guard let s, s > 0 else { return "" }
    let d = Date(timeIntervalSince1970: s)
    let f = DateFormatter()
    f.dateFormat = Calendar.current.isDateInToday(d) ? "'오늘' HH:mm" : Calendar.current.isDateInTomorrow(d) ? "'내일' HH:mm" : "M월 d일 HH:mm"
    return f.string(from: d)
}
func took(_ a: Double?, _ b: Double?) -> String {
    guard let a else { return "" }
    let t = Int(((b ?? Date().timeIntervalSince1970) - a).rounded())
    return t < 60 ? "\(max(t, 0))초" : t < 3600 ? "\(t / 60)분 \(t % 60)초" : "\(t / 3600)시간 \(t % 3600 / 60)분"
}

/// 다른 Mac 의 워크플로·Job 목록 (그 Mac 이름과 함께)
struct RemoteWF { var flows: FlowsData?; var flowRuns: [FlowRun] = []; var jobs: JobsData?; var jobRuns: [JobRun] = [] }

@MainActor final class WorkflowsModel: ObservableObject {
    @Published var tab: String
    @Published var flows: FlowsData?
    @Published var flowRuns: [FlowRun] = []
    @Published var jobs: JobsData?
    @Published var jobRuns: [JobRun] = []
    @Published var remote: [String: RemoteWF] = [:]
    @Published var toast: String?
    let asker = Asker()
    private var toastClear: DispatchWorkItem?
    init(tab: String) { self.tab = tab }

    /// peers 가 nil 이면 이 Mac 만 (다른 Mac 목록은 그대로 둔다)
    func refresh(peers: [PeerInfo]? = nil) async {
        let s = Server.shared
        if let f = try? await s.get("/api/flows", as: FlowsData.self) { flows = f }
        if let r = try? await s.get("/api/flow-runs", as: FlowRuns.self), r.runs != flowRuns { flowRuns = r.runs }
        if let j = try? await s.get("/api/jobs", as: JobsData.self) { jobs = j }
        if let r = try? await s.get("/api/runs", as: JobRuns.self), r.runs != jobRuns { jobRuns = r.runs }
        // 다른 Mac: 닿으면 그 Mac 의 목록, 닿지 않으면 뺀다
        guard let peers else { return }
        for p in peers {
            guard let f = try? await s.get("/api/flows", as: FlowsData.self, timeout: 10, device: p.id) else { remote[p.id] = nil; continue }
            var r = RemoteWF(flows: f)
            r.flowRuns = (try? await s.get("/api/flow-runs", as: FlowRuns.self, timeout: 10, device: p.id))?.runs ?? []
            r.jobs = try? await s.get("/api/jobs", as: JobsData.self, timeout: 10, device: p.id)
            r.jobRuns = (try? await s.get("/api/runs", as: JobRuns.self, timeout: 10, device: p.id))?.runs ?? []
            remote[p.id] = r
        }
        for k in remote.keys where !peers.contains(where: { $0.id == k }) { remote[k] = nil }
    }
    func say(_ t: String) {
        toast = t
        toastClear?.cancel()
        let w = DispatchWorkItem { [weak self] in self?.toast = nil }
        toastClear = w
        DispatchQueue.main.asyncAfter(deadline: .now() + 4, execute: w)
    }
    func schedule(_ sc: Schedule, _ body: [String: Any], device: String? = nil) async {
        var b = body
        b["key"] = sc.key
        do { try await Server.shared.post("/api/schedule", b, device: device) } catch { say(error.localizedDescription) }
    }
}

struct WorkflowsView: View {
    @EnvironmentObject var wb: WB
    @EnvironmentObject var store: Store
    @StateObject private var m: WorkflowsModel

    init(hash: String) { _m = StateObject(wrappedValue: WorkflowsModel(tab: hash.hasPrefix("#job") ? "jobs" : "flows")) }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 14) {
                HStack(alignment: .firstTextBaseline, spacing: 14) {
                    Text("Workflows").font(.system(size: 24, weight: .bold)).foregroundStyle(Color.uiInk)
                    Picker("", selection: $m.tab) {
                        Text("워크플로우").tag("flows")
                        Text("Job").tag("jobs")
                    }
                    .pickerStyle(.segmented).labelsHidden().fixedSize()
                }
                Text(m.tab == "jobs" ? "Job 은 Claude 에게 맡길 일 하나씩이에요. 바로 돌리거나, 예약하거나, 워크플로우의 단계로 써요."
                     : "Job 을 이어서 순서대로 또는 동시에 돌리는 묶음이에요. 예약해 두면 정한 시각에 돌아요.")
                    .font(.system(size: 13)).foregroundStyle(Color.uiInk3)
                HStack(alignment: .top, spacing: 14) {
                    if m.tab == "jobs" { jobsCard; jobRunsCard } else { flowsCard; flowRunsCard }
                }
            }
            .padding(.horizontal, 22).padding(.top, 18).padding(.bottom, 24)
            .frame(maxWidth: .infinity, alignment: .leading)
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
            var n = 0
            while !Task.isCancelled {
                // 다른 Mac 은 9초마다 (터널 너머라 조금 느리게)
                await m.refresh(peers: n % 3 == 0 ? store.peers : nil)
                n += 1
                try? await Task.sleep(nanoseconds: 3_000_000_000)
            }
        }
    }

    // ── 공통 ──

    func card<C: View, A: View>(_ title: String, @ViewBuilder action: () -> A, @ViewBuilder _ c: () -> C) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack {
                Text(title).font(.system(size: 16, weight: .semibold)).foregroundStyle(Color.uiInk)
                Spacer()
                action()
            }
            c()
        }
        .padding(18)
        .frame(maxWidth: .infinity, alignment: .topLeading)
        .background(Color.uiPanel, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 14, style: .continuous).strokeBorder(Color.uiLine))
    }

    func statusPill(_ st: String) -> some View {
        let (dot, bg, ink): (Color, Color, Color) = switch st {
        case "success": (Color(nsColor: NSColor(hex: 0x16A34A)), .dyn(0xE9F7EE, 0x16A34A, 1, 0.16), .dyn(0x15803D, 0x86EFAC))
        case "failed": (Color(nsColor: NSColor(hex: 0xDC2626)), .dyn(0xFEECEC, 0xDC2626, 1, 0.16), .dyn(0xB91C1C, 0xFCA5A5))
        case "running": (.workC, .workBg, .workInk)
        case "waiting": (.waitC, .waitBg, .waitInk)
        default: (.idleC, .idleBg, .idleInk)
        }
        return HStack(spacing: 5) { Circle().fill(dot).frame(width: 6, height: 6); Text(runStatusName[st] ?? st).font(.system(size: 11.5, weight: .semibold)) }
            .foregroundStyle(ink).padding(.horizontal, 8).padding(.vertical, 2).background(bg, in: Capsule())
    }

    func link(_ title: String, _ action: @escaping () -> Void) -> some View {
        Button(action: action) { Text(title).font(.system(size: 14, weight: .semibold)).foregroundStyle(Color.uiInk) }.buttonStyle(.plain)
    }

    @ViewBuilder func schedLine(_ sc: Schedule?, device: String? = nil, runNow: @escaping () -> Void) -> some View {
        if let sc {
            HStack(spacing: 8) {
                HStack(spacing: 4) {
                    Circle().fill(sc.paused == true ? Color.idleC : Color.workC).frame(width: 6, height: 6)
                    Text("예약 ").font(.system(size: 12)) + Text(sc.text).font(.system(size: 12, weight: .bold))
                }
                .padding(.horizontal, 7).padding(.vertical, 2).background(sc.paused == true ? Color.idleBg : Color.workBg, in: Capsule())
                Text(sc.paused == true ? "꺼 둠" : "다음 실행 \(whenSec(sc.next).isEmpty ? "-" : whenSec(sc.next))").font(.system(size: 12)).foregroundStyle(Color.uiInk3)
                Button(sc.paused == true ? "켜기" : "끄기") { Task { await m.schedule(sc, ["paused": !(sc.paused ?? false)], device: device); await m.refresh(peers: device == nil ? nil : store.peers) } }.controlSize(.mini)
                if let n = sc.missed, n > 0 {
                    Text("놓친 예약 \(n)번 (마지막 \(whenSec(sc.missed_at)))").font(.system(size: 12)).foregroundStyle(Color.waitInk)
                    Button("지금 실행") { Task { await m.schedule(sc, ["clear_missed": true], device: device); runNow() } }.controlSize(.mini)
                    Button("지우기") { Task { await m.schedule(sc, ["clear_missed": true], device: device); await m.refresh(peers: device == nil ? nil : store.peers) } }.controlSize(.mini)
                } else if let note = sc.note, !note.isEmpty {
                    Text(note).font(.system(size: 12)).foregroundStyle(Color.uiInk3)
                }
            }
        }
    }

    func problems(_ ps: [Problem]) -> some View {
        ForEach(ps, id: \.file) { p in
            (Text(p.file).bold() + Text("  \(p.message)")).font(.system(size: 12)).foregroundStyle(.red)
        }
    }

    func rowBox<C: View>(@ViewBuilder _ c: () -> C) -> some View {
        c()
            .padding(.vertical, 10).padding(.horizontal, 4)
            .frame(maxWidth: .infinity, alignment: .leading)
            .overlay(alignment: .bottom) { Rectangle().fill(Color.uiLine2).frame(height: 1) }
    }

    // ── 다른 Mac 묶음 머리 ──
    func remoteHead(_ id: String) -> some View {
        HStack(spacing: 5) {
            Image(systemName: "network").font(.system(size: 11, weight: .semibold))
            Text("\(store.peerName(id)) · 원격").font(.system(size: 13, weight: .semibold))
        }
        .foregroundStyle(Color.accentColor)
        .padding(.top, 10)
    }

    // ── 워크플로우 ──

    var flowsCard: some View {
        card("저장한 워크플로우", action: { Button("+ 새 워크플로우") { wb.openWeb("#flowedit") }.controlSize(.small) }) {
            if let d = m.flows {
                if d.flows.isEmpty { Text("아직 워크플로우가 없어요. [+ 새 워크플로우] 로 Job 을 그래프에서 이어 만들어요.").font(.system(size: 13)).foregroundStyle(Color.uiInk3) }
                flowRows(d, device: nil)
            } else { Text("불러오는 중…").font(.system(size: 13)).foregroundStyle(Color.uiInk3) }
            // 다른 Mac 의 워크플로우
            ForEach(store.peers) { p in
                if let d = m.remote[p.id]?.flows, !d.flows.isEmpty {
                    remoteHead(p.id)
                    flowRows(d, device: p.id)
                }
            }
        }
    }

    @ViewBuilder func flowRows(_ d: FlowsData, device: String?) -> some View {
        let names = Dictionary(d.flows.map { ($0.flow.id, $0.flow.name) }, uniquingKeysWith: { a, _ in a })
        ForEach(d.flows, id: \.flow.id) { x in flowRow(x, names: names, device: device) }
        problems(d.problems)
    }

    func flowRow(_ x: FlowItem, names: [String: String], device: String?) -> some View {
        let f = x.flow
        let down = x.downstream ?? []
        let go = { (h: String) in wb.openWeb(tagDevice(h, device)) }
        let fid = f.id.addingPercentEncoding(withAllowedCharacters: .urlPathAllowed) ?? f.id
        return rowBox {
            HStack(alignment: .top, spacing: 12) {
                VStack(alignment: .leading, spacing: 4) {
                    HStack(spacing: 6) {
                        link(f.name) { go("#wf-\(fid)") }
                        if let device { remoteChip(device) }
                    }
                    (Text(f.id).font(.system(size: 11.5, design: .monospaced)) + Text("  단계 \(f.steps.count)개").font(.system(size: 12))).foregroundStyle(Color.uiInk3)
                    if let a = f.after { Text("← \"\(names[a.flow] ?? a.flow)\" 이(가) \(flowWhen[a.when ?? ""] ?? "끝나면") 이어서 시작").font(.system(size: 12)).foregroundStyle(Color.uiInk2) }
                    if !down.isEmpty { Text("끝나면 → " + down.map { "\($0.name)\(($0.when ?? "success") != "success" ? " (\(flowWhen[$0.when ?? ""] ?? ""))" : "")" }.joined(separator: ", ")).font(.system(size: 12)).foregroundStyle(Color.uiInk2) }
                    schedLine(x.schedule, device: device) { Task { await runFlow(f.id, device: device) } }
                }
                Spacer(minLength: 8)
                if let l = x.last_run {
                    Button { go("#flow-\(l.id)") } label: {
                        VStack(alignment: .trailing, spacing: 3) { statusPill(l.waiting?.v == true ? "waiting" : l.status); Text(whenSec(l.started_at)).font(.system(size: 11.5)).foregroundStyle(Color.uiInk3) }
                    }
                    .buttonStyle(.plain).help("마지막 실행 보기")
                } else {
                    Text("아직 안 돌림").font(.system(size: 12)).foregroundStyle(Color.uiInk3)
                }
                VStack(alignment: .trailing, spacing: 4) {
                    HStack(spacing: 4) {
                        Button("자세히") { go("#wf-\(fid)") }.controlSize(.small)
                        Button("고치기") { go("#flowedit-\(f.id)") }.controlSize(.small)
                    }
                    HStack(spacing: 4) {
                        Button("지우기") { Task { await removeFlow(f, down, device: device) } }.controlSize(.small)
                        Button("실행") { Task { await runFlow(f.id, device: device) } }.buttonStyle(.borderedProminent).controlSize(.small).disabled(x.last_run?.status == "running")
                    }
                }
            }
        }
        .contextMenu {
            Button("자세히") { go("#wf-\(fid)") }
            Button("고치기") { go("#flowedit-\(f.id)") }
            Button("실행") { Task { await runFlow(f.id, device: device) } }
            Divider()
            Button("지우기") { Task { await removeFlow(f, down, device: device) } }
        }
    }

    /// 다른 Mac 의 것이라는 표
    func remoteChip(_ device: String) -> some View {
        HStack(spacing: 3) {
            Image(systemName: "network").font(.system(size: 9, weight: .semibold))
            Text(store.peerName(device)).font(.system(size: 11, weight: .medium))
        }
        .padding(.horizontal, 6).padding(.vertical, 1)
        .background(Color.accentColor.opacity(0.14), in: Capsule())
        .foregroundStyle(Color.accentColor)
        .help("\(store.peerName(device)) 의 것 (원격)")
    }

    var flowRunsCard: some View {
        card("최근 실행", action: { EmptyView() }) {
            if m.flowRuns.isEmpty { Text("아직 실행한 적이 없어요.").font(.system(size: 13)).foregroundStyle(Color.uiInk3) }
            ForEach(m.flowRuns) { r in flowRunRow(r, device: nil) }
            ForEach(store.peers) { p in
                if let rs = m.remote[p.id]?.flowRuns, !rs.isEmpty {
                    remoteHead(p.id)
                    ForEach(rs.prefix(15)) { r in flowRunRow(r, device: p.id) }
                }
            }
        }
    }

    func flowRunRow(_ r: FlowRun, device: String?) -> some View {
        Button { wb.openWeb(tagDevice("#flow-\(r.id)", device)) } label: {
            rowBox {
                HStack(spacing: 10) {
                    statusPill(r.waiting?.v == true ? "waiting" : r.status)
                    Text(r.flow_name ?? "").font(.system(size: 13.5, weight: .semibold)).foregroundStyle(Color.uiInk).lineLimit(1)
                    if let t = r.trigger_label, !t.isEmpty { Text(t).font(.system(size: 11.5)).padding(.horizontal, 6).padding(.vertical, 1).background(Color.uiChip, in: RoundedRectangle(cornerRadius: 5)).foregroundStyle(Color.uiInk2) }
                    if let device { remoteChip(device) }
                    Spacer(minLength: 6)
                    Text("\(whenSec(r.started_at)), \(took(r.started_at, r.ended_at))").font(.system(size: 12)).foregroundStyle(Color.uiInk3)
                }
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }

    func runFlow(_ id: String, device: String? = nil) async {
        do {
            let r = try await Server.shared.post("/api/flow-run", ["flow": id], device: device)
            if let rid = r["id"] as? Int { wb.openWeb(tagDevice("#flow-\(rid)", device)) }
            await m.refresh(peers: device == nil ? nil : store.peers)
        } catch { m.say(error.localizedDescription) }
    }

    func removeFlow(_ f: FlowDef, _ next: [Downstream], device: String? = nil) async {
        if !next.isEmpty {
            _ = await m.asker.ask("아직 지울 수 없어요", "\"\(next.map(\.name).joined(separator: "\", \""))\" 이(가) 이 워크플로우가 끝나면 이어서 시작해요. 그 워크플로우를 열어 [이어서 시작] 을 먼저 풀어 주세요.")
            return
        }
        let whereText = device.map { " (\(store.peerName($0)))" } ?? ""
        guard await m.asker.ask("워크플로우를 지울까요?", "\"\(f.name)\"\(whereText) 워크플로우를 지워요. 단계로 쓰던 Job 과 지난 실행 기록은 남아요.", ok: "지우기", danger: true) != nil else { return }
        do { try await Server.shared.post("/api/flow/delete", ["id": f.id], device: device); m.say("워크플로우를 지웠어요") } catch { m.say(error.localizedDescription) }
        await m.refresh(peers: device == nil ? nil : store.peers)
    }

    // ── Job ──

    var jobsCard: some View {
        card("저장한 Job", action: { Button("+ 새 Job") { wb.openWeb("#jobedit") }.controlSize(.small) }) {
            if let d = m.jobs {
                if d.jobs.isEmpty { Text("아직 Job 이 없어요. [+ 새 Job] 으로 Claude 에게 맡길 일을 만들어요.").font(.system(size: 13)).foregroundStyle(Color.uiInk3) }
                ForEach(d.jobs, id: \.job.id) { x in jobRow(x, device: nil) }
                problems(d.problems)
            } else { Text("불러오는 중…").font(.system(size: 13)).foregroundStyle(Color.uiInk3) }
            ForEach(store.peers) { p in
                if let d = m.remote[p.id]?.jobs, !d.jobs.isEmpty {
                    remoteHead(p.id)
                    ForEach(d.jobs, id: \.job.id) { x in jobRow(x, device: p.id) }
                }
            }
        }
    }

    func jobRow(_ x: JobItem, device: String?) -> some View {
        let j = x.job
        let go = { (h: String) in wb.openWeb(tagDevice(h, device)) }
        return rowBox {
            HStack(alignment: .top, spacing: 12) {
                VStack(alignment: .leading, spacing: 4) {
                    HStack(spacing: 6) {
                        link(j.name) { go("#job-\(j.id)") }
                        if let device { remoteChip(device) }
                    }
                    (Text(j.id).font(.system(size: 11.5, design: .monospaced)) + Text("  \(device == nil ? (j.folder?.replacingOccurrences(of: NSHomeDirectory(), with: "~") ?? "부를 세션의 폴더에서 일해요") : (j.folder ?? "부를 세션의 폴더에서 일해요"))").font(.system(size: 12))).foregroundStyle(Color.uiInk3)
                    if let a = j.artifacts, !a.isEmpty { Text("결과물: \(a.joined(separator: ", "))").font(.system(size: 12)).foregroundStyle(Color.uiInk2) }
                    schedLine(x.schedule, device: device) { Task { await runJob(j.id, device: device) } }
                }
                Spacer(minLength: 8)
                if let l = x.last_run {
                    Button { go("#run-\(l.id)") } label: {
                        VStack(alignment: .trailing, spacing: 3) { statusPill(l.status); Text(whenSec(l.started_at)).font(.system(size: 11.5)).foregroundStyle(Color.uiInk3) }
                    }
                    .buttonStyle(.plain).help("마지막 실행 보기")
                } else {
                    Text("아직 안 돌림").font(.system(size: 12)).foregroundStyle(Color.uiInk3)
                }
                VStack(alignment: .trailing, spacing: 4) {
                    HStack(spacing: 4) {
                        Button("자세히") { go("#job-\(j.id)") }.controlSize(.small)
                        Button("고치기") { go("#jobedit-\(j.id)") }.controlSize(.small)
                    }
                    HStack(spacing: 4) {
                        Button("지우기") { Task { await deleteJob(j, device: device) } }.controlSize(.small)
                        Button("실행") { Task { await runJob(j.id, device: device) } }.buttonStyle(.borderedProminent).controlSize(.small).disabled(x.last_run?.status == "running")
                    }
                }
            }
        }
        .contextMenu {
            Button("자세히") { go("#job-\(j.id)") }
            Button("고치기") { go("#jobedit-\(j.id)") }
            Button("실행") { Task { await runJob(j.id, device: device) } }
            Divider()
            Button("지우기") { Task { await deleteJob(j, device: device) } }
        }
    }

    var jobRunsCard: some View {
        card("최근 실행", action: { EmptyView() }) {
            if m.jobRuns.isEmpty { Text("아직 실행한 적이 없어요.").font(.system(size: 13)).foregroundStyle(Color.uiInk3) }
            ForEach(m.jobRuns) { r in jobRunRow(r, device: nil) }
            ForEach(store.peers) { p in
                if let rs = m.remote[p.id]?.jobRuns, !rs.isEmpty {
                    remoteHead(p.id)
                    ForEach(rs.prefix(15)) { r in jobRunRow(r, device: p.id) }
                }
            }
        }
    }

    func jobRunRow(_ r: JobRun, device: String?) -> some View {
        Button { wb.openWeb(tagDevice("#run-\(r.id)", device)) } label: {
            rowBox {
                HStack(spacing: 10) {
                    statusPill(r.status)
                    Text(r.job_name ?? "").font(.system(size: 13.5, weight: .semibold)).foregroundStyle(Color.uiInk).lineLimit(1)
                    if let dn = r.denied, let data = dn.data(using: .utf8), let arr = try? JSONSerialization.jsonObject(with: data) as? [Any], !arr.isEmpty {
                        Text("권한 막힘 \(arr.count)").font(.system(size: 11.5)).padding(.horizontal, 6).padding(.vertical, 1).background(Color.waitBg, in: RoundedRectangle(cornerRadius: 5)).foregroundStyle(Color.waitInk)
                    }
                    if r.trigger == "schedule" { Text("예약").font(.system(size: 11.5)).padding(.horizontal, 6).padding(.vertical, 1).background(Color.uiChip, in: RoundedRectangle(cornerRadius: 5)).foregroundStyle(Color.uiInk2) }
                    if let device { remoteChip(device) }
                    Spacer(minLength: 6)
                    Text("\(whenSec(r.started_at)), \(took(r.started_at, r.ended_at))").font(.system(size: 12)).foregroundStyle(Color.uiInk3)
                }
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }

    func runJob(_ id: String, device: String? = nil) async {
        do {
            let r = try await Server.shared.post("/api/run", ["job": id], device: device)
            if let rid = r["id"] as? Int { wb.openWeb(tagDevice("#run-\(rid)", device)) }
            await m.refresh(peers: device == nil ? nil : store.peers)
        } catch { m.say(error.localizedDescription) }
    }

    func deleteJob(_ j: JobDef, device: String? = nil) async {
        let whereText = device.map { " (\(store.peerName($0)))" } ?? ""
        guard await m.asker.ask("Job 을 지울까요?", "\"\(j.name)\"\(whereText) Job 을 지워요. 지난 실행 기록은 남아요.", ok: "지우기", danger: true) != nil else { return }
        do { try await Server.shared.post("/api/job/delete", ["id": j.id], device: device); m.say("Job 을 지웠어요") } catch { m.say(error.localizedDescription) }
        await m.refresh(peers: device == nil ? nil : store.peers)
    }
}
