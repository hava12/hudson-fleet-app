// 설정 창 (⌘,): 작업대와 따로 뜨는 창. IntelliJ Settings 처럼 왼쪽에 찾기 + 묶음 목록, 오른쪽에 경로 머리줄 + 고른 항목, 아래에 닫기.
// 바꾼 것은 바로 적용된다 (적용·확인 단추 없이). 고른 항목은 기억해 다음에 열면 그 자리.
import AppKit
import SwiftUI

enum SetPane: String, CaseIterable, Identifiable {
    case look, term, mcp, hook, out, remote, update, perm, keep, dirs
    var id: String { rawValue }
    var title: String {
        switch self {
        case .look: "화면"
        case .term: "터미널"
        case .mcp: "MCP 연결"
        case .hook: "도우미 알림 (훅)"
        case .out: "터미널로 옮기기"
        case .remote: "다른 컴퓨터"
        case .update: "업데이트"
        case .perm: "macOS 권한"
        case .keep: "기록 보관"
        case .dirs: "폴더"
        }
    }
    var icon: String {
        switch self {
        case .look: "paintpalette"
        case .term: "terminal"
        case .mcp: "point.3.connected.trianglepath.dotted"
        case .hook: "bell"
        case .out: "arrow.up.forward.app"
        case .remote: "network"
        case .update: "arrow.down.circle"
        case .perm: "lock.shield"
        case .keep: "archivebox"
        case .dirs: "folder"
        }
    }
    /// 찾기에 걸리는 낱말 (제목 말고도)
    var words: String {
        switch self {
        case .look: "테마 어둡게 밝게 시스템 다크 라이트 색"
        case .term: "글자 글꼴 폰트 크기 한글 고정폭 ghostty 색 컬러 테마 배경 바탕 어둡게 밝게 팔레트 color theme"
        case .mcp: "claude code 작업 기록 도구 서버 설치 연결"
        case .hook: "훅 hook 알림 도우미 부탁 답"
        case .out: "ghostty 기본 터미널 밖의 터미널 옮기기 앱"
        case .remote: "원격 중계 relay 맥북 연결 코드 ssh 입구 잠자기 sleep"
        case .update: "버전 새 버전 릴리스 github 받기"
        case .perm: "권한 전체 디스크 문서 데스크탑 다운로드 허용"
        case .keep: "보관 기간 지우기 로그 용량 일"
        case .dirs: "폴더 경로 job 기록 데이터"
        }
    }
}

/// 왼쪽 목록의 묶음 (IntelliJ 의 Appearance & Behavior · Editor … 처럼)
let setGroups: [(name: String, panes: [SetPane])] = [
    ("모양", [.look, .term]),
    ("Claude Code", [.mcp, .hook, .out]),
    ("연결", [.remote]),
    ("앱", [.update, .perm, .keep, .dirs]),
]

@MainActor final class SetNav: ObservableObject {
    static let shared = SetNav()
    @Published var pane: SetPane = SetPane(rawValue: pref("hf.setPane") as? String ?? "") ?? .look {
        didSet { prefs.set(pane.rawValue, forKey: "hf.setPane") }
    }
    @Published var q = ProcessInfo.processInfo.environment["HF_SET_Q"] ?? ""
    @Published var folded: Set<String> = Set((pref("hf.setFolded") as? [String]) ?? []) {
        didSet { prefs.set(Array(folded), forKey: "hf.setFolded") }
    }

    func pickVisible() {
        if !matches(pane), let f = setGroups.flatMap(\.panes).first(where: matches) { pane = f }
    }

    func matches(_ p: SetPane) -> Bool {
        let words = q.lowercased().split(separator: " ").map(String.init)
        guard !words.isEmpty else { return true }
        let group = setGroups.first { $0.panes.contains(p) }?.name ?? ""
        let hay = "\(p.title) \(group) \(p.words)".lowercased()
        return words.allSatisfy { hay.contains($0) }
    }
}

struct SettingsWindow: View {
    @EnvironmentObject var wb: WB
    @ObservedObject var nav = SetNav.shared
    @Environment(\.dismissWindow) private var dismissWindow
    @Environment(\.openWindow) private var openWindow
    @FocusState private var searchFocus: Bool

    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 0) {
                sidebar.frame(width: 250)
                Divider()
                VStack(spacing: 0) {
                    header
                    Divider()
                    SettingsView(pane: nav.pane)
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
            Divider()
            footer
        }
        .frame(minWidth: 820, minHeight: 540)
        .background(Color.uiGround)
        .onAppear {
            // 작업대 창이 닫혀 있으면 여기서 다시 연다 ("다른 컴퓨터 설정 열기" 등)
            wb.openMainWindow = { [openWindow] in openWindow(id: "main") }
            // 시험(HF_PREFS) 때는 사람이 쓰는 앱 뒤로
            if ProcessInfo.processInfo.environment["HF_PREFS"] != nil {
                DispatchQueue.main.asyncAfter(deadline: .now() + 0.3) { NSApp.windows.first { $0.title == "설정" }?.orderBack(nil) }
            }
        }
    }

    // 왼쪽: 찾기 + 묶음 목록 (찾는 중에는 맞는 것만, 묶음은 다 펼쳐서)
    var sidebar: some View {
        let searching = !nav.q.trimmingCharacters(in: .whitespaces).isEmpty
        let groups = setGroups.map { (name: $0.name, panes: $0.panes.filter(nav.matches)) }.filter { !$0.panes.isEmpty }
        return VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 6) {
                Image(systemName: "magnifyingglass").font(.system(size: 11.5)).foregroundStyle(.secondary)
                TextField("찾기", text: $nav.q)
                    .textFieldStyle(.plain).font(.system(size: 13))
                    .focused($searchFocus)
                    .onSubmit { if let f = groups.first?.panes.first { nav.pane = f } }
                if searching {
                    Button { nav.q = "" } label: { Image(systemName: "xmark.circle.fill").font(.system(size: 11.5)) }
                        .buttonStyle(.plain).foregroundStyle(.secondary).help("찾기 지우기")
                }
            }
            .padding(.horizontal, 9).frame(height: 28)
            .background(Color.uiPanel, in: RoundedRectangle(cornerRadius: 7))
            .overlay(RoundedRectangle(cornerRadius: 7).strokeBorder(searchFocus ? Color.accentColor.opacity(0.7) : Color.uiLine))
            .padding(.horizontal, 12).padding(.top, 14).padding(.bottom, 10)

            ScrollView {
                VStack(alignment: .leading, spacing: 1) {
                    if groups.isEmpty {
                        Text("맞는 설정이 없어요").font(.system(size: 12.5)).foregroundStyle(Color.uiInk3).padding(.horizontal, 16).padding(.vertical, 6)
                    }
                    ForEach(groups, id: \.name) { g in
                        let open = searching || !nav.folded.contains(g.name)
                        Button {
                            if nav.folded.contains(g.name) { nav.folded.remove(g.name) } else { nav.folded.insert(g.name) }
                        } label: {
                            HStack(spacing: 5) {
                                Image(systemName: open ? "chevron.down" : "chevron.right").font(.system(size: 9, weight: .bold)).frame(width: 10)
                                Text(g.name).font(.system(size: 12.5, weight: .semibold))
                                Spacer(minLength: 0)
                            }
                            .foregroundStyle(Color.uiInk2)
                            .padding(.horizontal, 12).frame(height: 26)
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .padding(.top, 4)
                        if open {
                            ForEach(g.panes) { p in row(p) }
                        }
                    }
                }
                .padding(.bottom, 12)
            }
        }
        .background(Color.dyn(0xF3F4F6, 0x1B1C1F))
        // 찾는 중에 고른 항목이 목록에서 빠지면 맞는 첫 항목을 고른다 (창을 열 때 찾기 글이 남아 있어도)
        .onChange(of: nav.q) { _, _ in nav.pickVisible() }
        .onAppear { nav.pickVisible() }
    }

    func row(_ p: SetPane) -> some View {
        let on = nav.pane == p
        return Button { nav.pane = p } label: {
            HStack(spacing: 8) {
                Image(systemName: p.icon).font(.system(size: 12)).frame(width: 18)
                Text(p.title).font(.system(size: 13)).lineLimit(1)
                Spacer(minLength: 0)
            }
            .foregroundStyle(on ? Color.white : Color.uiInk)
            .padding(.leading, 26).padding(.trailing, 10).frame(height: 28)
            .background(on ? Color.accentColor : Color.clear, in: RoundedRectangle(cornerRadius: 6))
            .padding(.horizontal, 6)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }

    // 오른쪽 위: 경로 (설정 › 묶음 › 항목)
    var header: some View {
        let group = setGroups.first { $0.panes.contains(nav.pane) }?.name ?? ""
        return HStack(spacing: 6) {
            Text(group).font(.system(size: 13)).foregroundStyle(Color.uiInk3)
            Image(systemName: "chevron.right").font(.system(size: 9, weight: .semibold)).foregroundStyle(Color.uiInk3)
            Text(nav.pane.title).font(.system(size: 14, weight: .semibold)).foregroundStyle(Color.uiInk)
            Spacer()
        }
        .padding(.horizontal, 26).frame(height: 44)
        .background(Color.uiPanel)
    }

    // 아래: 바로 적용된다는 안내 + 닫기 (Esc)
    var footer: some View {
        HStack(spacing: 10) {
            Image(systemName: "checkmark.circle").font(.system(size: 11.5)).foregroundStyle(Color.uiInk3)
            Text("바꾼 것은 바로 적용돼요").font(.system(size: 12)).foregroundStyle(Color.uiInk3)
            Spacer()
            Button("닫기") { dismissWindow(id: "settings") }
                .keyboardShortcut(.cancelAction)
                .controlSize(.large)
        }
        .padding(.horizontal, 16).frame(height: 50)
        .background(Color.uiPanel)
    }
}

/// 메뉴의 "설정…" (⌘,): 설정 창을 연다
struct SettingsMenuButton: View {
    @Environment(\.openWindow) private var openWindow
    var body: some View {
        Button("설정…") { openWindow(id: "settings") }.keyboardShortcut(",", modifiers: .command)
    }
}
