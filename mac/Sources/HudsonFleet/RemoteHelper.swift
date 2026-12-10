// 다른 Mac 의 도우미 (#468, 네이티브)
// - 부탁하는 쪽: 세션 머리줄 [더 보기] → [다른 Mac 의 도우미 연결…] 창. 연결한 다른 Mac 을 고르면 그 Mac 이 빌려주는 프리셋·열린 세션
//   (/api/peer/<기기>/helper/lend)이 보이고, 고르면 이 세션의 도우미로 잇는다 (/api/helper/link 의 peer). 부탁은 그 Mac 에서 처리된다
// - 빌려주는 쪽: 설정 → 다른 컴퓨터의 [다른 Mac 이 이 Mac 의 도우미 쓰기] 칸 (LendSection): 켜기·폴더·받은 부탁 기록
// 시험: HF_OPEN="remotehelper:<세션 id>" 면 그 세션의 창을 연다
import SwiftUI

/// 다른 Mac 의 도우미 연결 창을 띄울 세션
struct RemoteHelperTarget: Identifiable, Equatable { let id: String }

@MainActor final class RemoteHelperModel: ObservableObject {
    @Published var peer = ""
    @Published var offer: [String: Any]?
    @Published var loading = false
    @Published var error: String?
    /// 고른 것: "p:<프리셋 id>" · "s:<세션 id>"
    @Published var pick = "" { didSet { if oldValue != pick { role = pickedName.map { String($0.prefix(40)) } ?? role } } }
    @Published var role = ""
    @Published var waitMin = 30
    @Published var busy = false

    var presets: [[String: Any]] { offer?["presets"] as? [[String: Any]] ?? [] }
    var sessions: [[String: Any]] { offer?["sessions"] as? [[String: Any]] ?? [] }
    var on: Bool { offer?["on"] as? Bool == true }
    var macName: String { offer?["name"] as? String ?? "다른 Mac" }
    var picked: [String: Any]? {
        if pick.hasPrefix("p:") { return presets.first { $0["id"] as? String == String(pick.dropFirst(2)) } }
        if pick.hasPrefix("s:") { return sessions.first { $0["sid"] as? String == String(pick.dropFirst(2)) } }
        return nil
    }
    var pickedName: String? { picked.flatMap { ($0["name"] as? String) ?? ($0["title"] as? String) } }

    func load() async {
        guard !peer.isEmpty else { return }
        loading = true; error = nil; offer = nil; pick = ""
        defer { loading = false }
        do {
            let d = try await Server.shared.raw("/api/peer/\(peer)/helper/lend", timeout: 25)
            let v = (try? JSONSerialization.jsonObject(with: d) as? [String: Any]) ?? [:]
            if let e = v["error"] as? String, v["on"] == nil { error = e; return }
            offer = v
            // 시험: HF_REMOTE_PICK="p:<프리셋 id>" 면 그것을 고른 채로
            if let p = ProcessInfo.processInfo.environment["HF_REMOTE_PICK"] { pick = p }
        } catch { self.error = error.localizedDescription }
    }

    /// 잇기 → 실패하면 까닭
    /// peerName: 이 Mac 이 그 Mac 을 부르는 이름 (다른 컴퓨터 목록의 이름)
    func link(owner: String, peerName: String?) async -> String? {
        guard let p = picked else { return "빌릴 프리셋이나 세션을 골라 주세요" }
        let r = role.trimmingCharacters(in: .whitespaces)
        guard !r.isEmpty else { return "역할 이름을 적어 주세요" }
        busy = true
        defer { busy = false }
        var body: [String: Any] = ["owner": owner, "role": r, "peer": peer, "peer_label": "\(peerName ?? macName) · \(pickedName ?? r)"]
        if pick.hasPrefix("p:") {
            body["preset"] = String(pick.dropFirst(2))
            body["spec"] = ["name": r, "agent": p["agent"] as? String ?? "claude", "desc": p["desc"] as? String ?? "", "mode": p["mode"] as? String ?? ""] as [String: Any]
        } else {
            body["sid"] = String(pick.dropFirst(2))
            body["spec"] = ["name": r, "agent": p["agent"] as? String ?? "claude"] as [String: Any]
        }
        if waitMin != 30 { body["wait_min"] = waitMin }
        do { _ = try await Server.shared.post("/api/helper/link", body); return nil } catch { return error.localizedDescription }
    }
}

struct RemoteHelperSheet: View {
    @EnvironmentObject var store: Store
    @EnvironmentObject var wb: WB
    @Environment(\.dismiss) private var dismiss
    let sid: String
    @StateObject private var m = RemoteHelperModel()

    var peers: [PeerInfo] { store.peers }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("다른 Mac 의 도우미 연결").font(.system(size: 17, weight: .semibold))
            Text("연결한 다른 Mac 의 프리셋이나 열린 세션에 이 세션의 일을 맡겨요. 부탁은 그 Mac 에서 처리되고, 답과 그림을 이 Mac 으로 가져와요. 그 Mac 의 설정 → 다른 컴퓨터에서 빌려주기를 켜 둬야 해요.")
                .font(.system(size: 12.5)).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            if peers.isEmpty {
                Text("연결한 다른 Mac 이 없어요. 설정 → 다른 컴퓨터에서 먼저 연결해요.").font(.system(size: 12.5)).foregroundStyle(.orange)
            } else {
                HStack {
                    Text("Mac").font(.system(size: 12, weight: .medium)).foregroundStyle(.secondary)
                    Picker("", selection: $m.peer) {
                        Text("고르기").tag("")
                        ForEach(peers) { p in Text(p.name).tag(p.id) }
                    }
                    .labelsHidden().frame(width: 260)
                    if m.loading { ProgressView().controlSize(.small) }
                    Spacer()
                    if !m.peer.isEmpty { Button("다시 읽기") { Task { await m.load() } }.controlSize(.small) }
                }
                if let e = m.error { Text(e).font(.system(size: 12.5)).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true) }
                if let o = m.offer, !m.on {
                    Text(o["error"] as? String ?? "그 Mac 은 빌려주기를 켜지 않았어요").font(.system(size: 12.5)).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
                }
                if m.on { choices }
            }
            HStack {
                Spacer()
                Button("취소") { dismiss() }.keyboardShortcut(.cancelAction)
                Button(m.busy ? "잇는 중…" : "연결") {
                    Task {
                        let name = peers.first { $0.id == m.peer }?.name
                        if let e = await m.link(owner: sid, peerName: name) { m.error = e; return }
                        wb.flashHead(sid, "\"\(m.role)\" — \(name ?? m.macName) 의 도우미를 연결했어요")
                        dismiss()
                    }
                }
                .buttonStyle(.borderedProminent).keyboardShortcut(.defaultAction).disabled(m.picked == nil || m.busy)
            }
        }
        .padding(20)
        .frame(width: 560)
        .task {
            if m.peer.isEmpty, let first = peers.first(where: { $0.connected != false }) ?? peers.first { m.peer = first.id }
        }
        .onChange(of: m.peer) { _, _ in Task { await m.load() } }
    }

    @ViewBuilder var choices: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 4) {
                Text("프리셋 — 꺼져 있으면 그 Mac 이 띄워요").font(.system(size: 11.5, weight: .semibold)).foregroundStyle(.secondary)
                if m.presets.isEmpty { Text("없어요").font(.system(size: 12)).foregroundStyle(Color.uiInk3) }
                ForEach(m.presets.indices, id: \.self) { i in
                    let p = m.presets[i]
                    row("p:\(p["id"] as? String ?? "")", agent: p["agent"] as? String, title: p["name"] as? String ?? "",
                        sub: [p["desc"] as? String, (p["mode"] as? String) == "bypassPermissions" ? "모든 도구 허용" : nil].compactMap { $0?.isEmpty == false ? $0 : nil }.joined(separator: " · "))
                }
                Text("열린 세션 — 그 Mac 에서 열려 있는 동안만").font(.system(size: 11.5, weight: .semibold)).foregroundStyle(.secondary).padding(.top, 6)
                if m.sessions.isEmpty { Text("없어요").font(.system(size: 12)).foregroundStyle(Color.uiInk3) }
                ForEach(m.sessions.indices, id: \.self) { i in
                    let s = m.sessions[i]
                    row("s:\(s["sid"] as? String ?? "")", agent: s["agent"] as? String, title: s["title"] as? String ?? "세션", sub: s["folder"] as? String ?? "")
                }
            }
        }
        // 창이 내용 크기로 잡히므로 목록 높이를 정해 준다 (안 정하면 0 으로 접힘)
        .frame(height: min(260, CGFloat(max(1, m.presets.count) + max(1, m.sessions.count)) * 36 + 50))
        if m.picked != nil {
            HStack(spacing: 10) {
                Text("역할 이름").font(.system(size: 12, weight: .medium)).foregroundStyle(.secondary)
                TextField("예: 그림 그리기", text: $m.role).textFieldStyle(.roundedBorder).frame(width: 200)
                Text("기다리는 시간").font(.system(size: 12, weight: .medium)).foregroundStyle(.secondary)
                Picker("", selection: $m.waitMin) { ForEach(presetWaitOpts, id: \.self) { w in Text("\(waitLabel(w))\(w == 30 ? " (기본)" : "")").tag(w) } }.labelsHidden().frame(width: 130)
            }
            if (m.picked?["mode"] as? String) == "bypassPermissions" {
                Text("이 프리셋은 그 Mac 에서 모든 도구를 묻지 않고 써요. 맡긴 일이 그 Mac 의 파일을 묻지 않고 바꿀 수 있어요.")
                    .font(.system(size: 12)).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
            }
            Text("그 Mac 의 도우미는 이 Mac 의 파일을 볼 수 없어요. 필요한 내용은 부탁 글에 담기도록 Claude 에게 알려 줘요.")
                .font(.system(size: 11.5)).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
        }
    }

    func row(_ key: String, agent: String?, title: String, sub: String) -> some View {
        let on = m.pick == key
        return Button { m.pick = key } label: {
            HStack(spacing: 8) {
                Image(systemName: on ? "largecircle.fill.circle" : "circle").foregroundStyle(on ? Color.accentColor : Color.uiInk3).font(.system(size: 12))
                Circle().fill(Color.agent(agent)).frame(width: 7, height: 7)
                VStack(alignment: .leading, spacing: 1) {
                    Text(title).font(.system(size: 12.5, weight: .medium)).foregroundStyle(Color.uiInk).lineLimit(1)
                    if !sub.isEmpty { Text(sub).font(.system(size: 11)).foregroundStyle(Color.uiInk3).lineLimit(1) }
                }
                Spacer()
            }
            .padding(.horizontal, 8).padding(.vertical, 5)
            .background(on ? Color.accentColor.opacity(0.1) : Color.clear, in: RoundedRectangle(cornerRadius: 7))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }
}

// ── 빌려주는 쪽: 설정 → 다른 컴퓨터 ──

@MainActor final class LendModel: ObservableObject {
    @Published var v: [String: Any] = [:]
    @Published var folder = ""
    @Published var busy = false
    private var sig = ""

    var on: Bool { v["on"] as? Bool == true }
    var log: [[String: Any]] { v["log"] as? [[String: Any]] ?? [] }
    var defaultFolder: String { (v["default_folder"] as? String ?? "").replacingOccurrences(of: NSHomeDirectory(), with: "~") }

    func load() async {
        guard let d = try? await Server.shared.raw("/api/helper/lend/settings") else { return }
        let s = String(decoding: d, as: UTF8.self)
        guard s != sig else { return }
        sig = s
        let nv = (try? JSONSerialization.jsonObject(with: d) as? [String: Any]) ?? [:]
        // 고치는 중인 폴더 칸은 덮지 않는다
        if folder == (v["folder"] as? String ?? "") { folder = nv["folder"] as? String ?? "" }
        v = nv
    }

    func save(on: Bool) async throws {
        busy = true
        defer { busy = false }
        let f = folder.trimmingCharacters(in: .whitespaces)
        var body: [String: Any] = ["on": on]
        if !f.isEmpty { body["folder"] = f }
        v = try await Server.shared.post("/api/helper/lend/settings", body)
        sig = ""
    }
}

struct LendSection: View {
    @StateObject private var m = LendModel()
    let asker: Asker
    let say: (String) -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 10) {
                Text("다른 Mac 이 이 Mac 의 도우미 쓰기").font(.system(size: 15, weight: .semibold))
                Text(m.on ? "켜짐" : "꺼짐").font(.system(size: 11.5, weight: .medium))
                    .padding(.horizontal, 8).padding(.vertical, 2)
                    .background((m.on ? Color.green : Color.gray).opacity(0.18), in: Capsule())
                Spacer()
                Button(m.on ? "끄기" : "켜기") { Task { await toggle() } }.disabled(m.busy)
                    .buttonStyle(.borderedProminent).tint(m.on ? .gray : .accentColor)
            }
            Text("켜면 연결한 다른 Mac 의 세션이 이 Mac 의 프리셋이나 열린 세션을 도우미로 써서 일을 맡길 수 있어요. 부탁은 이 Mac 에서 처리돼요 (한 번에 3개까지). 켜고 끄기는 이 Mac 에서만 돼요.")
                .font(.system(size: 12.5)).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            HStack(spacing: 8) {
                Text("프리셋 도우미가 일할 폴더").font(.system(size: 12, weight: .medium)).foregroundStyle(.secondary)
                TextField(m.defaultFolder.isEmpty ? "~/hudson-fleet-helpers" : m.defaultFolder, text: $m.folder).textFieldStyle(.roundedBorder).frame(maxWidth: 360)
                Button("적용") { Task { do { try await m.save(on: m.on); say("폴더를 바꿨어요") } catch { say(error.localizedDescription) } } }
                    .controlSize(.small).disabled(m.busy || m.folder == (m.v["folder"] as? String ?? ""))
            }
            Text("다른 Mac 의 도우미는 이 폴더에서 돌아 이 Mac 의 다른 폴더를 보지 않아요(열린 세션을 빌려주면 그 세션의 폴더). 30분 쉬면 앱이 닫아요. 처음 쓰는 폴더면 Claude Code·Codex 가 폴더를 믿을지 이 Mac 화면에서 물어요.")
                .font(.system(size: 11.5)).foregroundStyle(Color.uiInk3).fixedSize(horizontal: false, vertical: true)
            if !m.log.isEmpty {
                Text("받은 부탁").font(.system(size: 12, weight: .semibold)).foregroundStyle(.secondary).padding(.top, 4)
                VStack(alignment: .leading, spacing: 4) {
                    ForEach(m.log.indices, id: \.self) { i in logRow(m.log[i]) }
                }
            }
        }
        .padding(16)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color.primary.opacity(0.03), in: RoundedRectangle(cornerRadius: 12))
        .task {
            while !Task.isCancelled {
                await m.load()
                try? await Task.sleep(nanoseconds: 3_000_000_000)
            }
        }
    }

    func toggle() async {
        if !m.on {
            guard await asker.ask("다른 Mac 이 이 Mac 의 도우미를 쓰게 할까요?", "연결한 다른 Mac 의 세션이 이 Mac 의 프리셋으로 도우미를 띄우거나 열린 세션에 일을 맡길 수 있어요. 맡긴 일은 그 프리셋·세션의 권한대로 이 Mac 에서 돌아요 (모든 도구 허용 프리셋이면 묻지 않고 파일을 바꿔요). 받은 부탁은 여기 기록에 보여요.", ok: "켜기") != nil else { return }
        }
        do { try await m.save(on: !m.on); say(m.on ? "다른 Mac 이 이 Mac 의 도우미를 쓸 수 있어요" : "빌려주기를 껐어요") } catch { say(error.localizedDescription) }
    }

    func logRow(_ x: [String: Any]) -> some View {
        let st = x["status"] as? String ?? ""
        let name = ["queued": "차례 기다림", "starting": "띄우는 중", "sent": "보냄", "working": "일하는 중", "waiting": "사람의 답 기다림", "done": "끝남", "failed": "실패", "cancelled": "취소"][st] ?? st
        let when = (x["created"] as? Double).map { Date(timeIntervalSince1970: $0).formatted(date: .omitted, time: .shortened) } ?? ""
        return VStack(alignment: .leading, spacing: 1) {
            HStack(spacing: 6) {
                Text(x["from"] as? String ?? "다른 Mac").font(.system(size: 12, weight: .medium))
                Text("→ \(x["role"] as? String ?? "")").font(.system(size: 12))
                Text(name).font(.system(size: 11)).foregroundStyle(st == "failed" ? Color.red : st == "done" ? Color.secondary : Color.orange)
                Spacer()
                Text(when).font(.system(size: 11)).foregroundStyle(Color.uiInk3)
            }
            Text(x["message"] as? String ?? "").font(.system(size: 11.5)).foregroundStyle(Color.uiInk3).lineLimit(1)
            if let e = x["error"] as? String, !e.isEmpty { Text(e).font(.system(size: 11)).foregroundStyle(.red).lineLimit(2) }
        }
        .padding(.vertical, 3)
    }
}
