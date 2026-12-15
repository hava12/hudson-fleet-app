// Job 편집 (#jobedit · #jobedit-<id>, 다른 Mac 이면 "@<기기>"): 웹 화면의 편집 창(ui/flowedit.js editJob)과 같은 칸·규칙.
// 저장하면 Job 목록으로 돌아가고 이 탭은 닫힌다.
import AppKit
import SwiftUI

@MainActor final class JobEditModel: ObservableObject, TabEditor {
    var device: String?
    /// 이 탭에서 처음 연 뒤 읽었나 (화면이 다시 만들어져도 다시 읽어 고친 내용을 덮지 않게)
    var started = false
    /// 읽었을 때(또는 저장했을 때)의 칸 값 — 지금 값과 다르면 저장하지 않은 고친 내용
    private var baseline: String?
    var unsaved: Bool { loaded && baseline != nil && snapshot() != baseline }
    var unsavedName: String { "\"\(name.isEmpty ? "새 Job" : name)\"" }
    private func snapshot() -> String {
        [name, prompt, session, folder, model, effort, check, tools, deny, timeout, retry, artifacts, schedule].joined(separator: "\u{1}")
    }
    @Published var loaded = false
    @Published var loadError: String?
    @Published var saveError: String?
    @Published var saving = false

    @Published var name = ""
    @Published var prompt = ""
    @Published var session = ""
    @Published var folder = ""
    @Published var model = ""
    @Published var effort = ""
    @Published var check = ""
    @Published var tools = ""
    @Published var deny = ""
    @Published var timeout = ""
    @Published var retry = "0"
    @Published var artifacts = ""
    @Published var schedule = ""
    /// 프리셋으로 채우기에서 고른 것 (저장하지 않음)
    @Published var presetPick = ""

    @Published var sessions: [[String: Any]] = []
    @Published var folders: [String] = []
    @Published var presets: [[String: Any]] = []
    @Published var claude: AgentInfo?
    var home = ""
    /// 사람이 고치지 않은 폴더 값 (새 Job 의 추천 폴더나 빈칸). 부를 세션을 바꾸면 이 값일 때만 따라 바꾼다. nil 이면 사람이 고쳤다
    var autoFolder: String?

    func load(_ id: String?) async {
        do {
            if let id {
                let q = id.addingPercentEncoding(withAllowedCharacters: .alphanumerics) ?? id
                let data = try await Server.shared.raw("/api/job?id=\(q)", device: device)
                guard let o = try JSONSerialization.jsonObject(with: data) as? [String: Any], let f = o["form"] as? [String: Any] else { throw err("Job 을 읽지 못했어요") }
                name = f["name"] as? String ?? ""
                prompt = f["prompt"] as? String ?? ""
                session = f["session"] as? String ?? ""
                folder = f["folder"] as? String ?? ""
                model = f["model"] as? String ?? ""
                effort = f["effort"] as? String ?? ""
                check = f["check"] as? String ?? ""
                tools = (f["tools"] as? [String] ?? []).joined(separator: ", ")
                deny = (f["deny"] as? [String] ?? []).joined(separator: ", ")
                timeout = f["timeout"] as? String ?? ""
                retry = String(f["retry"] as? Int ?? 0)
                artifacts = (f["artifacts"] as? [String] ?? []).joined(separator: ", ")
                schedule = f["schedule"] as? String ?? ""
            }
        } catch {
            loadError = error.localizedDescription
            return
        }
        // 목록은 못 읽어도 직접 적으면 된다
        if let d = try? await Server.shared.raw("/api/folders", device: device), let a = try? JSONSerialization.jsonObject(with: d) as? [String] { folders = a }
        home = (try? await Server.shared.raw("/api/status", device: device)).flatMap { try? JSONSerialization.jsonObject(with: $0) as? [String: Any] }?["home"] as? String ?? ""
        // 부를 세션: 열린 세션과 대화 기록이 남은 최근 세션 (Job 은 Claude Code 로 돌아서 Codex·Antigravity·뒤에서 도는 세션은 뺀다)
        if let d = try? await Server.shared.raw("/api/sessions", device: device), let a = try? JSONSerialization.jsonObject(with: d) as? [[String: Any]] {
            sessions = a.filter { !["codex", "agy"].contains($0["agent"] as? String ?? "") && ($0["kind"] as? String) != "auto" }
        }
        claude = (try? await Server.shared.get("/api/agents", as: [AgentInfo].self, device: device))?.first { $0.id == "claude" }
        if let d = try? await Server.shared.raw("/api/presets", device: device), let a = try? JSONSerialization.jsonObject(with: d) as? [[String: Any]] {
            presets = a.filter { ($0["agent"] as? String) == "claude" }
        }
        if id == nil {
            autoFolder = session.isEmpty ? (suggest.first ?? "") : ""
            folder = autoFolder ?? ""
        } else {
            autoFolder = folder.isEmpty ? (session.isEmpty ? (suggest.first ?? "") : "") : nil
        }
        baseline = snapshot()
        loaded = true
    }

    /// 추천 폴더 (~ 로 줄여서)
    var suggest: [String] { folders.map(tilde) }
    func tilde(_ p: String) -> String { !home.isEmpty && p.hasPrefix(home) ? "~" + p.dropFirst(home.count) : p }

    func sessionOf(_ sid: String) -> [String: Any]? { sessions.first { $0["sid"] as? String == sid } }
    func sessionLabel(_ x: [String: Any]) -> String {
        let t = (x["title"] as? String).flatMap { $0.isEmpty ? nil : $0 } ?? (x["name"] as? String).flatMap { $0.isEmpty ? nil : $0 } ?? String((x["sid"] as? String ?? "").prefix(8))
        let short = t.count > 44 ? String(t.prefix(43)) + "…" : t
        let dir = (x["cwd"] as? String).map { ($0 as NSString).lastPathComponent } ?? ""
        return dir.isEmpty ? short : "\(short) · \(dir)"
    }
    /// 폴더 칸 안내: 부를 세션을 고르면 비워 둬도 된다
    func folderHint() -> String {
        if session.isEmpty { return "~/dev/my-project" }
        if let c = sessionOf(session)?["cwd"] as? String { return "비워 두면 세션 폴더: \(tilde(c))" }
        return "비워 두면 그 세션의 폴더"
    }
    /// 부를 세션을 바꿈: 폴더를 아직 안 고쳤으면 세션을 고르면 비우고(세션 폴더를 따름), 세션을 빼면 추천 폴더로
    func setSession(_ v: String) {
        let cur = folder.trimmingCharacters(in: .whitespaces)
        session = v
        if let a = autoFolder, cur == a || cur.isEmpty {
            autoFolder = v.isEmpty ? (suggest.first ?? "") : ""
            folder = autoFolder ?? ""
        }
    }
    func setFolder(_ v: String) {
        if v != (autoFolder ?? "\u{0}") { autoFolder = nil }
        folder = v
    }
    /// 프리셋으로 채우기: 모델·effort·허용 도구·막을 도구
    func fill(preset id: String) {
        guard let p = presets.first(where: { $0["id"] as? String == id }) else { return }
        model = p["model"] as? String ?? ""
        effort = p["effort"] as? String ?? ""
        tools = (p["tools"] as? [String] ?? []).joined(separator: ", ")
        deny = (p["deny"] as? [String] ?? []).joined(separator: ", ")
    }

    var modelOpts: [(String, String)] {
        let ms = claude?.models ?? []
        return [("", "기본값")] + (ms.isEmpty ? [("opus", "Opus"), ("sonnet", "Sonnet"), ("haiku", "Haiku")] : ms.map { ($0.id, $0.name) })
    }
    var effortOpts: [(String, String)] {
        let es = claude?.efforts ?? ["low", "medium", "high", "xhigh", "max"]
        return [("", "기본값")] + es.map { ($0, $0) }
    }

    func list(_ s: String) -> [String] { s.split(separator: ",").map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty } }

    /// 저장 → 새 id (실패하면 nil 과 saveError)
    func save(_ id: String?) async -> String? {
        saving = true
        defer { saving = false }
        let form: [String: Any] = [
            "name": name, "folder": folder, "prompt": prompt, "session": session, "check": check, "model": model, "effort": effort,
            "tools": list(tools), "deny": list(deny), "timeout": timeout, "retry": max(0, Int(retry.trimmingCharacters(in: .whitespaces)) ?? 0),
            "artifacts": list(artifacts), "schedule": schedule,
        ]
        var body: [String: Any] = ["form": form]
        if let id { body["id"] = id }
        do {
            let r = try await Server.shared.post("/api/job/save", body, device: device)
            saveError = nil
            baseline = snapshot()
            return r["id"] as? String ?? id ?? ""
        } catch {
            saveError = error.localizedDescription
            return nil
        }
    }

    private func err(_ s: String) -> NSError { NSError(domain: "hudson-fleet", code: 0, userInfo: [NSLocalizedDescriptionKey: s]) }
}

struct JobEditView: View {
    @EnvironmentObject var wb: WB
    /// 고칠 Job id (nil 이면 새 Job)
    let id: String?
    var device: String? = nil
    /// 이 화면이 들어 있는 탭 (저장·취소하면 닫는다)
    let tabId: String
    /// 고치던 내용 (WB 가 탭 id 로 들고 있어 칸 나누기·새 창으로 화면이 다시 만들어져도 남는다)
    @ObservedObject var m: JobEditModel

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 14) {
                Button("← Job 목록") { back() }.buttonStyle(.link).font(.system(size: 12.5))
                Text(id == nil ? "새 Job" : "Job 고치기: \(m.name)").font(.system(size: 22, weight: .bold)).lineLimit(1)
                if let e = m.loadError {
                    Text(e).foregroundStyle(.red).font(.system(size: 13))
                } else if !m.loaded {
                    Text("불러오는 중…").font(.system(size: 13)).foregroundStyle(Color.uiInk3)
                } else {
                    form
                }
            }
            .padding(.horizontal, 22).padding(.vertical, 18)
            .frame(maxWidth: 820, alignment: .leading)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .background(Color.uiGround)
        .task(id: id ?? "") {
            // 처음 한 번만 읽는다 (닫을 때 저장하지 않은 고친 내용이 있으면 WB 가 묻는다)
            guard !m.started else { return }
            m.started = true
            m.device = device
            await m.load(id)
            // 시험: HF_JOBEDIT_SET="name=…;check=…" 로 칸을 채우고, HF_JOBEDIT_SAVE=<파일> 이면 저장해 새 id 를 그 파일에 적는다
            let env = ProcessInfo.processInfo.environment
            for kv in (env["HF_JOBEDIT_SET"] ?? "").split(separator: ";") {
                let p = kv.split(separator: "=", maxSplits: 1).map(String.init)
                guard p.count == 2 else { continue }
                switch p[0] { case "name": m.name = p[1]; case "prompt": m.prompt = p[1]; case "check": m.check = p[1]; case "timeout": m.timeout = p[1]; case "tools": m.tools = p[1]; case "folder": m.setFolder(p[1]); default: break }
            }
            if env["HF_JOBEDIT_SAVE"] != nil { try? await Task.sleep(nanoseconds: 1_500_000_000); await save() }
        }
    }

    @ViewBuilder var form: some View {
        Text("Job 은 Claude 에게 맡길 일 하나예요. 지시문대로 일하고, 확인 명령을 적으면 그 명령이 성공해야 성공으로 봐요. 허용 도구에 적은 도구만 묻지 않고 써요 (비우면 도구 없이 답만 해요). 워크플로우에서는 단계마다 부를 세션·폴더·모델·effort 를 따로 정할 수 있어요.")
            .font(.system(size: 12.5)).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
        if let e = m.saveError { Text("저장하지 못했어요: \(e)").font(.system(size: 12.5)).foregroundStyle(.red).fixedSize(horizontal: false, vertical: true) }
        field("이름") { TextField("예: 테스트 고치기", text: $m.name).textFieldStyle(.roundedBorder) }
        field("지시문 (Claude 에게 할 말)") {
            TextEditor(text: $m.prompt)
                .font(.system(size: 13))
                .frame(minHeight: 120)
                .padding(4)
                .overlay(RoundedRectangle(cornerRadius: 6).stroke(Color.secondary.opacity(0.35)))
                .overlay(alignment: .topLeading) {
                    if m.prompt.isEmpty {
                        Text("예: npm test 를 돌려 실패하는 테스트를 고쳐 줘. 고친 내용을 out/fix.md 에 정리해 줘.").font(.system(size: 13)).foregroundStyle(.tertiary).padding(.horizontal, 9).padding(.vertical, 8).allowsHitTesting(false)
                    }
                }
        }
        field("부를 세션 (선택)", note: "고르면 그 세션의 대화를 복사해 이어서 일해요. 그 세션이 알고 있는 내용과 쓰던 모델 그대로, 그 세션의 폴더에서요. 원래 세션은 건드리지 않아요. 세션이 끝났어도 대화 기록이 남아 있으면 돼요.") {
            Picker("", selection: Binding(get: { m.session }, set: { m.setSession($0) })) {
                Text("부르지 않음 (새로 시작)").tag("")
                if !m.session.isEmpty, m.sessionOf(m.session) == nil { Text("세션 \(m.session.prefix(8)) (목록에 없음)").tag(m.session) }
                let live = m.sessions.filter { $0["live"] as? Bool ?? false }
                let past = m.sessions.filter { !($0["live"] as? Bool ?? false) }
                if !live.isEmpty {
                    Section("열린 세션") { ForEach(live.indices, id: \.self) { i in Text(m.sessionLabel(live[i])).tag(live[i]["sid"] as? String ?? "") } }
                }
                if !past.isEmpty {
                    Section("최근 세션") { ForEach(past.indices, id: \.self) { i in Text(m.sessionLabel(past[i])).tag(past[i]["sid"] as? String ?? "") } }
                }
            }
            .labelsHidden()
        }
        field("프리셋으로 채우기 (선택)", note: "고르면 아래 모델·effort·허용 도구·막을 도구를 그 프리셋 값으로 채워요. 채운 뒤 고쳐도 되고, 이 칸은 저장하지 않아요 (Claude Code 프리셋만).") {
            Picker("", selection: Binding(get: { m.presetPick }, set: { m.presetPick = $0; m.fill(preset: $0) })) {
                Text(m.presets.isEmpty ? "고르지 않음 (프리셋은 Sessions 의 [프리셋] 에서 만들어요)" : "고르지 않음").tag("")
                ForEach(m.presets.indices, id: \.self) { i in Text(m.presets[i]["name"] as? String ?? "").tag(m.presets[i]["id"] as? String ?? "") }
            }
            .labelsHidden()
        }
        field("세션이 없을 때 일할 폴더") {
            HStack(spacing: 8) {
                TextField(m.folderHint(), text: Binding(get: { m.folder }, set: { m.setFolder($0) })).textFieldStyle(.roundedBorder)
                if !m.suggest.isEmpty {
                    Menu("최근 폴더") { ForEach(m.suggest, id: \.self) { f in Button(f) { m.setFolder(f) } } }.fixedSize()
                }
                if device == nil { Button("Finder에서 고르기") { pickFolder() }.fixedSize() }
            }
        }
        HStack(alignment: .top, spacing: 14) {
            field("세션이 없을 때 모델") { Picker("", selection: $m.model) { ForEach(m.modelOpts, id: \.0) { o in Text(o.1).tag(o.0) } }.labelsHidden() }
            field("세션이 없을 때 effort") { Picker("", selection: $m.effort) { ForEach(m.effortOpts, id: \.0) { o in Text(o.1).tag(o.0) } }.labelsHidden() }
        }
        Text("부를 세션을 고르지 않았거나 그 세션의 대화 기록이 없어졌을 때, 이 폴더에서 이 모델·effort 로 새로 시작해요. 부를 세션을 고르고 폴더를 적으면 세션을 불러도 이 폴더에서 일해요.")
            .font(.system(size: 11.5)).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
        field("성공 확인 명령 (선택)") { TextField("예: npm test", text: $m.check).textFieldStyle(.roundedBorder) }
        field("허용 도구 (쉼표로)") { TextField("예: Read, Edit, Bash(npm test:*)", text: $m.tools).textFieldStyle(.roundedBorder) }
        field("막을 도구 (선택, 쉼표로)") { TextField("예: Bash(git push:*)", text: $m.deny).textFieldStyle(.roundedBorder) }
        HStack(alignment: .top, spacing: 14) {
            field("시간 제한") { TextField("20m (90s, 1h 처럼)", text: $m.timeout).textFieldStyle(.roundedBorder) }
            field("실패하면 다시 해 볼 횟수") { TextField("0", text: $m.retry).textFieldStyle(.roundedBorder) }
        }
        field("결과물로 모을 파일 (선택, 쉼표로)") { TextField("예: out/report.md, dist/*.png", text: $m.artifacts).textFieldStyle(.roundedBorder) }
        field("예약 (선택)") { TextField("예: 매일 09:00 · 평일 09:00 · 30분마다", text: $m.schedule).textFieldStyle(.roundedBorder) }
        HStack {
            Spacer()
            Button("취소") { back() }.keyboardShortcut(.cancelAction)
            Button(m.saving ? "저장하는 중…" : "저장") { Task { await save() } }
                .keyboardShortcut(.defaultAction)
                .disabled(m.saving || m.name.trimmingCharacters(in: .whitespaces).isEmpty)
        }
        .padding(.top, 6)
    }

    func field<C: View>(_ label: String, note: String? = nil, @ViewBuilder _ c: () -> C) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(label).font(.system(size: 12, weight: .medium)).foregroundStyle(.secondary)
            c()
            if let note { Text(note).font(.system(size: 11.5)).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true) }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    func save() async {
        guard let newId = await m.save(id) else { return }
        // 시험(HF_JOBEDIT_SAVE): 저장한 id 를 적는다
        if let out = ProcessInfo.processInfo.environment["HF_JOBEDIT_SAVE"], !out.isEmpty { try? newId.write(toFile: out, atomically: true, encoding: .utf8) }
        wb.openWeb(tagDevice(newId.isEmpty ? "#jobs" : "#job-\(newId)", device))
        wb.close(tabId)
    }

    /// 목록으로 (고친 채면 묻고, 닫지 않기로 하면 그대로)
    func back() {
        guard wb.close(tabId) else { return }
        wb.openWeb(tagDevice("#jobs", device))
    }

    /// 이 Mac 의 폴더를 고른다 (다른 Mac 을 볼 때는 경로를 적는다)
    func pickFolder() {
        let p = NSOpenPanel()
        p.canChooseDirectories = true
        p.canChooseFiles = false
        p.allowsMultipleSelection = false
        let cur = (m.folder as NSString).expandingTildeInPath
        if !cur.isEmpty { p.directoryURL = URL(fileURLWithPath: cur) }
        if p.runModal() == .OK, let u = p.url { m.setFolder(m.tilde(u.path)) }
    }
}
