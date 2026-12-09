// Projects (네이티브 목록): 웹 #para 와 같은 정보 — 프로젝트 · 영역 · 보관 세 칸, 만들기 · 고치기 · 숨기기 · 지우기 · 영역/상태 바꾸기.
// 프로젝트 이름을 누르면 그 프로젝트 화면(#para-<번호>: 구조도·흐름·작업, 아직 웹)이 탭으로 열린다.
import AppKit
import SwiftUI

struct ParaTask: Decodable, Hashable { let id: Int; let status: String?; let sid: String? }
struct ParaProject: Decodable, Identifiable, Hashable {
    let id: Int
    let name: String
    let done_when: String?
    let status: String
    let area_id: Int?
    let start: String?
    let end: String?
    let folder: String?
    let hidden_at: String?
    let tasks: [ParaTask]?
    var todo: Int { (tasks ?? []).filter { $0.status == "todo" }.count }
    var sessions: Int { Set((tasks ?? []).compactMap(\.sid)).count }
}
struct ParaArea: Decodable, Identifiable, Hashable { let id: Int; let name: String; let keep: String?; let archived_at: String? }
struct ParaResource: Decodable, Identifiable, Hashable {
    let id: Int
    let title: String
    let summary: String?
    let body: String?
    let project_id: Int?
    let project: String?
    let area: String?
}
struct ParaData: Decodable { let projects: [ParaProject]; let areas: [ParaArea]; let resources: [ParaResource] }

let projectStatusName = ["pending": "시작 전", "active": "진행 중", "done": "끝남"]

final class ParaForm: ObservableObject {
    @Published var name = ""
    @Published var done = ""
    @Published var folder = ""
    @Published var area: Int = 0
    @Published var areaName = ""
    @Published var areaKeep = ""
}

@MainActor final class ParaModel: ObservableObject {
    @Published var data: ParaData?
    @Published var tab = (pref("hf.paraTab") as? String) ?? "p" { didSet { prefs.set(tab, forKey: "hf.paraTab") } }
    @Published var toast: String?
    @Published var openNotes: Set<Int> = []
    let asker = Asker()
    let form = ParaForm()
    private var toastClear: DispatchWorkItem?

    func refresh() async {
        if let d = try? await Server.shared.get("/api/para", as: ParaData.self) { data = d }
    }
    func say(_ t: String) {
        toast = t
        toastClear?.cancel()
        let w = DispatchWorkItem { [weak self] in self?.toast = nil }
        toastClear = w
        DispatchQueue.main.asyncAfter(deadline: .now() + 4, execute: w)
    }
    @discardableResult func post(_ path: String, _ body: [String: Any], ok: String? = nil) async -> Bool {
        do {
            try await Server.shared.post(path, body)
            if let ok { say(ok) }
            await refresh()
            return true
        } catch { say(error.localizedDescription); return false }
    }
    func projectBody(_ p: ParaProject) -> [String: Any] {
        ["id": p.id, "name": p.name, "done_when": p.done_when ?? "", "area_id": p.area_id.map { $0 as Any } ?? NSNull(), "status": p.status]
    }
}

struct ProjectsView: View {
    @EnvironmentObject var wb: WB
    @EnvironmentObject var store: Store
    @StateObject private var m = ParaModel()

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 14) {
                VStack(alignment: .leading, spacing: 4) {
                    Text("Projects").font(.system(size: 24, weight: .bold)).foregroundStyle(Color.uiInk)
                    Text("프로젝트(끝나는 일), 영역(계속 지킬 일), 보관(끝난 프로젝트와 그 정리). 프로젝트 이름을 누르면 구조도·흐름·작업이 있는 프로젝트 화면이 열려요.")
                        .font(.system(size: 13)).foregroundStyle(Color.uiInk3)
                }
                if let d = m.data { tabs(d); tabBody(d) } else { Text("불러오는 중…").font(.system(size: 13)).foregroundStyle(Color.uiInk3) }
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
            while !Task.isCancelled {
                await m.refresh()
                try? await Task.sleep(nanoseconds: 4_000_000_000)
            }
        }
    }

    func counts(_ d: ParaData) -> [String: Int] {
        let visible = d.projects.filter { $0.hidden_at == nil }
        let doneIds = Set(visible.filter { $0.status == "done" }.map(\.id))
        let loose = d.resources.filter { !doneIds.contains($0.project_id ?? -1) }
        return ["p": visible.filter { $0.status != "done" }.count, "a": d.areas.filter { $0.archived_at == nil }.count,
                "x": doneIds.count + d.areas.filter { $0.archived_at != nil }.count + loose.count]
    }

    func tabs(_ d: ParaData) -> some View {
        let c = counts(d)
        return HStack(spacing: 6) {
            ForEach([("p", "프로젝트"), ("a", "영역"), ("x", "보관")], id: \.0) { k, v in
                Button { m.tab = k } label: {
                    Text("\(v) \(c[k] ?? 0)").font(.system(size: 13, weight: m.tab == k ? .semibold : .regular))
                        .padding(.horizontal, 12).padding(.vertical, 6)
                        .foregroundStyle(m.tab == k ? Color.uiInk : Color.uiInk2)
                        .background(m.tab == k ? Color.uiPanel : Color.clear, in: RoundedRectangle(cornerRadius: 8))
                        .overlay(RoundedRectangle(cornerRadius: 8).strokeBorder(m.tab == k ? Color.uiLine : Color.clear))
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
            }
        }
    }

    @ViewBuilder func tabBody(_ d: ParaData) -> some View {
        VStack(alignment: .leading, spacing: 14) {
            switch m.tab {
            case "a": areasTab(d)
            case "x": archiveTab(d)
            default: projectsTab(d)
            }
        }
        .padding(20)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color.uiPanel, in: RoundedRectangle(cornerRadius: 16, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 16, style: .continuous).strokeBorder(Color.uiLine))
    }

    // ── 프로젝트 ──

    @ViewBuilder func projectsTab(_ d: ParaData) -> some View {
        let live = d.projects.filter { $0.hidden_at == nil && $0.status != "done" }
        let areasLive = d.areas.filter { $0.archived_at == nil }
        ProjectForm(form: m.form, areas: areasLive) {
            let f = m.form
            guard !f.name.trimmingCharacters(in: .whitespaces).isEmpty else { m.say("이름을 적어 주세요"); return }
            Task {
                if await m.post("/api/project", ["name": f.name, "done_when": f.done, "folder": f.folder, "area_id": f.area == 0 ? NSNull() : f.area as Any], ok: "프로젝트를 만들었어요") {
                    f.name = ""; f.done = ""; f.folder = ""
                }
            }
        }
        ForEach(["active", "pending"], id: \.self) { k in
            let list = live.filter { $0.status == k }
            if !list.isEmpty {
                Text("\(projectStatusName[k] ?? k) \(list.count)").font(.system(size: 13.5, weight: .semibold)).foregroundStyle(Color.uiInk2).padding(.top, 4)
                ForEach(list) { p in projectRow(p, areas: d.areas) }
            }
        }
        if live.isEmpty {
            Text("진행 중인 프로젝트가 없어요. 끝나는 때와 완료 조건이 있는 일을 프로젝트로 만들어요.").font(.system(size: 12.5)).foregroundStyle(Color.uiInk3)
        }
        let hidden = d.projects.filter { $0.hidden_at != nil }
        if !hidden.isEmpty {
            DisclosureGroup("숨긴 프로젝트 \(hidden.count)") {
                ForEach(hidden) { p in
                    HStack {
                        Text(p.name).font(.system(size: 13))
                        Spacer()
                        Button("다시 보이기") { Task { await m.post("/api/project", ["id": p.id, "hidden": false]) } }.controlSize(.small)
                    }
                    .padding(.vertical, 3)
                }
            }
            .font(.system(size: 12.5)).foregroundStyle(Color.uiInk2)
        }
    }

    func projectRow(_ p: ParaProject, areas: [ParaArea]) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 10) {
                Button { wb.openWeb("#para-\(p.id)") } label: {
                    HStack(spacing: 5) {
                        Image(systemName: "folder").font(.system(size: 12)).foregroundStyle(Color.projInk)
                        Text(p.name).font(.system(size: 14.5, weight: .semibold)).foregroundStyle(Color.uiInk)
                    }
                }
                .buttonStyle(.plain).help("프로젝트 화면 열기 (구조도·흐름·작업)")
                Text("#\(p.id)").font(.system(size: 12)).foregroundStyle(Color.uiInk3)
                Picker("", selection: Binding(get: { p.area_id ?? 0 }, set: { v in
                    var b = m.projectBody(p); b["area_id"] = v == 0 ? NSNull() : v as Any
                    Task { await m.post("/api/project", b) }
                })) {
                    Text("영역 없음").tag(0)
                    ForEach(areas.filter { $0.archived_at == nil || $0.id == p.area_id }) { a in Text(a.name).tag(a.id) }
                }
                .labelsHidden().fixedSize().controlSize(.small)
                Picker("", selection: Binding(get: { p.status }, set: { v in Task { await setStatus(p, v) } })) {
                    ForEach(["pending", "active", "done"], id: \.self) { k in Text(projectStatusName[k] ?? k).tag(k) }
                }
                .labelsHidden().fixedSize().controlSize(.small)
                Text([p.start, p.end.map { "~ \($0)" }].compactMap { $0 }.joined(separator: " ")).font(.system(size: 12)).foregroundStyle(Color.uiInk3)
                Text("남은 일 \(p.todo), 세션 \(p.sessions)개").font(.system(size: 12)).foregroundStyle(Color.uiInk3)
                Spacer(minLength: 6)
                Button("고치기") { Task { await edit(p) } }.controlSize(.small)
                Button("숨기기") {
                    Task { if await m.asker.ask("\"\(p.name)\" 을 숨길까요?", "그 작업이 화면에서 빠지고, 에이전트는 계속 기록합니다.", ok: "숨기기") != nil { await m.post("/api/project", ["id": p.id, "hidden": true]) } }
                }.controlSize(.small)
                Button("지우기") {
                    Task { if await m.asker.ask("\"\(p.name)\" 을 지울까요?", "작업과 남긴 정리는 프로젝트 없음으로 남습니다.", ok: "지우기", danger: true) != nil { await m.post("/api/project", ["id": p.id, "delete": true]) } }
                }.controlSize(.small)
            }
            HStack(spacing: 10) {
                (Text("완료 조건 ").foregroundColor(Color.uiInk3) + Text(p.done_when ?? "").foregroundColor(Color.uiInk)).font(.system(size: 12.5))
                if let f = p.folder, !f.isEmpty {
                    Button { NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: (f as NSString).expandingTildeInPath)]) } label: {
                        Text(f.replacingOccurrences(of: NSHomeDirectory(), with: "~")).font(.system(size: 12, design: .monospaced)).foregroundStyle(Color.uiInk3)
                    }
                    .buttonStyle(.plain).help("Finder 에서 코드 폴더 보기")
                }
            }
        }
        .padding(.horizontal, 14).padding(.vertical, 12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color.uiGround.opacity(0.45), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(Color.uiLine2))
    }

    func setStatus(_ p: ParaProject, _ v: String) async {
        if v == p.status { return }
        if v == "done", p.todo > 0, await m.asker.ask("\"\(p.name)\" 을 끝낼까요?", "남은 일 \(p.todo)건은 반려(비고: 프로젝트 끝남)로 정리돼요. 다른 프로젝트로 옮길 일이 있으면 취소하고, Tasks 에서 그 작업의 프로젝트를 바꾸세요.", ok: "끝내기") == nil { return }
        var b = m.projectBody(p)
        b["status"] = v
        await m.post("/api/project", b)
    }

    func edit(_ p: ParaProject) async {
        guard let r = await m.asker.ask("프로젝트 고치기", ok: "저장", fields: [AskField(label: "이름", value: p.name), AskField(label: "완료 조건 (한 줄)", value: p.done_when ?? "")]) else { return }
        var b = m.projectBody(p)
        b["name"] = r[0]; b["done_when"] = r[1]
        await m.post("/api/project", b)
    }

    // ── 영역 ──

    @ViewBuilder func areasTab(_ d: ParaData) -> some View {
        let live = d.areas.filter { $0.archived_at == nil }
        AreaForm(form: m.form) {
            let f = m.form
            guard !f.areaName.trimmingCharacters(in: .whitespaces).isEmpty else { m.say("영역 이름을 적어 주세요"); return }
            Task { if await m.post("/api/area", ["name": f.areaName, "keep": f.areaKeep], ok: "영역을 만들었어요") { f.areaName = ""; f.areaKeep = "" } }
        }
        if live.isEmpty {
            Text("영역은 끝나지 않고 계속 지킬 책임이에요. 예: 건강, 회사 백엔드").font(.system(size: 12.5)).foregroundStyle(Color.uiInk3)
        }
        ForEach(live) { a in
            HStack(alignment: .top, spacing: 10) {
                VStack(alignment: .leading, spacing: 5) {
                    HStack(spacing: 8) {
                        Text(a.name).font(.system(size: 14, weight: .semibold)).foregroundStyle(Color.uiInk)
                        if let k = a.keep, !k.isEmpty { Text(k).font(.system(size: 12.5)).foregroundStyle(Color.uiInk3) }
                    }
                    let ps = d.projects.filter { $0.area_id == a.id && $0.status != "done" && $0.hidden_at == nil }
                    if !ps.isEmpty {
                        HStack(spacing: 5) { ForEach(ps) { p in Text(p.name).font(.system(size: 11.5)).padding(.horizontal, 7).padding(.vertical, 2).background(Color.projBg, in: Capsule()).foregroundStyle(Color.projInk) } }
                    }
                }
                Spacer()
                Button("고치기") {
                    Task {
                        if let r = await m.asker.ask("영역 고치기", ok: "저장", fields: [AskField(label: "영역 이름", value: a.name), AskField(label: "유지할 상태", value: a.keep ?? "")]) {
                            await m.post("/api/area", ["id": a.id, "name": r[0], "keep": r[1]])
                        }
                    }
                }.controlSize(.small)
                Button("보관") { Task { await m.post("/api/area", ["id": a.id, "archive": true], ok: "보관했어요") } }.controlSize(.small)
                Button("지우기") { Task { if await m.asker.ask("\"\(a.name)\" 영역을 지울까요?", ok: "지우기", danger: true) != nil { await m.post("/api/area", ["id": a.id, "delete": true]) } } }.controlSize(.small)
            }
            .padding(.horizontal, 14).padding(.vertical, 10)
            .background(Color.uiGround.opacity(0.45), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(Color.uiLine2))
        }
    }

    // ── 보관 ──

    @ViewBuilder func archiveTab(_ d: ParaData) -> some View {
        let visible = d.projects.filter { $0.hidden_at == nil }
        let doneP = visible.filter { $0.status == "done" }
        let doneIds = Set(doneP.map(\.id))
        let loose = d.resources.filter { !doneIds.contains($0.project_id ?? -1) }
        let archived = d.areas.filter { $0.archived_at != nil }
        Text("끝난 프로젝트 \(doneP.count)").font(.system(size: 13.5, weight: .semibold)).foregroundStyle(Color.uiInk2)
        ForEach(doneP) { p in
            VStack(alignment: .leading, spacing: 6) {
                projectRow(p, areas: d.areas)
                ForEach(d.resources.filter { $0.project_id == p.id }) { r in note(r, showWhere: false) }.padding(.leading, 18)
            }
        }
        if !loose.isEmpty {
            DisclosureGroup("따로 남긴 정리 \(loose.count)") { ForEach(loose) { r in note(r, showWhere: true) } }
                .font(.system(size: 12.5)).foregroundStyle(Color.uiInk2)
        }
        Text("보관한 영역 \(archived.count)").font(.system(size: 13.5, weight: .semibold)).foregroundStyle(Color.uiInk2).padding(.top, 6)
        ForEach(archived) { a in
            HStack {
                Text(a.name).font(.system(size: 13))
                Spacer()
                Button("되살리기") { Task { await m.post("/api/area", ["id": a.id, "archive": false]) } }.controlSize(.small)
                Button("지우기") { Task { if await m.asker.ask("\"\(a.name)\" 영역을 지울까요?", ok: "지우기", danger: true) != nil { await m.post("/api/area", ["id": a.id, "delete": true]) } } }.controlSize(.small)
            }
            .padding(.vertical, 3)
        }
    }

    /// 보관할 때 남긴 정리 한 장: 제목 · 한 줄 요약, 펼치면 본문
    func note(_ r: ParaResource, showWhere: Bool) -> some View {
        let open = m.openNotes.contains(r.id)
        return VStack(alignment: .leading, spacing: 6) {
            Button { if open { m.openNotes.remove(r.id) } else { m.openNotes.insert(r.id) } } label: {
                HStack(spacing: 6) {
                    Image(systemName: open ? "chevron.down" : "chevron.right").font(.system(size: 9, weight: .semibold)).foregroundStyle(Color.uiInk3)
                    Text(r.title).font(.system(size: 13, weight: .semibold)).foregroundStyle(Color.uiInk)
                    Text([r.summary, showWhere ? r.project : nil, showWhere ? r.area : nil].compactMap { $0 }.filter { !$0.isEmpty }.joined(separator: ", "))
                        .font(.system(size: 12)).foregroundStyle(Color.uiInk3).lineLimit(1)
                }
            }
            .buttonStyle(.plain)
            if open {
                BriefView(text: r.body ?? "") { _ in }
                Button("지우기") { Task { if await m.asker.ask("\"\(r.title)\" 정리를 지울까요?", ok: "지우기", danger: true) != nil { await m.post("/api/resource", ["id": r.id]) } } }.controlSize(.small)
            }
        }
        .padding(.vertical, 4)
    }
}

/// 새 프로젝트: 이름 · 완료 조건 · 코드 폴더(고르기) · 영역 · 만들기
struct ProjectForm: View {
    @ObservedObject var form: ParaForm
    let areas: [ParaArea]
    let create: () -> Void
    var body: some View {
        HStack(spacing: 8) {
            TextField("프로젝트 이름", text: $form.name).textFieldStyle(.roundedBorder).frame(minWidth: 140)
            TextField("완료 조건 (한 줄)", text: $form.done).textFieldStyle(.roundedBorder).frame(minWidth: 200)
            TextField("코드 폴더 (선택)", text: $form.folder).textFieldStyle(.roundedBorder).frame(minWidth: 160)
            Button("고르기…") {
                let p = NSOpenPanel()
                p.canChooseDirectories = true; p.canChooseFiles = false; p.allowsMultipleSelection = false
                p.prompt = "이 폴더로"
                if p.runModal() == .OK, let u = p.url { form.folder = u.path.replacingOccurrences(of: NSHomeDirectory(), with: "~") }
            }
            .controlSize(.small)
            Picker("", selection: $form.area) {
                Text("영역 없음").tag(0)
                ForEach(areas) { a in Text(a.name).tag(a.id) }
            }
            .labelsHidden().fixedSize()
            Button("만들기", action: create).buttonStyle(.borderedProminent)
        }
    }
}

/// 새 영역: 이름 · 유지할 상태 · 만들기
struct AreaForm: View {
    @ObservedObject var form: ParaForm
    let create: () -> Void
    var body: some View {
        HStack(spacing: 8) {
            TextField("영역 이름", text: $form.areaName).textFieldStyle(.roundedBorder).frame(minWidth: 160)
            TextField("유지할 상태 (한 줄, 선택)", text: $form.areaKeep).textFieldStyle(.roundedBorder).frame(minWidth: 240)
            Button("만들기", action: create).buttonStyle(.borderedProminent)
        }
    }
}
