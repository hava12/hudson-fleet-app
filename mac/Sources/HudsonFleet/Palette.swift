// 명령 팔레트 (⌘⇧P · ⌘K): 화면·세션·프로젝트·열린 탭·명령을 글자로 찾아 바로 연다. ↑↓ 고르기, Enter 열기, Esc 닫기
import AppKit
import SwiftUI

struct PItem: Identifiable {
    let id: String
    let icon: String
    let title: String
    let sub: String
    let run: () -> Void
}

@MainActor final class PaletteModel: ObservableObject {
    @Published var query = ""
    @Published var index = 0
}

struct PaletteView: View {
    @EnvironmentObject var wb: WB
    @EnvironmentObject var store: Store
    @StateObject private var m = PaletteModel()
    @FocusState private var focused: Bool

    var items: [PItem] {
        var out: [PItem] = []
        let screens: [(String, String, String)] = [("현황", "#live", "square.grid.2x2"), ("Tasks", "#tasks", "checklist"), ("Workflows", "#flows", "point.3.connected.trianglepath.dotted"), ("Projects", "#para", "folder"), ("Job", "#jobs", "play.rectangle"), ("프리셋", "#presets", "square.stack.3d.up"), ("GitHub", "#github", "hf.github"), ("확장 — 플러그인·스킬·MCP", "#extensions", "puzzlepiece.extension"), ("설정", "#settings", "gearshape")]
        for (n, h, i) in screens { out.append(PItem(id: "s\(h)", icon: i, title: n, sub: "화면", run: { [wb] in wb.openWeb(h) })) }
        for (s, _) in store.liveTree() {
            out.append(PItem(id: "x\(s.sid)", icon: s.agent == "shell" ? "terminal" : "bubble.left.and.text.bubble.right", title: s.label, sub: ["열린 세션", s.model_name, s.cwd.map { $0.replacingOccurrences(of: NSHomeDirectory(), with: "~") }].compactMap { $0 }.joined(separator: " · "), run: { [wb] in wb.openSession(s.sid, title: s.label) }))
        }
        for p in store.projects where !p.archived { out.append(PItem(id: "p\(p.id)", icon: "folder", title: p.name, sub: "프로젝트", run: { [wb] in wb.openWeb("#para-\(p.id)") })) }
        let cmds: [(String, String, String, () -> Void)] = [
            ("새 세션…", "명령 · ⌘N", "plus", { [wb] in wb.newSession = true }),
            ("시작하기 안내", "명령 · 처음 쓰는 사람을 위한 안내 (도움말 메뉴에도 있어요)", "list.bullet.clipboard", { [wb] in OnboardModel.reopen(wb) }),
            ("오른쪽으로 나누기", "명령 · ⌘\\", "rectangle.split.2x1", { [wb] in wb.splitActive() }),
            ("칸 하나로 합치기", "명령", "rectangle", { [wb] in wb.joinAll() }),
            ("다음 칸으로 초점", "명령 · ⌃⌘→", "arrow.right.square", { [wb] in wb.focusGroup(1) }),
            ("탐색 보이기/숨기기", "명령 · ⌘B", "sidebar.left", { [wb] in wb.showExplorer.toggle(); wb.save() }),
            ("세션 머리줄 한 줄/펼치기", "명령", "rectangle.compress.vertical", { [wb] in wb.headCompact.toggle(); wb.save() }),
            ("아래 패널 접기/펴기", "명령 · ⌃`", "rectangle.bottomthird.inset.filled", { [wb] in wb.showPanel.toggle(); wb.save() }),
            ("테마: 밝게", "명령", "sun.max", { [wb] in wb.setTheme("light") }),
            ("테마: 어둡게", "명령", "moon", { [wb] in wb.setTheme("dark") }),
            ("테마: 시스템", "명령", "circle.lefthalf.filled", { [wb] in wb.setTheme("") }),
            ("탭 닫기", "명령 · ⌘W", "xmark", { [wb] in wb.closeActive() }),
        ]
        for (n, sub, i, run) in cmds { out.append(PItem(id: "c\(n)", icon: i, title: n, sub: sub, run: run)) }
        for t in wb.tabs { out.append(PItem(id: "t\(t.id)", icon: "square.on.square", title: t.title, sub: "열린 탭", run: { [wb] in wb.select(t.id) })) }
        let q = m.query.trimmingCharacters(in: .whitespaces).lowercased()
        if q.isEmpty { return out }
        let words = q.split(separator: " ").map(String.init)
        return out.filter { it in let hay = (it.title + " " + it.sub).lowercased(); return words.allSatisfy { hay.contains($0) } }
    }

    var body: some View {
        let list = items
        let sel = min(m.index, max(list.count - 1, 0))
        ZStack(alignment: .top) {
            Color.black.opacity(0.12).ignoresSafeArea().onTapGesture { wb.palette = false }
            VStack(spacing: 0) {
                HStack(spacing: 8) {
                    Image(systemName: "magnifyingglass").foregroundStyle(.secondary)
                    TextField("화면·세션·프로젝트·명령 찾기", text: $m.query)
                        .textFieldStyle(.plain).font(.system(size: 15))
                        .focused($focused)
                        .onSubmit { run(list, sel) }
                        .onChange(of: m.query) { _, _ in m.index = 0 }
                        .onKeyPress(.downArrow) { m.index = min(sel + 1, max(list.count - 1, 0)); return .handled }
                        .onKeyPress(.upArrow) { m.index = max(sel - 1, 0); return .handled }
                        .onKeyPress(.escape) { wb.palette = false; return .handled }
                }
                .padding(.horizontal, 14).frame(height: 46)
                Divider()
                ScrollViewReader { proxy in
                    ScrollView {
                        VStack(spacing: 0) {
                            ForEach(Array(list.prefix(80).enumerated()), id: \.element.id) { i, it in
                                Button { run(list, i) } label: {
                                    HStack(spacing: 10) {
                                        HFIcon(name: it.icon, size: 13).frame(width: 18).foregroundStyle(i == sel ? Color.white : Color.secondary)
                                        Text(it.title).lineLimit(1)
                                        Spacer(minLength: 8)
                                        Text(it.sub).font(.system(size: 11.5)).lineLimit(1).truncationMode(.middle).foregroundStyle(i == sel ? Color.white.opacity(0.85) : Color.secondary)
                                    }
                                    .font(.system(size: 13))
                                    .foregroundStyle(i == sel ? Color.white : Color.primary)
                                    .padding(.horizontal, 12).frame(height: 32)
                                    .background(i == sel ? Color.accentColor : Color.clear, in: RoundedRectangle(cornerRadius: 6))
                                    .contentShape(Rectangle())
                                }
                                .buttonStyle(.plain)
                                .id(i)
                            }
                            if list.isEmpty { Text("찾은 것이 없어요").foregroundStyle(.secondary).padding(16) }
                        }
                        .padding(6)
                    }
                    .frame(height: min(CGFloat(max(min(list.count, 80), 1)) * 32 + 12, 380))
                    .onChange(of: m.index) { _, v in proxy.scrollTo(v, anchor: .center) }
                }
            }
            .frame(width: 600)
            .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 12))
            .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(Color.primary.opacity(0.12)))
            .shadow(color: .black.opacity(0.25), radius: 24, y: 10)
            .padding(.top, 70)
        }
        .onAppear { m.query = ProcessInfo.processInfo.environment["HF_PALETTE_Q"] ?? ""; m.index = 0; DispatchQueue.main.async { focused = true } }
    }

    func run(_ list: [PItem], _ i: Int) {
        guard list.indices.contains(i) else { return }
        wb.palette = false
        list[i].run()
    }
}
