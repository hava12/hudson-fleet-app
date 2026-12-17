// Tasks (네이티브): 웹 #tasks 와 같은 칸반 — 머리 띠(거르기: 프로젝트 · 찾기 · 끝남 기간) · 상태 칸 다섯 · 카드 끌어 옮기기 · 카드를 누르면 모달(자세히·옮기기·요청·맡기기).
// 데이터: /api/board?days= (3초마다). 옮기기 규칙과 묻는 말은 웹(ui/fleet.js moveTask·requestTask·assignTask·decideAssign)과 같다.
// 연결한 다른 Mac 의 작업도 같은 보드에 Mac 이름 표와 함께 (6초마다). 그 카드의 옮기기·요청·맡기기·고치기는 그 Mac 에서 일어난다.
import AppKit
import SwiftUI
import UniformTypeIdentifiers

// ── 데이터 ──

struct BoardTask: Decodable, Identifiable, Hashable {
    let id: Int
    let text: String
    let col: String
    let status: String
    let tag: String?
    let note: String?
    let brief: String?
    let details: String?
    let flow: String?
    let project: String?
    let project_id: Int?
    let sid: String?
    let title: String?
    let name: String?
    let live: Bool
    let source: String?
    let created_at: String?
    let updated_at: String?
    let asg_id: Int?
    let asg_state: String?
    let asg_result: String?
    let asg_asks: [String]
    let req_id: Int?
    let req_live: Bool
    let req_sid: String?
    let req_title: String?
    /// 다른 Mac 의 작업이면 그 기기 id (보기·옮기기·요청·맡기기가 그 Mac 으로 간다)
    var device: String? = nil
    /// 카드 열쇠: 번호는 Mac 마다 따로 매기므로 기기와 함께 ("12" · "12@<기기>")
    var key: String { device.map { "\(id)@\($0)" } ?? "\(id)" }

    enum K: String, CodingKey {
        case id, text, col, status, tag, note, brief, details, flow, project, project_id, sid, title, name, live, source, created_at, updated_at
        case asg_id, asg_state, asg_result, asg_questions, req_id, req_live, req_sid, req_title
    }
    init(from d: Decoder) throws {
        let c = try d.container(keyedBy: K.self)
        func s(_ k: K) -> String? { (try? c.decodeIfPresent(String.self, forKey: k)) ?? nil }
        func i(_ k: K) -> Int? { (try? c.decodeIfPresent(Int.self, forKey: k)) ?? nil }
        func b(_ k: K) -> Bool { ((try? c.decodeIfPresent(Bool.self, forKey: k)) ?? nil) ?? false }
        id = try c.decode(Int.self, forKey: .id)
        text = s(.text) ?? ""
        col = s(.col) ?? "todo"
        status = s(.status) ?? "todo"
        tag = s(.tag); note = s(.note); brief = s(.brief); details = s(.details); flow = s(.flow)
        project = s(.project); project_id = i(.project_id); sid = s(.sid); title = s(.title); name = s(.name)
        live = b(.live); source = s(.source); created_at = s(.created_at); updated_at = s(.updated_at)
        asg_id = i(.asg_id); asg_state = s(.asg_state); asg_result = s(.asg_result)
        // 맡긴 일이 묻는 것: 배열이거나 JSON 글
        if let a = try? c.decodeIfPresent([String].self, forKey: .asg_questions) { asg_asks = a }
        else if let t = s(.asg_questions), let data = t.data(using: .utf8), let a = try? JSONSerialization.jsonObject(with: data) as? [String] { asg_asks = a }
        else { asg_asks = [] }
        req_id = i(.req_id); req_live = b(.req_live); req_sid = s(.req_sid); req_title = s(.req_title)
    }

    var detailList: [String] { (details?.data(using: .utf8)).flatMap { try? JSONSerialization.jsonObject(with: $0) as? [String] } ?? [] }
    var flowObj: [String: Any]? { (flow?.data(using: .utf8)).flatMap { try? JSONSerialization.jsonObject(with: $0) as? [String: Any] } }
    var sessName: String { let n = title ?? name ?? String((sid ?? "").prefix(8)); return n.count > 26 ? String(n.prefix(26)) + "…" : n }
    /// 완료 조건 체크 (다 함, 전체)
    var progress: (Int, Int)? { briefProgress(brief) }
}
struct BoardData: Decodable { let tasks: [BoardTask] }

struct BoardCol { let k: String; let name: String; let hint: String; let empty: String; let dot: Color; let bg: Color; let ink: Color }
let boardCols: [BoardCol] = [
    BoardCol(k: "todo", name: "남은 일", hint: "아직 아무도 잡지 않은 일", empty: "남은 일이 없어요.", dot: .idleC, bg: .idleBg, ink: .idleInk),
    BoardCol(k: "doing", name: "하는 중", hint: "열린 세션이 하고 있거나, 맡겨서 도는 일", empty: "지금 하는 일이 없어요.", dot: .workC, bg: .workBg, ink: .workInk),
    BoardCol(k: "review", name: "확인 대기", hint: "맡긴 일이 끝나 내 확인을 기다려요", empty: "확인할 일이 없어요.", dot: .waitC, bg: .waitBg, ink: .waitInk),
    BoardCol(k: "stopped", name: "멈춤", hint: "끝내지 못하고 멈춘 일", empty: "멈춘 일이 없어요.", dot: Color(nsColor: NSColor(hex: 0xDC2626)), bg: .dyn(0xFEECEC, 0xDC2626, 1, 0.16), ink: .dyn(0xB91C1C, 0xFCA5A5)),
    BoardCol(k: "done", name: "끝남", hint: "", empty: "", dot: Color(nsColor: NSColor(hex: 0x16A34A)), bg: .dyn(0xE9F7EE, 0x16A34A, 1, 0.16), ink: .dyn(0x15803D, 0x86EFAC)),
]
let colName = Dictionary(uniqueKeysWithValues: boardCols.map { ($0.k, $0.name) })
let taskStatusName = ["todo": "남은 일", "done": "완료", "stopped": "중단", "rejected": "반려"]

private let checkRe = try! NSRegularExpression(pattern: "^(\\s*[-*+]\\s+\\[)( |x|X)(\\].*)$")
func briefProgress(_ b: String?) -> (Int, Int)? {
    guard let b, !b.isEmpty else { return nil }
    let secs = b.components(separatedBy: "\n## ")
    let sec = secs.first { $0.hasPrefix("완료 조건") || $0.hasPrefix("## 완료 조건") } ?? b
    var done = 0, total = 0
    for l in sec.split(separator: "\n", omittingEmptySubsequences: false) {
        let s = String(l)
        guard let m = checkRe.firstMatch(in: s, range: NSRange(s.startIndex..., in: s)), let r = Range(m.range(at: 2), in: s) else { continue }
        total += 1
        if s[r] != " " { done += 1 }
    }
    return total > 0 ? (done, total) : nil
}
/// n 번째 체크 칸 뒤집기 (코드 블록 안은 세지 않는다)
func toggleCheck(_ text: String, _ n: Int) -> String {
    var i = -1, fence = false
    return text.components(separatedBy: "\n").map { l in
        if l.hasPrefix("```") { fence.toggle() }
        guard !fence, let m = checkRe.firstMatch(in: l, range: NSRange(l.startIndex..., in: l)),
              let a = Range(m.range(at: 1), in: l), let b = Range(m.range(at: 2), in: l), let c = Range(m.range(at: 3), in: l) else { return l }
        i += 1
        return i == n ? String(l[a]) + (l[b] == " " ? "x" : " ") + String(l[c]) : l
    }.joined(separator: "\n")
}
/// 남은 일 형식에서 한 제목 아래의 글 (없거나 비었으면 nil)
func briefSection(_ b: String?, _ name: String) -> String? {
    guard let b else { return nil }
    var out: [String] = [], on = false
    for l in b.components(separatedBy: "\n") {
        if l.hasPrefix("## ") { if on { break }; on = l.dropFirst(3).trimmingCharacters(in: .whitespaces) == name; continue }
        if on { out.append(l) }
    }
    let t = out.joined(separator: "\n").trimmingCharacters(in: .whitespacesAndNewlines)
    return t.isEmpty ? nil : t
}
let briefTemplate = "## 왜\n\n\n## 할 일\n1. \n\n## 완료 조건\n- [ ] \n\n## 지금 상태\n시작 안 함\n\n## 참고\n"

func dayText(_ iso: String?) -> String {
    guard let iso else { return "" }
    let f = ISO8601DateFormatter()
    f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
    let d = f.date(from: iso) ?? { f.formatOptions = [.withInternetDateTime]; return f.date(from: iso) }()
    guard let d else { return "" }
    let o = DateFormatter()
    o.dateFormat = Calendar.current.isDateInToday(d) ? "'오늘' HH:mm" : "M/d"
    return o.string(from: d)
}

// ── 모델 ──

@MainActor final class BoardModel: ObservableObject {
    /// 이 Mac 의 작업 + 다른 Mac 의 작업 (Mac 순서대로)
    @Published var tasks: [BoardTask]?
    /// 고른 카드 열쇠 ("12" · "12@<기기>")
    @Published var sel: String? { didSet { if sel != oldValue { aiView = false } } }
    /// 고른 카드를 AI용(이어받기 글 전체)으로 보나. 카드를 바꾸면 사람용으로
    @Published var aiView = false
    @Published var q = (pref("hf.boardQ") as? String) ?? "" { didSet { prefs.set(q, forKey: "hf.boardQ") } }
    /// nil 모든 프로젝트 · "0" 프로젝트 없음 · "<번호>" 이 Mac 의 프로젝트 · "<번호>@<기기>" 다른 Mac 의 프로젝트
    @Published var project: String? = pref("hf.boardProjectKey") as? String {
        didSet { if let p = project { prefs.set(p, forKey: "hf.boardProjectKey") } else { prefs.removeObject(forKey: "hf.boardProjectKey") } }
    }
    @Published var days = (pref("hf.boardDays") as? Int) ?? 7 { didSet { prefs.set(days, forKey: "hf.boardDays"); Task { await refresh() } } }
    @Published var toast: String?
    @Published var busy = false
    /// 끌고 있는 카드가 올라간 칸
    @Published var dropOver: String?
    let asker = Asker()
    weak var wb: WB?
    weak var store: Store?
    private var toastClear: DispatchWorkItem?
    private var local: [BoardTask]?
    private var remote: [String: [BoardTask]] = [:]

    /// remoteToo: 다른 Mac 의 작업도 다시 읽는다 (닿는 Mac 만. 잠깐 못 읽으면 지난 것을 그대로 둔다)
    func refresh(remoteToo: Bool = true) async {
        if let d = try? await Server.shared.get("/api/board?days=\(days)", as: BoardData.self) { local = d.tasks }
        let peers = (store?.peers ?? []).filter { store?.remote[$0.id] != nil }
        if remoteToo {
            for p in peers {
                if let d = try? await Server.shared.get("/api/board?days=\(days)", as: BoardData.self, timeout: 10, device: p.id) {
                    remote[p.id] = d.tasks.map { var t = $0; t.device = p.id; return t }
                }
            }
        }
        for k in remote.keys where !peers.contains(where: { $0.id == k }) { remote[k] = nil }
        guard let l = local else { return }
        let all = l + peers.flatMap { remote[$0.id] ?? [] }
        if all != tasks { tasks = all }
    }

    func task(_ key: String) -> BoardTask? { tasks?.first { $0.key == key } }

    /// 거르기용 프로젝트 열쇠 (숨긴·없는 프로젝트는 "0")
    func pkey(_ t: BoardTask, _ names: [String: String]) -> String {
        guard let p = t.project_id else { return "0" }
        let k = t.device.map { "\(p)@\($0)" } ?? "\(p)"
        return names[k] != nil ? k : "0"
    }

    func say(_ t: String) {
        toast = t
        toastClear?.cancel()
        let w = DispatchWorkItem { [weak self] in self?.toast = nil }
        toastClear = w
        DispatchQueue.main.asyncAfter(deadline: .now() + 4, execute: w)
    }

    func shown(_ names: [String: String]) -> [BoardTask] {
        let words = q.lowercased().split(separator: " ").map(String.init)
        return (tasks ?? []).filter { t in
            guard project == nil || pkey(t, names) == project else { return false }
            let mac = t.device.map { store?.peerName($0) ?? $0 } ?? ""
            let hay = "#\(t.id) \(t.text) \(t.project ?? "") \(t.title ?? "") \(t.tag ?? "") \(t.note ?? "") \(mac)".lowercased()
            return words.allSatisfy { hay.contains($0) }
        }
    }

    // ── 옮기기 (웹 whyNot · moveTask 와 같다) ──

    func whyNot(_ t: BoardTask, _ to: String) -> String? {
        if to == t.col { return nil }
        if to == "review" { return "확인 대기는 맡긴 일이 끝나면 저절로 와요" }
        if t.col == "review" { return to == "stopped" ? "확인 대기는 승인(끝남), 돌려보내기(하는 중), 그만두기(남은 일)로만 옮겨요" : nil }
        if t.asg_state == "running" { return to == "todo" ? nil : "맡겨서 도는 일은 남은 일로 옮겨 그만두거나, 끝날 때까지 기다려요" }
        if t.col == "done" && to == "doing" { return "끝난 일은 먼저 남은 일로 되돌린 뒤 맡겨요" }
        return nil
    }

    func move(_ t: BoardTask, to: String) async {
        if to == t.col { return }
        if let why = whyNot(t, to) { say(why); return }
        if let aid = t.asg_id {
            let action = ["todo": "cancel", "doing": "return", "done": "approve"][to] ?? ""
            await decide(t, aid, action)
        } else if to == "doing" {
            guard let r = await asker.ask("어떻게 넘길까요?", "\(where_(t))#\(t.id) \(t.text)", ok: "다음", fields: [AskField(label: "방법", value: "request", kind: .options([
                ("request", "세션에 요청: 고른 세션이 이어서 하고 스스로 기록", false), ("assign", "맡기기: 뒤에서 돌리고 결과를 내가 확인·승인", false),
            ]))]) else { return }
            _ = r[0] == "request" ? await request(t) : await assign(t)
        } else if to == "todo" {
            await setStatus(t, "todo", nil)
        } else if to == "stopped" {
            guard let r = await asker.ask("멈춤으로 옮길까요?", "#\(t.id) \(t.text)", ok: "옮기기", fields: [AskField(label: "멈춘 이유 (선택)", value: "", placeholder: "예: 디자인 시안을 받아야 함")]) else { return }
            await setStatus(t, "stopped", r[0])
        } else if to == "done" {
            guard let r = await asker.ask("끝남으로 옮길까요?", "#\(t.id) \(t.text)", ok: "옮기기", fields: [
                AskField(label: "어떻게 끝났나요", value: "done", kind: .options([("done", "완료: 다 했음", false), ("rejected", "반려: 하지 않기로 함", false)])),
                AskField(label: "비고 (선택)", value: "", placeholder: "완료면 결과, 반려면 이유"),
            ]) else { return }
            await setStatus(t, r[0], r[1])
        }
        await refresh()
    }

    func setStatus(_ t: BoardTask, _ status: String, _ note: String?) async {
        var body: [String: Any] = ["id": t.id, "status": status]
        if let n = note, !n.trimmingCharacters(in: .whitespaces).isEmpty { body["note"] = n }
        do {
            try await Server.shared.post("/api/task", body, device: t.device)
            say("#\(t.id) 을 \(["rejected": "반려", "done": "완료", "stopped": "멈춤"][status] ?? "남은 일")로 옮겼어요")
        } catch { say(error.localizedDescription) }
    }

    func update(_ t: BoardTask, _ patch: [String: Any], ok: String? = nil) async {
        var body = patch
        body["id"] = t.id
        do { try await Server.shared.post("/api/task", body, device: t.device); if let ok { say(ok) } } catch { say(error.localizedDescription) }
        await refresh()
    }

    private func json(_ path: String, device: String?) async -> [String: Any]? {
        do {
            let d = try await Server.shared.raw(path, device: device)
            return try JSONSerialization.jsonObject(with: d) as? [String: Any]
        } catch { say(error.localizedDescription); return nil }
    }

    // 세션에 요청: 고른 세션이 이어서 하고 끝나면 스스로 기록
    @discardableResult func request(_ t: BoardTask) async -> Bool {
        guard let pv = await json("/api/request/preview?task_id=\(t.id)", device: t.device) else { return false }
        if pv["active"] as? Bool == true || (pv["active"] as? Int) != nil { say("맡겨서 도는 중이에요. 맡긴 일을 그만둔 뒤 요청하세요"); return false }
        let why = ["left": "이 일을 남긴 세션", "project": "같은 프로젝트", "live": "같은 폴더에서 열려 있음"]
        let how = ["term": "앱 터미널에 입력", "outside": "앱 밖에서 열림, 옮겨서", "closed": "앱 터미널로 이어 열기"]
        var opts: [(value: String, label: String, disabled: Bool)] = ((pv["sessions"] as? [[String: Any]]) ?? []).map { x in
            let sid = x["sid"] as? String ?? ""
            let title = (x["title"] as? String).flatMap { $0.isEmpty ? nil : $0 } ?? String(sid.prefix(8))
            let w = why[x["why"] as? String ?? ""] ?? (x["why"] as? String ?? "")
            let h = how[x["place"] as? String ?? ""] ?? ((x["live"] as? Bool ?? false) ? "열려 있음" : "이어서")
            return (sid, "\(title.count > 26 ? String(title.prefix(26)) + "…" : title) (\(w), \(h))", false)
        }
        let fresh = pv["fresh"] as? [String: Any] ?? [:]
        if fresh["ok"] as? Bool == true { opts.append((value: "", label: "새 세션: \(((fresh["folder"] as? String) ?? "").replacingOccurrences(of: NSHomeDirectory(), with: "~")) (앱 터미널에 새로)", disabled: false)) }
        if opts.isEmpty { say(fresh["error"] as? String ?? "요청할 세션이 없어요"); return false }
        let models: [(value: String, label: String, disabled: Bool)] = [("", "그대로", false), ("opus", "Opus", false), ("sonnet", "Sonnet", false), ("haiku", "Haiku", false), ("fable", "Fable", false)]
        let efforts: [(value: String, label: String, disabled: Bool)] = [("", "그대로", false), ("low", "low (가볍게)", false), ("medium", "medium", false), ("high", "high", false), ("xhigh", "xhigh", false), ("max", "max (가장 깊게)", false)]
        guard let r = await asker.ask("이 일을 세션에 요청할까요?",
            "\(where_(t))#\(t.id) \(t.text)\n고른 세션이 앱 터미널에서 이 일을 이어서 하고, 끝나면 스스로 작업을 완료로 기록해요. 자세한 내용(남은 일 형식)도 함께 보내요. 일하는 모습을 그 세션에서 보며 묻고 답할 수 있어요.\n모델·effort 는 새로 여는 세션에만 써요 (비우면 그 세션이 쓰던 것, 새 세션은 기본값).",
            ok: "요청하기", fields: [
                AskField(label: "어느 세션에", value: opts[0].value, kind: .options(opts)),
                AskField(label: "덧붙일 말 (선택)", value: "", kind: .multiline, placeholder: "예: 표 2 도 같이 봐 줘"),
                AskField(label: "모델", value: "", kind: .options(models)),
                AskField(label: "effort", value: "", kind: .options(efforts)),
            ]) else { return false }
        var body: [String: Any] = ["task_id": t.id, "message": r[1]]
        body["sid"] = r[0].isEmpty ? NSNull() : r[0]
        if !r[2].isEmpty { body["model"] = r[2] }
        if !r[3].isEmpty { body["effort"] = r[3] }
        do {
            var q = try await Server.shared.post("/api/request", body, timeout: 90, device: t.device)
            if q["need"] as? String == "outside" {
                guard q["movable"] as? Bool == true else { say("\(q["app"] as? String ?? "다른 앱")에서 열린 세션이라 옮길 수 없어요. 그 앱에서 닫은 뒤 다시 요청하세요"); return false }
                guard await asker.ask("앱 터미널로 옮겨서 요청할까요?", "이 세션은 \(q["app"] as? String ?? "앱 밖")에서 열려 있어 그 창에는 입력할 수 없어요. 그 세션을 끝내고 같은 대화를 앱 터미널에서 이어 연 뒤 요청해요 (대화는 그대로예요).", ok: "옮기고 요청") != nil else { return false }
                body["outside"] = "move"
                q = try await Server.shared.post("/api/request", body, timeout: 90, device: t.device)
            }
            say(["term": "앱 터미널의 그 세션에 입력했어요", "move": "앱 터미널로 옮겨 이어 열고 요청했어요", "continue": "앱 터미널로 이어 열고 요청했어요", "new": "앱 터미널에 새 세션을 열고 요청했어요"][q["kind"] as? String ?? ""] ?? "요청했어요")
            await refresh()
            return true
        } catch { say(error.localizedDescription); return false }
    }

    // 맡기기: 뒤에서 돌리고 끝나면 확인 대기로
    @discardableResult func assign(_ t: BoardTask) async -> Bool {
        guard let pv = await json("/api/assign/preview?task_id=\(t.id)", device: t.device) else { return false }
        if pv["active"] is Int || pv["active"] as? Bool == true { say("이미 맡긴 일이에요"); return false }
        func opt(_ k: String, _ label: String) -> (value: String, label: String, disabled: Bool) {
            let p = pv[k] as? [String: Any] ?? [:]
            if p["ok"] as? Bool != true { return (k, "\(label): 할 수 없음 (\(p["error"] as? String ?? ""))", true) }
            let fallback = k == "continue" && (p["mode"] as? String) != "continue" ? " (대화를 찾지 못해 새로 시작)" : ""
            return (k, "\(label)\(fallback), \(((p["folder"] as? String) ?? "").replacingOccurrences(of: NSHomeDirectory(), with: "~"))", false)
        }
        let sess = pv["session"] as? String
        let modes = [opt("continue", sess.map { "\"\($0.count > 24 ? String($0.prefix(24)) + "…" : $0)\" 세션 이어서" } ?? "그 일을 남긴 세션 이어서"), opt("fresh", "새로 시작")]
        guard let first = modes.first(where: { !$0.disabled }) else { say(((pv["fresh"] as? [String: Any])?["error"] as? String) ?? "맡길 수 없어요"); return false }
        let copy = ((pv["continue"] as? [String: Any])?["copy"] as? Bool ?? false) || ((pv["fresh"] as? [String: Any])?["copy"] as? Bool ?? false)
        guard let r = await asker.ask("이 일을 Claude 에게 맡길까요?",
            "\(where_(t))#\(t.id) \(t.text)\n뒤에서 돌고, 끝나면 \"나를 기다리는 일\"에 확인 대기로 올라와요.\(copy ? "\n고치기는 프로젝트 복사본에서 해요. 원래 폴더는 승인할 때만 바뀌고, 같은 폴더의 다른 세션 작업과 섞이지 않아요." : "")\n명령은 샌드박스 안에서 돌아요: 조사는 어디에도 쓰지 못하고, 고치기는 복사본(과 빌드 캐시)에만 써요. 열쇠·토큰 폴더는 읽지 못하고, 네트워크는 패키지 저장소만 돼요.\n커밋·push 는 막아 두니, 바뀐 내용을 보고 승인한 뒤 직접 커밋하세요.",
            ok: "맡기기", fields: [
                AskField(label: "어떻게", value: first.value, kind: .options(modes)),
                AskField(label: "권한", value: "edit", kind: .options([("edit", "고치기: 파일 수정과 명령 실행", false), ("read", "조사만: 파일을 바꾸지 않음", false)])),
            ]) else { return false }
        do {
            let a = try await Server.shared.post("/api/assign", ["task_id": t.id, "mode": r[0], "power": r[1]], timeout: 90, device: t.device)
            say(a["note"] as? String ?? "맡겼어요. 끝나면 알려 드려요")
            await refresh()
            return true
        } catch { say(error.localizedDescription); return false }
    }

    // 맡긴 일 승인·돌려보내기·그만두기 (웹 decideAssign 과 같다)
    func decide(_ t: BoardTask, _ aid: Int, _ action: String) async {
        var feedback: String?
        let branchAsk = { (why: String) async -> Bool in
            await self.asker.ask("브랜치로 남길까요?", "\(why)복사본의 지금 모습을 브랜치 hudson/task-\(t.id) 로 남기고 작업 #\(t.id) 을 완료로 닫아요. 원래 폴더는 그대로 두니, 브랜치를 보고 직접 합치세요.", ok: "브랜치로 남기기") != nil
        }
        switch action {
        case "approve":
            guard await asker.ask("승인할까요?", "작업 #\(t.id) 을 완료로 닫아요. 복사본에서 일했으면 바뀐 내용을 원래 폴더에 넣어요. 커밋은 직접 하세요.", ok: "승인") != nil else { return }
        case "return":
            guard let r = await asker.ask("돌려보낼까요?", "의견을 붙여 같은 대화를 이어 다시 맡겨요.", ok: "돌려보내기", fields: [AskField(label: "의견", value: "", kind: .multiline, placeholder: "예: 버튼 색은 그대로 두고 글자만 바꿔 줘")]) else { return }
            feedback = r[0]
        case "cancel":
            guard await asker.ask("그만둘까요?", "\(t.asg_state == "running" ? "도는 실행을 멈춰요. " : "")작업은 남은 일로 그대로 둬요. 복사본에서 바꾼 내용은 버려요 (남기려면 맡긴 일 화면의 [브랜치로 남기기]).", ok: "그만두기", danger: true) != nil else { return }
        default: return
        }
        do {
            var body: [String: Any] = ["action": action]
            if let f = feedback { body["feedback"] = f }
            var r = try await Server.shared.post("/api/assignments/\(aid)/decide", body, timeout: 90, device: t.device)
            var act = action
            if r["conflict"] as? Bool == true {
                let files = (r["files"] as? [String] ?? []).joined(separator: ", ")
                guard await branchAsk("그사이 원래 폴더에서 같은 곳이 바뀌어 바뀐 내용을 넣지 못했어요\(files.isEmpty ? "" : " (\(files))"). 아무것도 바꾸지 않았어요.\n\n") else { return }
                act = "branch"
                r = try await Server.shared.post("/api/assignments/\(aid)/decide", ["action": "branch"], timeout: 90, device: t.device)
            }
            say(["approve": (r["applied"] as? Int).map { "승인했어요. 바뀐 파일 \($0)개를 원래 폴더에 넣고 작업을 완료로 닫았어요" } ?? "승인했어요. 작업을 완료로 닫았어요",
                 "branch": "브랜치 \(r["branch"] as? String ?? "") 로 남기고 작업을 완료로 닫았어요", "return": "돌려보냈어요. 다시 돌아요", "cancel": "그만뒀어요"][act] ?? "")
        } catch { say(error.localizedDescription) }
        await refresh()
    }

    /// 다른 Mac 의 작업이면 "<Mac> 의 작업 · " (묻는 창 맨 앞에: 어느 Mac 에서 일어나는지)
    func where_(_ t: BoardTask) -> String { t.device.map { "\(store?.peerName($0) ?? "다른 Mac") 의 작업 · " } ?? "" }

    func editBrief(_ t: BoardTask) async {
        guard let r = await asker.ask("#\(t.id) 자세히 적기", "다섯 제목(## 왜 · ## 할 일 · ## 완료 조건 · ## 지금 상태 · ## 참고) 아래에 적어요. 완료 조건은 \"- [ ] \" 로 쓰면 체크할 수 있어요. 모두 지우면 형식도 지워져요.",
                                     ok: "저장", fields: [AskField(label: t.text, value: t.brief ?? briefTemplate, kind: .multiline)], wide: true) else { return }
        await update(t, ["brief": r[0]], ok: "저장했어요")
    }
}

// ── 화면 ──

struct TasksView: View {
    @EnvironmentObject var wb: WB
    @EnvironmentObject var store: Store
    /// 탭 주소 (#tasks · #task-<번호>): 번호가 있으면 그 카드를 고른다
    let hash: String
    @StateObject private var m = BoardModel()

    /// 프로젝트 이름: 이 Mac 은 "<번호>", 다른 Mac 은 "<번호>@<기기>" (이름 뒤에 Mac 이름)
    var projectNames: [String: String] {
        var names = Dictionary(store.projects.map { ("\($0.id)", $0.name) }, uniquingKeysWith: { a, _ in a })
        for (dev, list) in store.remoteProjects { for p in list { names["\(p.id)@\(dev)"] = "\(p.name) · \(store.peerName(dev))" } }
        return names
    }

    var body: some View {
        let names = projectNames
        let shown = m.shown(names)
        let by = Dictionary(grouping: shown, by: \.col)
        VStack(spacing: 0) {
            band(all: m.tasks ?? [], by: by, names: names)
                .padding(.horizontal, 22).padding(.top, 18).padding(.bottom, 12)
            HStack(alignment: .top, spacing: 0) {
                GeometryReader { geo in
                    let colW = max(210, (geo.size.width - 22 * 2 - 12 * 4) / 5)
                    ScrollView(.horizontal) {
                        HStack(alignment: .top, spacing: 12) {
                            ForEach(boardCols, id: \.k) { c in column(c, by[c.k] ?? []).frame(width: colW) }
                        }
                        .padding(.horizontal, 22).padding(.bottom, 18)
                        .frame(height: geo.size.height, alignment: .top)
                    }
                }
            }
        }
        .background(Color.uiGround)
        // 고른 카드: 보드 위에 모달처럼 띄운다 (바깥을 누르거나 Esc 로 닫기). 보드는 그대로 넓게
        .overlay {
            if let key = m.sel {
                GeometryReader { geo in
                    ZStack {
                        Color.black.opacity(0.36).contentShape(Rectangle()).onTapGesture { select(nil) }
                        detail(key, names: names)
                            .frame(width: min(680, geo.size.width - 48))
                            .frame(maxHeight: max(320, geo.size.height - 56))
                            .fixedSize(horizontal: false, vertical: true)
                            .background(Color.uiPanel, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
                            .overlay(RoundedRectangle(cornerRadius: 14, style: .continuous).strokeBorder(Color.uiLine))
                            .clipShape(RoundedRectangle(cornerRadius: 14, style: .continuous))
                            .shadow(color: .black.opacity(0.25), radius: 24, y: 8)
                        Button("") { select(nil) }.keyboardShortcut(.cancelAction).opacity(0).frame(width: 0, height: 0)
                    }
                    .frame(width: geo.size.width, height: geo.size.height)
                }
                .transition(.opacity)
            }
        }
        .animation(.easeOut(duration: 0.12), value: m.sel)
        .overlay(alignment: .bottom) {
            if let t = m.toast {
                Text(t).font(.system(size: 12.5)).padding(.horizontal, 14).padding(.vertical, 8)
                    .background(.regularMaterial, in: Capsule()).padding(.bottom, 18).transition(.opacity)
            }
        }
        .animation(.easeOut(duration: 0.12), value: m.toast)
        .asker(m.asker)
        .task {
            m.wb = wb
            m.store = store
            pick(hash)
            var n = 0
            while !Task.isCancelled {
                // 이 Mac 은 3초마다, 다른 Mac 은 6초마다 (중계가 느려도 이 Mac 의 보드가 늦지 않게). 숨은 탭이면 묻지 않는다
                if !wb.isHidden("web:tasks") { await m.refresh(remoteToo: n % 2 == 0) }
                n += 1
                try? await Task.sleep(nanoseconds: 3_000_000_000)
            }
        }
        .onChange(of: hash) { _, h in pick(h) }
        // 알림 통로로 보드가 바뀌어 오면 바로 (보이는 탭일 때)
        .onReceive(NotificationCenter.default.publisher(for: LiveFeed.changed)) { n in
            guard (n.userInfo?["path"] as? String)?.hasPrefix("/api/board") == true, !wb.isHidden("web:tasks") else { return }
            Task { await m.refresh(remoteToo: !((n.userInfo?["device"] as? String) ?? "").isEmpty) }
        }
    }

    /// #task-12 → "12" · #task-12@<기기> → "12@<기기>" · #tasks → 고르지 않음
    func pick(_ h: String) {
        if let r = h.range(of: "^#task-\\d+(@.+)?$", options: .regularExpression) { m.sel = String(h[r].dropFirst(6)) } else if h == "#tasks" { m.sel = nil }
        // 시험: HF_TASK_AI 면 고른 카드를 AI용 보기로
        if m.sel != nil, ProcessInfo.processInfo.environment["HF_TASK_AI"] != nil { m.aiView = true }
    }
    func select(_ key: String?) {
        m.sel = key
        // 탭 주소도 맞춘다 (다시 켜도 그 카드)
        wb.openWeb(key.map { "#task-\($0)" } ?? "#tasks")
    }

    // 머리 띠: 영역 색 + 요약 + 거르기
    func band(all: [BoardTask], by: [String: [BoardTask]], names: [String: String]) -> some View {
        let daysText = m.days == 1 ? "오늘" : "최근 \(m.days)일"
        let sum = boardCols.filter { $0.k != "done" }.map { "\($0.name) \(by[$0.k]?.count ?? 0)" }.joined(separator: " · ") + " · \(daysText) 끝남 \(by["done"]?.count ?? 0)"
        let counts = Dictionary(grouping: all, by: { t in m.pkey(t, names) }).mapValues(\.count)
        return HStack(spacing: 10) {
            Image(systemName: "checklist").font(.system(size: 14, weight: .semibold)).foregroundStyle(.white)
                .frame(width: 30, height: 30).background(Color(nsColor: NSColor(hex: 0x0F766E)), in: RoundedRectangle(cornerRadius: 9, style: .continuous))
            Text("Tasks").font(.system(size: 18, weight: .bold)).foregroundStyle(Color.dyn(0x134E4A, 0x99F6E4))
            Text(sum).font(.system(size: 13)).foregroundStyle(Color.dyn(0x115E59, 0x99F6E4).opacity(0.9)).lineLimit(1).truncationMode(.tail)
            Spacer(minLength: 8)
            Picker("", selection: $m.project) {
                Text("모든 프로젝트 \(all.count)").tag(String?.none)
                ForEach(counts.keys.filter { $0 != "0" }.sorted { (names[$0] ?? "") < (names[$1] ?? "") }, id: \.self) { k in Text("\(names[k] ?? "") \(counts[k] ?? 0)").tag(String?.some(k)) }
                if let n = counts["0"] { Text("프로젝트 없음 \(n)").tag(String?.some("0")) }
            }
            .labelsHidden().fixedSize().controlSize(.small)
            HStack(spacing: 5) {
                Image(systemName: "magnifyingglass").font(.system(size: 11)).foregroundStyle(.secondary)
                TextField("낱말이나 #번호로 찾기", text: $m.q).textFieldStyle(.plain).font(.system(size: 12.5))
            }
            .padding(.horizontal, 8).frame(width: 210, height: 24)
            .background(Color.uiPanel, in: RoundedRectangle(cornerRadius: 7))
            .overlay(RoundedRectangle(cornerRadius: 7).strokeBorder(Color.dyn(0x99D5CC, 0x2DD4BF, 1, 0.35)))
            Picker("", selection: $m.days) {
                Text("끝남: 오늘까지").tag(1)
                Text("끝남: 최근 7일").tag(7)
                Text("끝남: 최근 30일").tag(30)
            }
            .labelsHidden().fixedSize().controlSize(.small)
        }
        .padding(.horizontal, 14).padding(.vertical, 10)
        .background(Color.dyn(0xE6F6F4, 0x0F766E, 1, 0.2), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(Color.dyn(0xCCEDE8, 0x2DD4BF, 1, 0.28)))
    }

    // 상태 칸 하나: 머리(상태 색 · 개수 · 설명) + 카드들. 카드를 끌어 놓으면 그 칸으로 옮긴다
    func column(_ c: BoardCol, _ list: [BoardTask]) -> some View {
        let daysText = m.days == 1 ? "오늘" : "최근 \(m.days)일"
        let cards = c.k == "done" ? Array(list.prefix(60)) : list
        let over = m.dropOver == c.k
        return VStack(alignment: .leading, spacing: 0) {
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 7) {
                    Circle().fill(c.dot).frame(width: 8, height: 8)
                    Text(c.name).font(.system(size: 13.5, weight: .bold)).foregroundStyle(c.ink)
                    Spacer(minLength: 0)
                    Text("\(list.count)").font(.system(size: 12, weight: .bold)).monospacedDigit()
                        .foregroundStyle(c.k == "review" && !list.isEmpty ? .white : c.ink)
                        .padding(.horizontal, 7).padding(.vertical, 1)
                        .background(c.k == "review" && !list.isEmpty ? Color.waitC : Color.uiPanel, in: Capsule())
                }
                Text(c.k == "done" ? "\(daysText) 완료·반려" : c.hint).font(.system(size: 11.5)).foregroundStyle(Color.uiInk3).lineLimit(1)
            }
            .padding(.horizontal, 12).padding(.vertical, 10)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(c.bg)
            Divider().opacity(0.6)
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 8) {
                    if cards.isEmpty {
                        Text(c.k == "done" ? "\(daysText) 끝낸 일이 없어요." : c.empty).font(.system(size: 12)).foregroundStyle(Color.uiInk3).padding(.vertical, 4)
                    }
                    ForEach(cards, id: \.key) { t in card(t) }
                    if list.count > cards.count { Text("최근 60개만 보여요.").font(.system(size: 11.5)).foregroundStyle(Color.uiInk3) }
                }
                .padding(10)
            }
        }
        .background(Color.dyn(0xFAFAFA, 0x1B1C1F), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(over ? c.dot : Color.uiLine, lineWidth: over ? 2 : 1))
        .dropDestination(for: String.self) { items, _ in
            guard let s = items.first, let t = m.task(s) else { return false }
            Task { await m.move(t, to: c.k) }
            return true
        } isTargeted: { on in m.dropOver = on ? c.k : (m.dropOver == c.k ? nil : m.dropOver) }
    }

    func card(_ t: BoardTask) -> some View {
        let sel = m.sel == t.key
        return VStack(alignment: .leading, spacing: 7) {
            Text(t.text).font(.system(size: 13)).foregroundStyle(t.col == "done" ? Color.uiInk2 : Color.uiInk).lineLimit(4).multilineTextAlignment(.leading)
            if let st = cardState(t) { pill(st.0, dot: st.1, bg: st.2, ink: st.3) }
            if (t.col == "done" || t.col == "stopped"), let n = t.note, !n.isEmpty {
                Text(n).font(.system(size: 12)).foregroundStyle(t.col == "stopped" ? Color.dyn(0xB91C1C, 0xFCA5A5) : Color.uiInk3).lineLimit(2)
            }
            HStack(spacing: 6) {
                Text("#\(t.id)").font(.system(size: 12, weight: .bold)).monospacedDigit().foregroundStyle(Color.tasksC).fixedSize()
                if let g = t.tag, !g.isEmpty { chip(g) }
                if t.status == "rejected" { chip("반려") }
                if let p = t.progress {
                    HStack(spacing: 2) { Image(systemName: "checkmark.square").font(.system(size: 10)); Text("\(p.0)/\(p.1)").font(.system(size: 11)).monospacedDigit() }
                        .foregroundStyle(p.0 == p.1 ? Color.dyn(0x15803D, 0x86EFAC) : Color.uiInk3).help("완료 조건")
                }
                if let p = t.project, !p.isEmpty {
                    Text(p.count > 16 ? String(p.prefix(16)) + "…" : p).font(.system(size: 11)).lineLimit(1)
                        .padding(.horizontal, 6).padding(.vertical, 1).background(Color.projBg, in: RoundedRectangle(cornerRadius: 5)).foregroundStyle(Color.projInk).help(p)
                }
            }
            HStack(spacing: 6) {
                if let d = t.device { macChip(store.peerName(d)) }
                Circle().fill(t.live ? Color.workC : Color.idleC.opacity(0.6)).frame(width: 6, height: 6)
                Text(t.sessName).font(.system(size: 11.5)).foregroundStyle(Color.uiInk3).lineLimit(1).help(t.live ? "열려 있는 세션" : "끝난 세션")
                Spacer(minLength: 0)
                Text(dayText(t.col == "done" || t.col == "stopped" ? t.updated_at : t.created_at)).font(.system(size: 11.5)).foregroundStyle(Color.uiInk3)
            }
        }
        .padding(.horizontal, 11).padding(.vertical, 10)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color.uiPanel, in: RoundedRectangle(cornerRadius: 10, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).strokeBorder(sel ? Color.uiInk : Color.uiLine, lineWidth: sel ? 2 : 1))
        .contentShape(Rectangle())
        .onTapGesture { select(sel ? nil : t.key) }
        .draggable(t.key) {
            Text("#\(t.id) \(t.text)").font(.system(size: 12.5)).lineLimit(2).padding(8).frame(width: 220, alignment: .leading)
                .background(Color.uiPanel, in: RoundedRectangle(cornerRadius: 8))
        }
        .contextMenu {
            Button("자세히") { select(t.key) }
            if let s = t.req_sid ?? t.sid { Button("대화로 이동") { wb.openSession(s) } }
            Divider()
            ForEach(boardCols.filter { $0.k != t.col && $0.k != "review" }, id: \.k) { c in
                Button("\(c.name)으로 옮기기") { Task { await m.move(t, to: c.k) } }
            }
        }
    }

    /// 카드의 상태 표: 맡긴 일 · 세션에 요청함 · 세션에서 하는 중
    func cardState(_ t: BoardTask) -> (String, Color, Color, Color)? {
        if t.asg_state == "running" { return ("맡김: 도는 중", .workC, .workBg, .workInk) }
        if t.asg_state == "review" { return (t.asg_asks.isEmpty ? "확인 대기" : "답이 필요해요", .waitC, .waitBg, .waitInk) }
        if t.col == "doing" { return (t.req_live ? "세션에 요청함" : "세션에서 하는 중", .workC, .workBg, .workInk) }
        return nil
    }

    func pill(_ text: String, dot: Color, bg: Color, ink: Color) -> some View {
        HStack(spacing: 5) {
            Circle().fill(dot).frame(width: 6, height: 6)
            Text(text).font(.system(size: 11.5, weight: .semibold))
        }
        .foregroundStyle(ink).padding(.horizontal, 8).padding(.vertical, 2).background(bg, in: Capsule())
    }

    /// 다른 Mac 의 작업 표 (탐색의 원격 표와 같은 모양)
    func macChip(_ name: String) -> some View {
        HStack(spacing: 3) {
            Image(systemName: "network").font(.system(size: 9, weight: .semibold))
            Text(name).font(.system(size: 10.5, weight: .medium)).lineLimit(1)
        }
        .padding(.horizontal, 5).padding(.vertical, 1)
        .background(Color.accentColor.opacity(0.14), in: Capsule())
        .foregroundStyle(Color.accentColor)
        .help("\(name) 의 작업 (원격) — 옮기기·요청·맡기기·고치기가 그 Mac 에서 일어나요")
    }

    func chip(_ t: String) -> some View {
        Text(t).font(.system(size: 11)).padding(.horizontal, 6).padding(.vertical, 1)
            .background(Color.uiChip, in: RoundedRectangle(cornerRadius: 5)).foregroundStyle(Color.uiInk2)
    }

    // ── 모달: 고른 카드 ──

    @ViewBuilder func detail(_ key: String, names: [String: String]) -> some View {
        if let t = m.task(key) {
            ScrollView {
                VStack(alignment: .leading, spacing: 14) {
                    HStack(spacing: 6) {
                        Text("작업 #\(t.id)").font(.system(size: 12.5)).foregroundStyle(Color.uiInk3)
                        if let d = t.device { macChip(store.peerName(d)) }
                        Spacer()
                        Button("닫기") { select(nil) }.controlSize(.small)
                    }
                    Text(t.text).font(.system(size: 16, weight: .semibold)).foregroundStyle(Color.uiInk).textSelection(.enabled)
                    HStack(spacing: 6) {
                        if let c = boardCols.first(where: { $0.k == t.col }) { pill(c.name, dot: c.dot, bg: c.bg, ink: c.ink) }
                        if let g = t.tag, !g.isEmpty { chip(g) }
                        if t.status != "todo" { chip(taskStatusName[t.status] ?? t.status) }
                        if let p = t.progress { progressChip(p) }
                    }
                    actions(t)
                    // 사람용: 결과·할 일·지금 상태·흐름도만 · AI용: 세션에 요청하거나 맡길 때 보내는 이어받기 글 전체
                    Picker("", selection: $m.aiView) {
                        Text("사람용").tag(false)
                        Text("AI용").tag(true)
                    }
                    .pickerStyle(.segmented).labelsHidden().fixedSize()
                    .help("사람용: 결과·할 일·지금 상태만 간단히 보여 줘요. AI용: 세션에 작업을 요청하거나 맡길 때 함께 보내는 자세한 내용(왜·할 일·완료 조건·지금 상태·참고)이에요")
                    if m.aiView { aiPart(t) } else { humanPart(t, names: names) }
                }
                .padding(18)
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            .background(Color.uiPanel)
        } else {
            VStack(alignment: .leading, spacing: 10) {
                HStack { Text("작업 #\(key.split(separator: "@").first.map(String.init) ?? key)").font(.system(size: 15, weight: .semibold)); Spacer(); Button("닫기") { select(nil) }.controlSize(.small) }
                Text(m.tasks == nil || (key.contains("@") && m.tasks?.contains(where: { $0.device != nil }) != true) ? "불러오는 중…" : "이 작업은 지금 보드에 없어요. 끝난 지 오래됐거나 숨긴 프로젝트의 일일 수 있어요.").font(.system(size: 12.5)).foregroundStyle(Color.uiInk3)
                Spacer()
            }
            .padding(18).background(Color.uiPanel)
        }
    }

    /// 사람용: 사람이 알아야 할 것만 (결과·답할 것·할 일·지금 상태·흐름도·프로젝트와 때)
    @ViewBuilder func humanPart(_ t: BoardTask, names: [String: String]) -> some View {
        if t.req_id != nil && (t.status == "todo" || t.status == "stopped") {
            Text("\(t.req_live ? "요청한 세션" : "요청했던 세션") ").font(.system(size: 12.5, weight: .semibold))
                + Text("\(t.req_title ?? (t.req_sid.map { String($0.prefix(8)) } ?? "새 세션"))\(t.req_live ? " (도는 중)" : " (끝남)")").font(.system(size: 12.5))
        }
        if t.asg_state == "review" {
            labeled("맡긴 일 결과", t.asg_result ?? "결과 한 줄을 받지 못했어요. [바뀐 내용 보기]에서 확인하세요.")
            if !t.asg_asks.isEmpty {
                VStack(alignment: .leading, spacing: 4) {
                    Text("답이 필요해요").font(.system(size: 12.5, weight: .bold)).foregroundStyle(Color.waitInk)
                    ForEach(Array(t.asg_asks.enumerated()), id: \.offset) { i, q in Text("\(i + 1). \(q)").font(.system(size: 12.5)) }
                    Text("[답하기] 에서 답하면 같은 대화로 이어서 해요.").font(.system(size: 11.5)).foregroundStyle(Color.uiInk3)
                }
            }
        }
        if let n = t.note, !n.isEmpty, t.status != "todo" {
            labeled(["done": "결과", "stopped": "멈춘 이유", "rejected": "반려 이유"][t.status] ?? "비고", n)
        }
        let d = t.detailList
        if !d.isEmpty {
            block(t.status == "done" ? "한 일" : "할 일") { ForEach(Array(d.enumerated()), id: \.offset) { _, x in Text("• \(x)").font(.system(size: 12.5)).foregroundStyle(Color.uiInk) } }
        }
        // 끝나지 않은 일: 이어받기 글의 "지금 상태" (어디까지 했나 · 사람이 정할 것)
        let now = t.status == "done" || t.status == "rejected" ? nil : briefSection(t.brief, "지금 상태")
        if let now { block("지금 상태") { plainLines(now) } }
        if let f = t.flowObj { block("흐름도") { flowView(f) } }
        if d.isEmpty && now == nil && t.flowObj == nil && (t.note ?? "").isEmpty && t.brief != nil {
            Text("요약이 없어요. [AI용]에서 자세한 내용을 볼 수 있어요.").font(.system(size: 12)).foregroundStyle(Color.uiInk3)
        }
        meta(t, names: names)
    }

    /// AI용: 세션에 요청하거나 맡길 때 보내는 이어받기 글 전체 (고치기·완료 조건 체크)
    @ViewBuilder func aiPart(_ t: BoardTask) -> some View {
        Text("세션에 작업을 요청하거나 맡길 때 함께 보내는 내용이에요. 다른 세션이 이 글만 읽고 이어서 진행할 수 있게 적어 둬요.")
            .font(.system(size: 12)).foregroundStyle(Color.uiInk3).fixedSize(horizontal: false, vertical: true)
        briefBox(t)
        VStack(alignment: .leading, spacing: 6) {
            metaRow("작업 번호", "#\(t.id)")
            if let s = t.sid { metaRow("세션 ID", s) }
            metaRow("작성자", t.source == "human" ? "사람" : "에이전트")
        }
    }

    /// 마크다운 몇 줄을 그대로 (꾸밈만)
    func plainLines(_ s: String) -> some View {
        VStack(alignment: .leading, spacing: 3) {
            ForEach(Array(s.components(separatedBy: "\n").filter { !$0.trimmingCharacters(in: .whitespaces).isEmpty }.enumerated()), id: \.offset) { _, l in
                Text((try? AttributedString(markdown: l, options: .init(interpretedSyntax: .inlineOnlyPreservingWhitespace))) ?? AttributedString(l))
                    .font(.system(size: 12.5)).foregroundStyle(Color.uiInk).textSelection(.enabled)
            }
        }
    }

    func progressChip(_ p: (Int, Int)) -> some View {
        Text("완료 조건 \(p.0)/\(p.1)").font(.system(size: 11.5, weight: .semibold))
            .padding(.horizontal, 7).padding(.vertical, 1)
            .background(p.0 == p.1 ? Color.dyn(0xE9F7EE, 0x16A34A, 1, 0.16) : Color.uiChip, in: Capsule())
            .foregroundStyle(p.0 == p.1 ? Color.dyn(0x15803D, 0x86EFAC) : Color.uiInk2)
    }

    @ViewBuilder func actions(_ t: BoardTask) -> some View {
        let mv = { (to: String, label: String, primary: Bool) -> AnyView in
            AnyView(Button(label) { Task { await m.move(t, to: to) } }.buttonStyle(.bordered).tint(primary ? .accentColor : nil).controlSize(.small))
        }
        let conv = t.req_sid ?? t.sid
        FlowLayout(spacing: 6) {
            if let aid = t.asg_id {
                if t.asg_state == "review" && !t.asg_asks.isEmpty {
                    Button("답하기") { wb.openWeb(tagDevice("#assign-\(aid)", t.device)) }.buttonStyle(.borderedProminent).controlSize(.small)
                    mv("done", "승인", false); mv("todo", "그만두기", false)
                } else if t.asg_state == "review" {
                    mv("done", "승인", true); mv("doing", "돌려보내기", false); mv("todo", "그만두기", false)
                    Button("바뀐 내용 보기") { wb.openWeb(tagDevice("#assign-\(aid)", t.device)) }.buttonStyle(.bordered).controlSize(.small)
                } else {
                    Button("맡긴 일 보기") { wb.openWeb(tagDevice("#assign-\(aid)", t.device)) }.buttonStyle(.bordered).controlSize(.small)
                    mv("todo", "멈추고 그만두기", false)
                }
            } else if t.col == "done" {
                mv("todo", "남은 일로 되돌리기", false)
            } else {
                Button(t.req_live ? "세션에 다시 요청" : "세션에 요청") { Task { await m.request(t) } }.buttonStyle(.borderedProminent).controlSize(.small)
                if t.col != "doing" { Button("맡기기") { Task { await m.assign(t) } }.buttonStyle(.bordered).controlSize(.small) }
                mv("done", "끝남으로", false)
                if t.col != "stopped" { mv("stopped", "멈춤으로", false) }
                if t.col != "todo" { mv("todo", "남은 일로", false) }
            }
            if let s = conv { Button("대화로 이동") { wb.openSession(s) }.buttonStyle(.bordered).controlSize(.small) }
        }
    }

    // 남은 일 형식: 마크다운으로 보이고 체크 칸은 눌러서 바로 고친다
    @ViewBuilder func briefBox(_ t: BoardTask) -> some View {
        if let b = t.brief, !b.isEmpty {
            VStack(alignment: .leading, spacing: 8) {
                HStack(spacing: 8) {
                    Text("전달 내용").font(.system(size: 13.5, weight: .bold))
                    if let p = t.progress { progressChip(p) }
                    Spacer()
                    Button("고치기") { Task { await m.editBrief(t) } }.controlSize(.small)
                }
                BriefView(text: b) { n in Task { await m.update(t, ["brief": toggleCheck(b, n)]) } }
            }
            .padding(12)
            .background(Color.uiGround.opacity(0.6), in: RoundedRectangle(cornerRadius: 10))
        } else {
            VStack(alignment: .leading, spacing: 8) {
                Text("아직 자세한 내용이 없어요. 왜 · 할 일 · 완료 조건 · 지금 상태 · 참고를 적어 두면 세션에 요청하거나 맡길 때 함께 보내요.").font(.system(size: 12)).foregroundStyle(Color.uiInk3)
                Button("자세히 적기") { Task { await m.editBrief(t) } }.controlSize(.small)
            }
            .padding(12)
            .background(Color.uiGround.opacity(0.6), in: RoundedRectangle(cornerRadius: 10))
        }
    }

    func meta(_ t: BoardTask, names: [String: String]) -> some View {
        let projects = t.device.map { store.remoteProjects[$0] ?? [] } ?? store.projects
        return VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 8) {
                Text("프로젝트").font(.system(size: 12)).foregroundStyle(Color.uiInk3).frame(width: 64, alignment: .leading)
                Picker("", selection: Binding(get: { t.project_id ?? 0 }, set: { v in Task { await m.update(t, ["project": v]) } })) {
                    Text("프로젝트 없음").tag(0)
                    ForEach(projects.filter { $0.status != "done" || $0.id == t.project_id }) { p in Text(p.name).tag(p.id) }
                }
                .labelsHidden().fixedSize().controlSize(.small)
            }
            if let d = t.device { metaRow("Mac", "\(store.peerName(d)) (원격)") }
            metaRow("세션", "\(t.sessName)\(t.live ? " (열려 있음)" : "")")
            metaRow("만든 때", dayText(t.created_at))
            metaRow("바뀐 때", dayText(t.updated_at))
        }
    }

    func metaRow(_ k: String, _ v: String) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Text(k).font(.system(size: 12)).foregroundStyle(Color.uiInk3).frame(width: 64, alignment: .leading)
            Text(v).font(.system(size: 12.5)).foregroundStyle(Color.uiInk).textSelection(.enabled)
        }
    }

    func labeled(_ k: String, _ v: String) -> some View {
        (Text("\(k) ").font(.system(size: 12.5, weight: .bold)) + Text(v).font(.system(size: 12.5))).foregroundStyle(Color.uiInk).textSelection(.enabled)
    }

    func block<C: View>(_ title: String, @ViewBuilder _ c: () -> C) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(title).font(.system(size: 13, weight: .bold)).foregroundStyle(Color.uiInk)
            c()
        }
    }

    @ViewBuilder func flowView(_ f: [String: Any]) -> some View {
        VStack(alignment: .leading, spacing: 5) {
            if let tr = f["trigger"] as? String { (Text("시작 ").bold() + Text(tr)).font(.system(size: 12.5)) }
            ForEach(Array(((f["steps"] as? [[String: Any]]) ?? []).enumerated()), id: \.offset) { i, s in
                (Text("\(i + 1). ") + Text(s["title"] as? String ?? "").bold() + Text(" \(s["detail"] as? String ?? "")") + Text((s["branch"] as? String).map { " (\($0))" } ?? "").foregroundColor(.secondary))
                    .font(.system(size: 12.5))
            }
            if let o = f["outputs"] as? [String], !o.isEmpty { (Text("결과 ").bold() + Text(o.joined(separator: ", "))).font(.system(size: 12.5)) }
        }
        .foregroundStyle(Color.uiInk)
    }
}

/// 남은 일 형식 보기: ## 제목 · 번호/점 목록 · 체크 칸(눌러서 뒤집기) · 보통 줄 (줄마다 마크다운 꾸밈)
struct BriefView: View {
    let text: String
    let toggle: (Int) -> Void
    var body: some View {
        let lines = text.components(separatedBy: "\n")
        var n = -1
        var fence = false
        let items: [(Int, AnyView)] = lines.enumerated().compactMap { idx, l in
            if l.hasPrefix("```") { fence.toggle(); return nil }
            if fence { return (idx, AnyView(Text(l).font(.system(size: 12, design: .monospaced)).foregroundStyle(Color.uiInk2))) }
            let s = l.trimmingCharacters(in: .whitespaces)
            if s.isEmpty { return nil }
            if s.hasPrefix("#") {
                let t = s.drop { $0 == "#" }.trimmingCharacters(in: .whitespaces)
                return (idx, AnyView(Text(t).font(.system(size: 12.5, weight: .bold)).foregroundStyle(Color.uiInk).padding(.top, 4)))
            }
            if let m = checkRe.firstMatch(in: l, range: NSRange(l.startIndex..., in: l)), let b = Range(m.range(at: 2), in: l), let c = Range(m.range(at: 3), in: l) {
                n += 1
                let k = n
                let on = l[b] != " "
                let rest = String(l[c].dropFirst()).trimmingCharacters(in: .whitespaces)
                return (idx, AnyView(Button { toggle(k) } label: {
                    HStack(alignment: .firstTextBaseline, spacing: 6) {
                        Image(systemName: on ? "checkmark.square.fill" : "square").font(.system(size: 12)).foregroundStyle(on ? Color.dyn(0x15803D, 0x86EFAC) : Color.uiInk3)
                        md(rest).foregroundStyle(on ? Color.uiInk3 : Color.uiInk)
                    }
                }.buttonStyle(.plain)))
            }
            return (idx, AnyView(md(s).foregroundStyle(Color.uiInk)))
        }
        return VStack(alignment: .leading, spacing: 4) { ForEach(items, id: \.0) { $0.1 } }
    }
    func md(_ s: String) -> Text {
        let a = (try? AttributedString(markdown: s, options: .init(interpretedSyntax: .inlineOnlyPreservingWhitespace))) ?? AttributedString(s)
        return Text(a).font(.system(size: 12.5))
    }
}

/// 단추가 넘치면 다음 줄로
struct FlowLayout: Layout {
    var spacing: CGFloat = 6
    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let w = proposal.width ?? .infinity
        var x: CGFloat = 0, y: CGFloat = 0, row: CGFloat = 0, maxX: CGFloat = 0
        for v in subviews {
            let s = v.sizeThatFits(.unspecified)
            if x > 0 && x + s.width > w { x = 0; y += row + spacing; row = 0 }
            x += s.width + spacing
            row = max(row, s.height)
            maxX = max(maxX, x - spacing)
        }
        return CGSize(width: min(maxX, w), height: y + row)
    }
    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        var x = bounds.minX, y = bounds.minY, row: CGFloat = 0
        for v in subviews {
            let s = v.sizeThatFits(.unspecified)
            if x > bounds.minX && x + s.width > bounds.maxX { x = bounds.minX; y += row + spacing; row = 0 }
            v.place(at: CGPoint(x: x, y: y), proposal: ProposedViewSize(s))
            x += s.width + spacing
            row = max(row, s.height)
        }
    }
}
