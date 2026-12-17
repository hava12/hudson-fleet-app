// 작업대 틀: 아이콘 줄 · 탐색 · 탭 칸(여러 개 나란히, 탭을 끌어 옮기고 나누기) · 아래 패널 · 상태 줄. 칸 경계는 끌어서 크기 조절
import AppKit
import SwiftUI
import WebKit

/// 앱 설정 저장소 (시험은 HF_PREFS 로 따로 두어, 쓰고 있는 앱의 탭·크기를 건드리지 않는다)
let prefs: UserDefaults = ProcessInfo.processInfo.environment["HF_PREFS"].flatMap { UserDefaults(suiteName: $0) } ?? .standard
/// 읽기: 시험(HF_PREFS)은 그 저장소에 적힌 것만 (UserDefaults(suiteName:) 는 앱 기본 저장소까지 읽어 쓰고 있는 앱의 탭이 섞인다)
private let testDomain: [String: Any]? = ProcessInfo.processInfo.environment["HF_PREFS"].map { UserDefaults.standard.persistentDomain(forName: $0) ?? [:] }
func pref(_ k: String) -> Any? { testDomain.map { $0[k] } ?? UserDefaults.standard.object(forKey: k) }
/// 지금 값 (시험 중에도 이 실행에서 바꾼 값이 보이게, 실제 앱 설정은 읽지 않게)
func livePref(_ k: String) -> Any? {
    if let n = ProcessInfo.processInfo.environment["HF_PREFS"] { return UserDefaults.standard.persistentDomain(forName: n)?[k] }
    return UserDefaults.standard.object(forKey: k)
}

// ── 탭 ──

/// 탭 안 편집 화면의 모델 (WB 가 탭 id 로 들고 있다): 저장하지 않은 고친 내용이 있으면 탭을 닫거나 앱을 끌 때 묻는다
@MainActor protocol TabEditor: AnyObject {
    var unsaved: Bool { get }
    /// 묻는 창에 쓸 이름 (예: "새 워크플로우")
    var unsavedName: String { get }
}

enum TabKind: Codable, Hashable { case session(String), web(String) }
struct WTab: Identifiable, Codable, Hashable {
    var id: String
    var kind: TabKind
    var title: String
    /// 다른 Mac 의 세션 탭이면 그 기기 id (그 Mac 이 닿지 않아 세션 목록에서 빠져도 "닿지 않아요" 로 보이게 적어 둔다)
    var device: String? = nil
}

/// 웹 주소 → 탭 열쇠 (웹 작업대와 같은 규칙: Tasks·현황·Projects·설정은 하나, 프로젝트·실행·Job·워크플로우는 하나씩)
/// 다른 Mac 의 화면 주소: "#para-4@<기기 id>" → ("#para-4", 기기 id)
func splitDevice(_ hash: String) -> (String, String?) {
    guard let i = hash.lastIndex(of: "@"), hash.hasPrefix("#") else { return (hash, nil) }
    let d = String(hash[hash.index(after: i)...])
    return d.isEmpty ? (hash, nil) : (String(hash[..<i]), d)
}
/// 다른 Mac 의 화면에서 연 주소는 그 Mac 의 것으로 (세션은 세션 id 로 찾으므로 그대로)
func tagDevice(_ to: String, _ dev: String?) -> String {
    guard let dev, to.hasPrefix("#"), !to.contains("@"), !to.hasPrefix("#session") else { return to }
    return "\(to)@\(dev)"
}

/// Tasks 주소 (#tasks · #task-<번호> · 다른 Mac 의 작업 #task-<번호>@<기기>): 다른 Mac 의 작업도 이 앱의 Tasks 탭 하나에서 본다
func isTasksHash(_ h: String) -> Bool { h.range(of: "^#tasks?(-\\d+)?(@.+)?$", options: .regularExpression) != nil }

func webKey(_ hash0: String) -> (id: String, title: String, icon: String) {
    if isTasksHash(hash0) { return ("web:tasks", "Tasks", "checklist") }
    let (hash, dev) = splitDevice(hash0)
    if let dev {
        let k = webKey(hash)
        return ("\(k.id)@\(dev)", "\(k.title) · 원격", k.icon)
    }
    func m(_ p: String) -> String? { hash.range(of: p, options: .regularExpression).map { String(hash[$0]) } }
    if let id = m("^#assign-\\d+$") { return ("web:\(id)", "맡긴 일 \(id.dropFirst(8))", "tray.full") }
    if hash.isEmpty || hash == "#live" || hash.hasPrefix("#assign-") { return ("web:live", "현황", "square.grid.2x2") }
    if m("^#tasks?(-\\d+)?$") != nil { return ("web:tasks", "Tasks", "checklist") }
    if let id = m("^#para-\\d+$") { return ("web:\(id)", "프로젝트 \(id.dropFirst(6))", "folder") }
    if hash == "#para" { return ("web:para", "Projects", "folder") }
    if let id = m("^#run-\\d+$") { return ("web:\(id)", "실행 \(id.dropFirst(5))", "play.rectangle") }
    if hash.hasPrefix("#jobedit") { return ("web:\(hash)", hash == "#jobedit" ? "새 Job" : "Job 고치기", "play.rectangle") }
    if hash.hasPrefix("#flowedit") { return ("web:\(hash)", hash == "#flowedit" ? "새 워크플로우" : "워크플로우 고치기", "point.3.connected.trianglepath.dotted") }
    if hash == "#jobs" || hash.hasPrefix("#job-") { return ("web:\(hash)", hash == "#jobs" ? "Job" : "Job · \(hash.dropFirst(5))", "play.rectangle") }
    if hash == "#flows" || hash.hasPrefix("#wf-") || hash.hasPrefix("#flow") { return ("web:\(hash)", hash == "#flows" ? "Workflows" : "워크플로우", "point.3.connected.trianglepath.dotted") }
    if hash == "#settings" { return ("web:settings", "설정", "gearshape") }
    if hash == "#settings-remote" { return ("web:settings-remote", "다른 컴퓨터", "network") }
    if hash.hasPrefix("#presets") { return ("web:presets", "프리셋", "square.stack.3d.up") }
    if hash == "#extensions" { return ("web:extensions", "확장", "puzzlepiece.extension") }
    if hash == "#github" { return ("web:github", "GitHub", "hf.github") }
    if hash.hasPrefix("#session-") { return ("web:\(hash)", "대화", "bubble.left.and.bubble.right") }
    return ("web:\(hash)", hash, "doc")
}

/// 탭 묶음(칸): 왼쪽부터 열(세로 줄)로 나란히, 한 열 안에서는 위에서 아래로. 칸마다 탭 목록·고른 탭·크기 비율
struct TabGroupModel: Codable, Hashable, Identifiable {
    var id: String = UUID().uuidString
    var tabs: [String] = []
    var active: String?
    /// 열의 너비 비율 — 열의 맨 위 칸 것만 쓴다
    var weight: Double = 1
    /// 바로 앞 칸의 아래에 쌓인 칸인지 (같은 열). 없으면 새 열의 맨 위 (예전 저장은 키가 없어 모두 나란히)
    var under: Bool? = nil
    /// 열 안에서의 높이 비율
    var rowWeight: Double? = nil
    var isUnder: Bool { under == true }
    var rows: Double { max(rowWeight ?? 1, 0.05) }
}

@MainActor final class WB: ObservableObject {
    /// 열린 탭 전부 (어느 칸에 있든)
    @Published var tabs: [WTab] = []
    /// 칸들 (적어도 하나, 많아야 maxGroups)
    @Published var groups: [TabGroupModel] = [TabGroupModel()]
    /// 초점이 있는 칸 (새 탭이 열리는 곳, 단축키가 다루는 곳)
    @Published var focused = 0
    /// 따로 띄운 창들 (탭을 창 밖 빈 곳으로 끌어 놓으면 생김). 저장하지 않는다: 앱을 다시 켜면 그 탭들은 작업대로 돌아온다
    @Published var windows: [TabGroupModel] = []
    /// 앞에 있는(키) 따로 띄운 창 — 단축키(탭 닫기·다음 탭)가 그 창의 탭을 다룬다. nil 이면 작업대 창
    @Published var focusedWin: String?
    /// 따로 띄운 창 열기 (Root 가 채운다: openWindow) · 창을 놓을 자리(놓은 곳) · 창 번호
    var openTabWindow: ((String) -> Void)?
    var winAt: [String: NSPoint] = [:]
    var winNumbers: [String: Int] = [:]
    /// 작업대 창 (Root 가 알려 준다)
    weak var mainWindow: NSWindow?
    /// 닫힌 작업대 창을 다시 여는 길 (창마다 채운다: SwiftUI 의 openWindow)
    var openMainWindow: (() -> Void)?
    /// Dock 아이콘 누름(AppDelegate)이 찾는 작업대
    static weak var current: WB?
    /// 켤 때 한 번 하는 일(단축키·서버 잇기)을 했나 (작업대 창을 다시 열면 Root 가 다시 뜬다)
    var started = false
    /// 작업대 창이 열려 있나 (내려 둔 것도)
    var mainOpen: Bool { mainWindow.map { $0.isVisible || $0.isMiniaturized } ?? false }
    /// 작업대 창을 앞으로. 닫혀 있으면 다시 연다 (설정 창이나 따로 띄운 탭 창만 남았을 때)
    func showMain(open: (() -> Void)? = nil) {
        guard let w = mainWindow, mainOpen else { (open ?? openMainWindow)?(); return }
        if w.isMiniaturized { w.deminiaturize(nil) }
        w.makeKeyAndOrderFront(nil)
    }
    /// 작업대 단축키(탭 닫기·n번째 탭·탐색…)를 받을 창인가: 작업대 창이나 따로 띄운 탭 창.
    /// 설정 창 같은 다른 창이 앞이면 키를 그 창과 메뉴에 넘긴다 (뒤의 작업대 탭이 닫히지 않게)
    func ownsKeys(_ w: NSWindow?) -> Bool {
        guard let w else { return false }
        return w === mainWindow || winNumbers.values.contains(w.windowNumber)
    }
    private var dragWatch: Timer?
    private var dragging: String?
    private var keyWatch: NSObjectProtocol?
    private var secretWatch: NSObjectProtocol?
    @Published var showExplorer = true
    @Published var showPanel = true
    @Published var newSession = false
    /// 다른 Mac 의 도우미 연결 창을 띄운 세션
    @Published var remoteHelperFor: RemoteHelperTarget?
    @Published var palette = false
    @Published var showClosed = false
    @Published var showPresets = true
    /// 탐색의 열린 세션·프로젝트 묶음을 펼쳐 둘지 (머리를 누르면 접고 편다)
    @Published var showLive = true
    @Published var showProjects = true
    @Published var answering: String?
    /// 보기 답하기가 실패한 까닭 (세션 → 서버가 준 글): 누른 카드 안에 잠깐 보인다
    @Published var answerError: [String: String] = [:]
    func answerFailed(_ sid: String, _ text: String?) {
        answerError[sid] = text
        guard let text else { return }
        DispatchQueue.main.asyncAfter(deadline: .now() + 12) { [weak self] in if self?.answerError[sid] == text { self?.answerError[sid] = nil } }
    }
    // 칸 크기 (끌어서 바꾸고 기억)
    @Published var explorerWidth: CGFloat = 260
    @Published var panelHeight: CGFloat = 200
    /// 테마: "dark" 어둡게(처음) · "light" 밝게 · "" 시스템 (웹 화면의 테마 설정과 같은 값)
    @Published var theme = "dark"
    /// 세션 탭 머리줄: 한 줄(처음) / 펼침
    @Published var headCompact = true
    static let maxGroups = 4
    private var terms: [String: TermLink] = [:]
    private var webs: [String: WebLink] = [:]
    /// 세션 탭 머리줄 (세션마다 하나)
    private var heads: [String: WebLink] = [:]
    weak var store: Store?

    init() {
        if let data = pref("hf.tabs") as? Data, let t = try? JSONDecoder().decode([WTab].self, from: data) { tabs = t }
        if let data = pref("hf.groups") as? Data, let g = try? JSONDecoder().decode([TabGroupModel].self, from: data), !g.isEmpty {
            groups = g
            focused = min(max(pref("hf.focused") as? Int ?? 0, 0), g.count - 1)
        } else {
            // 예전 저장(탭 한 줄 + 오른쪽 나란히 하나)에서
            let side = pref("hf.side") as? String
            groups = [TabGroupModel(tabs: tabs.map(\.id).filter { $0 != side }, active: pref("hf.active") as? String)]
            if let side, tabs.contains(where: { $0.id == side }) { groups.append(TabGroupModel(tabs: [side], active: side)) }
        }
        showExplorer = pref("hf.explorer") as? Bool ?? true
        showPanel = pref("hf.panel") as? Bool ?? true
        if let w = pref("hf.explorerWidth") as? Double { explorerWidth = w }
        if let h = pref("hf.panelHeight") as? Double { panelHeight = h }
        theme = ProcessInfo.processInfo.environment["HF_THEME"] ?? pref("hf.theme") as? String ?? "dark"
        headCompact = pref("hf.headCompact") as? Bool ?? true
        showLive = pref("hf.showLive") as? Bool ?? true
        showProjects = pref("hf.showProjects") as? Bool ?? true
        showClosed = pref("hf.showClosed") as? Bool ?? false
        showPresets = pref("hf.showPresets") as? Bool ?? true
        tidy()
        if tabs.isEmpty {
            tabs = [WTab(id: "web:live", kind: .web("#live"), title: "현황")]
            groups = [TabGroupModel(tabs: ["web:live"], active: "web:live")]
            focused = 0
        }
        // 켤 때 보이는 탭(칸마다 고른 것)만 그린다: 나머지는 처음부터 내려놓은 상태로, 누를 때 그린다
        // (저장된 탭을 다 그리면 켤 때마다 웹 화면·구독·Codex 읽기가 탭 수만큼 생긴다)
        unloaded = Set(tabs.map(\.id)).subtracting(groups.compactMap(\.active))
        // 앞에 온 창이 따로 띄운 창이면 단축키가 그 창의 탭을 다루게 (설정 창 등 다른 창은 그대로)
        keyWatch = NotificationCenter.default.addObserver(forName: NSWindow.didBecomeKeyNotification, object: nil, queue: .main) { [weak self] n in
            guard let w = n.object as? NSWindow else { return }
            let num = w.windowNumber
            MainActor.assumeIsolated {
                guard let self, num == self.mainWindow?.windowNumber || self.winNumbers.values.contains(num) else { return }
                let id = self.winNumbers.first { $0.value == num }?.key
                if self.focusedWin != id { self.focusedWin = id }
            }
        }
        // 서버가 다시 켜져 앱 비밀 값이 바뀌면: 열린 웹 화면은 새 값으로 다시 열고, 터미널은 바로 다시 잇는다
        secretWatch = NotificationCenter.default.addObserver(forName: Server.secretChanged, object: nil, queue: .main) { [weak self] _ in
            MainActor.assumeIsolated { self?.rekey() }
        }
    }

    private func rekey() {
        for w in webs.values { w.rekey() }
        for w in heads.values { w.rekey() }
        MapExporter.shared.forget()
        LiveFeed.shared.retryNow()
        NotificationCenter.default.post(name: NetKick.name, object: nil)
    }

    func save() {
        let d = prefs
        d.set(try? JSONEncoder().encode(tabs), forKey: "hf.tabs")
        d.set(try? JSONEncoder().encode(groups), forKey: "hf.groups")
        d.set(focused, forKey: "hf.focused")
        d.set(showExplorer, forKey: "hf.explorer")
        d.set(showPanel, forKey: "hf.panel")
        d.set(headCompact, forKey: "hf.headCompact")
        d.set(showLive, forKey: "hf.showLive")
        d.set(showProjects, forKey: "hf.showProjects")
        d.set(showClosed, forKey: "hf.showClosed")
        d.set(showPresets, forKey: "hf.showPresets")
        d.set(Double(explorerWidth), forKey: "hf.explorerWidth")
        d.set(Double(panelHeight), forKey: "hf.panelHeight")
    }

    /// 칸 정리: 없는 탭은 빼고, 어느 칸에도 없는 탭은 첫 칸에, 빈 칸은 없앤다(하나는 남김), 고른 탭이 칸에 있게
    private func tidy() {
        let ids = Set(tabs.map(\.id))
        var seen = Set<String>()
        // 따로 띄운 창: 없는 탭은 빼고, 빈 창은 없앤다 (창은 스스로 닫힌다)
        for i in windows.indices { windows[i].tabs = windows[i].tabs.filter { ids.contains($0) && seen.insert($0).inserted } }
        windows.removeAll { $0.tabs.isEmpty }
        for i in windows.indices where !(windows[i].active.map { windows[i].tabs.contains($0) } ?? false) { windows[i].active = windows[i].tabs.first }
        if let w = focusedWin, !windows.contains(where: { $0.id == w }) { focusedWin = nil }
        for i in groups.indices {
            groups[i].tabs = groups[i].tabs.filter { ids.contains($0) && seen.insert($0).inserted }
        }
        let loose = tabs.map(\.id).filter { !seen.contains($0) }
        if !loose.isEmpty { groups[0].tabs += loose }
        if groups.count > 1 {
            // 빈 칸을 없앤다. 열 단위로 보고, 열의 맨 위 칸이 비면 남은 첫 칸이 맨 위가 된다 (열 너비를 물려받음)
            var cols: [[TabGroupModel]] = []
            for g in groups { if g.isUnder, !cols.isEmpty { cols[cols.count - 1].append(g) } else { cols.append([g]) } }
            groups = cols.flatMap { col -> [TabGroupModel] in
                var kept = col.filter { !$0.tabs.isEmpty }
                guard !kept.isEmpty else { return [] }
                kept[0].under = nil
                kept[0].weight = col[0].weight
                for i in kept.indices.dropFirst() { kept[i].under = true }
                return kept
            }
        }
        if groups.isEmpty { groups = [TabGroupModel()] }
        groups[0].under = nil
        for i in groups.indices where !(groups[i].active.map { groups[i].tabs.contains($0) } ?? false) {
            groups[i].active = groups[i].tabs.first
        }
        focused = min(max(focused, 0), groups.count - 1)
    }

    /// 초점 칸의 고른 탭
    var active: String? {
        get {
            if let w = focusedWin, let win = windows.first(where: { $0.id == w }) { return win.active }
            return groups.indices.contains(focused) ? groups[focused].active : nil
        }
        set {
            guard let id = newValue else { return }
            if let wi = win(of: id) {
                windows[wi].active = id
                if focusedWin != windows[wi].id { focusedWin = windows[wi].id; front(windows[wi].id) }
            } else if let gi = group(of: id) { focusedWin = nil; focused = gi; groups[gi].active = id }
        }
    }
    /// 그 탭이 있는 따로 띄운 창
    func win(of id: String) -> Int? { windows.firstIndex { $0.tabs.contains(id) } }
    /// 따로 띄운 창을 앞으로
    func front(_ w: String) {
        guard let n = winNumbers[w], let nsw = NSApp.windows.first(where: { $0.windowNumber == n }) else { return }
        nsw.makeKeyAndOrderFront(nil)
    }
    func group(of id: String) -> Int? { groups.firstIndex { $0.tabs.contains(id) } }
    func select(_ id: String) { active = id; save() }

    /// 탭을 연다: 이미 있으면 그 칸에서 고르고, 없으면 초점 칸의 고른 탭 바로 뒤에. split 이면 오른쪽 새 칸에
    private func put(_ t: WTab, side toSide: Bool = false) {
        if let i = tabs.firstIndex(where: { $0.id == t.id }) {
            tabs[i].title = t.title
            if t.device != nil { tabs[i].device = t.device }
        } else { tabs.append(t) }
        if toSide {
            split(t.id, from: group(of: t.id) ?? focused)
        } else if win(of: t.id) != nil {
            active = t.id
        } else if let gi = group(of: t.id) {
            focusedWin = nil
            focused = gi
            groups[gi].active = t.id
        } else {
            focusedWin = nil
            var g = groups[focused]
            let at = (g.active.flatMap { g.tabs.firstIndex(of: $0) } ?? (g.tabs.count - 1)) + 1
            g.tabs.insert(t.id, at: min(max(at, 0), g.tabs.count))
            g.active = t.id
            groups[focused] = g
        }
        save()
    }

    /// 탭을 새 칸으로: 오른쪽(그 칸이 있는 열의 오른쪽에 새 열) 또는 아래(같은 열, 그 칸 바로 아래 — 그 칸 높이를 반씩).
    /// 칸이 다 찼으면 이웃 칸으로
    func split(_ id: String, from gi: Int, down: Bool = false) {
        let from = group(of: id)
        let baseId = groups[min(max(from ?? gi, 0), groups.count - 1)].id
        if let from { groups[from].tabs.removeAll { $0 == id } }
        for i in windows.indices { windows[i].tabs.removeAll { $0 == id } }
        focusedWin = nil
        let base = groups.firstIndex { $0.id == baseId } ?? 0
        let newId: String
        if groups.count < Self.maxGroups {
            var g = TabGroupModel(tabs: [id], active: id)
            var at = base + 1
            if down {
                g.under = true
                let half = groups[base].rows / 2
                groups[base].rowWeight = half
                g.rowWeight = half
            } else {
                while at < groups.count, groups[at].isUnder { at += 1 }
            }
            groups.insert(g, at: at)
            newId = g.id
        } else {
            let to = min(base + 1, groups.count - 1)
            groups[to].tabs.append(id)
            groups[to].active = id
            newId = groups[to].id
        }
        tidy()
        focused = groups.firstIndex { $0.id == newId } ?? focused
        save()
    }

    /// 열(세로 줄)마다 그 열의 칸 번호들 (위에서 아래로)
    var columns: [[Int]] {
        var cols: [[Int]] = []
        for i in groups.indices {
            if groups[i].isUnder, !cols.isEmpty { cols[cols.count - 1].append(i) } else { cols.append([i]) }
        }
        return cols
    }

    /// 탭을 다른 칸으로 (끌어다 놓기). before 가 있으면 그 탭 앞에
    func move(_ id: String, to gi: Int, before: String? = nil) {
        guard tabs.contains(where: { $0.id == id }), groups.indices.contains(gi) else { return }
        let keep = groups[gi].id
        for i in groups.indices { groups[i].tabs.removeAll { $0 == id } }
        for i in windows.indices { windows[i].tabs.removeAll { $0 == id } }
        focusedWin = nil
        guard let to = groups.firstIndex(where: { $0.id == keep }) else { return }
        let at = before.flatMap { groups[to].tabs.firstIndex(of: $0) } ?? groups[to].tabs.count
        groups[to].tabs.insert(id, at: at)
        groups[to].active = id
        focused = to
        tidy()
        focused = groups.firstIndex { $0.id == keep } ?? 0
        save()
    }

    /// 칸 하나로 합치기
    func joinAll() {
        let all = groups.flatMap(\.tabs) + windows.flatMap(\.tabs)
        let act = active
        windows = []
        focusedWin = nil
        groups = [TabGroupModel(tabs: all, active: act)]
        focused = 0
        tidy()
        save()
    }

    /// device: 그 세션이 도는 Mac (방금 다른 Mac 에 띄워 아직 목록에 없는 세션도 그 Mac 의 탭으로)
    func openSession(_ sid: String, title: String? = nil, side: Bool = false, device: String? = nil) {
        store?.markSeen([sid])
        let name = title ?? store?.session(sid)?.label ?? String(sid.prefix(8))
        put(WTab(id: "session:\(sid)", kind: .session(sid), title: name, device: device ?? store?.session(sid)?.device), side: side)
    }

    /// 세션 탭이 어느 Mac 의 것인지 적어 둔다 (예전에 연 탭은 기기를 모른다: 목록에서 찾으면 그때)
    func noteDevice(_ sid: String) {
        guard let d = store?.session(sid)?.device, let i = tabs.firstIndex(where: { $0.id == "session:\(sid)" }), tabs[i].device != d else { return }
        tabs[i].device = d
        save()
    }

    /// 앱 터미널로 옮기는 중인 세션들 (그동안 탭에는 "이어 여는 중")
    @Published var resuming: Set<String> = []

    /// 설정 창 열기 (Root 가 채운다: SwiftUI 의 openWindow)
    var openSettings: ((SetPane?) -> Void)?

    func openWeb(_ hash: String, side: Bool = false) {
        // 설정은 탭이 아니라 따로 뜨는 창
        if hash == "#settings", let o = openSettings { o(nil); return }
        let k = webKey(hash)
        if let i = tabs.firstIndex(where: { $0.id == k.id }), case .web(let old) = tabs[i].kind, old != hash {
            tabs[i].kind = .web(hash)
            // 이미 열린 화면이면 다시 읽지 않고 그 안에서 주소만 바꾼다 (프리셋 화면의 #presets-sub-… 같은 동작도 그대로 받는다)
            if let w = webs[k.id] { w.view.evaluateJavaScript("location.hash = \(Self.jsString(hash))") }
        }
        put(WTab(id: k.id, kind: .web(hash), title: k.title), side: side)
    }

    static func jsString(_ s: String) -> String {
        let d = (try? JSONSerialization.data(withJSONObject: [s])) ?? Data("[\"\"]".utf8)
        return String(String(decoding: d, as: UTF8.self).dropFirst().dropLast())
    }

    /// 이 프리셋으로 새 세션 창 (프리셋을 골라 둔 채로)
    func newSession(preset id: String?) {
        if let id { UserDefaults.standard.set(id, forKey: "hf.preset") }
        newSession = true
    }

    /// 프리셋 지우기 (묻고)
    func deletePreset(_ p: Preset) {
        let a = NSAlert()
        a.messageText = "프리셋을 지울까요?"
        a.informativeText = "\"\(p.name)\" 프리셋을 지워요. 이 프리셋으로 만든 세션·Job 은 그대로예요. 다른 구성이 이 프리셋을 따르고 있으면 그 줄은 지금 값의 사본으로 바뀌어 남아요."
        a.addButton(withTitle: "지우기").hasDestructiveAction = true
        a.addButton(withTitle: "취소")
        guard a.runModal() == .alertFirstButtonReturn else { return }
        Task { _ = try? await Server.shared.post("/api/preset/delete", ["id": p.id, "detach": true]); await store?.loadPresets() }
    }

    /// worktree 세션 끝내기: 원래 폴더에 넣기(묻고) · 브랜치로 남기기 · 버리기(묻고). 결과는 머리줄 알림 글로
    func workspaceAct(_ s: Session, _ action: String) {
        let origin = (s.workspace?.origin ?? "원래 폴더").replacingOccurrences(of: NSHomeDirectory(), with: "~")
        if action != "keep" {
            let a = NSAlert()
            if action == "merge" {
                a.messageText = "바뀐 내용을 원래 폴더에 넣을까요?"
                a.informativeText = "\(origin) 에 그대로 적용해요 (커밋은 하지 않아요). 그사이 원래 폴더에서 같은 곳이 바뀌었으면 아무것도 넣지 않고 알려 줘요."
                a.addButton(withTitle: "넣기")
            } else {
                a.messageText = "worktree 를 버릴까요?"
                a.informativeText = "이 세션을 닫고 worktree 를 지워요. 원래 폴더는 그대로예요. 남기고 싶은 게 있으면 먼저 브랜치로 남겨요."
                a.addButton(withTitle: "버리기").hasDestructiveAction = true
            }
            a.addButton(withTitle: "취소")
            guard a.runModal() == .alertFirstButtonReturn else { return }
        }
        let sid = s.sid
        Task {
            do {
                let r = try await Server.shared.post("/api/session/workspace", ["sid": sid, "action": action], timeout: 60, device: s.device)
                let files = (r["files"] as? [Any])?.count ?? 0
                headLink(sid).flash(action == "merge" ? (files > 0 ? "원래 폴더에 넣었어요 (\(files)개 파일, 커밋은 안 했어요)" : "넣을 바뀐 것이 없어요")
                    : action == "keep" ? "브랜치로 남겼어요: \(r["branch"] as? String ?? "")" : "worktree 를 버렸어요")
                await store?.fast()
            } catch {
                headLink(sid).flash(error.localizedDescription)
            }
        }
    }

    /// 밖의 터미널(또는 뒤에서) 도는 세션을 앱 터미널로 옮긴다: 묻고 → 그 claude 를 끝내고 같은 세션을 앱 터미널에서 이어 엶 → 그 탭으로
    func moveIn(_ s: Session) {
        let a = NSAlert()
        a.messageText = "이 세션을 앱으로 옮길까요?"
        let busy = s.group == "work" || s.group == "wait"
        a.informativeText = "\(s.app ?? "다른 터미널")에서 도는 Claude Code 를 끝내고, 같은 세션을 앱 터미널에서 이어 열어요. 대화는 그대로 이어져요."
            + (busy ? "\n지금 일하는 중(또는 답을 기다리는 중)이라 하던 일은 멈춰요." : "")
            + (s.kind == "background" ? "" : "\n\(s.app ?? "그 터미널") 창은 셸로 돌아가요. 창은 직접 닫아 주세요.")
        a.addButton(withTitle: "옮기기")
        a.addButton(withTitle: "취소")
        guard a.runModal() == .alertFirstButtonReturn else { return }
        let sid = s.sid
        let title = s.label
        openSession(sid, title: title)
        resuming.insert(sid)
        Task {
            defer { resuming.remove(sid) }
            do {
                try await Server.shared.post("/api/session/move", ["sid": sid], timeout: 40, device: s.device)
                for _ in 0..<30 {
                    await store?.fast()
                    if let x = store?.session(sid), x.isLive, x.term != nil { return }
                    try? await Task.sleep(nanoseconds: 500_000_000)
                }
            } catch {
                headLink(sid).flash("앱으로 옮기지 못했어요: \(error.localizedDescription)")
            }
        }
    }

    /// 웹 화면이 알려 준 주소를 탭으로
    func open(_ hash: String) {
        if let r = hash.range(of: "[0-9a-f-]{36}$", options: .regularExpression), hash.hasPrefix("#session") { openSession(String(hash[r])) } else { openWeb(hash) }
    }

    /// 탭 안 편집 화면(그래프 편집기·Job 편집·프리셋)의 모델: 화면이 다시 만들어져도(오래 안 봐 내려놓음·칸 나누기·새 창으로)
    /// 고치던 내용이 남게 탭 id 로 들고 있다가 탭을 닫을 때 놓는다
    private var editors: [String: AnyObject] = [:]
    func editor<M: AnyObject>(_ tabId: String, _ make: () -> M) -> M {
        if let m = editors[tabId] as? M { return m }
        let m = make()
        editors[tabId] = m
        return m
    }
    /// 그 탭에 저장하지 않은 고친 내용이 있나
    func unsaved(_ id: String) -> Bool { (editors[id] as? TabEditor)?.unsaved ?? false }
    /// 저장하지 않은 편집 탭들의 이름 (앱을 끌 때 묻는다)
    var unsavedNames: [String] { tabs.compactMap { t in (editors[t.id] as? TabEditor).flatMap { $0.unsaved ? $0.unsavedName : nil } } }

    /// 저장하지 않은 고친 내용을 버릴지 묻는다 (quitting: 앱을 끌 때)
    static func askDiscard(_ names: [String], quitting: Bool = false) -> Bool {
        let a = NSAlert()
        a.messageText = quitting ? "저장하지 않고 끌까요?" : "저장하지 않고 닫을까요?"
        a.informativeText = "\(names.joined(separator: ", ")) 의 고친 내용이 저장되지 않았어요. \(quitting ? "앱을 끄면" : "닫으면") 버려요."
        a.addButton(withTitle: quitting ? "버리고 끄기" : "버리고 닫기").hasDestructiveAction = true
        a.addButton(withTitle: "취소")
        return a.runModal() == .alertFirstButtonReturn
    }

    /// 탭 닫기 (저장하지 않은 고친 내용이 있으면 묻는다) → 닫았나
    @discardableResult
    func close(_ id: String) -> Bool {
        guard let i = tabs.firstIndex(where: { $0.id == id }) else { return false }
        if let e = editors[id] as? TabEditor, e.unsaved, !Self.askDiscard([e.unsavedName]) { return false }
        editors[id] = nil
        let t = tabs.remove(at: i)
        if case .session(let sid) = t.kind { terms[sid]?.close(); terms[sid] = nil; heads[sid] = nil }
        webs[t.id] = nil
        webs["\(t.id)#body"] = nil
        if case .session(let sid) = t.kind { convs[sid]?.close(); convs[sid] = nil }
        hiddenSince[t.id] = nil
        unloaded.remove(t.id)
        if let wi = win(of: id) {
            let w = windows[wi]
            let j = w.tabs.firstIndex(of: id) ?? 0
            windows[wi].tabs.remove(at: j)
            if w.active == id, !windows[wi].tabs.isEmpty { windows[wi].active = windows[wi].tabs[max(0, min(j, windows[wi].tabs.count - 1))] }
        }
        if let gi = group(of: id) {
            let g = groups[gi]
            let j = g.tabs.firstIndex(of: id) ?? 0
            groups[gi].tabs.remove(at: j)
            if g.active == id { groups[gi].active = groups[gi].tabs.isEmpty ? nil : groups[gi].tabs[max(0, min(j, groups[gi].tabs.count - 1))] }
            if groups[gi].tabs.isEmpty && groups.count > 1 {
                groups.remove(at: gi)
                focused = min(gi > 0 ? gi - 1 : 0, groups.count - 1)
            }
        }
        tidy()
        save()
        return true
    }

    func closeActive() { if let a = active { close(a) } }

    var mainTabs: [WTab] {
        if let w = focusedWin, let win = windows.first(where: { $0.id == w }) { return win.tabs.compactMap { id in tabs.first { $0.id == id } } }
        return groups.indices.contains(focused) ? groups[focused].tabs.compactMap { id in tabs.first { $0.id == id } } : []
    }
    func step(_ n: Int) {
        let list = mainTabs
        guard !list.isEmpty else { return }
        let i = list.firstIndex { $0.id == active } ?? 0
        active = list[(i + n + list.count) % list.count].id
        save()
    }
    func goTab(_ n: Int) {
        let list = mainTabs
        guard !list.isEmpty else { return }
        if let t = (n == 9 ? list.last : (n - 1 < list.count ? list[n - 1] : nil)) { active = t.id }
        save()
    }
    /// 이웃 칸으로 초점
    func focusGroup(_ d: Int) {
        guard groups.count > 1 else { return }
        focused = (focused + d + groups.count) % groups.count
        save()
    }
    /// 고른 탭을 오른쪽(또는 아래) 칸으로 나누기
    func splitActive(down: Bool = false) { if let a = active, groups[focused].tabs.count > 1 || groups.count == 1 { split(a, from: focused, down: down) } }

    func tab(_ id: String) -> WTab? { tabs.first { $0.id == id } }
    /// 칸마다 보이고 있는 세션 탭의 세션
    var visibleSessionIds: [String] { (groups + windows).compactMap { g in g.active.flatMap { $0.hasPrefix("session:") ? String($0.dropFirst(8)) : nil } } }

    // ── 따로 띄운 창 ──

    /// 탭을 따로 띄운 창으로 (그 창의 탭 줄에 끌어 놓기). before 가 있으면 그 탭 앞에
    func moveToWindow(_ id: String, _ w: String, before: String? = nil) {
        guard tabs.contains(where: { $0.id == id }), windows.contains(where: { $0.id == w }) else { return }
        for i in groups.indices { groups[i].tabs.removeAll { $0 == id } }
        for i in windows.indices { windows[i].tabs.removeAll { $0 == id } }
        guard let wi = windows.firstIndex(where: { $0.id == w }) else { return }
        let at = before.flatMap { windows[wi].tabs.firstIndex(of: $0) } ?? windows[wi].tabs.count
        windows[wi].tabs.insert(id, at: at)
        windows[wi].active = id
        focusedWin = w
        tidy()
        save()
    }

    /// 탭을 새 창으로 (창 밖 빈 곳에 놓은 자리 p, 화면 좌표). 따로 띄운 창의 하나뿐인 탭이면 그 창만 옮긴다
    func detach(_ id: String, at p: NSPoint) {
        guard tabs.contains(where: { $0.id == id }) else { return }
        if let w = windows.first(where: { $0.tabs == [id] }), let n = winNumbers[w.id], let nsw = NSApp.windows.first(where: { $0.windowNumber == n }) {
            place(nsw, at: p)
            return
        }
        for i in groups.indices { groups[i].tabs.removeAll { $0 == id } }
        for i in windows.indices { windows[i].tabs.removeAll { $0 == id } }
        let g = TabGroupModel(tabs: [id], active: id)
        windows.append(g)
        focusedWin = g.id
        winAt[g.id] = p
        tidy()
        save()
        openTabWindow?(g.id)
    }

    /// 따로 띄운 창을 닫으면: 그 창의 탭들을 작업대의 초점 칸으로 돌려놓는다 (탭이 닫히지 않는다)
    func dock(_ w: String) {
        winNumbers[w] = nil
        winAt[w] = nil
        guard let wi = windows.firstIndex(where: { $0.id == w }) else { return }
        let ts = windows[wi].tabs, act = windows[wi].active
        windows.remove(at: wi)
        if focusedWin == w { focusedWin = nil }
        if groups.indices.contains(focused) {
            groups[focused].tabs += ts.filter { !groups[focused].tabs.contains($0) }
            if let a = act { groups[focused].active = a }
        }
        tidy()
        save()
    }

    /// 탭을 끌기 시작함: 마우스를 뗄 때 이 앱의 창 밖이면 그 탭을 새 창으로 (탭 줄에 놓은 것은 놓은 곳이 처리)
    /// 끄는 동안은 이벤트 추적 모드라 타이머를 common 모드로 돌린다
    func dragStarted(_ id: String) {
        dragging = id
        dragWatch?.invalidate()
        let t = Timer(timeInterval: 0.05, repeats: true) { [weak self] _ in MainActor.assumeIsolated { self?.dragTick() } }
        RunLoop.main.add(t, forMode: .common)
        dragWatch = t
    }
    private func dragTick() {
        guard let id = dragging else { dragWatch?.invalidate(); dragWatch = nil; return }
        if NSEvent.pressedMouseButtons & 1 != 0 { return }
        dragWatch?.invalidate()
        dragWatch = nil
        dragging = nil
        let p = NSEvent.mouseLocation
        // 이 앱의 창(작업대·따로 띄운 창·설정) 안이면 그대로. 보이지 않게 떠 있는 도우미 창은 세지 않는다
        if NSApp.windows.contains(where: { $0.isVisible && $0.canBecomeMain && $0.frame.contains(p) }) { return }
        detach(id, at: p)
    }
    /// 탭 안을 눌렀을 때 그 탭의 칸으로 초점
    func focusTab(_ id: String) { if let gi = group(of: id), gi != focused { focused = gi; save() } }

    func termLink(_ sid: String, term: String) -> TermLink {
        // 같은 터미널·같은 Mac 이면 그대로 (세션 목록을 늦게 읽어 처음에 어느 Mac 인지 몰랐으면 새로 잇는다)
        let dev = store?.session(sid)?.device
        if let t = terms[sid], t.termId == term, t.device == dev { return t }
        terms[sid]?.close()
        let t = TermLink(termId: term, device: dev)
        t.onFocus = { [weak self] in self?.focusTab("session:\(sid)") }
        terms[sid] = t
        return t
    }

    /// 다시 잇기: 터미널을 새로 만들어 지난 출력부터 다시 받는다
    func reconnect(_ sid: String) {
        terms[sid]?.close()
        terms[sid] = nil
        objectWillChange.send()
    }

    // ── 테마 ──
    /// 처음(고른 적 없을 때)은 어둡게
    static let themes: [(String, String)] = [("dark", "어둡게"), ("light", "밝게"), ("", "시스템")]
    var themeName: String { Self.themes.first { $0.0 == theme }?.1 ?? "시스템" }
    func setTheme(_ t: String) {
        theme = t
        prefs.set(t, forKey: "hf.theme")
        applyTheme()
    }
    func nextTheme() {
        let i = Self.themes.firstIndex { $0.0 == theme } ?? 0
        setTheme(Self.themes[(i + 1) % Self.themes.count].0)
    }
    /// 터미널 바탕이 밝은지 (터미널 색은 앱 모양과 따로 정한다: 설정 → 터미널 → 색)
    var termLight: Bool { TermLook.theme.light }
    /// 터미널 글자·색을 바꾼 뒤 열린 터미널(앱 터미널·대화 터미널)에 바로
    func applyTermLook() {
        let l = termLight
        for t in terms.values { t.relook() }
        for c in convs.values { c.setLight(l) }
    }

    func applyTheme() {
        NSApp.appearance = theme == "light" ? NSAppearance(named: .aqua) : theme == "dark" ? NSAppearance(named: .darkAqua) : nil
        for w in webs.values { w.setTheme(theme) }
        for w in heads.values { w.setTheme(theme) }
    }

    /// 시험: 지금 탭의 웹 화면 (그림으로 찍기)
    var activeWebView: WKWebView? { active.flatMap { webs[$0]?.view } }

    /// 시험: 지금 탭의 웹 화면에서 JS 실행
    func runJS(_ js: String) {
        guard let a = active else { return }
        if a.hasPrefix("session:"), let h = heads[String(a.dropFirst(8))] { h.view.evaluateJavaScript(js) } else { webs[a]?.view.evaluateJavaScript(js) }
    }

    /// 세션 머리줄 아래에 알림 글 (그 세션 탭이 열려 있으면)
    func flashHead(_ sid: String, _ t: String) { heads[sid]?.flash(t) }

    /// 안 보이는 탭 (그 탭의 웹 화면은 새로 고침을 멈춤)
    private var hiddenTabs: Set<String> = []
    /// 안 보이게 된 때 (탭 id → 그때)
    private var hiddenSince: [String: Date] = [:]
    /// 웹 화면을 내려놓은 탭: 그 탭 화면은 빈칸이고, 다시 보면 새로 연다
    @Published var unloaded: Set<String> = []
    private var reaper: Timer?
    /// 이만큼 안 본 탭은 웹 화면을 내려놓는다 (시험: HF_UNLOAD_SECS)
    private let unloadAfter: TimeInterval = Double(ProcessInfo.processInfo.environment["HF_UNLOAD_SECS"] ?? "") ?? 600
    /// 안 보이는 탭인가 (네이티브 화면도 숨어 있으면 새로 읽지 않게)
    func isHidden(_ id: String) -> Bool { hiddenTabs.contains(id) }

    /// 탭이 보이는지 알린다: 안 보이는 탭의 웹 화면(머리줄·대화 글·웹 탭)은 2초 새로 고침을 멈춘다
    func setActive(_ t: WTab, _ on: Bool) {
        if on {
            hiddenTabs.remove(t.id)
            hiddenSince[t.id] = nil
            // 내려놓았던 탭을 다시 보면 새로 연다 (화면을 그리는 중에 바꾸지 않게 다음 차례에)
            if unloaded.contains(t.id) {
                if ProcessInfo.processInfo.environment["HF_DEBUG"] != nil { FileHandle.standardError.write("reload \(t.id)\n".data(using: .utf8)!) }
                DispatchQueue.main.async { self.unloaded.remove(t.id) }
            }
        } else {
            hiddenTabs.insert(t.id)
            if hiddenSince[t.id] == nil { hiddenSince[t.id] = Date() }
        }
        startReaper()
        var links = [webs[t.id], webs["\(t.id)#body"]]
        if case .session(let sid) = t.kind { links.append(heads[sid]) }
        for w in links.compactMap({ $0 }) where w.paused == on { w.paused = !on }
    }

    private func startReaper() {
        guard reaper == nil else { return }
        reaper = Timer.scheduledTimer(withTimeInterval: min(60, max(1, unloadAfter / 3)), repeats: true) { [weak self] _ in
            MainActor.assumeIsolated { self?.reapHidden() }
        }
    }

    /// 오래 안 본 탭의 웹 화면(세션 머리줄·대화 글·웹 탭)을 내려놓는다: WebKit 프로세스 하나가 60MB 쯤이라, 탭을 많이 열어 두면 쌓인다.
    /// 터미널(TermLink)은 그대로 둔다 (다시 열 때 지난 출력을 다시 받지 않게)
    private func reapHidden() {
        let now = Date()
        for (id, since) in hiddenSince where now.timeIntervalSince(since) >= unloadAfter && !unloaded.contains(id) {
            guard tabs.contains(where: { $0.id == id }) else { hiddenSince[id] = nil; continue }
            // 저장하지 않은 고친 내용이 있는 탭은 내려놓지 않는다
            if unsaved(id) { continue }
            // 먼저 탭 화면을 빈칸으로 바꾸고, 화면이 정리된 뒤(1초) 웹 화면을 놓는다
            // (바로 놓으면 사라지기 직전에 한 번 더 그려지는 화면이 머리줄을 새로 만들어 붙잡는다)
            unloaded.insert(id)
            DispatchQueue.main.asyncAfter(deadline: .now() + 1) { [weak self] in self?.dropLinks(id) }
            if ProcessInfo.processInfo.environment["HF_DEBUG"] != nil { FileHandle.standardError.write("unload \(id)\n".data(using: .utf8)!) }
        }
    }

    /// 내려놓은 탭의 웹 화면을 놓는다 (그사이 다시 열었으면 그대로)
    private func dropLinks(_ id: String) {
        guard unloaded.contains(id), let t = tabs.first(where: { $0.id == id }) else { return }
        webs[t.id] = nil
        webs["\(t.id)#body"] = nil
        if case .session(let sid) = t.kind {
            heads[sid] = nil
            convs[sid]?.close()
            convs[sid] = nil
        }
    }

    func headLink(_ sid: String) -> WebLink {
        if let w = heads[sid] { return w }
        let dev = store?.session(sid)?.device
        let w = WebLink(hash: "#session-\(sid)", theme: theme, head: true, device: dev)
        w.paused = hiddenTabs.contains("session:\(sid)")
        w.onOpen = { [weak self] to in self?.open(tagDevice(to, dev)) }
        w.onFocus = { [weak self] in self?.focusTab("session:\(sid)") }
        // 이 Mac 의 Claude Code 세션에 도우미를 붙이면: [도우미 알림] 훅이 꺼져 있을 때 켤지 한 번 묻는다
        w.onLinksGrew = { [weak self, weak w] in
            // (시험 HF_HOOK_NUDGE 때는 에이전트를 가리지 않는다 — 시험 기록에는 Claude 세션이 없어서)
            guard dev == nil, ProcessInfo.processInfo.environment["HF_HOOK_NUDGE"] != nil || (self?.store?.session(sid)?.agent ?? "claude") == "claude" else { return }
            Task { await HookNudge.maybeAsk(w) }
        }
        heads[sid] = w
        return w
    }

    /// 앱 밖에서 만든 세션·끝난 세션: 웹 본문(?feed)이 대화를 Claude Code 모양의 글로 만들어 넘긴다 (보이지 않게 둔다)
    func feedLink(_ tab: WTab, sid: String) -> WebLink { webLink(tab, hash: "#session-\(sid)", key: "\(tab.id)#body", body: true, feed: true, device: store?.session(sid)?.device) }

    /// 대화 터미널: 앱 세션과 같은 Ghostty 뷰에 그 글을 그리고, 입력 줄의 말은 웹 본문의 보내기로
    var convs: [String: ConvLink] = [:]
    func convTerm(_ sid: String, feed: WebLink) -> ConvLink {
        if let c = convs[sid] { return c }
        let c = ConvLink(light: termLight)
        c.onFocus = { [weak self] in self?.focusTab("session:\(sid)") }
        c.onLayout = { [weak feed] cols, light in feed?.view.evaluateJavaScript("window.hfFeed && window.hfFeed(\(cols), \(light))") }
        c.onSend = { [weak feed] t in feed?.view.evaluateJavaScript("window.hfSay && window.hfSay(\(WB.jsString(t)))") }
        feed.onScreen = { [weak c, weak feed, weak self] text, cols in
            guard let c else { return }
            // 웹이 다른 폭으로 만든 글이면 이 폭으로 다시 만들어 달라고 한다
            if c.cols > 0, cols != c.cols { feed?.view.evaluateJavaScript("window.hfFeed && window.hfFeed(\(c.cols), \(self?.termLight ?? false))"); return }
            c.setScreen(text)
        }
        feed.onToast = { [weak self] t in self?.headLink(sid).flash(t) }
        convs[sid] = c
        return c
    }
    /// 대화 터미널 입력 줄 아래 안내
    func convHint(_ s: Session?) -> String {
        guard let s else { return "" }
        // 앱 세션(앱이 붙잡고 돌리는 Claude Code·Codex 도우미): 보낸 말은 바로 그 대화로
        if s.isLive, s.kind == "app" { return "앱 세션 · 보낸 말은 바로 이 대화로 가요" }
        if s.isLive { return "\(s.app ?? "다른 터미널")에서 도는 세션 · 보낸 말은 그 세션에 메시지로 가요" }
        if s.agent == "codex" { return "끝난 Codex 세션 · 이어 열기는 아직 안 돼요" }
        return "끝난 세션 · 말을 보내면 앱 터미널에서 같은 세션으로 이어 열려요"
    }

    func webLink(_ tab: WTab, hash: String, key: String? = nil, body: Bool = false, feed: Bool = false, device: String? = nil) -> WebLink {
        if let w = webs[key ?? tab.id] { return w }
        let w = WebLink(hash: hash, theme: theme, body: body, feed: feed, device: device)
        w.paused = hiddenTabs.contains(tab.id)
        let tid = tab.id
        w.onFocus = { [weak self] in self?.focusTab(tid) }
        w.onNewSession = { [weak self] id in self?.newSession(preset: id) }
        w.onClose = { [weak self] in DispatchQueue.main.async { self?.close(tid) } }
        w.onOpen = { [weak self] to in
            if ProcessInfo.processInfo.environment["HF_DEBUG"] != nil { FileHandle.standardError.write("web open \(to) from \(tab.id)\n".data(using: .utf8)!) }
            self?.open(tagDevice(to, device))
        }
        webs[key ?? tab.id] = w
        return w
    }
}

// ── 색 ──

extension Color {
    static let agClaude = Color(red: 0.85, green: 0.47, blue: 0.34)
    static let agCodex = Color(red: 0.06, green: 0.64, blue: 0.50)
    static let agAgy = Color(red: 0.26, green: 0.52, blue: 0.96)
    static let hfOrange = Color(red: 1, green: 0.31, blue: 0)
    static func agent(_ a: String?) -> Color {
        switch a { case "codex": return .agCodex; case "agy": return .agAgy; case "shell": return .gray; default: return .agClaude }
    }
}

// ── 아이콘: "hf.github" 는 GitHub 화면 머리의 가지 그림(ui/index.html band-ic SVG, 24 칸 기준)을 직접 그리고, 나머지 이름은 SF Symbols ──

struct HFGlyph: Shape {
    let name: String
    func path(in r: CGRect) -> Path {
        var p = Path()
        func pt(_ x: CGFloat, _ y: CGFloat) -> CGPoint { CGPoint(x: x, y: y) }
        switch name {
        case "hf.github":
            for (x, y) in [(6.0, 5.0), (6, 19), (18, 8)] { p.addEllipse(in: CGRect(x: x - 2, y: y - 2, width: 4, height: 4)) }
            p.move(to: pt(6, 7)); p.addLine(to: pt(6, 17))
            p.move(to: pt(18, 10)); p.addCurve(to: pt(8, 17), control1: pt(18, 14), control2: pt(12, 13))
        default: break
        }
        let k = min(r.width, r.height) / 24
        return p.applying(CGAffineTransform(translationX: r.minX + (r.width - 24 * k) / 2, y: r.minY + (r.height - 24 * k) / 2).scaledBy(x: k, y: k))
    }
}

/// 아이콘 하나: hf.* 는 웹과 같은 선 그림, 아니면 SF Symbol. size 는 글자 크기 기준
struct HFIcon: View {
    let name: String
    var size: CGFloat = 13
    var body: some View {
        if name.hasPrefix("hf.") {
            // SF Symbol 과 눈대중 크기를 맞춘다 (선 굵기는 웹의 1.9/24)
            let box = size * 1.18
            HFGlyph(name: name).stroke(style: StrokeStyle(lineWidth: max(1, box * 1.9 / 24), lineCap: .round, lineJoin: .round)).frame(width: box, height: box)
        } else {
            Image(systemName: name).font(.system(size: size))
        }
    }
}

// ── 전체 ──

struct Workbench: View {
    @EnvironmentObject var store: Store
    @EnvironmentObject var wb: WB

    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 0) {
                ActivityBar()
                if wb.showExplorer {
                    Explorer().frame(width: wb.explorerWidth)
                    Sash(axis: .vertical, value: $wb.explorerWidth, range: 180...560, defaultValue: 260, grows: 1) { wb.save() }
                }
                VStack(spacing: 0) {
                    EditorArea()
                    if wb.showPanel {
                        Sash(axis: .horizontal, value: $wb.panelHeight, range: 90...640, defaultValue: 200, grows: -1) { wb.save() }
                        BottomPanel().frame(height: wb.panelHeight)
                    } else {
                        // 접었을 때도 그 자리에 머리줄만 남긴다: 누르면 다시 편다
                        FoldedPanelBar()
                    }
                }
                .frame(minWidth: 420)
            }
            StatusBar()
        }
        .overlay { if wb.palette { PaletteView() } }
        .sheet(isPresented: $wb.newSession) { NewSessionSheet().environmentObject(store).environmentObject(wb) }
        .sheet(item: $wb.remoteHelperFor) { t in RemoteHelperSheet(sid: t.id).environmentObject(store).environmentObject(wb) }
    }
}

// ── 창 끌기: 제목 줄을 숨겼으니 탭 줄·탐색 머리의 빈 곳을 끌면 창이 움직이고, 두 번 누르면 창 크기 키우기 ──

final class DragView: NSView {
    override var mouseDownCanMoveWindow: Bool { true }
    override func mouseDown(with e: NSEvent) {
        if e.clickCount == 2 { window?.performZoom(nil) } else { window?.performDrag(with: e) }
    }
}
struct WindowDragArea: NSViewRepresentable {
    func makeNSView(context: Context) -> NSView { DragView() }
    func updateNSView(_ v: NSView, context: Context) {}
}

/// 창 왼쪽 위의 신호등 단추 자리
let titleInset: CGFloat = 30

// ── 칸 경계: 끌어서 크기 바꾸기, 두 번 누르면 처음 크기 ──

struct Sash: View {
    enum Axis { case vertical, horizontal }
    let axis: Axis
    @Binding var value: CGFloat
    let range: ClosedRange<CGFloat>
    let defaultValue: CGFloat
    /// 끄는 쪽과 값이 커지는 쪽: 1 = 오른쪽·아래로 끌면 커짐, -1 = 반대
    let grows: CGFloat
    var done: () -> Void
    @GestureState private var start: CGFloat? = nil

    var body: some View {
        let vertical = axis == .vertical
        ZStack {
            Rectangle().fill(Color(nsColor: .windowBackgroundColor))
            Rectangle().fill(Color(nsColor: .separatorColor)).frame(width: vertical ? 1 : nil, height: vertical ? nil : 1)
        }
        .frame(width: vertical ? 5 : nil, height: vertical ? nil : 5)
        .contentShape(Rectangle())
        .onHover { inside in if inside { (vertical ? NSCursor.resizeLeftRight : NSCursor.resizeUpDown).push() } else { NSCursor.pop() } }
        .gesture(
            DragGesture(minimumDistance: 1, coordinateSpace: .global)
                .updating($start) { _, st, _ in if st == nil { st = value } }
                .onChanged { g in
                    let base = start ?? value
                    let d = (vertical ? g.translation.width : g.translation.height) * grows
                    value = min(range.upperBound, max(range.lowerBound, base + d))
                }
                .onEnded { _ in done() }
        )
        .onTapGesture(count: 2) { value = defaultValue; done() }
        .help("끌어서 크기 바꾸기 · 두 번 누르면 처음 크기")
    }
}

// ── 아이콘 줄 ──

struct ActivityBar: View {
    @EnvironmentObject var wb: WB
    var body: some View {
        VStack(spacing: 4) {
            item("square.grid.2x2", "현황", on: wb.active == "web:live") { wb.openWeb("#live") }
            item("checklist", "Tasks", on: wb.active == "web:tasks") { wb.openWeb("#tasks") }
            item("terminal", "Sessions", on: wb.active?.hasPrefix("session:") == true) {
                if let s = wb.tabs.last(where: { $0.id.hasPrefix("session:") }) { wb.active = s.id } else { wb.newSession = true }
            }
            item("point.3.connected.trianglepath.dotted", "Workflows", on: wb.active?.hasPrefix("web:#flow") == true || wb.active?.hasPrefix("web:#wf") == true) { wb.openWeb("#flows") }
            item("folder", "Projects", on: wb.active?.hasPrefix("web:para") == true || wb.active?.hasPrefix("web:#para") == true) { wb.openWeb("#para") }
            item("hf.github", "GitHub", on: wb.active == "web:github") { wb.openWeb("#github") }
            Spacer()
            item("puzzlepiece.extension", "확장", on: wb.active == "web:extensions") { wb.openWeb("#extensions") }
            item("sidebar.left", "탐색", on: false) { withAnimation(.easeOut(duration: 0.15)) { wb.showExplorer.toggle() }; wb.save() }
            item("gearshape", "설정", on: false) { wb.openWeb("#settings") }
        }
        .padding(.top, titleInset + 4).padding(.bottom, 8)
        .frame(width: 64)
        .background(ZStack(alignment: .top) { Color(red: 0.08, green: 0.08, blue: 0.09); WindowDragArea().frame(height: titleInset) })
    }

    func item(_ icon: String, _ label: String, on: Bool, _ run: @escaping () -> Void) -> some View {
        Button(action: run) {
            VStack(spacing: 3) {
                HFIcon(name: icon, size: 17).frame(height: 20)
                Text(label).font(.system(size: 10))
            }
            .frame(width: 56, height: 48)
            .foregroundStyle(on ? Color.white : Color(white: 0.66))
            .background(on ? Color.white.opacity(0.11) : Color.clear, in: RoundedRectangle(cornerRadius: 9))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .help(label)
    }
}

// ── 탐색 ──

struct Explorer: View {
    @EnvironmentObject var store: Store
    @EnvironmentObject var wb: WB

    var body: some View {
        VStack(spacing: 0) {
            HStack {
                Text("탐색").font(.system(size: 12, weight: .bold)).foregroundStyle(.secondary)
                Spacer()
                Button { wb.openWeb("#presets") } label: { Label("프리셋", systemImage: "square.stack.3d.up") }
                    .controlSize(.small).help("프리셋 — 하위 프리셋까지 나무로 만들고 고쳐요")
                Button { wb.newSession = true } label: { Label("새 세션", systemImage: "plus") }
                    .controlSize(.small).help("새 세션 (⌘N)")
            }
            .padding(.horizontal, 12).frame(height: 38)
            .background(WindowDragArea())
            ScrollView {
                VStack(alignment: .leading, spacing: 1) {
                    section("열린 세션", count: store.liveTree().count + store.peers.reduce(0) { $0 + store.liveTree(device: $1.id).count }, toggle: $wb.showLive)
                    if wb.showLive {
                        ForEach(store.liveTree(), id: \.0.sid) { pair in sessionRow(pair.0, depth: pair.1) }
                        // 다른 Mac 의 열린 세션 (그 Mac 이름 표)
                        ForEach(store.peers) { p in
                            ForEach(store.liveTree(device: p.id), id: \.0.sid) { pair in sessionRow(pair.0, depth: pair.1) }
                        }
                    }
                    section("최근 끝난 세션", count: closed.count, toggle: $wb.showClosed)
                    if wb.showClosed { ForEach(closed) { s in sessionRow(s, depth: 0) } }
                    let remoteProjects = store.peers.flatMap { (store.remoteProjects[$0.id] ?? []).filter { !$0.archived } }
                    section("프로젝트", count: store.projects.filter { !$0.archived }.count + remoteProjects.count, toggle: $wb.showProjects)
                    if wb.showProjects {
                        ForEach(store.projects.filter { !$0.archived }) { p in
                            row(icon: "folder", color: .secondary, title: p.name, meta: nil, on: wb.active == "web:#para-\(p.id)") { wb.openWeb("#para-\(p.id)") }
                                .contextMenu { Button("오른쪽에 나란히 열기") { wb.openWeb("#para-\(p.id)", side: true) } }
                        }
                        // 다른 Mac 의 프로젝트
                        ForEach(remoteProjects, id: \.self) { p in
                            let h = "#para-\(p.id)@\(p.device ?? "")"
                            row(icon: "folder", color: .secondary, title: p.name, meta: nil, on: wb.active == webKey(h).id, remote: store.peerName(p.device)) { wb.openWeb(h) }
                                .contextMenu { Button("오른쪽에 나란히 열기") { wb.openWeb(h, side: true) } }
                        }
                    }
                    section("프리셋", count: store.presets.count, toggle: $wb.showPresets)
                    if wb.showPresets {
                        ForEach(presetTree(store.presets), id: \.key) { item in presetRow(item.preset, depth: item.depth, root: item.root, key: item.key) }
                        if store.presets.isEmpty {
                            Button { wb.openWeb("#presets-new") } label: { Label("새 프리셋", systemImage: "plus").font(.system(size: 12)) }
                                .buttonStyle(.plain).foregroundStyle(.secondary).padding(.leading, 8).padding(.vertical, 4)
                        }
                    }
                }
                .padding(.horizontal, 8).padding(.bottom, 16)
                .frame(maxWidth: .infinity, minHeight: 300, alignment: .topLeading)
                .contentShape(Rectangle())
                // 빈 곳 우클릭
                .contextMenu {
                    Button("새 세션…") { wb.newSession = true }
                    Button("새 프리셋…") { wb.openWeb("#presets-new") }
                    Button("프리셋 보기") { wb.openWeb("#presets") }
                }
            }
        }
        .background(Color(nsColor: .controlBackgroundColor))
    }

    /// 프리셋 나무: 저장해 둔 구성마다 그 도우미 트리를 들여 쓴다 (4단계까지). root: 그 줄이 속한 구성
    func presetTree(_ list: [Preset]) -> [(key: String, preset: Preset, depth: Int, root: Preset)] {
        var out: [(key: String, preset: Preset, depth: Int, root: Preset)] = []
        func walk(_ root: Preset, _ p: Preset, _ path: [Int]) {
            out.append((key: "\(root.id)/\(path.map(String.init).joined(separator: "."))", preset: p, depth: path.count, root: root))
            guard path.count < 3 else { return }
            for (i, c) in (p.helpers ?? []).enumerated() { walk(root, c, path + [i]) }
        }
        for r in list { walk(r, r, []) }
        return out
    }

    func presetRow(_ p: Preset, depth: Int, root: Preset, key: String) -> some View {
        let meta = [depth > 0 ? "\(depth + 1)단계" : nil, depth > 0 ? p.life : nil].compactMap { $0 }.joined(separator: " · ")
        // 도우미 줄: 프리셋 화면(캔버스)에서 그 구성을 띄우고 그 줄을 고른다 ("구성id/자리" → "구성id:자리")
        let pick = "#presets-pick-\(key.replacingOccurrences(of: "/", with: ":"))"
        return row(icon: nil, color: Color.agent(p.agent), title: p.name, meta: meta.isEmpty ? nil : meta, on: false, depth: depth) { wb.openWeb(depth == 0 ? "#presets-edit-\(root.id)" : pick) }
            .contextMenu {
                Button("\(depth == 0 ? "이" : "\"\(root.name)\"") 구성으로 새 세션…") { wb.newSession(preset: root.id) }
                if depth == 0 { Button("도우미 더하기…") { wb.openWeb("#presets-sub-\(root.id)") } }
                Button(depth == 0 ? "고치기…" : "프리셋 화면에서 고치기…") { wb.openWeb(depth == 0 ? "#presets-edit-\(root.id)" : pick) }
                if depth == 0 { Divider(); Button("지우기…") { wb.deletePreset(root) } }
            }
            .help([p.name, depth > 0 ? "\"\(root.name)\" 구성의 도우미" : nil, p.helperCount > 0 ? "도우미 \(p.helperCount)개" : nil, depth == 0 ? "누르면 고치기 · 우클릭으로 도우미 더하기·새 세션" : "도우미는 프리셋 화면에서 고쳐요"].compactMap { $0 }.joined(separator: "\n"))
    }

    var closed: [Session] { Array(store.sessions.filter { !$0.isLive && $0.kind != "auto" }.prefix(12)) }

    /// 묶음 머리: 누르면 접고 편다 (toggle 이 있으면 단추)
    @ViewBuilder func section(_ title: String, count: Int, toggle: Binding<Bool>? = nil) -> some View {
        let head = HStack(spacing: 6) {
            if let toggle { Image(systemName: toggle.wrappedValue ? "chevron.down" : "chevron.right").font(.system(size: 9, weight: .semibold)).frame(width: 10) }
            Text(title).font(.system(size: 11.5, weight: .medium))
            Spacer()
            Text("\(count)").font(.system(size: 11)).padding(.horizontal, 6).background(Color.primary.opacity(0.06), in: Capsule())
        }
        .foregroundStyle(.secondary)
        .padding(.horizontal, 6).padding(.top, 10).padding(.bottom, 3)
        .contentShape(Rectangle())
        if let t = toggle {
            Button { t.wrappedValue.toggle(); wb.save() } label: { head }
                .buttonStyle(.plain)
                .help(t.wrappedValue ? "\(title) 접기" : "\(title) 펴기")
        } else {
            head
        }
    }

    func sessionRow(_ s: Session, depth: Int) -> some View {
        let meta: String? = s.helper_of.map { ($0.auto ?? false) ? "\($0.level ?? 2)단계 · \($0.role ?? "")" : "도우미 · \($0.role ?? "")" }
            ?? s.model_name ?? (s.agent == "shell" ? "터미널" : nil)
        return row(icon: nil, color: Color.agent(s.agent), title: s.label, meta: meta, on: wb.active == "session:\(s.sid)", depth: depth, state: s.isLive ? (s.waiting_on != nil ? "work" : s.group) : nil, dim: !s.isLive, remote: s.device.map { store.peerName($0) }) {
            wb.openSession(s.sid, title: s.label)
        }
        .contextMenu {
            Button("열기") { wb.openSession(s.sid, title: s.label) }
            Button("오른쪽에 나란히 열기") { wb.openSession(s.sid, title: s.label, side: true) }
            if s.isLive, s.term == nil, s.movable == true { Divider(); Button("앱으로 옮기기…") { wb.moveIn(s) } }
            if let cwd = s.cwd, s.device == nil { Button("Finder 에서 폴더 보기") { NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: cwd)]) } }
        }
        .help([s.label, s.cwd.map { $0.replacingOccurrences(of: NSHomeDirectory(), with: "~") }, s.workspace != nil ? "worktree로 작업" : nil].compactMap { $0 }.joined(separator: "\n"))
    }

    func row(icon: String?, color: Color, title: String, meta: String?, on: Bool, depth: Int = 0, state: String? = nil, dim: Bool = false, remote: String? = nil, _ run: @escaping () -> Void) -> some View {
        Button(action: run) {
            HStack(spacing: 7) {
                if depth > 0 { Text("└").font(.system(size: 11)).foregroundStyle(.tertiary) }
                if let icon { Image(systemName: icon).font(.system(size: 12)).foregroundStyle(color) } else { Circle().fill(color.opacity(dim ? 0.45 : 1)).frame(width: 8, height: 8) }
                Text(title).font(.system(size: 13)).lineLimit(1).truncationMode(.tail).foregroundStyle(dim ? .secondary : .primary)
                Spacer(minLength: 4)
                if let meta { Text(meta).font(.system(size: 11)).foregroundStyle(.secondary).lineLimit(1) }
                if let remote { remoteChip(remote) }
                if let state { stateDot(state) }
            }
            .padding(.leading, 6 + CGFloat(depth) * 16).padding(.trailing, 8)
            .frame(height: 28)
            .background(on ? Color.accentColor.opacity(0.16) : Color.clear, in: RoundedRectangle(cornerRadius: 6))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }

    /// 다른 Mac 의 것이라는 표 (그 Mac 이름)
    func remoteChip(_ name: String) -> some View {
        HStack(spacing: 3) {
            Image(systemName: "network").font(.system(size: 9, weight: .semibold))
            Text(name).font(.system(size: 10.5, weight: .medium)).lineLimit(1)
        }
        .padding(.horizontal, 5).padding(.vertical, 1)
        .background(Color.accentColor.opacity(0.14), in: Capsule())
        .foregroundStyle(Color.accentColor)
        .help("\(name) 의 것 (원격)")
    }

    @ViewBuilder func stateDot(_ g: String) -> some View {
        switch g {
        case "work": Circle().fill(Color.accentColor).frame(width: 7, height: 7).help("일하는 중")
        case "wait": Circle().fill(Color.hfOrange).frame(width: 7, height: 7).help("답을 기다림")
        default: Circle().strokeBorder(Color.secondary, lineWidth: 1.5).frame(width: 7, height: 7).help("쉬는 중")
        }
    }
}

// ── 탭 묶음 ──

struct EditorArea: View {
    @EnvironmentObject var wb: WB
    /// 칸 경계를 끄는 동안: 시작할 때의 두 칸 비율
    @GestureState private var dragStart: [Double]? = nil

    var body: some View {
        GeometryReader { geo in
            let cols = wb.columns
            let sashW: CGFloat = 5
            let avail = max(geo.size.width - CGFloat(cols.count - 1) * sashW, 1)
            let total = cols.reduce(0) { $0 + max(wb.groups[$1[0]].weight, 0.05) }
            HStack(spacing: 0) {
                // 열마다 맨 위 칸 id 로 (칸을 옮기거나 지워도 열 화면이 섞이지 않게)
                ForEach(cols.indices.map { Slot(id: wb.groups[cols[$0][0]].id, i: $0) }) { c in
                    let col = cols[c.i]
                    if c.i > 0 { colSash(a: cols[c.i - 1][0], b: col[0], avail: avail, total: total) }
                    Column(rows: col).frame(width: avail * CGFloat(max(wb.groups[col[0]].weight, 0.05) / total))
                }
            }
        }
    }

    /// 열 a 와 열 b(맨 위 칸 번호) 사이 경계: 끌면 두 열의 너비 비율만 바뀐다 (두 번 누르면 둘을 같게)
    func colSash(a: Int, b: Int, avail: CGFloat, total: Double) -> some View {
        Sash2(vertical: true)
            .gesture(
                DragGesture(minimumDistance: 1, coordinateSpace: .global)
                    .updating($dragStart) { _, st, _ in if st == nil, wb.groups.indices.contains(b) { st = [wb.groups[a].weight, wb.groups[b].weight] } }
                    .onChanged { g in
                        guard let st = dragStart ?? (wb.groups.indices.contains(b) ? [wb.groups[a].weight, wb.groups[b].weight] : nil) else { return }
                        let pair = st[0] + st[1]
                        let minW = 220 / Double(avail) * total
                        let d = Double(g.translation.width) / Double(avail) * total
                        let x = min(max(st[0] + d, minW), pair - minW)
                        wb.groups[a].weight = x
                        wb.groups[b].weight = pair - x
                    }
                    .onEnded { _ in wb.save() }
            )
            .onTapGesture(count: 2) {
                let pair = wb.groups[a].weight + wb.groups[b].weight
                wb.groups[a].weight = pair / 2; wb.groups[b].weight = pair / 2; wb.save()
            }
            .help("끌어서 칸 너비 바꾸기 · 두 번 누르면 같은 너비")
    }
}

/// 한 열: 칸들을 위에서 아래로 (칸 사이 경계를 끌면 높이 비율)
struct Column: View {
    @EnvironmentObject var wb: WB
    let rows: [Int]
    @GestureState private var dragStart: [Double]? = nil

    var body: some View {
        if rows.count == 1 {
            TabGroup(gi: rows[0])
        } else {
            GeometryReader { geo in
                let sashH: CGFloat = 5
                let avail = max(geo.size.height - CGFloat(rows.count - 1) * sashH, 1)
                let total = rows.reduce(0) { $0 + wb.groups[$1].rows }
                VStack(spacing: 0) {
                    ForEach(rows.indices.map { Slot(id: wb.groups[rows[$0]].id, i: $0) }) { r in
                        let gi = rows[r.i]
                        if r.i > 0 { rowSash(a: rows[r.i - 1], b: gi, avail: avail, total: total) }
                        TabGroup(gi: gi).frame(height: avail * CGFloat(wb.groups[gi].rows / total))
                    }
                }
            }
        }
    }

    func rowSash(a: Int, b: Int, avail: CGFloat, total: Double) -> some View {
        Sash2(vertical: false)
            .gesture(
                DragGesture(minimumDistance: 1, coordinateSpace: .global)
                    .updating($dragStart) { _, st, _ in if st == nil, wb.groups.indices.contains(b) { st = [wb.groups[a].rows, wb.groups[b].rows] } }
                    .onChanged { g in
                        guard let st = dragStart ?? (wb.groups.indices.contains(b) ? [wb.groups[a].rows, wb.groups[b].rows] : nil) else { return }
                        let pair = st[0] + st[1]
                        let minH = 140 / Double(avail) * total
                        let d = Double(g.translation.height) / Double(avail) * total
                        let y = min(max(st[0] + d, minH), pair - minH)
                        wb.groups[a].rowWeight = y
                        wb.groups[b].rowWeight = pair - y
                    }
                    .onEnded { _ in wb.save() }
            )
            .onTapGesture(count: 2) {
                let pair = wb.groups[a].rows + wb.groups[b].rows
                wb.groups[a].rowWeight = pair / 2; wb.groups[b].rowWeight = pair / 2; wb.save()
            }
            .help("끌어서 칸 높이 바꾸기 · 두 번 누르면 같은 높이")
    }
}

/// 열·칸을 그릴 때 쓰는 자리 (id: 그 칸 id, i: 몇 번째)
struct Slot: Identifiable { let id: String; let i: Int }

/// 칸 사이 경계 (세로 줄: 좌우 칸 사이 · 가로 줄: 위아래 칸 사이)
struct Sash2: View {
    let vertical: Bool
    var body: some View {
        ZStack {
            Rectangle().fill(Color(nsColor: .windowBackgroundColor))
            Rectangle().fill(Color(nsColor: .separatorColor)).frame(width: vertical ? 1 : nil, height: vertical ? nil : 1)
        }
        .frame(width: vertical ? 5 : nil, height: vertical ? nil : 5)
        .contentShape(Rectangle())
        .onHover { inside in if inside { (vertical ? NSCursor.resizeLeftRight : NSCursor.resizeUpDown).push() } else { NSCursor.pop() } }
    }
}

struct TabGroup: View {
    @EnvironmentObject var wb: WB
    @EnvironmentObject var store: Store
    let gi: Int
    /// 따로 띄운 창의 탭 묶음이면 그 창 id (작업대 칸이 아님)
    var win: String? = nil

    var model: TabGroupModel {
        if let w = win { return wb.windows.first { $0.id == w } ?? TabGroupModel() }
        return wb.groups.indices.contains(gi) ? wb.groups[gi] : TabGroupModel()
    }
    var isFocused: Bool { win.map { wb.focusedWin == $0 } ?? (wb.focused == gi) }

    /// 탭 줄에 끌어 놓은 탭을 이 칸(또는 이 창)으로
    func take(_ id: String, before: String? = nil) {
        if let w = win { wb.moveToWindow(id, w, before: before) } else { wb.move(id, to: gi, before: before) }
    }

    var body: some View {
        let ids = model.tabs
        let selected = model.active
        let list = ids.compactMap { wb.tab($0) }
        VStack(spacing: 0) {
            // 탭이 많으면 좁아진다 (이름은 말줄임). 남는 빈 곳은 창 끌기. 탭을 끌어 다른 칸의 탭 줄에 놓으면 그 칸으로
            // 탭을 창 밖 빈 곳으로 끌어 놓으면 새 창으로 (wb.dragStarted 가 마우스를 뗄 때를 지켜본다)
            HStack(spacing: 0) {
                if win != nil { Color.clear.frame(width: 78) } else if !wb.showExplorer && gi == 0 { Color.clear.frame(width: 12) }
                ForEach(list) { t in
                    tabButton(t, selected: selected)
                        .frame(minWidth: 70, maxWidth: 230)
                        .onDrag {
                            wb.dragStarted(t.id)
                            return NSItemProvider(object: t.id as NSString)
                        }
                        .dropDestination(for: String.self) { items, _ in
                            guard let id = items.first, id != t.id else { return false }
                            take(id, before: t.id); return true
                        }
                }
                WindowDragArea().frame(minWidth: 24, maxWidth: .infinity)
                    .dropDestination(for: String.self) { items, _ in
                        guard let id = items.first else { return false }
                        take(id); return true
                    }
                if win == nil { splitButton(selected: selected); splitDownButton(selected: selected) }
            }
            .frame(height: 38)
            .background(Color(nsColor: .windowBackgroundColor))
            Divider()
            ZStack {
                ForEach(list) { t in
                    Group {
                        // 오래 안 본 탭은 화면을 내려놓는다 (빈칸 → 웹 화면·WebKit 프로세스가 놓임). 다시 보면 새로 그린다
                        if wb.unloaded.contains(t.id) && t.id != selected { Color.clear } else { content(t, selected: selected) }
                    }
                        .opacity(t.id == selected ? 1 : 0)
                        .allowsHitTesting(t.id == selected)
                        // 안 보이는 탭(투명하게 남겨 둠)의 웹 화면은 새로 고침을 멈춘다
                        .onAppear { wb.setActive(t, t.id == selected) }
                        .onChange(of: selected) { _, s in wb.setActive(t, t.id == s) }
                }
                if ids.isEmpty {
                    VStack(spacing: 10) {
                        Text("왼쪽 탐색에서 세션을 누르면 여기에 탭으로 열려요").foregroundStyle(.secondary)
                        Button("새 세션 (⌘N)") { wb.newSession = true }
                    }
                }
            }
            // 칸 안을 누르면 그 칸에 초점 (새 탭·단축키가 이 칸으로)
        }
    }

    /// 탭 줄 오른쪽 끝: 누르면 고른 탭을 오른쪽 칸으로, 탭을 끌어 놓으면 그 탭을 오른쪽 새 칸으로
    func splitButton(selected: String?) -> some View {
        Button { if let a = selected { wb.split(a, from: gi) } } label: {
            Image(systemName: "rectangle.split.2x1").font(.system(size: 13)).frame(width: 34, height: 38).contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .foregroundStyle(.secondary)
        .disabled(selected == nil || (model.tabs.count < 2 && wb.groups.count >= WB.maxGroups))
        .dropDestination(for: String.self) { items, _ in
            guard let id = items.first else { return false }
            wb.split(id, from: gi); return true
        }
        .help("오른쪽으로 나누기 (⌘\\) · 탭을 여기에 끌어 놓아도 나뉘어요")
    }

    /// 탭 줄 오른쪽 끝(둘째): 누르면 고른 탭을 아래 칸으로, 탭을 끌어 놓으면 그 탭을 아래 새 칸으로
    func splitDownButton(selected: String?) -> some View {
        Button { if let a = selected { wb.split(a, from: gi, down: true) } } label: {
            Image(systemName: "rectangle.split.1x2").font(.system(size: 13)).frame(width: 30, height: 38).contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .foregroundStyle(.secondary)
        .disabled(selected == nil || (model.tabs.count < 2 && wb.groups.count >= WB.maxGroups))
        .dropDestination(for: String.self) { items, _ in
            guard let id = items.first else { return false }
            wb.split(id, from: gi, down: true); return true
        }
        .help("아래로 나누기 (⌘⇧\\) · 탭을 여기에 끌어 놓아도 나뉘어요")
    }

    func tabButton(_ t: WTab, selected: String?) -> some View {
        let on = t.id == selected
        return HStack(spacing: 6) {
            switch t.kind {
            case .session(let sid): Circle().fill(Color.agent(store.session(sid)?.agent)).frame(width: 7, height: 7)
            case .web(let h): HFIcon(name: webKey(h).icon, size: 11).foregroundStyle(.secondary)
            }
            Text(tabTitle(t)).font(.system(size: 12.5)).lineLimit(1).truncationMode(.tail)
            Spacer(minLength: 0)
            Button { wb.close(t.id) } label: { Image(systemName: "xmark").font(.system(size: 9, weight: .semibold)) }
                .buttonStyle(.plain).foregroundStyle(.secondary).opacity(on ? 1 : 0.6).help("닫기 (⌘W)")
        }
        .padding(.horizontal, 12).frame(height: 38)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(on ? Color(nsColor: .textBackgroundColor) : Color.clear)
        .overlay(alignment: .top) { if on { Rectangle().fill(isFocused ? Color.accentColor : Color.secondary.opacity(0.5)).frame(height: 2) } }
        .overlay(alignment: .trailing) { Rectangle().fill(Color.primary.opacity(0.08)).frame(width: 1) }
        .contentShape(Rectangle())
        .onTapGesture { wb.select(t.id) }
        .contextMenu {
            if win != nil {
                Button("작업대로 돌려놓기") { wb.move(t.id, to: wb.focused) }
            } else {
                Button("새 창으로 띄우기") {
                    let f = NSApp.keyWindow?.frame ?? .zero
                    wb.detach(t.id, at: NSPoint(x: f.midX - 300, y: f.maxY - 60))
                }
                Button("오른쪽으로 나누기") { wb.split(t.id, from: gi) }
                Button("아래로 나누기") { wb.split(t.id, from: gi, down: true) }
            }
            if win == nil, wb.groups.count > 1 {
                ForEach(Array(wb.groups.indices).filter { $0 != gi }, id: \.self) { to in
                    Button("\(to + 1)번째 칸으로 옮기기") { wb.move(t.id, to: to) }
                }
                Button("칸 하나로 합치기") { wb.joinAll() }
            }
            Divider()
            Button("닫기") { wb.close(t.id) }
        }
        .help(tabTitle(t))
    }

    func tabTitle(_ t: WTab) -> String {
        if case .session(let sid) = t.kind, let s = store.session(sid) { return s.device != nil ? "\(s.label) · \(store.peerName(s.device))" : s.label }
        if case .web(let h0) = t.kind {
            let (h, dev) = splitDevice(h0)
            if h.hasPrefix("#para-"), let id = Int(h.dropFirst(6)), let p = (dev.map { store.remoteProjects[$0] ?? [] } ?? store.projects).first(where: { $0.id == id }) {
                return dev != nil ? "\(p.name) · \(store.peerName(dev))" : p.name
            }
        }
        return t.title
    }

    @ViewBuilder func content(_ t: WTab, selected: String?) -> some View {
        switch t.kind {
        case .session(let sid):
            if let s = store.session(sid), let term = s.term, s.isLive {
                SessionTerminal(sid: sid, term: term, visible: t.id == selected, focus: t.id == selected && isFocused)
            } else if wb.resuming.contains(sid) {
                SessionBody(sid: sid, head: wb.headLink(sid)) { _ in
                    VStack(spacing: 10) {
                        ProgressView().controlSize(.small)
                        Text("앱 터미널에서 이어 여는 중…").font(.system(size: 12.5)).foregroundStyle(.secondary)
                    }
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                }
            } else if store.session(sid) != nil {
                // 앱 터미널이 아닌 세션(밖의 터미널·끝난 세션): 앱 세션과 같은 머리줄 + 같은 Ghostty 터미널에 대화와 입력 줄
                SessionConv(tab: t, sid: sid, visible: t.id == selected, focus: t.id == selected && isFocused)
            } else {
                MissingSession(tab: t)
            }
        case .web(let h0) where splitDevice(h0).1 != nil && !isTasksHash(h0):
            // 다른 Mac 의 화면 ("#…@<기기>"): 프로젝트 화면은 네이티브로, 나머지는 그 Mac 의 웹 화면을 칸 안에
            let (h, dev) = splitDevice(h0)
            let num = { (pre: String) -> Int? in h.range(of: "^\(pre)\\d+$", options: .regularExpression).flatMap { Int(h[$0].dropFirst(pre.count)) } }
            let rest = { (pre: String) in String(h.dropFirst(pre.count)).removingPercentEncoding ?? String(h.dropFirst(pre.count)) }
            if let n = num("#para-") { ProjectView(id: n, device: dev) }
            else if let n = num("#run-") { RunView(id: n, device: dev) }
            else if let n = num("#flow-") { FlowRunView(id: n, device: dev) }
            else if let n = num("#assign-") { AssignView(id: n, device: dev) }
            else if h.hasPrefix("#wf-") { FlowInfoView(id: rest("#wf-"), device: dev) }
            else if h.hasPrefix("#job-") { JobView(id: rest("#job-"), device: dev) }
            else if h == "#jobedit" || h.hasPrefix("#jobedit-") { JobEditView(id: h == "#jobedit" ? nil : rest("#jobedit-"), device: dev, tabId: t.id, m: wb.editor(t.id) { JobEditModel() }) }
            else if h == "#flowedit" || h.hasPrefix("#flowedit-") { FlowEditView(fid: h == "#flowedit" ? nil : rest("#flowedit-"), device: dev, tabId: t.id, m: wb.editor(t.id) { FlowEditModel() }) }
            else { WebPane(link: wb.webLink(t, hash: h, device: dev)) }
        case .web(let h):
            // 현황은 네이티브 화면 (맡긴 일 #assign-N 은 자기 탭의 네이티브 화면). 비교용 HF_WEB_LIVE=1 이면 웹
            if (h == "#live" || h.isEmpty), ProcessInfo.processInfo.environment["HF_WEB_LIVE"] == nil {
                OverviewView()
            } else if isTasksHash(h), ProcessInfo.processInfo.environment["HF_WEB_TASKS"] == nil {
                // Tasks 도 네이티브 (비교용 HF_WEB_TASKS=1 이면 웹)
                TasksView(hash: h)
            } else if h == "#flows" || h == "#jobs", ProcessInfo.processInfo.environment["HF_WEB_FLOWS"] == nil {
                // Workflows 목록도 네이티브 (편집기·자세히·실행 보기는 웹 탭)
                WorkflowsView(hash: h)
            } else if let r = h.range(of: "^#run-\\d+$", options: .regularExpression), let n = Int(h[r].dropFirst(5)), ProcessInfo.processInfo.environment["HF_WEB_RUN"] == nil {
                // Job 실행 하나·Job 자세히도 네이티브
                RunView(id: n)
            } else if let r = h.range(of: "^#para-\\d+$", options: .regularExpression), let n = Int(h[r].dropFirst(6)), ProcessInfo.processInfo.environment["HF_WEB_PARA"] == nil {
                // 프로젝트 화면도 네이티브 (구조도 그림 포함)
                ProjectView(id: n)
            } else if let r = h.range(of: "^#assign-\\d+$", options: .regularExpression), let n = Int(h[r].dropFirst(8)), ProcessInfo.processInfo.environment["HF_WEB_RUN"] == nil {
                // 맡긴 일 하나도 네이티브 (자기 탭으로)
                AssignView(id: n)
            } else if let r = h.range(of: "^#flow-\\d+$", options: .regularExpression), let n = Int(h[r].dropFirst(6)), ProcessInfo.processInfo.environment["HF_WEB_RUN"] == nil {
                // 워크플로우 실행·자세히도 네이티브
                FlowRunView(id: n)
            } else if h.hasPrefix("#wf-"), ProcessInfo.processInfo.environment["HF_WEB_RUN"] == nil {
                FlowInfoView(id: String(h.dropFirst(4)).removingPercentEncoding ?? String(h.dropFirst(4)))
            } else if h.hasPrefix("#job-"), ProcessInfo.processInfo.environment["HF_WEB_RUN"] == nil {
                JobView(id: String(h.dropFirst(5)).removingPercentEncoding ?? String(h.dropFirst(5)))
            } else if h == "#flowedit" || h.hasPrefix("#flowedit-"), ProcessInfo.processInfo.environment["HF_WEB_FLOWEDIT"] == nil {
                // 그래프 편집기도 네이티브 (비교용 HF_WEB_FLOWEDIT=1 이면 웹)
                FlowEditView(fid: h == "#flowedit" ? nil : String(h.dropFirst(10)).removingPercentEncoding ?? String(h.dropFirst(10)), tabId: t.id, m: wb.editor(t.id) { FlowEditModel() })
            } else if h == "#jobedit" || h.hasPrefix("#jobedit-"), ProcessInfo.processInfo.environment["HF_WEB_JOBEDIT"] == nil {
                // Job 편집도 네이티브 (비교용 HF_WEB_JOBEDIT=1 이면 웹)
                JobEditView(id: h == "#jobedit" ? nil : String(h.dropFirst(9)).removingPercentEncoding ?? String(h.dropFirst(9)), tabId: t.id, m: wb.editor(t.id) { JobEditModel() })
            } else if h.hasPrefix("#presets"), ProcessInfo.processInfo.environment["HF_WEB_PRESETS"] == nil {
                // 프리셋도 네이티브 (주소의 동작 #presets-new·sub·edit·run 도)
                PresetsView(hash: h, m: wb.editor(t.id) { PresetsModel() })
            } else if h == "#extensions", ProcessInfo.processInfo.environment["HF_WEB_EXT"] == nil {
                ExtensionsView()
            } else if h == "#github", ProcessInfo.processInfo.environment["HF_WEB_GH"] == nil {
                GitHubView()
            } else if h == "#settings-remote", ProcessInfo.processInfo.environment["HF_WEB_REMOTE"] == nil {
                // 다른 컴퓨터 (기기 잇기·연결 코드·QR)도 네이티브 (비교용 HF_WEB_REMOTE=1 이면 웹)
                RemoteView()
            } else if h == "#settings", ProcessInfo.processInfo.environment["HF_WEB_SETTINGS"] == nil {
                // 설정도 네이티브
                SettingsView()
            } else if h == "#para", ProcessInfo.processInfo.environment["HF_WEB_PARA"] == nil {
                // Projects 목록도 네이티브 (프로젝트 화면 #para-<번호> 는 아직 웹)
                ProjectsView()
            } else {
                WebPane(link: wb.webLink(t, hash: h))
            }
        }
    }
}

/// 세션 목록에 없는 세션 탭: 목록을 받기 전(또는 탭을 그린 지 4초 안)이면 찾는 중. 그 뒤에도 없으면
/// 다른 Mac 의 세션이고 그 Mac 이 닿지 않으면 그렇다고, 아니면 끝났거나 기록이 없는 세션이라고 (어느 쪽이든 탭 닫기 단추)
struct MissingSession: View {
    @EnvironmentObject var wb: WB
    @EnvironmentObject var store: Store
    let tab: WTab
    @StateObject private var waited = MissingWait()

    var body: some View {
        let settled = waited.done && store.sessionsLoaded && store.remoteChecked
        VStack(spacing: 10) {
            if settled, let dev = tab.device, !store.peerReachable(dev) {
                Text("\(store.peerName(dev)) 에 닿지 않아요").font(.system(size: 14, weight: .semibold))
                Text("그 Mac 이 켜져 있고 연결돼 있는지 봐 주세요. 다시 닿으면 이 탭이 그대로 열려요.").font(.system(size: 12.5)).foregroundStyle(.secondary)
                HStack(spacing: 8) {
                    Button("다시 시도") { Task { await store.loadRemote(full: true) } }
                    Button("탭 닫기") { wb.close(tab.id) }
                }
            } else if settled {
                Text("끝났거나 기록이 없는 세션이에요").font(.system(size: 14, weight: .semibold))
                Text("터미널을 끝냈거나(exit) 대화 기록이 남지 않은 세션, 또는 오래돼 세션 목록에서 빠진 세션이에요.").font(.system(size: 12.5)).foregroundStyle(.secondary)
                Button("탭 닫기") { wb.close(tab.id) }
            } else {
                ProgressView().controlSize(.small)
                Text("세션을 찾는 중…").foregroundStyle(.secondary)
            }
        }
        .multilineTextAlignment(.center)
        .padding(24)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .task {
            try? await Task.sleep(nanoseconds: 4_000_000_000)
            waited.done = true
        }
    }
}
/// 탭을 그린 뒤 잠깐 기다렸나 (막 연 세션이 목록에 늦게 올라와도 "끝난 세션" 으로 번쩍이지 않게)
final class MissingWait: ObservableObject { @Published var done = false }

struct SessionConv: View {
    @EnvironmentObject var wb: WB
    @EnvironmentObject var store: Store
    let tab: WTab
    let sid: String
    let visible: Bool
    let focus: Bool
    var body: some View {
        let feed = wb.feedLink(tab, sid: sid)
        let conv = wb.convTerm(sid, feed: feed)
        let hint = wb.convHint(store.session(sid))
        SessionBody(sid: sid, head: wb.headLink(sid)) { covered in
            ZStack {
                // 웹 본문은 글만 만들어 넘긴다 (터미널 뒤에 두어 보이지 않게, 멈추지 않게)
                WebPane(link: feed).opacity(0.01).allowsHitTesting(false)
                TerminalPane(link: conv, visible: visible && !covered, focus: focus && !covered)
            }
        }
        .task(id: hint) { conv.hint = hint }
        .onAppear { wb.noteDevice(sid) }
    }
}

struct SessionTerminal: View {
    @EnvironmentObject var wb: WB
    let sid: String
    let term: String
    let visible: Bool
    let focus: Bool
    var body: some View {
        let link = wb.termLink(sid, term: term)
        SessionBody(sid: sid, head: wb.headLink(sid)) { covered in
            ZStack(alignment: .top) {
                TerminalPane(link: link, visible: visible && !covered, focus: focus && !covered)
                TermBanner(link: link) { wb.reconnect(sid) }
            }
        }
        .onAppear { wb.noteDevice(sid) }
    }
}

/// 세션 탭: 위에 세션 머리줄(웹: 이름 바꾸기·바뀐 내용·도우미·닫기), 아래 본문(앱 터미널 세션은 네이티브 터미널, 아니면 대화).
/// 머리줄에서 창이 뜨면 머리줄이 칸 전체를 덮었다가 창을 닫으면 돌아온다. content 에는 덮였는지가 온다
struct SessionBody<Content: View>: View {
    @EnvironmentObject var wb: WB
    let sid: String
    @ObservedObject var head: WebLink
    @ViewBuilder let content: (Bool) -> Content
    var body: some View {
        // 한 줄이면 네이티브 머리줄(30)만 보이고 웹 머리줄은 숨겨 둔다 (창을 띄울 때만 칸 전체로)
        let compact = wb.headCompact
        let h = compact ? 0 : min(max(head.height, 0), 360)
        ZStack(alignment: .top) {
            VStack(spacing: 0) {
                if compact { SessionHeadBar(sid: sid, head: head) } else { Color.clear.frame(height: h) }
                if compact || h > 0 { Divider() }
                content(head.cover)
            }
            WebPane(link: head)
                .frame(maxWidth: .infinity)
                .frame(height: head.cover ? nil : max(h, 1))
                .frame(maxHeight: head.cover ? .infinity : nil, alignment: .top)
                .opacity(compact && !head.cover ? 0 : 1)
                .allowsHitTesting(!compact || head.cover)
            // 펼친 머리줄: 오른쪽 위에 접기 단추
            if !compact && !head.cover && h > 0 {
                HStack {
                    Spacer()
                    Button { wb.headCompact = true; wb.save() } label: { Image(systemName: "chevron.up").font(.system(size: 11, weight: .semibold)).frame(width: 24, height: 22) }
                        .buttonStyle(.plain).foregroundStyle(.secondary)
                        .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 6))
                        .help("머리줄을 한 줄로 접기")
                }
                .padding(.trailing, 6).padding(.top, 4)
            }
            if let t = head.toast {
                VStack {
                    Spacer()
                    Text(t).font(.system(size: 12.5)).padding(.horizontal, 14).padding(.vertical, 8)
                        .background(.regularMaterial, in: Capsule()).padding(.bottom, 18)
                }
                .allowsHitTesting(false)
                .transition(.opacity)
            }
        }
        .animation(.easeOut(duration: 0.12), value: head.toast)
    }
}

struct TermBanner: View {
    @ObservedObject var link: TermLink
    let retry: () -> Void
    var body: some View {
        if link.ended {
            HStack(spacing: 10) {
                Text("터미널 연결이 끊겼어요")
                Button("다시 잇기", action: retry)
            }
            .padding(.horizontal, 12).padding(.vertical, 8)
            .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 8))
            .padding(10)
        } else if link.retrying {
            // 네트워크가 바뀌었거나 앱 서버가 다시 켜지는 중: 스스로 다시 잇는다 (그동안 친 글자는 가지 않는다)
            HStack(spacing: 8) {
                ProgressView().controlSize(.small)
                Text("연결이 끊겨 다시 잇는 중이에요")
                Button("지금 다시", action: retry)
            }
            .font(.system(size: 12.5))
            .padding(.horizontal, 12).padding(.vertical, 7)
            .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 8))
            .padding(10)
        }
    }
}

/// 세션 탭의 한 줄 머리줄: 이름 · 상태 · 모델 · 폴더 · 단추(이름 바꾸기·바뀐 내용·파일·도우미·더 보기).
/// 펼친 머리줄(도우미·부탁 카드)은 도우미 단추(연결이 있을 때)나 명령 팔레트로 연다.
/// 단추는 숨은 웹 머리줄의 같은 단추를 눌러 같은 창을 띄운다
struct SessionHeadBar: View {
    @EnvironmentObject var wb: WB
    @EnvironmentObject var store: Store
    let sid: String
    @ObservedObject var head: WebLink

    var body: some View {
        let s = store.session(sid)
        HStack(spacing: 8) {
            Circle().fill(Color.agent(s?.agent)).frame(width: 7, height: 7)
            Text(s?.label ?? "세션").font(.system(size: 12.5, weight: .semibold)).lineLimit(1).truncationMode(.tail).layoutPriority(2).help(s?.label ?? "")
            if let g = s?.group { stateChip(s?.waiting_on != nil && g == "work" ? "inner" : g) }
            if let m = s?.model_name, !m.isEmpty { Text(m).font(.system(size: 11.5)).foregroundStyle(.secondary).lineLimit(1) }
            if let c = s?.cwd { Text(c.replacingOccurrences(of: NSHomeDirectory(), with: "~")).font(.system(size: 11.5)).foregroundStyle(.tertiary).lineLimit(1).truncationMode(.middle).help(c) }
            if s?.workspace != nil {
                Button { if head.acts.contains("diff") { head.act("diff") } } label: {
                    Text("worktree").font(.system(size: 10.5, weight: .medium)).padding(.horizontal, 6).padding(.vertical, 1).background(Color.accentColor.opacity(0.12), in: Capsule()).foregroundStyle(Color.accentColor)
                }
                .buttonStyle(.plain)
                .help("저장소 복사본(worktree)에서 일해요\(s?.workspace?.origin.map { " · 원래 폴더 \($0.replacingOccurrences(of: NSHomeDirectory(), with: "~"))" } ?? "") — 눌러서 바뀐 내용을 보고, 더 보기에서 원래 폴더에 넣기·브랜치로 남기기·버리기")
            }
            Spacer(minLength: 6)
            // 단추: 자리가 있으면 아이콘 + 글자, 좁으면 아이콘만 (어느 쪽이든 올리면 설명)
            ViewThatFits(in: .horizontal) {
                actions(s, labels: true)
                actions(s, labels: false)
            }
            .layoutPriority(1)
        }
        .padding(.leading, 12).padding(.trailing, 8)
        .frame(height: 30)
        .background(Color(nsColor: .windowBackgroundColor))
    }

    @ViewBuilder func actions(_ s: Session?, labels: Bool) -> some View {
        HStack(spacing: labels ? 2 : 0) {
            if head.acts.contains("move-in") { act("square.and.arrow.down", "앱으로 옮기기", "밖의 터미널에서 도는 이 세션을 끝내고 같은 세션을 앱 터미널에서 이어 열어요 — 그다음부터는 앱 세션과 똑같이 써요", labels) { head.act("move-in") } }
            if head.acts.contains("resume") { act("terminal", "터미널로 이어 열기", "Claude Code 화면 그대로 앱 터미널에서 이 세션을 이어 열어요", labels) { head.act("resume") } }
            // 앱 세션(정식 통로): 멈추기 · 같은 대화를 그 에이전트 화면 그대로 앱 터미널에서
            if head.acts.contains("host-interrupt") { act("stop.circle", "멈추기", "이 세션이 하던 일을 멈춰요", labels) { head.act("host-interrupt") } }
            if head.acts.contains("host-term") { act("terminal", "터미널로 열기", "같은 대화를 화면 그대로 앱 터미널에서 열어요 — 도우미는 터미널을 닫으면 다시 정식 통로로 이어 가요", labels) { head.act("host-term") } }
            if head.acts.contains("rename") { act("pencil", "이름 바꾸기", "이 세션의 이름 바꾸기", labels) { head.act("rename") } }
            if head.acts.contains("diff") { act("plus.forwardslash.minus", "바뀐 내용", "이 세션이 바꾼 내용을 줄 단위로 보고, 줄에 메모를 달아 세션에 보내요", labels) { head.act("diff") } }
            if head.files > 0 {
                act("doc.on.doc", "파일 \(head.files)", head.unseen > 0 ? "이 세션이 만들거나 고친 파일 \(head.files)개 (확인하지 않은 것 \(head.unseen)개)" : "이 세션이 만들거나 고친 파일 \(head.files)개", labels, short: "\(head.files)") { head.act("files") }
            }
            if head.acts.contains("helper-link") {
                let n = head.links
                act("person.2", n > 0 ? "도우미 \(n)" : "도우미", n > 0 ? "연결된 도우미 \(n)개\(head.asks > 0 ? " · 진행 중인 부탁 \(head.asks)개" : "") — 눌러서 머리줄을 펼쳐 봐요" : "다른 에이전트 세션을 도우미로 연결해 일을 맡겨요", labels, short: n > 0 ? "\(n)" : nil) {
                    if n > 0 || head.asks > 0 { wb.headCompact = false; wb.save() } else { head.act("helper-link") }
                }
            }
            Menu {
                if head.acts.contains("helper-link") { Button("도우미 연결…") { head.act("helper-link") } }
                // 다른 Mac 의 세션·프리셋을 도우미로 (연결한 다른 Mac 이 있고, 이 Mac 의 세션일 때)
                if head.acts.contains("helper-link"), !store.peers.isEmpty, s?.device == nil { Button("다른 Mac 의 도우미 연결…") { wb.remoteHelperFor = RemoteHelperTarget(id: sid) } }
                if head.acts.contains("save-structure") { Button("구성 저장… (이 세션과 도우미들을 프리셋으로)") { head.act("save-structure") } }
                // 다른 Mac 의 세션은 여기서 닫거나 옮기지 않는다 (그 Mac 에서만)
                let mine = s?.device == nil
                if mine && head.acts.contains("term-move") { Button("밖의 터미널로 옮기기") { head.act("term-move") } }
                // worktree 세션: 바뀐 내용을 원래 폴더에 넣기 · 브랜치로 남기기 · 버리기
                if mine, let s, s.workspace != nil {
                    Divider()
                    Button("원래 폴더에 넣기…") { wb.workspaceAct(s, "merge") }
                    Button("브랜치로 남기기") { wb.workspaceAct(s, "keep") }
                    Button("worktree 버리기…") { wb.workspaceAct(s, "discard") }
                }
                if let c = s?.cwd {
                    Button("Finder 에서 폴더 보기") { NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: c)]) }
                    Button("폴더 경로 복사") { NSPasteboard.general.clearContents(); NSPasteboard.general.setString(c, forType: .string) }
                }
                if mine && head.acts.contains("term-close") { Divider(); Button("터미널 닫기…") { head.act("term-close") } }
                if mine && head.acts.contains("sess-close") { Divider(); Button("세션 닫기…") { head.act("sess-close") } }
                if mine && head.acts.contains("host-stop") { Divider(); Button("세션 닫기…") { head.act("host-stop") } }
            } label: {
                HStack(spacing: 4) {
                    Image(systemName: "ellipsis").font(.system(size: 11.5))
                    if labels { Text("더 보기").font(.system(size: 11.5)) }
                }
            }
            .menuStyle(.borderlessButton).menuIndicator(.hidden).fixedSize().foregroundStyle(.secondary)
            .padding(.horizontal, labels ? 6 : 4)
            .help("밖의 터미널로 옮기기 · Finder 에서 폴더 보기 · 경로 복사 · 터미널 닫기")
        }
        .fixedSize()
    }

    /// 단추 하나: 아이콘 (+ 글자). short 는 아이콘만일 때 옆에 붙일 숫자
    func act(_ icon: String, _ label: String, _ tip: String, _ labels: Bool, short: String? = nil, _ run: @escaping () -> Void) -> some View {
        Button(action: run) {
            HStack(spacing: 4) {
                Image(systemName: icon).font(.system(size: 11.5))
                if labels { Text(label).font(.system(size: 11.5)).lineLimit(1) } else if let short { Text(short).font(.system(size: 11)) }
            }
            .padding(.horizontal, labels ? 7 : 5).frame(height: 22)
            .contentShape(Rectangle())
        }
        .buttonStyle(HeadButtonStyle())
        .help(tip)
    }

    @ViewBuilder func stateChip(_ g: String) -> some View {
        let (label, color): (String, Color) = switch g {
        case "work": ("일하는 중", .accentColor)
        case "inner": ("안에서 일하는 중", .accentColor)
        case "wait": ("답을 기다림", .hfOrange)
        case "closed": ("끝남", .secondary)
        default: ("쉬는 중", .secondary)
        }
        HStack(spacing: 4) {
            Circle().fill(color).frame(width: 6, height: 6)
            Text(label).font(.system(size: 11))
        }
        .padding(.horizontal, 7).padding(.vertical, 2)
        .background(Color.primary.opacity(0.06), in: Capsule())
        .foregroundStyle(.secondary)
        .fixedSize()
    }
}

/// 머리줄 단추: 평소엔 글자색만, 올리거나 누르면 옅은 바탕
struct HeadButtonStyle: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View { HeadButtonBody(configuration: configuration) }
}
private struct HeadButtonBody: View {
    let configuration: ButtonStyle.Configuration
    @Environment(\.isEnabled) private var enabled
    var body: some View {
        HoverBox { hover in
            configuration.label
                .foregroundStyle(Color.secondary)
                .background(Color.primary.opacity(configuration.isPressed ? 0.12 : hover ? 0.07 : 0), in: RoundedRectangle(cornerRadius: 6))
        }
        .opacity(enabled ? 1 : 0.45)
    }
}
/// 마우스가 올라와 있는지 (@State 없이: 명령줄 도구만으로 빌드해 SwiftUI 의 @State 매크로를 못 쓴다)
final class HoverModel: ObservableObject { @Published var on = false }
struct HoverBox<Content: View>: View {
    @StateObject private var m = HoverModel()
    let content: (Bool) -> Content
    init(@ViewBuilder _ content: @escaping (Bool) -> Content) { self.content = content }
    var body: some View { content(m.on).onHover { m.on = $0 } }
}

// ── 아래 패널: 나를 기다리는 일 ──

/// 접힌 아래 패널: 머리줄만 (나를 기다리는 일 · 수 · [펼치기]). 줄 어디를 눌러도 편다
struct FoldedPanelBar: View {
    @EnvironmentObject var store: Store
    @EnvironmentObject var wb: WB

    var body: some View {
        let n = store.waiting.count + store.waitOthers.count
        VStack(spacing: 0) {
            Divider()
            Button { wb.showPanel = true; wb.save() } label: {
                HStack(spacing: 8) {
                    Text("나를 기다리는 일").font(.system(size: 12.5, weight: .semibold)).foregroundStyle(.primary)
                    if n > 0 {
                        Text("\(n)").font(.system(size: 11, weight: .bold)).foregroundStyle(.white)
                            .padding(.horizontal, 6).background(Color(red: 0.76, green: 0.25, blue: 0.05), in: Capsule())
                    }
                    Spacer()
                    HStack(spacing: 4) {
                        Image(systemName: "chevron.up").font(.system(size: 10, weight: .semibold))
                        Text("펼치기").font(.system(size: 12))
                    }
                    .foregroundStyle(.secondary)
                }
                .padding(.horizontal, 14).frame(height: 30)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .help("아래 패널 펼치기 (⌃`)")
        }
        .background(Color(nsColor: .windowBackgroundColor))
    }
}

struct BottomPanel: View {
    @EnvironmentObject var store: Store
    @EnvironmentObject var wb: WB

    var body: some View {
        let n = store.waiting.count + store.waitOthers.count
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 8) {
                Text("나를 기다리는 일").font(.system(size: 12.5, weight: .semibold))
                if n > 0 {
                    Text("\(n)").font(.system(size: 11, weight: .bold)).foregroundStyle(.white)
                        .padding(.horizontal, 6).background(Color(red: 0.76, green: 0.25, blue: 0.05), in: Capsule())
                }
                Spacer()
                Button { wb.showPanel = false; wb.save() } label: {
                    HStack(spacing: 4) {
                        Image(systemName: "chevron.down").font(.system(size: 10, weight: .semibold))
                        Text("접기").font(.system(size: 12))
                    }
                }
                .buttonStyle(.plain).foregroundStyle(.secondary).help("아래 패널 접기 (⌃`) — 접어도 이 줄은 남으니 [펼치기]로 열어요")
            }
            .padding(.horizontal, 14).frame(height: 32)
            Divider()
            ScrollView {
                if n == 0 { Text("없어요").foregroundStyle(.secondary).padding(14).frame(maxWidth: .infinity, alignment: .leading) }
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 320), spacing: 8)], spacing: 8) {
                    ForEach(store.waiting) { w in card(w) }
                    ForEach(store.waitOthers) { it in
                        WaitCard(accent: it.cancelAsk != nil, open: { if let s = it.session, it.device == nil { wb.openSession(s) } else { wb.openWeb(it.hash) } }, content: {
                            VStack(alignment: .leading, spacing: 6) {
                                HStack(spacing: 8) {
                                    Circle().fill(Color.hfOrange).frame(width: 8, height: 8)
                                    Text(it.title).font(.system(size: 13, weight: .semibold)).lineLimit(2)
                                    Spacer(minLength: 0)
                                    if let d = it.device { panelRemoteChip(store.peerName(d)) }
                                }
                                Text(it.sub).font(.system(size: 12)).foregroundStyle(.secondary).lineLimit(it.cancelAsk != nil ? 3 : 1)
                            }
                        }, extra: {
                            // 도우미에게 넘어가지 않은 부탁: 도우미 화면을 보거나 부탁을 멈춘다
                            if let id = it.cancelAsk {
                                HStack(spacing: 6) {
                                    if let s = it.session, it.device == nil { Button("화면 보기") { wb.openSession(s) }.controlSize(.small) }
                                    Button("취소") { Task { _ = try? await Server.shared.post("/api/helper/cancel", ["id": id], device: it.device) } }.controlSize(.small)
                                }
                            }
                        })
                        .help(it.cancelAsk != nil ? "도우미 세션을 열어 화면을 확인해요" : "눌러서 열기")
                    }
                }
                .padding(10)
            }
        }
        .background(Color(nsColor: .textBackgroundColor))
    }

    func card(_ w: WaitSession) -> some View {
        // 카드 어디를 눌러도 그 세션을 연다 (메뉴 답 단추는 그 자리에서 답한다)
        WaitCard(accent: w.menu != nil, open: { store.markSeen([w.sid]); wb.openSession(w.sid, title: w.title) }, content: {
            VStack(alignment: .leading, spacing: 8) {
                HStack(spacing: 8) {
                    Circle().fill(w.menu != nil || w.group == "wait" ? Color.hfOrange : Color.secondary).frame(width: 8, height: 8)
                    Text(w.menu != nil ? (w.menu?.question.flatMap { $0.trimmingCharacters(in: .whitespaces).isEmpty ? nil : $0 } ?? "하나 골라 주세요") : (w.group == "wait" ? "세션이 답을 기다려요" : w.by == "auto" ? "알림을 받고 스스로 한 차례 일했어요" : "세션이 일을 마쳤어요")).font(.system(size: 13, weight: .semibold)).lineLimit(2)
                    Spacer(minLength: 0)
                    if let d = w.device { panelRemoteChip(store.peerName(d)) }
                }
                Text(w.title ?? String(w.sid.prefix(8))).font(.system(size: 12)).foregroundStyle(.secondary).lineLimit(1)
            }
        }, extra: {
            if let m = w.menu, let qs = m.questions, !qs.isEmpty {
                QuestionsForm(questions: qs, busy: wb.answering == w.sid) { ans in answerAll(w, m, ans) }
            } else if let m = w.menu, let opts = m.options, !opts.isEmpty {
                FlowButtons(options: opts.map(\.label), busy: wb.answering == w.sid) { i in answer(w, m, i) }
            }
            // 답하지 못했으면 그 까닭 (그새 질문이 바뀜 등)
            AnswerError(text: wb.answerError[w.sid])
        })
        .help("눌러서 세션 열기")
    }

    /// 질문 묶음을 한 번에 답한다
    func answerAll(_ w: WaitSession, _ m: WaitMenu, _ answers: [String: String]) {
        send(w, ["sid": w.sid, "sig": m.sig, "pick": 0, "answers": answers])
    }

    func answer(_ w: WaitSession, _ m: WaitMenu, _ i: Int) {
        send(w, ["sid": w.sid, "sig": m.sig, "pick": i + 1])
    }

    /// 답을 보낸다. 실패하면 서버가 준 까닭을 그 카드 안에 보인다
    private func send(_ w: WaitSession, _ body: [String: Any]) {
        wb.answering = w.sid
        wb.answerFailed(w.sid, nil)
        Task {
            do { _ = try await Server.shared.post("/api/session/answer", body, device: w.device) } catch { wb.answerFailed(w.sid, error.localizedDescription) }
            wb.answering = nil
            await store.fast()
            if w.device != nil { await store.loadRemote(full: false) }
        }
    }

    /// 다른 Mac 의 것이라는 표
    func panelRemoteChip(_ name: String) -> some View {
        HStack(spacing: 3) {
            Image(systemName: "network").font(.system(size: 9, weight: .semibold))
            Text(name).font(.system(size: 10.5, weight: .medium)).lineLimit(1)
        }
        .padding(.horizontal, 5).padding(.vertical, 1)
        .background(Color.accentColor.opacity(0.14), in: Capsule())
        .foregroundStyle(Color.accentColor)
    }
}

/// 기다리는 일 카드 한 장: 카드 바탕이 통째로 단추다 (글자는 누름을 바탕으로 넘기고, 답 단추만 따로 받는다)
struct WaitCard<Content: View, Extra: View>: View {
    let accent: Bool
    let open: () -> Void
    @ViewBuilder let content: () -> Content
    @ViewBuilder var extra: () -> Extra

    var body: some View {
        HoverBox { hover in
            VStack(alignment: .leading, spacing: 8) {
                content().allowsHitTesting(false)
                extra()
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(10)
            .background {
                Button(action: open) {
                    RoundedRectangle(cornerRadius: 9)
                        .fill(Color(nsColor: .controlBackgroundColor))
                        .overlay(RoundedRectangle(cornerRadius: 9).fill(Color.primary.opacity(hover ? 0.05 : 0)))
                        .overlay(RoundedRectangle(cornerRadius: 9).strokeBorder(Color.primary.opacity(hover ? 0.18 : 0.08)))
                }
                .buttonStyle(.plain)
            }
            .overlay(alignment: .leading) { if accent { Rectangle().fill(Color.hfOrange).frame(width: 3).clipShape(RoundedRectangle(cornerRadius: 2)).allowsHitTesting(false) } }
            .onHover { inside in if inside { NSCursor.pointingHand.push() } else { NSCursor.pop() } }
        }
    }
}
extension WaitCard where Extra == EmptyView {
    init(accent: Bool, open: @escaping () -> Void, @ViewBuilder content: @escaping () -> Content) {
        self.init(accent: accent, open: open, content: content, extra: { EmptyView() })
    }
}

/// 질문 묶음의 고른 값 (@State 매크로 없이)
final class QuestionsModel: ObservableObject {
    /// 질문마다 고른 보기들
    @Published var picked: [Int: Set<String>] = [:]
    /// 질문마다 직접 적은 글 (적으면 보기 대신 이 글)
    @Published var typed: [Int: String] = [:]
}

/// 앱 세션의 보기 질문 묶음: 질문마다 보기를 고르거나(여럿 고르기면 여럿) 직접 적고 [보내기] 한 번으로 답한다
struct QuestionsForm: View {
    let questions: [WaitQuestion]
    let busy: Bool
    let send: ([String: String]) -> Void
    @StateObject private var m = QuestionsModel()

    func answer(_ i: Int) -> String? {
        let t = (m.typed[i] ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        if !t.isEmpty { return t }
        let q = questions[i]
        let picked = q.options.map(\.label).filter { m.picked[i]?.contains($0) ?? false }
        return picked.isEmpty ? nil : picked.joined(separator: ", ")
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            ForEach(Array(questions.enumerated()), id: \.offset) { i, q in
                VStack(alignment: .leading, spacing: 4) {
                    HStack(spacing: 6) {
                        if let h = q.header, !h.isEmpty {
                            Text(h).font(.system(size: 10.5, weight: .semibold)).padding(.horizontal, 5).padding(.vertical, 1)
                                .background(Color.accentColor.opacity(0.14), in: Capsule()).foregroundStyle(Color.accentColor)
                        }
                        if q.multi == true { Text("여러 개 고르기").font(.system(size: 10.5)).foregroundStyle(.secondary) }
                    }
                    Text(q.question).font(.system(size: 12.5, weight: .medium)).fixedSize(horizontal: false, vertical: true)
                    ForEach(q.options, id: \.label) { o in
                        let on = m.picked[i]?.contains(o.label) ?? false
                        Button {
                            var s = m.picked[i] ?? []
                            if q.multi == true { if on { s.remove(o.label) } else { s.insert(o.label) } } else { s = on ? [] : [o.label] }
                            m.picked[i] = s
                            m.typed[i] = ""
                        } label: {
                            HStack(alignment: .top, spacing: 6) {
                                Image(systemName: q.multi == true ? (on ? "checkmark.square.fill" : "square") : (on ? "largecircle.fill.circle" : "circle"))
                                    .font(.system(size: 12)).foregroundStyle(on ? Color.accentColor : .secondary)
                                VStack(alignment: .leading, spacing: 1) {
                                    Text(o.label).font(.system(size: 12))
                                    if let d = o.desc, !d.isEmpty { Text(d).font(.system(size: 11)).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true) }
                                }
                                Spacer(minLength: 0)
                            }
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain).disabled(busy)
                    }
                    TextField("직접 적기 (적으면 보기 대신 이 답을 보내요)", text: Binding(get: { m.typed[i] ?? "" }, set: { m.typed[i] = $0; if !$0.isEmpty { m.picked[i] = [] } }))
                        .textFieldStyle(.roundedBorder).font(.system(size: 12)).disabled(busy)
                }
            }
            let ready = questions.indices.allSatisfy { answer($0) != nil }
            HStack {
                Spacer()
                Button("보내기") {
                    var out: [String: String] = [:]
                    for i in questions.indices { if let a = answer(i) { out[questions[i].question] = a } }
                    send(out)
                }
                .controlSize(.small).keyboardShortcut(.defaultAction).disabled(busy || !ready)
                .help(ready ? "고른 답을 한 번에 보내요" : "모든 질문에 답해 주세요")
            }
        }
    }
}

/// 보기 답하기가 실패한 까닭 (기다리는 일 카드·현황 카드 안에, 없으면 아무것도 없음)
struct AnswerError: View {
    let text: String?
    var body: some View {
        if let text {
            Text(text).font(.system(size: 12)).foregroundStyle(Color(red: 0.9, green: 0.3, blue: 0.25)).fixedSize(horizontal: false, vertical: true)
        }
    }
}

struct FlowButtons: View {
    let options: [String]
    let busy: Bool
    let pick: (Int) -> Void
    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            ForEach(Array(options.enumerated()), id: \.offset) { i, label in
                Button { pick(i) } label: { Text("\(i + 1). \(label)").frame(maxWidth: .infinity, alignment: .leading) }
                    .controlSize(.small).disabled(busy)
            }
        }
    }
}

// ── 상태 줄 ──

struct StatusBar: View {
    @EnvironmentObject var store: Store
    @EnvironmentObject var wb: WB
    var body: some View {
        HStack(spacing: 14) {
            HStack(spacing: 5) {
                Circle().fill(store.serverOn ? (store.serverIssue == nil ? Color.green : Color.orange) : Color.gray).frame(width: 7, height: 7)
                Text(store.serverOn ? "서버 켜짐" : "서버 꺼짐")
                if !store.version.isEmpty { Text("v\(store.version)").font(.system(size: 11, design: .monospaced)).foregroundStyle(Color(white: 0.65)) }
            }
            .help(store.serverIssue ?? "")
            // 서버를 다시 띄우지 못했거나 비밀 값이 맞지 않으면: 까닭 · 다시 시도 · 기록 열기
            if let issue = store.serverIssue {
                let warn = Color(red: 1, green: 0.7, blue: 0.4)
                HStack(spacing: 8) {
                    Image(systemName: "exclamationmark.triangle.fill").font(.system(size: 10.5)).foregroundStyle(warn)
                    Text(issue).foregroundStyle(warn).lineLimit(1).truncationMode(.tail)
                    Button("다시 시도") { Task { await store.revive(); await store.fast() } }.buttonStyle(.plain).foregroundStyle(Color.white)
                        .help("서버를 찾거나 다시 띄워요")
                    if FileManager.default.fileExists(atPath: Server.shared.logFile.path) {
                        Button("기록 열기") { NSWorkspace.shared.open(Server.shared.logFile) }.buttonStyle(.plain).foregroundStyle(Color.white)
                            .help(Server.shared.logFile.path)
                    }
                }
                .help(issue)
            }
            // 남은 주간 사용량 (에이전트마다 "이번 주" 한도에서 남은 %, 20% 아래면 주황·5% 아래면 빨강). 올리면 5시간 한도·초기화 때까지
            let left = weekLeft
            if !left.isEmpty {
                HStack(spacing: 6) {
                    Text("이번 주 남음").foregroundStyle(Color(white: 0.6))
                    ForEach(left, id: \.0) { name, pct in
                        Text("\(name) \(pct)%").foregroundStyle(pct <= 5 ? Color(red: 1, green: 0.45, blue: 0.45) : pct < 20 ? Color(red: 1, green: 0.7, blue: 0.4) : Color(white: 0.79))
                    }
                }
                .help(usageHelp)
            }
            Spacer()
            let subs = store.sessions.filter { $0.isLive && ($0.helper_of?.auto ?? false) }.count
            if subs > 0 { Text("하위 세션 \(subs)") }
            // 나를 기다리는 일: 늘 보이고, 누르면 아래 패널을 펴고 접는다 (있으면 주황 점·글자)
            let waitN = store.waiting.count + store.waitOthers.count
            Button { wb.showPanel = waitN > 0 ? true : !wb.showPanel; wb.save() } label: {
                HStack(spacing: 5) {
                    Circle().fill(waitN > 0 ? Color.hfOrange : Color(white: 0.4)).frame(width: 7, height: 7)
                    Text("기다리는 일 \(waitN)")
                }
            }
            .buttonStyle(.plain)
            .foregroundStyle(waitN > 0 ? Color(red: 1, green: 0.7, blue: 0.54) : Color(white: 0.65))
            .help(wb.showPanel ? "아래 패널의 나를 기다리는 일 (⌃` 로 접기)" : "아래 패널을 펼쳐 나를 기다리는 일을 봐요 (⌃`)")
            Button { wb.nextTheme() } label: { Text("테마 \(wb.themeName)") }.buttonStyle(.plain).help("테마 바꾸기: 어둡게 → 밝게 → 시스템")
        }
        .font(.system(size: 12))
        .foregroundStyle(Color(white: 0.79))
        .padding(.horizontal, 12)
        .frame(height: 26)
        .background(Color(red: 0.08, green: 0.08, blue: 0.09))
    }

    /// 그 에이전트의 이번 주 한도 (Antigravity 는 "이번 주 · Gemini Models" 처럼 모델 묶음이 붙는다 — 첫 것)
    func week(_ a: AgentUsage?) -> Limit? {
        let l = a?.limits ?? []
        return l.first { $0.label == "이번 주" } ?? l.first { $0.label.hasPrefix("이번 주") }
    }
    /// [(에이전트, 남은 %)]
    var weekLeft: [(String, Int)] {
        guard let u = store.usage else { return [] }
        return [("Claude", week(u.claude)), ("Codex", week(u.codex)), ("Antigravity", week(u.antigravity))].compactMap { n, l in l.map { (n, max(0, 100 - Int($0.used.rounded()))) } }
    }
    var usageHelp: String {
        guard let u = store.usage else { return "" }
        func lines(_ name: String, _ a: AgentUsage?) -> [String] { (a?.limits ?? []).map { "\(name) \($0.label): \(max(0, 100 - Int($0.used.rounded())))% 남음 (\(Int($0.used.rounded()))% 씀)\($0.resets.map { " · \($0) 초기화" } ?? "")" } }
        return (lines("Claude", u.claude) + lines("Codex", u.codex) + lines("Antigravity", u.antigravity)).joined(separator: "\n")
    }
}

// ── 새 세션 ──

/// 프리셋 없이 늘 고를 수 있는 에이전트 (새 세션 창의 고른 값 → 에이전트 id · 이름). 처음 켠 사람도 바로 Claude Code·Codex·Antigravity 를 연다
let builtinAgents: [(tag: String, agent: String, name: String)] = [("__claude__", "claude", "Claude Code"), ("__codex__", "codex", "Codex"), ("__agy__", "agy", "Antigravity")]
func builtinAgent(_ tag: String?) -> (agent: String, name: String)? { builtinAgents.first { $0.tag == tag }.map { ($0.agent, $0.name) } }
/// 다른 Mac 의 폴더를 ~ 로 줄여 보인다 (/Users/<이름>/dev/x → ~/dev/x: 그 Mac 의 서버가 자기 홈으로 다시 편다)
func tildePath(_ p: String) -> String {
    let parts = p.split(separator: "/", omittingEmptySubsequences: false)
    guard parts.count >= 3, parts[0].isEmpty, parts[1] == "Users", !parts[2].isEmpty else { return p }
    return (["~"] + parts.dropFirst(3)).joined(separator: "/")
}

@MainActor final class SheetModel: ObservableObject {
    @Published var text = ""
    @Published var workspace = false
    @Published var error: String?
    @Published var busy = false
    /// 프리셋 원본 (도우미 트리를 사본으로 가져올 때)
    @Published var raw: [[String: Any]] = []
    /// 이 세션만의 도우미 구성: 고른 프리셋의 트리 사본 (프리셋은 그대로)
    @Published var tree: [[String: Any]] = []
    var treeFor: String?
    @Published var note: String?
    /// 프리셋 없이 고른 에이전트도 도우미를 붙일 수 있게 (처음엔 접어 두어 창을 단순하게)
    @Published var showHelpers = false
    /// 고른 Mac 의 에이전트 (서버에서 받아 오면 창이 목록·없음 표시를 다시 그리게 이 모델이 들고 있는다: 캔버스 모델의 값은 창이 지켜보지 않는다)
    @Published var agents: [AgentInfo] = []
    /// 다른 Mac 에 띄울 때: 그 Mac 에서 최근에 세션을 연 폴더 · 고른 폴더 (이 Mac 의 폴더 칸과 따로)
    @Published var folders: [String] = []
    @Published var remoteFolder = ""
    /// 몇 번째 읽기인가 (Mac 을 빨리 바꾸면 늦게 온 앞 Mac 의 답은 버린다)
    private var gen = 0
    /// 도우미 캔버스 (창 안에서만 고침: 맨 위는 "이 세션")
    let canvas = TreeCanvasModel()

    init() {
        canvas.rootEditable = false
        canvas.rootNote = "이 세션은 위에서 고른 에이전트나 프리셋의 설정으로 띄워요. 노드 오른쪽 점을 끌거나 위쪽 칩을 끌어다 놓아 도우미를 붙이고, 도우미를 누르면 여기서 설정을 고칠 수 있어요. 바꾼 구성은 이 세션에만 쓰고, 프리셋은 그대로예요."
        canvas.commit = { [weak self] _, root in
            self?.tree = root["helpers"] as? [[String: Any]] ?? []
            self?.sync()
            return nil
        }
    }

    /// 프리셋은 이 Mac 의 것 (설정을 그대로 실어 보내니 다른 Mac 에 띄울 때도 쓴다) · 에이전트·폴더는 고른 Mac 의 것
    func load(device: String? = nil) async {
        if let d = try? await Server.shared.raw("/api/presets"), let a = try? JSONSerialization.jsonObject(with: d) as? [[String: Any]] { raw = a }
        canvas.library = raw
        await loadDevice(device)
    }
    /// 고른 Mac 의 에이전트(설치됐나)와, 다른 Mac 이면 그 Mac 의 최근 폴더
    func loadDevice(_ device: String?) async {
        gen += 1
        let my = gen
        // 앞서 고른 Mac 의 것이 남아 "없음" 을 잘못 보이지 않게
        if !agents.isEmpty { agents = []; canvas.agents = [] }
        let a = try? await Server.shared.get("/api/agents", as: [AgentInfo].self, timeout: 15, device: device)
        guard my == gen else { return }
        if let a {
            if a != agents { agents = a }
            if a != canvas.agents { canvas.agents = a }
        }
        guard let device else { folders = []; return }
        var list: [String] = []
        if let d = try? await Server.shared.raw("/api/folders", timeout: 15, device: device), let a = try? JSONSerialization.jsonObject(with: d) as? [String] { list = a.map(tildePath) }
        guard my == gen else { return }
        folders = list
        let saved = prefs.string(forKey: "hf.folder.\(device)") ?? ""
        remoteFolder = saved.isEmpty ? list.first ?? "" : saved
    }
    /// 고른 프리셋이 바뀌면 그 도우미 트리를 사본으로
    func pick(_ id: String) {
        guard treeFor != id else { return }
        treeFor = id
        tree = raw.first { $0["id"] as? String == id }?["helpers"] as? [[String: Any]] ?? []
        canvas.sel = nil
        sync()
    }
    /// 고른 에이전트(또는 프리셋의 에이전트)가 고른 Mac 에 없으면 그 정보 (목록을 아직 못 읽었으면 nil)
    func missing(_ tag: String) -> AgentInfo? {
        guard let agent = builtinAgent(tag)?.agent ?? raw.first(where: { $0["id"] as? String == tag }).map({ $0["agent"] as? String ?? "claude" }) else { return nil }
        return agents.first { $0.id == agent && $0.ok == false }
    }
    /// 캔버스의 나무 = 이 세션(고른 에이전트·프리셋의 설정) + 지금 도우미 트리
    func sync() {
        let b = builtinAgent(treeFor)
        var root = raw.first { $0["id"] as? String == treeFor } ?? ["agent": b?.agent ?? "claude", "name": b?.name ?? ""]
        root["id"] = "s"
        root["name"] = "이 세션 · \(root["name"] as? String ?? "")"
        root["helpers"] = tree
        canvas.roots = [root]
    }
}

struct NewSessionSheet: View {
    @EnvironmentObject var store: Store
    @EnvironmentObject var wb: WB
    @Environment(\.dismiss) var dismiss
    @AppStorage("hf.preset") private var presetId = ""
    @AppStorage("hf.folder") private var folder = ""
    /// 세션을 띄울 Mac: "" 이면 이 Mac, 아니면 연결한 다른 Mac 의 id (마지막에 고른 것을 기억)
    @AppStorage("hf.newDevice", store: prefs) private var device = ""
    @StateObject private var m = SheetModel()

    /// 고른 다른 Mac (그 Mac 을 연결 목록에서 뺐으면 이 Mac)
    var dev: String? { store.peers.contains { $0.id == device } ? device : nil }
    var whereName: String { dev.map { store.peerName($0) } ?? "이 Mac" }
    /// 고른 Mac 에 닿나 (이 Mac 이면 늘)
    var reachable: Bool { dev.map { store.peerReachable($0) } ?? true }
    var chosenFolder: String { (dev == nil ? folder : m.remoteFolder).trimmingCharacters(in: .whitespaces) }

    /// 도우미 칸을 펼쳐 넓은 창으로 보이나
    var wide: Bool { presetId != "__shell__" && (builtinAgent(presetId) == nil || m.showHelpers) }

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text(dev == nil ? "새 세션" : "새 세션 · \(whereName)").font(.title2.bold())
            // 다른 Mac 을 연결해 두었으면: 어느 Mac 에서 띄울지
            if !store.peers.isEmpty {
                Picker("Mac", selection: $device) {
                    Text("이 Mac").tag("")
                    ForEach(store.peers) { p in Text(store.peerReachable(p.id) ? p.name : "\(p.name) (연결 안 됨)").tag(p.id) }
                }
                if dev != nil {
                    Text(reachable ? "세션은 \(whereName) 에서 실행돼요. 폴더·에이전트·도우미도 그 Mac 에 있는 것을 써요." : "\(whereName) 에 연결할 수 없어요. 그 Mac 이 켜져 있고 네트워크에 연결돼 있는지 확인해 주세요.")
                        .font(.system(size: 11.5)).foregroundStyle(reachable ? Color.secondary : Color.orange).fixedSize(horizontal: false, vertical: true)
                }
            }
            Picker("세션 종류", selection: $presetId) {
                // 셋 다 늘 보인다. 고른 Mac 에 없으면 "(이 Mac 에 없음)" 과 설치 명령
                ForEach(builtinAgents, id: \.tag) { b in
                    Text(m.missing(b.tag) == nil ? b.name : "\(b.name) (\(whereName) 에 없음)").tag(b.tag)
                }
                Text("터미널 (zsh)").tag("__shell__")
                if !store.presets.isEmpty {
                    Divider()
                    Section("저장한 프리셋") {
                        ForEach(store.presets) { p in Text("\(p.name)\(p.helperCount == 0 ? "" : " · 도우미 \(p.helperCount)")").tag(p.id) }
                    }
                }
            }
            if let a = m.missing(presetId) {
                Text("\(whereName) 에 \(a.name) 가 없어요. " + (a.install.map { "\(dev == nil ? "" : "그 Mac 의 ")터미널에서 \($0) 로 설치한 뒤 이 창을 다시 열어 주세요." } ?? "설치한 뒤 이 창을 다시 열어 주세요."))
                    .font(.callout).foregroundStyle(.orange).textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
            }
            HStack {
                if dev == nil {
                    TextField("폴더", text: $folder, prompt: Text("~/dev/my-project"))
                    Button("고르기…") {
                        let panel = NSOpenPanel()
                        panel.canChooseDirectories = true; panel.canChooseFiles = false; panel.allowsMultipleSelection = false
                        if panel.runModal() == .OK, let u = panel.url { folder = u.path.replacingOccurrences(of: NSHomeDirectory(), with: "~") }
                    }
                } else {
                    // 다른 Mac 의 폴더: 이 Mac 의 폴더 고르기 창으로는 못 고르니, 그 Mac 에서 최근에 세션을 연 폴더나 직접 적기
                    TextField("폴더", text: $m.remoteFolder, prompt: Text("\(whereName) 의 폴더 경로 (예: ~/dev/my-project)"))
                    Menu("최근 폴더") {
                        ForEach(m.folders, id: \.self) { f in Button(f) { m.remoteFolder = f } }
                    }
                    .fixedSize()
                    .disabled(m.folders.isEmpty)
                    .help(m.folders.isEmpty ? "\(whereName) 에서 최근에 세션을 연 폴더가 없어요. 폴더 경로를 직접 적어 주세요" : "\(whereName) 에서 최근에 세션을 연 폴더")
                }
            }
            VStack(alignment: .leading, spacing: 3) {
                Toggle("worktree로 작업 (git 저장소만)", isOn: $m.workspace)
                // 무엇을 하는지 바로 보이게 (웹의 새 세션 창과 같은 설명)
                Text("원래 폴더는 그대로 두고 git worktree 에서 일해요 (커밋 안 한 변경까지 담아 만들어요). 끝나면 세션의 [바뀐 내용]에서 원래 폴더에 넣거나, 브랜치로 남기거나, 버려요. 같은 저장소에서 세션 여러 개를 서로 부딪치지 않게 돌릴 때 좋아요.")
                    .font(.system(size: 11.5)).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            }
            if presetId != "__shell__" {
                if wide {
                    helpersBox
                } else {
                    HStack(spacing: 8) {
                        Text("도우미 없이 시작해요").font(.system(size: 12)).foregroundStyle(.secondary)
                        Button("도우미 붙이기…") { m.showHelpers = true }.controlSize(.small)
                            .help("다른 에이전트 세션을 붙여 두면 이 세션이 검토나 이미지 생성 같은 일을 맡길 수 있어요. 시작한 뒤에도 세션 위쪽 [도우미 연결] 로 붙일 수 있어요")
                    }
                }
                TextField("첫 마디 (선택)", text: $m.text, axis: .vertical).lineLimit(2...4)
            }
            if let e = m.error { Text(e).foregroundStyle(.red).font(.callout) }
            HStack {
                Button("프리셋 관리…") { dismiss(); wb.openWeb("#presets") }.help("모델·권한·도우미를 미리 정해 둔 프리셋을 만들고 고쳐요")
                Spacer()
                Button("취소") { dismiss() }.keyboardShortcut(.cancelAction)
                Button("시작") { start() }.keyboardShortcut(.defaultAction).disabled(m.busy || chosenFolder.isEmpty || m.missing(presetId) != nil || !reachable)
            }
        }
        .padding(22)
        .frame(width: wide ? 900 : 560)
        // 고른 값이 없거나 지워진 프리셋이면 Claude Code 로 (예전처럼 첫 프리셋·터미널로 두지 않는다)
        .onAppear {
            if !(presetId == "__shell__" || builtinAgent(presetId) != nil || store.presets.contains { $0.id == presetId }) { presetId = "__claude__" }
            // 기억해 둔 Mac 을 연결 목록에서 뺐으면 이 Mac 으로
            if dev == nil, !device.isEmpty { device = "" }
        }
        .task {
            await m.load(device: dev); m.pick(presetId)
            // 시험: HF_NEWSESSION_START=<초> 면 그만큼 뒤에 [시작] 을 누른 것처럼
            if let w = ProcessInfo.processInfo.environment["HF_NEWSESSION_START"].flatMap(Double.init) {
                try? await Task.sleep(nanoseconds: UInt64(w * 1_000_000_000))
                start()
            }
        }
        .onChange(of: presetId) { _, v in m.pick(v) }
        .onChange(of: device) { _, _ in Task { await m.loadDevice(dev) } }
    }

    /// 도우미 구성: 고른 프리셋의 트리 사본을 캔버스에서 이 세션만 고친다 (점을 끌어 잇기·칩 끌어 놓기·옆 칸에서 고치기)
    var helpersBox: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack {
                Text("도우미").font(.system(size: 12, weight: .medium)).foregroundStyle(.secondary)
                Text(m.tree.isEmpty ? "없이 시작해요 (시작한 뒤에도 세션 위쪽 [도우미 연결] 로 붙일 수 있어요)" : "\(presetCount(m.tree))개 — 이 세션이 필요할 때 띄워 일을 맡겨요")
                    .font(.system(size: 11.5)).foregroundStyle(.secondary)
                Spacer()
                Button("프리셋으로 저장…") { saveTree() }.controlSize(.small).disabled(presetId == "__shell__").help("고른 에이전트나 프리셋의 설정과 현재 도우미 구성을 새 프리셋으로 저장해요")
            }
            TreeCanvas(m: m.canvas, compact: true)
            if let n = m.note { Text(n).font(.system(size: 11.5)).foregroundStyle(.orange) }
        }
    }

    /// 고른 프리셋의 설정 + 지금 도우미 구성 → 새 프리셋
    func saveTree() {
        guard var p = m.raw.first(where: { $0["id"] as? String == presetId }) ?? builtinAgent(presetId).map({ ["agent": $0.agent, "name": $0.name] as [String: Any] }) else { return }
        let a = NSAlert()
        a.messageText = "프리셋으로 저장"
        a.informativeText = "고른 에이전트나 프리셋의 설정과 현재 도우미 구성을 새 프리셋으로 저장해요."
        let tf = NSTextField(frame: NSRect(x: 0, y: 0, width: 280, height: 24))
        tf.stringValue = "\(p["name"] as? String ?? "") 팀"
        a.accessoryView = tf
        a.addButton(withTitle: "저장"); a.addButton(withTitle: "취소")
        guard a.runModal() == .alertFirstButtonReturn else { return }
        p["id"] = ""; p["name"] = tf.stringValue; p["helpers"] = m.tree
        Task {
            do {
                let q = try await Server.shared.post("/api/preset/save", ["preset": p])
                await store.loadPresets(); await m.load()
                if let id = q["id"] as? String { m.treeFor = id; presetId = id; m.sync() }
                m.note = "프리셋으로 저장했어요"
            } catch { m.error = error.localizedDescription }
        }
    }

    func start() {
        m.busy = true; m.error = nil
        let dev = self.dev
        var body: [String: Any] = ["folder": chosenFolder]
        var title = "터미널"
        if presetId == "__shell__" { body["agent"] = "shell" } else if let b = builtinAgent(presetId) {
            // 프리셋 없이: 그 에이전트의 기본 설정으로 (모델·권한은 그 CLI 의 기본값)
            title = b.name
            body["agent"] = b.agent
            body["helpers"] = m.tree
            if !m.text.trimmingCharacters(in: .whitespaces).isEmpty { body["text"] = m.text }
        } else if let p = store.presets.first(where: { $0.id == presetId }) {
            title = p.name
            body["agent"] = p.agent ?? "claude"
            // 도우미는 창에서 짠 트리 (프리셋의 트리를 그대로 두었으면 그 사본, 다 뺐으면 빈 트리)
            body["helpers"] = m.tree
            for (k, v) in [("model", p.model), ("effort", p.effort), ("mode", p.mode), ("sandbox", p.sandbox), ("approval", p.approval)] { if let v, !v.isEmpty { body[k] = v } }
            if let t = p.tools, !t.isEmpty { body["tools"] = t }
            if let d = p.deny, !d.isEmpty { body["deny"] = d }
            if !m.text.trimmingCharacters(in: .whitespaces).isEmpty { body["text"] = m.text }
        }
        if m.workspace { body["workspace"] = true }
        Task {
            do {
                // 다른 Mac 이면 이 앱 서버가 그 Mac 으로 넘긴다 (/api/peer/<id>/term/start): 세션·도우미가 그 Mac 에서 뜬다
                let r = try await Server.shared.post("/api/term/start", body, device: dev)
                if let dev {
                    prefs.set(m.remoteFolder, forKey: "hf.folder.\(dev)")
                    await store.loadRemote(full: false)
                } else {
                    await store.fast()
                }
                if let sid = r["sid"] as? String { wb.openSession(sid, title: dev == nil ? title : "\(title) · \(whereName)", device: dev) }
                dismiss()
            } catch { m.error = error.localizedDescription }
            m.busy = false
        }
    }
}
