// Job 실행 하나(#run-N)와 Job 자세히(#job-<id>) — 네이티브. 웹 Job 화면의 오른쪽 자세히와 같은 내용.
// 실행: 상태·멈추기, 시작·걸린 시간·시도·비용, 오류, 권한 막힘(허용 도구에 넣을 것 복사), 마지막 답, 결과물(파일 탭·버전·미리 보기),
//       확인 명령, 이어서 대화하기(명령 복사), 진행 기록. 도는 동안은 2초마다 다시 읽는다.
// Job: 실행·고치기·지우기, 예약, 최근 30번 요약, 어떻게 도나, 지시문, 쓰이는 워크플로우, 마지막 성공의 결과물, 최근 실행.
import AppKit
import SwiftUI

extension Dictionary where Key == String, Value == Any {
    func str(_ k: String) -> String? { (self[k] as? String).flatMap { $0.isEmpty ? nil : $0 } }
    func num(_ k: String) -> Double? { (self[k] as? NSNumber)?.doubleValue }
    func int(_ k: String) -> Int? { (self[k] as? NSNumber)?.intValue }
    func bool(_ k: String) -> Bool? { (self[k] as? NSNumber)?.boolValue }
    func dict(_ k: String) -> [String: Any]? { self[k] as? [String: Any] }
    func list(_ k: String) -> [[String: Any]] { self[k] as? [[String: Any]] ?? [] }
    func strs(_ k: String) -> [String] { self[k] as? [String] ?? [] }
}

func copyText(_ s: String) { NSPasteboard.general.clearContents(); NSPasteboard.general.setString(s, forType: .string) }
func usd(_ v: Double?) -> String? { v.map { String(format: "$%.4f", $0) } }

/// 실행 상태 표 (성공·실패·도는 중·나를 기다림·멈춤 …)
func runStatusPill(_ st: String) -> some View {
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

/// 권한이 없어 막힌 도구 목록 (실행의 denied 는 JSON 글)
func deniedItems(_ r: [String: Any]) -> [[String: Any]] {
    guard let s = r.str("denied"), let d = s.data(using: .utf8), let a = try? JSONSerialization.jsonObject(with: d) as? [[String: Any]] else { return [] }
    return a
}

/// 자세히 화면의 한 칸: 제목 + 내용
func detailSection<C: View>(_ title: String, @ViewBuilder _ c: () -> C) -> some View {
    VStack(alignment: .leading, spacing: 8) {
        Text(title).font(.system(size: 13, weight: .semibold)).foregroundStyle(Color.uiInk2)
        c()
    }
    .frame(maxWidth: .infinity, alignment: .leading)
}

/// 이름 : 값 줄들
func metaGrid(_ rows: [(String, String)]) -> some View {
    Grid(alignment: .leading, horizontalSpacing: 16, verticalSpacing: 6) {
        ForEach(rows.indices, id: \.self) { i in
            GridRow {
                Text(rows[i].0).font(.system(size: 12.5)).foregroundStyle(Color.uiInk3)
                Text(rows[i].1).font(.system(size: 12.5)).foregroundStyle(Color.uiInk).textSelection(.enabled)
            }
        }
    }
}

/// 복사할 수 있는 명령 한 줄
func copyLine(_ text: String) -> some View {
    HStack(spacing: 8) {
        Text(text).font(.system(size: 12, design: .monospaced)).foregroundStyle(Color.uiInk).textSelection(.enabled).lineLimit(3)
        Spacer(minLength: 6)
        Button("복사") { copyText(text) }.controlSize(.small)
    }
    .padding(.horizontal, 10).padding(.vertical, 7)
    .background(Color.uiChip, in: RoundedRectangle(cornerRadius: 8, style: .continuous))
}

func preBlock(_ text: String) -> some View {
    Text(text.count > 200_000 ? String(text.prefix(200_000)) + "\n…" : text)
        .font(.system(size: 12, design: .monospaced)).foregroundStyle(Color.uiInk).textSelection(.enabled)
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(10)
        .background(Color.uiChip, in: RoundedRectangle(cornerRadius: 8, style: .continuous))
}

// MARK: - 결과물

@MainActor final class ArtModel: ObservableObject {
    var device: String?
    @Published var base: Int?
    @Published var view: Int?
    @Published var image: NSImage?
    @Published var text: String?
    @Published var note: String?
    private var loadedId: Int?

    func pick(base b: Int, view v: Int, kind: String) {
        base = b; view = v
        load(v, kind: kind)
    }
    func load(_ id: Int, kind: String) {
        guard loadedId != id else { return }
        loadedId = id
        image = nil; text = nil; note = nil
        switch kind {
        case "image", "markdown", "csv", "text":
            note = "불러오는 중…"
            Task {
                do {
                    let d = try await Server.shared.raw("/api/artifacts/\(id)/raw", timeout: 30, device: device)
                    guard loadedId == id else { return }
                    if kind == "image" { image = NSImage(data: d); note = image == nil ? "그림을 읽지 못했어요." : nil }
                    else { text = String(decoding: d, as: UTF8.self); note = nil }
                } catch { if loadedId == id { note = error.localizedDescription } }
            }
        case "html": note = "웹 페이지는 기본 앱(브라우저)으로 열어 보세요."
        default: note = "여기서 미리 볼 수 없는 파일이에요. 기본 앱으로 열어 보세요."
        }
    }
}

/// 결과물 칸: 파일마다 탭, 버전 고르기, 미리 보기 (그림·글·마크다운·CSV), 기본 앱으로 열기·Finder
struct ArtifactsBlock: View {
    let list: [[String: Any]]
    let say: (String) -> Void
    var device: String? = nil
    @StateObject private var a = ArtModel()

    var current: [String: Any]? { list.first { $0.int("id") == a.base } ?? list.first }

    var body: some View {
        if let cur = current {
            let id = cur.int("id") ?? 0
            let versions = cur.list("versions")
            let viewId = a.base == id ? (a.view ?? id) : id
            let kind = cur.str("kind") ?? "file"
            VStack(alignment: .leading, spacing: 8) {
                if list.count > 1 {
                    ScrollView(.horizontal, showsIndicators: false) {
                        HStack(spacing: 4) {
                            ForEach(list.indices, id: \.self) { i in
                                let x = list[i]
                                let xid = x.int("id") ?? 0
                                Button { a.pick(base: xid, view: xid, kind: x.str("kind") ?? "file") } label: {
                                    Text(URL(fileURLWithPath: x.str("path") ?? "").lastPathComponent).font(.system(size: 12, weight: xid == id ? .semibold : .regular))
                                        .padding(.horizontal, 9).padding(.vertical, 4)
                                        .background(xid == id ? Color.uiChip : Color.clear, in: RoundedRectangle(cornerRadius: 6))
                                }
                                .buttonStyle(.plain)
                            }
                        }
                    }
                }
                HStack(spacing: 8) {
                    Text(cur.str("path") ?? "").font(.system(size: 12, design: .monospaced)).lineLimit(1).truncationMode(.middle)
                    Text(ByteCountFormatter.string(fromByteCount: Int64(cur.int("size") ?? 0), countStyle: .file)).font(.system(size: 11.5)).foregroundStyle(Color.uiInk3)
                    if versions.count > 1 {
                        Picker("", selection: Binding(get: { viewId }, set: { a.pick(base: id, view: $0, kind: kind) })) {
                            ForEach(versions.indices, id: \.self) { i in
                                let v = versions[i]
                                Text("버전 \(versions.count - i) · \(whenSec(v.num("created_at")))\(v.int("run_id") == cur.int("run_id") ? " (이 실행)" : "")").tag(v.int("id") ?? 0)
                            }
                        }
                        .labelsHidden().frame(width: 230)
                    }
                    Spacer(minLength: 6)
                    Button("기본 앱으로 열기") { open(viewId, "app") }.controlSize(.small)
                    Button("Finder 에서 보기") { open(viewId, "finder") }.controlSize(.small)
                }
                Group {
                    if let img = a.image { Image(nsImage: img).resizable().scaledToFit().frame(maxHeight: 460) }
                    else if let t = a.text {
                        if kind == "markdown", let at = try? AttributedString(markdown: t, options: .init(interpretedSyntax: .inlineOnlyPreservingWhitespace)) {
                            Text(at).font(.system(size: 13)).textSelection(.enabled).frame(maxWidth: .infinity, alignment: .leading)
                        } else { preBlock(t) }
                    } else if let n = a.note { Text(n).font(.system(size: 12.5)).foregroundStyle(Color.uiInk3) }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            .padding(12)
            .background(Color.dyn(0xFAFAFA, 0x1B1C1F), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).strokeBorder(Color.uiLine))
            .onAppear { a.device = device; a.load(viewId, kind: kind) }
        }
    }

    func open(_ id: Int, _ how: String) {
        Task { do { try await Server.shared.post("/api/artifacts/\(id)/open", ["how": how], device: device) } catch { say(error.localizedDescription) } }
    }
}

// MARK: - 실행 하나

let runEventKind = ["start": "시작", "text": "에이전트", "tool": "도구", "tool_result": "결과", "result": "마지막 답", "fleet": "실행기", "stderr": "오류 출력", "denied": "권한 막힘"]

@MainActor final class RunModel: ObservableObject {
    var device: String?
    @Published var run: [String: Any]?
    @Published var events: [[String: Any]] = []
    @Published var arts: [[String: Any]] = []
    @Published var error: String?
    @Published var toast: String?
    private var sig = ""

    func load(_ id: Int) async {
        do {
            let d = try await Server.shared.raw("/api/runs/\(id)", device: device)
            guard let o = try JSONSerialization.jsonObject(with: d) as? [String: Any] else { return }
            if let e = o["error"] as? String { error = e; return }
            let a = (try? await Server.shared.raw("/api/runs/\(id)/artifacts", device: device)).flatMap { try? JSONSerialization.jsonObject(with: $0) as? [String: Any] }
            let s = String(decoding: d, as: UTF8.self) + String(a?.list("artifacts").count ?? 0)
            guard s != sig else { return }
            sig = s
            run = o.dict("run"); events = o.list("events"); arts = a?.list("artifacts") ?? []; error = nil
        } catch { if run == nil { self.error = error.localizedDescription } }
    }
    func say(_ t: String) { toast = t; DispatchQueue.main.asyncAfter(deadline: .now() + 4) { [weak self] in if self?.toast == t { self?.toast = nil } } }
}

struct RunView: View {
    let id: Int
    var device: String? = nil
    var body: some View {
        ScrollView {
            RunBody(id: id, device: device)
                .padding(.horizontal, 22).padding(.vertical, 18)
                .frame(maxWidth: 1100, alignment: .leading)
                .frame(maxWidth: .infinity, alignment: .leading)
        }
        .background(Color.uiGround)
    }
}

/// 실행 하나의 내용 (실행 화면과 워크플로우 실행의 단계 아래에 같이 쓴다). title 이 있으면 단계 안에 들어간 것
struct RunBody: View {
    @EnvironmentObject var wb: WB
    let id: Int
    var title: String? = nil
    var device: String? = nil
    @StateObject private var m = RunModel()

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            if let e = m.error { Text(e).foregroundStyle(.red).font(.system(size: 13)) }
            if let r = m.run { content(r) } else if m.error == nil { Text("불러오는 중…").font(.system(size: 13)).foregroundStyle(Color.uiInk3) }
        }
        .overlay(alignment: .bottom) { if let t = m.toast { Text(t).font(.system(size: 12.5)).padding(.horizontal, 14).padding(.vertical, 8).background(.regularMaterial, in: Capsule()).padding(.bottom, 18) } }
        .task(id: id) {
            m.device = device
            await m.load(id)
            while !Task.isCancelled {
                try? await Task.sleep(nanoseconds: (m.run?.str("status") == "running" ? 2 : 15) * 1_000_000_000)
                await m.load(id)
            }
        }
    }

    @ViewBuilder func content(_ r: [String: Any]) -> some View {
        let status = r.str("status") ?? ""
        let denied = deniedItems(r)
        if title == nil {
            Button("← Job 목록") { wb.openWeb(tagDevice("#jobs", device)) }.buttonStyle(.link).font(.system(size: 12.5))
        }
        HStack(alignment: .firstTextBaseline, spacing: 10) {
            Text(title ?? r.str("job_name") ?? r.str("job_id") ?? "실행").font(.system(size: title == nil ? 22 : 17, weight: .bold)).foregroundStyle(Color.uiInk)
            runStatusPill(status)
            if !denied.isEmpty { smallChip("권한 막힘 \(denied.count)").help("권한이 없어 막힌 도구가 있어요") }
            Spacer()
            if status == "running" {
                Button("멈추기") { Task { do { try await Server.shared.post("/api/runs/\(id)/stop", [:], device: device) } catch { m.say(error.localizedDescription) }; await m.load(id) } }
            }
            if title != nil { Button("Job 화면에서 보기") { wb.openWeb(tagDevice("#run-\(id)", device)) } }
            if let j = r.str("job_id") { Button("Job 자세히") { wb.openWeb(tagDevice("#job-\(j.addingPercentEncoding(withAllowedCharacters: .urlPathAllowed) ?? j)", device)) } }
        }
        uiCard {
            metaGrid([
                ("실행", "#\(r.int("id") ?? id)"),
                ("시작", whenSec(r.num("started_at"))),
                ("걸린 시간", took(r.num("started_at"), r.num("ended_at"))),
                ("시도", "\(r.int("attempt") ?? 1)번째"),
                ("대화", r["resumed_from"] is NSNull || r["resumed_from"] == nil ? "새로 시작" : "앞 단계에서 이어 감"),
            ] + (usd(r.num("cost_usd")).map { [("비용", $0)] } ?? []) + (r.str("folder").map { [("폴더", $0.replacingOccurrences(of: NSHomeDirectory(), with: "~"))] } ?? []))
        }
        if let e = r.str("error") { Text(e).font(.system(size: 13)).foregroundStyle(Color.dyn(0xB91C1C, 0xFCA5A5)).textSelection(.enabled) }
        if !denied.isEmpty { deniedBox(denied) }
        if let res = r.str("result") { detailSection("에이전트의 마지막 답") { preBlock(res) } }
        if !m.arts.isEmpty { detailSection("결과물 \(m.arts.count)개") { ArtifactsBlock(list: m.arts, say: m.say, device: device) } }
        if let ok = r.bool("check_ok") {
            detailSection(ok ? "확인 명령 통과" : "확인 명령 실패") { if let o = r.str("check_output") { preBlock(o) } }
        }
        if let sid = r.str("session_id") {
            detailSection("이어서 대화하기") { copyLine("cd \(shellQuote(r.str("folder") ?? "~")) && claude --resume \(sid)") }
        }
        detailSection("진행 기록") {
            if r.str("pruned_at") != nil || (r.num("pruned_at") ?? 0) > 0, m.events.isEmpty {
                Text("보관 기간이 지나 \(whenSec(r.num("pruned_at")))에 진행 기록과 결과물 사본을 지웠어요 (설정 → 기록 보관)").font(.system(size: 12.5)).foregroundStyle(Color.uiInk3)
            } else if m.events.isEmpty {
                Text(status == "running" ? "기다리는 중…" : "남은 진행 기록이 없어요.").font(.system(size: 12.5)).foregroundStyle(Color.uiInk3)
            } else {
                LazyVStack(alignment: .leading, spacing: 0) {
                    ForEach(m.events.indices, id: \.self) { i in eventRow(m.events[i]) }
                }
                .padding(.vertical, 4)
                .background(Color.dyn(0xFAFAFA, 0x1B1C1F), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
                .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).strokeBorder(Color.uiLine))
            }
        }
    }

    func eventRow(_ e: [String: Any]) -> some View {
        let kind = e.str("kind") ?? ""
        let bad = e.bool("ok") == false || kind == "stderr" || kind == "denied"
        let tint: Color = bad ? .dyn(0xB91C1C, 0xFCA5A5) : kind == "result" ? .dyn(0x15803D, 0x86EFAC) : kind == "tool" ? .workInk : Color.uiInk3
        return HStack(alignment: .firstTextBaseline, spacing: 10) {
            Text(runEventKind[kind] ?? kind).font(.system(size: 11, weight: .semibold)).foregroundStyle(tint).frame(width: 64, alignment: .leading)
            Text(e.str("text") ?? "").font(.system(size: 12, design: kind == "text" || kind == "result" ? .default : .monospaced))
                .foregroundStyle(bad ? tint : Color.uiInk).textSelection(.enabled).frame(maxWidth: .infinity, alignment: .leading)
        }
        .padding(.horizontal, 12).padding(.vertical, 5)
    }

    func deniedBox(_ items: [[String: Any]]) -> some View {
        let rules = items.compactMap { $0.str("rule") }.reduce(into: [String]()) { if !$0.contains($1) { $0.append($1) } }
        return VStack(alignment: .leading, spacing: 6) {
            (Text("권한이 없어 막힌 것 \(items.count)개").bold() + Text(" — Job 은 옆에서 허락할 사람이 없어, 허용 도구에 없는 일은 막혀요. 에이전트가 오류 없이 끝나도 하려던 일을 못 했을 수 있어요."))
                .font(.system(size: 12.5)).foregroundStyle(Color.waitInk)
            ForEach(items.indices, id: \.self) { i in
                HStack(spacing: 6) {
                    Text(items[i].str("tool") ?? "").font(.system(size: 12, weight: .medium))
                    if let t = items[i].str("target") { Text(t).font(.system(size: 11.5, design: .monospaced)).lineLimit(1).truncationMode(.middle).foregroundStyle(Color.uiInk2) }
                }
            }
            Text("허락하려면 Job 의 [고치기] → 허용 도구에 이것을 더해요").font(.system(size: 12)).foregroundStyle(Color.uiInk3)
            copyLine(rules.joined(separator: ", "))
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color.waitBg, in: RoundedRectangle(cornerRadius: 10, style: .continuous))
    }
}

func shellQuote(_ s: String) -> String {
    s.range(of: "^[A-Za-z0-9_./~-]+$", options: .regularExpression) != nil ? s : "'" + s.replacingOccurrences(of: "'", with: "'\\''") + "'"
}

// MARK: - Job 자세히

@MainActor final class JobModel: ObservableObject {
    var device: String?
    @Published var d: [String: Any]?
    @Published var error: String?
    @Published var toast: String?
    let asker = Asker()
    private var sig = ""

    func load(_ id: String) async {
        let q = id.addingPercentEncoding(withAllowedCharacters: .alphanumerics) ?? id
        do {
            let data = try await Server.shared.raw("/api/job/info?id=\(q)", device: device)
            guard let o = try JSONSerialization.jsonObject(with: data) as? [String: Any] else { return }
            if let e = o["error"] as? String { error = e; d = nil; return }
            let s = String(decoding: data, as: UTF8.self)
            guard s != sig else { return }
            sig = s; d = o; error = nil
        } catch { if d == nil { self.error = error.localizedDescription } }
    }
    func say(_ t: String) { toast = t; DispatchQueue.main.asyncAfter(deadline: .now() + 4) { [weak self] in if self?.toast == t { self?.toast = nil } } }
}

struct JobView: View {
    @EnvironmentObject var wb: WB
    let id: String
    var device: String? = nil
    @StateObject private var m = JobModel()

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                Button("← Job 목록") { wb.openWeb(tagDevice("#jobs", device)) }.buttonStyle(.link).font(.system(size: 12.5))
                if let e = m.error { Text(id).font(.system(size: 22, weight: .bold)); Text(e).foregroundStyle(.red).font(.system(size: 13)) }
                if let d = m.d, let j = d.dict("job") { content(d, j) } else if m.error == nil { Text("불러오는 중…").font(.system(size: 13)).foregroundStyle(Color.uiInk3) }
            }
            .padding(.horizontal, 22).padding(.vertical, 18)
            .frame(maxWidth: 1100, alignment: .leading)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .background(Color.uiGround)
        .overlay(alignment: .bottom) { if let t = m.toast { Text(t).font(.system(size: 12.5)).padding(.horizontal, 14).padding(.vertical, 8).background(.regularMaterial, in: Capsule()).padding(.bottom, 18) } }
        .asker(m.asker)
        .task(id: id) {
            m.device = device
            await m.load(id)
            while !Task.isCancelled {
                let running = m.d?.list("runs").first?.str("status") == "running"
                try? await Task.sleep(nanoseconds: (running ? 3 : 15) * 1_000_000_000)
                await m.load(id)
            }
        }
    }

    @ViewBuilder func content(_ d: [String: Any], _ j: [String: Any]) -> some View {
        let runs = d.list("runs")
        let running = runs.first?.str("status") == "running"
        let name = j.str("name") ?? id
        HStack(alignment: .firstTextBaseline, spacing: 10) {
            Text(name).font(.system(size: 22, weight: .bold)).foregroundStyle(Color.uiInk)
            Text(j.str("id") ?? id).font(.system(size: 12, design: .monospaced)).foregroundStyle(Color.uiInk3)
            if let last = runs.first {
                Button { wb.openWeb(tagDevice("#run-\(last.int("id") ?? 0)", device)) } label: {
                    HStack(spacing: 6) { runStatusPill(last.str("status") ?? ""); Text("마지막 \(whenSec(last.num("started_at")))").font(.system(size: 12)).foregroundStyle(Color.uiInk3) }
                }
                .buttonStyle(.plain)
            } else { Text("아직 안 돌림").font(.system(size: 12)).foregroundStyle(Color.uiInk3) }
            Spacer()
            Button("고치기") { wb.openWeb(tagDevice("#jobedit-\(id)", device)) }
            Button("지우기") { Task { await remove(name) } }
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
        detailSection("최근 30번") { statTiles(d.dict("stats")) }
        detailSection("어떻게 도나") {
            uiCard {
                let session = d.dict("session")
                let how = [j.str("model"), j.str("effort")].compactMap { $0 }.joined(separator: " · ")
                metaGrid([
                    ("일할 폴더", j.str("folder").map { $0.replacingOccurrences(of: NSHomeDirectory(), with: "~") } ?? "부를 세션의 폴더"),
                    ("부를 세션", session.map { s in (s.str("title") ?? String((s.str("sid") ?? "").prefix(8))) + (s.bool("exists") == true ? " (그 대화를 복사해 이어 가요)" : " (대화 기록이 없어 새로 시작해요)") } ?? "없음 (새 대화로 시작)"),
                    (session != nil ? "세션이 없을 때 모델" : "모델", how.isEmpty ? "기본 모델" : how),
                    ("시간 제한", "\(Int(((j.num("timeout_secs") ?? 0) / 60).rounded()))분"),
                    ("실패하면", (j.int("retry") ?? 0) > 0 ? "\(j.int("retry") ?? 0)번 다시 해 봄" : "다시 하지 않음"),
                    ("확인 명령", j.str("check") ?? "없음"),
                    ("결과물", j.strs("artifacts").isEmpty ? "모으지 않음" : j.strs("artifacts").joined(separator: ", ")),
                    ("묻지 않고 쓸 도구", j.strs("tools").isEmpty ? "없음" : j.strs("tools").joined(separator: ", ")),
                    ("막는 도구", j.strs("deny").isEmpty ? "없음" : j.strs("deny").joined(separator: ", ")),
                ])
            }
        }
        detailSection("지시문") { preBlock(j.str("prompt") ?? "") }
        detailSection("쓰이는 워크플로우") {
            let used = d.list("used_in")
            if used.isEmpty { Text("워크플로우에서 쓰지 않아요. 혼자 돌리거나 예약으로 돌아요.").font(.system(size: 12.5)).foregroundStyle(Color.uiInk3) }
            ForEach(used.indices, id: \.self) { i in
                let f = used[i]
                HStack(spacing: 8) {
                    Button(f.str("name") ?? "") { wb.openWeb(tagDevice("#wf-\(f.str("id") ?? "")", device)) }.buttonStyle(.link)
                    Text("단계 \(f.strs("steps").joined(separator: ", "))").font(.system(size: 12)).foregroundStyle(Color.uiInk3)
                }
            }
        }
        if let a = d.dict("artifacts"), !a.list("list").isEmpty {
            detailSection("마지막 성공의 결과물 (실행 #\(a.int("run") ?? 0))") { ArtifactsBlock(list: a.list("list"), say: m.say, device: device) }
        }
        detailSection("최근 실행") {
            if runs.isEmpty { Text("아직 실행한 적이 없어요.").font(.system(size: 12.5)).foregroundStyle(Color.uiInk3) }
            VStack(spacing: 0) {
                ForEach(runs.indices, id: \.self) { i in
                    let r = runs[i]
                    Button { wb.openWeb(tagDevice("#run-\(r.int("id") ?? 0)", device)) } label: {
                        HStack(spacing: 10) {
                            runStatusPill(r.bool("waiting") == true ? "waiting" : (r.str("status") ?? ""))
                            Text("#\(r.int("id") ?? 0)\(r.str("error").map { " · \($0)" } ?? "")").font(.system(size: 12.5)).foregroundStyle(Color.uiInk).lineLimit(1)
                            Spacer(minLength: 6)
                            if r.str("trigger") == "schedule" || r.str("trigger_label") != nil { smallChip(r.str("trigger_label") ?? "예약") }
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

    func run() async {
        do {
            let r = try await Server.shared.post("/api/run", ["job": id], device: device)
            if let rid = r["id"] as? Int { wb.openWeb(tagDevice("#run-\(rid)", device)) }
            await m.load(id)
        } catch { m.say(error.localizedDescription) }
    }

    func remove(_ name: String) async {
        guard await m.asker.ask("Job 을 지울까요?", "\"\(name)\" Job 을 지워요. 지난 실행 기록은 남아요.", ok: "지우기", danger: true) != nil else { return }
        do { try await Server.shared.post("/api/job/delete", ["id": id], device: device); wb.openWeb(tagDevice("#jobs", device)) } catch { m.say(error.localizedDescription) }
    }
}

/// 최근 실행 요약 타일 (Job·워크플로우 자세히)
@ViewBuilder func statTiles(_ s: [String: Any]?) -> some View {
    if let s, let n = s.int("runs"), n > 0 {
        let ok = s.int("success") ?? 0
        let rate = Int((Double(ok) / Double(n) * 100).rounded())
        let failed = s.int("failed") ?? 0
        HStack(spacing: 10) {
            statTile("실행", "\(n)번", nil)
            statTile("성공", "\(ok)번 (\(rate)%)", rate < 80 ? Color.waitInk : Color.dyn(0x15803D, 0x86EFAC))
            statTile("실패·멈춤", "\(failed)번", failed > 0 ? Color.waitInk : nil)
            statTile("평균 걸린 시간", secsText(s.num("avg_secs")), nil)
            statTile("비용 합", usd(s.num("cost")) ?? "-", nil)
        }
    } else { Text("아직 끝난 실행이 없어요.").font(.system(size: 12.5)).foregroundStyle(Color.uiInk3) }
}

func statTile(_ k: String, _ v: String, _ tint: Color?) -> some View {
    VStack(alignment: .leading, spacing: 4) {
        Text(k).font(.system(size: 11.5)).foregroundStyle(Color.uiInk3)
        Text(v).font(.system(size: 16, weight: .bold)).foregroundStyle(tint ?? Color.uiInk).monospacedDigit()
    }
    .padding(12)
    .frame(maxWidth: .infinity, alignment: .leading)
    .background(Color.uiPanel, in: RoundedRectangle(cornerRadius: 10, style: .continuous))
    .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).strokeBorder(Color.uiLine))
}

func secsText(_ v: Double?) -> String {
    guard let v else { return "-" }
    let t = Int(v.rounded())
    return t < 60 ? "\(t)초" : t < 3600 ? "\(t / 60)분 \(t % 60)초" : "\(t / 3600)시간 \(t % 3600 / 60)분"
}
