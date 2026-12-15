// 다른 컴퓨터 (#settings-remote): 웹 화면의 설정 → 다른 컴퓨터 카드와 두 안내 창(다른 Mac 더하기 · 기기 연결하기)을 네이티브로.
// 붙는 컴퓨터(열기·끊기·빼기·주소 바꾸기) · 이 Mac 에 연결한 기기(거두기) · 같은 망·중계·잠자기 막기 상태와 켜고 끄기.
// 모두 POST /api/remote/op (웹과 같은 명령). 원격 기기에서는 서버가 막는다 (이 Mac 에서만).
import AppKit
import CoreImage
import SwiftUI

@MainActor final class RemoteModel: ObservableObject {
    @Published var v: [String: Any] = [:]
    @Published var loadError: String?
    @Published var busy: String?
    @Published var toast: String?
    @Published var wizard: RemoteWizard?
    let asker = Asker()
    private var sig = ""

    func load() async {
        do {
            let d = try await Server.shared.raw("/api/remote")
            let s = String(decoding: d, as: UTF8.self)
            guard s != sig else { return }
            sig = s
            v = (try? JSONSerialization.jsonObject(with: d) as? [String: Any]) ?? [:]
            loadError = nil
        } catch { loadError = error.localizedDescription }
    }

    @discardableResult
    func op(_ body: [String: Any]) async throws -> [String: Any] {
        try await Server.shared.post("/api/remote/op", body, timeout: 60)
    }

    /// 단추 하나: 그동안 다른 단추를 막고, 실패하면 알리고, 끝나면 다시 읽는다
    func act(_ key: String, _ f: @escaping () async throws -> Void) async {
        busy = key
        do { try await f() } catch { say(error.localizedDescription) }
        busy = nil
        sig = ""
        await load()
    }

    func say(_ t: String) { toast = t; DispatchQueue.main.asyncAfter(deadline: .now() + 4.5) { [weak self] in if self?.toast == t { self?.toast = nil } } }

    var peers: [[String: Any]] { v["peers"] as? [[String: Any]] ?? [] }
    var allowed: [[String: Any]] { v["allowed"] as? [[String: Any]] ?? [] }
    var visits: [[String: Any]] { v["visits"] as? [[String: Any]] ?? [] }
    var gate: [String: Any] { v["gate"] as? [String: Any] ?? [:] }
    var relay: [String: Any]? { v["relay"] as? [String: Any] }
    var awake: [String: Any]? { v["awake"] as? [String: Any] }
    var now: Double { v["now"] as? Double ?? Date().timeIntervalSince1970 }

    /// 중계 연결 상태 → (색 on·warn·off, 짧은 말, 자세한 말)
    func relayState() -> (String, String, String?)? {
        guard let r = relay else { return nil }
        switch r["state"] as? String {
        case "on":
            let m = max(0, Int(((now - (r["since"] as? Double ?? now)) / 60).rounded()))
            return ("on", "연결됨 · " + (m < 1 ? "방금" : m < 60 ? "\(m)분째" : "\(m / 60)시간째"), nil)
        case "connecting": return ("off", "붙는 중…", nil)
        case "retry":
            let at = (r["retry_at"] as? Double).map { " (\(max(0, Int($0 - now)))초 뒤)" } ?? ""
            return ("warn", "다시 잇는 중\(at)", r["error"] as? String)
        default: return ("off", "꺼짐", nil)
        }
    }
}

/// 열린 안내 창
enum RemoteWizard: Identifiable, Equatable {
    case addPeer
    case host(start: Int)
    var id: String { if case .host(let s) = self { return "host-\(s)" } else { return "add" } }
}

struct RemoteView: View {
    @EnvironmentObject var wb: WB
    @StateObject private var m = RemoteModel()

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 18) {
                HStack(spacing: 10) {
                    Text("다른 컴퓨터").font(.system(size: 22, weight: .bold))
                    if !m.v.isEmpty { pillView }
                    Spacer()
                }
                Text("다른 Mac 의 hudson-fleet 을 이 앱에서 열거나, 다른 기기가 이 Mac 을 열게 해요. 잇는 일은 연결 코드 하나로 해요.")
                    .font(.system(size: 13)).foregroundStyle(.secondary)
                if let e = m.loadError, m.v.isEmpty { Text(e).foregroundStyle(.red).font(.system(size: 13)) }
                if !m.v.isEmpty {
                    peersSection
                    devicesSection
                    // 다른 Mac 이 이 Mac 의 세션·프리셋을 도우미로 쓰기 (#468)
                    LendSection(asker: m.asker, say: m.say)
                } else if m.loadError == nil {
                    Text("불러오는 중…").font(.system(size: 13)).foregroundStyle(Color.uiInk3)
                }
            }
            .padding(.horizontal, 22).padding(.vertical, 18)
            .frame(maxWidth: 900, alignment: .leading)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .background(Color.uiGround)
        .overlay(alignment: .bottom) { if let t = m.toast { Text(t).font(.system(size: 12.5)).padding(.horizontal, 14).padding(.vertical, 8).background(.regularMaterial, in: Capsule()).padding(.bottom, 18) } }
        .asker(m.asker)
        .sheet(item: Self.inline ? .constant(nil) : $m.wizard) { w in wizardView(w) }
        // 시험(HF_REMOTE_WIZ_INLINE): 안내 창을 시트 대신 화면 위에 바로 그린다 (그림으로 찍을 수 있게)
        .overlay(alignment: .top) {
            if Self.inline, let w = m.wizard {
                wizardView(w).background(Color(nsColor: .windowBackgroundColor), in: RoundedRectangle(cornerRadius: 12)).shadow(radius: 12).padding(.top, 40)
            }
        }
        .task {
            await m.load()
            // 시험: HF_REMOTE_WIZ=add · host · host:<단계> 면 그 안내 창을 연다
            if let w = ProcessInfo.processInfo.environment["HF_REMOTE_WIZ"], !w.isEmpty {
                m.wizard = w == "add" ? .addPeer : .host(start: Int(w.split(separator: ":").last.map(String.init) ?? "") ?? 0)
            }
            while !Task.isCancelled {
                try? await Task.sleep(nanoseconds: 2_500_000_000)
                await m.load()
            }
        }
    }

    static let inline = ProcessInfo.processInfo.environment["HF_REMOTE_WIZ_INLINE"] != nil

    @ViewBuilder func wizardView(_ w: RemoteWizard) -> some View {
        switch w {
        case .addPeer: AddPeerSheet(m: m).environmentObject(wb)
        case .host(let s): HostSheet(m: m, start: s)
        }
    }

    var devicesCount: Int { m.allowed.count + m.visits.count }
    var gateOn: Bool { m.gate["state"] as? String == "on" }

    @ViewBuilder var pillView: some View {
        let relayOn = m.relay?["on"] as? Bool == true
        let rs = m.relayState()
        let (kind, text): (String, String) = m.gate["on"] as? Bool == true && m.gate["state"] as? String == "retry" ? ("warn", "입구 다시 켜는 중")
            : relayOn && rs?.0 != "on" ? ("warn", "중계 다시 잇는 중")
            : devicesCount > 0 && (gateOn || relayOn || m.v["remote_login"] as? Bool == true) ? ("on", "기기 \(devicesCount) · " + ([gateOn ? "같은 망" : nil, relayOn ? "중계" : nil].compactMap { $0 }.joined(separator: " · ").nilIfEmpty ?? "직접 SSH"))
            : ("off", "이 Mac 에 연결한 기기 없음")
        HStack(spacing: 6) {
            Circle().fill(kind == "on" ? Color.green : kind == "warn" ? Color.orange : Color.secondary.opacity(0.5)).frame(width: 7, height: 7)
            Text(text).font(.system(size: 12))
        }
        .padding(.horizontal, 10).padding(.vertical, 4)
        .background(Color.primary.opacity(0.06), in: Capsule())
    }

    // ── 붙는 컴퓨터 ──

    @ViewBuilder var peersSection: some View {
        section("붙는 컴퓨터") {
            if m.peers.isEmpty {
                Text("아직 없어요. 그 Mac 에서 만든 연결 코드로 더해요.").font(.system(size: 12.5)).foregroundStyle(.secondary)
            } else {
                VStack(spacing: 0) { ForEach(m.peers.indices, id: \.self) { i in peerRow(m.peers[i]); if i < m.peers.count - 1 { Divider() } } }
                    .background(Color.primary.opacity(0.03), in: RoundedRectangle(cornerRadius: 10))
            }
            Button("다른 Mac 더하기") { m.wizard = .addPeer }.buttonStyle(.borderedProminent)
        }
    }

    func peerRow(_ p: [String: Any]) -> some View {
        let id = p["id"] as? String ?? ""
        let name = p["name"] as? String ?? ""
        let via = p["via"] as? String
        let connected = p["connected"] as? Bool ?? false
        let busyHere = m.busy == "c-\(id)"
        let enc: String? = via == "relay" ? ((p["e2e"] as? Bool ?? false) ? "종단 간 암호화" : "예전 코드 · 새 연결 코드 필요") : nil
        let route: String? = ["lan": "집 안으로", "wan": "바깥으로", "relay": "중계로"][p["route"] as? String ?? ""]
        let viaName = ["relay": "중계 서버", "url": "휴대폰용 주소", "gate": "같은 망"][via ?? ""] ?? "직접 SSH"
        let sub = [viaName, enc, connected ? (route.map { "\($0) 연결됨" } ?? "연결됨") : nil].compactMap { $0 }.joined(separator: " · ")
        let err = p["error"] as? String
        return HStack(alignment: .top, spacing: 10) {
            Circle().fill(connected ? Color.green : Color.secondary.opacity(0.4)).frame(width: 8, height: 8).padding(.top, 5)
            VStack(alignment: .leading, spacing: 2) {
                Text(name).font(.system(size: 13, weight: .semibold))
                Text(busyHere ? "붙는 중…" : sub).font(.system(size: 12)).foregroundStyle(.secondary)
                if let err, !connected, !busyHere { Text(err).font(.system(size: 12)).foregroundStyle(.red).fixedSize(horizontal: false, vertical: true) }
            }
            Spacer()
            HStack(spacing: 6) {
                if via == nil, err != nil, !connected {
                    Button("주소 바꾸기") {
                        Task {
                            guard let r = await m.asker.ask("붙을 주소 바꾸기", "밖에서 붙으면 같은 네트워크 이름(.local)이 안 닿아요. 공유기·VPN 주소로 바꿔요.", ok: "바꾸기",
                                                            fields: [AskField(label: "SSH 주소", value: p["addr"] as? String ?? "", placeholder: "user@주소:포트")]),
                                  let t = r.first?.trimmingCharacters(in: .whitespaces), !t.isEmpty else { return }
                            await m.act("u") { try await m.op(["op": "update", "id": id, "target": t]) }
                        }
                    }.controlSize(.small)
                }
                Button(connected ? "현황 열기" : "열기") {
                    Task {
                        await m.act("c-\(id)") {
                            try await m.op(["op": "connect", "id": id])
                            wb.openWeb(tagDevice("#live", id))
                        }
                    }
                }.controlSize(.small).disabled(m.busy != nil)
                if connected { Button("끊기") { Task { await m.act("d") { try await m.op(["op": "disconnect", "id": id]) } } }.controlSize(.small) }
                Button("빼기") {
                    Task {
                        guard await m.asker.ask("\(name) 을 목록에서 뺄까요?", "붙어 있으면 끊고, 이 기기에 둔 연결 코드의 키도 지워요.", ok: "빼기", danger: true) != nil else { return }
                        await m.act("r") { try await m.op(["op": "remove", "id": id]) }
                    }
                }.controlSize(.small).disabled(m.busy != nil)
            }
        }
        .padding(.horizontal, 12).padding(.vertical, 10)
    }

    // ── 이 Mac 에 연결한 기기 ──

    @ViewBuilder var devicesSection: some View {
        let devices: [(name: String, via: String, revoke: [String: Any])] =
            m.allowed.map { ($0["name"] as? String ?? "", "직접 SSH", ["op": "disallow", "key": $0["key"] as? String ?? ""]) }
            + m.visits.map { ($0["name"] as? String ?? "", ($0["kind"] as? String) == "gate" ? "같은 망" : "중계 서버", ["op": "visit_revoke", "id": $0["id"] as? String ?? ""]) }
        section("이 Mac 에 연결한 기기") {
            if devices.isEmpty {
                Text("아직 없어요.").font(.system(size: 12.5)).foregroundStyle(.secondary)
            } else {
                VStack(spacing: 0) {
                    ForEach(devices.indices, id: \.self) { i in
                        let d = devices[i]
                        HStack {
                            VStack(alignment: .leading, spacing: 2) {
                                Text(d.name).font(.system(size: 13, weight: .semibold))
                                Text(d.via).font(.system(size: 12)).foregroundStyle(.secondary)
                            }
                            Spacer()
                            Button("거두기") {
                                Task {
                                    guard await m.asker.ask("\(d.name) 의 연결을 거둘까요?", "그 기기는 이제 이 Mac 에 들어오지 못해요. 붙어 있던 연결도 끊겨요. 다시 붙으려면 연결 코드를 새로 만들어요.", ok: "거두기", danger: true) != nil else { return }
                                    await m.act("x") { try await m.op(d.revoke) }
                                }
                            }.controlSize(.small).disabled(m.busy != nil)
                        }
                        .padding(.horizontal, 12).padding(.vertical, 10)
                        if i < devices.count - 1 { Divider() }
                    }
                }
                .background(Color.primary.opacity(0.03), in: RoundedRectangle(cornerRadius: 10))
            }
            statusRows
            HStack(spacing: 8) {
                Button("기기 연결하기") { m.wizard = .host(start: 0) }.buttonStyle(.borderedProminent)
                let G = m.gate, R = m.relay
                if G["on"] as? Bool == true {
                    Button("같은 망 끄기") {
                        Task {
                            guard await m.asker.ask("같은 망 입구를 끌까요?", "이 Mac 의 입구를 닫아요. 같은 망으로 붙은 기기는 들어오지 못해요 (기기 목록은 그대로라 다시 켜면 이어져요).", ok: "끄기", danger: true) != nil else { return }
                            await m.act("goff") { try await m.op(["op": "gate_off"]) }
                        }
                    }
                } else if m.visits.contains(where: { $0["kind"] as? String == "gate" }) {
                    Button("같은 망 켜기") { Task { await m.act("gon") { try await m.op(["op": "gate_on"]) } } }
                }
                if let R {
                    if R["on"] as? Bool == true {
                        Button("중계 끄기") { Task { await m.act("off") { try await m.op(["op": "relay_off"]) } } }
                    } else {
                        Button("중계 켜기") { Task { await m.act("on") { try await m.op(["op": "relay_on"]) } } }
                    }
                }
            }
            .disabled(m.busy != nil)
        }
    }

    @ViewBuilder var statusRows: some View {
        let G = m.gate, R = m.relay, A = m.awake, rs = m.relayState()
        let gs = G["state"] as? String
        let lan = (G["routes"] as? [String: Any])?["lan"] as? String
        VStack(alignment: .leading, spacing: 6) {
            row("같은 망", gs == "on" ? "켜짐 · \(lan ?? "-")" : gs == "starting" ? "켜는 중…" : gs == "retry" ? "다시 켜는 중" : "꺼짐", color: gs == "on" ? .green : gs == "retry" ? .orange : nil)
            if !m.allowed.isEmpty { row("원격 로그인", m.v["remote_login"] as? Bool == true ? "켜짐 (직접 SSH 로 들어올 수 있음)" : "꺼짐") }
            if let R {
                let host = (R["target"] as? String ?? "").split(separator: "@").last.map(String.init) ?? ""
                row("중계 서버", "\((R["on"] as? Bool ?? false) ? rs?.1 ?? "" : "꺼짐") · \(host)\((R["domain"] as? String).map { " · \($0)" } ?? "")",
                    color: (R["on"] as? Bool ?? false) ? (rs?.0 == "on" ? .green : rs?.0 == "warn" ? .orange : nil) : nil)
                row("중계 암호화", (R["e2e_only"] as? Bool ?? false) ? "종단 간 암호화만 받음 (중계 서버는 내용을 못 봐요)" : "노트북 앱은 종단 간 암호화 · 휴대폰·브라우저 주소는 중계 서버에서 https 가 끝나요")
            } else {
                row("중계 서버", "쓰지 않음")
            }
            if let A {
                let on = A["on"] as? Bool ?? true
                HStack(alignment: .firstTextBaseline, spacing: 10) {
                    Text("잠자기 막기").font(.system(size: 12.5)).foregroundStyle(.secondary).frame(width: 110, alignment: .leading)
                    Toggle("", isOn: Binding(get: { on }, set: { want in Task { await m.act("aw") { try await m.op(["op": want ? "awake_on" : "awake_off"]) } } }))
                        .labelsHidden().toggleStyle(.switch).controlSize(.small).disabled(m.busy != nil)
                    Text(!on ? "꺼짐 · 원격을 켜 둬도 이 Mac 이 잠들 수 있어요" : A["held"] as? Bool == true ? "막는 중 · 원격을 켜 둔 동안 이 Mac 이 잠들지 않아요 (화면은 꺼져요)" : "켜짐 · 중계나 같은 망을 켜면 이 Mac 이 잠들지 않게 해요")
                        .font(.system(size: 12.5))
                }
            }
            if R?["on"] as? Bool == true, let e = rs?.2 { Text(e).font(.system(size: 12)).foregroundStyle(.red).fixedSize(horizontal: false, vertical: true) }
            if G["on"] as? Bool == true, gs == "retry", let e = G["error"] as? String { Text(e).font(.system(size: 12)).foregroundStyle(.red).fixedSize(horizontal: false, vertical: true) }
        }
        .padding(.vertical, 4)
    }

    func row(_ k: String, _ v: String, color: Color? = nil) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 10) {
            Text(k).font(.system(size: 12.5)).foregroundStyle(.secondary).frame(width: 110, alignment: .leading)
            if let color { Circle().fill(color).frame(width: 7, height: 7) }
            Text(v).font(.system(size: 12.5)).fixedSize(horizontal: false, vertical: true)
        }
    }

    func section<C: View>(_ title: String, @ViewBuilder _ c: () -> C) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            Text(title).font(.system(size: 15, weight: .semibold))
            c()
        }
        .padding(16)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color.primary.opacity(0.03), in: RoundedRectangle(cornerRadius: 12))
    }
}

// MARK: - 안내 창 공통

/// 연결 코드 같은 긴 글 + 복사
struct CodeBox: View {
    let label: String
    let text: String
    @ObservedObject var m: RemoteModel
    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack {
                Text(label).font(.system(size: 12, weight: .medium)).foregroundStyle(.secondary)
                Spacer()
                Button("복사") {
                    NSPasteboard.general.clearContents()
                    NSPasteboard.general.setString(text, forType: .string)
                    m.say("복사했어요")
                }.controlSize(.small)
            }
            ScrollView { Text(text).font(.system(size: 11.5, design: .monospaced)).textSelection(.enabled).frame(maxWidth: .infinity, alignment: .leading) }
                .frame(maxHeight: 120)
                .padding(8)
                .background(Color.primary.opacity(0.05), in: RoundedRectangle(cornerRadius: 8))
        }
    }
}

/// 주소 → QR 그림 (휴대폰으로 찍기)
func qrImage(_ s: String) -> NSImage? {
    guard let f = CIFilter(name: "CIQRCodeGenerator") else { return nil }
    f.setValue(Data(s.utf8), forKey: "inputMessage")
    f.setValue("M", forKey: "inputCorrectionLevel")
    guard let out = f.outputImage?.transformed(by: CGAffineTransform(scaleX: 8, y: 8)) else { return nil }
    let rep = NSCIImageRep(ciImage: out)
    let img = NSImage(size: rep.size)
    img.addRepresentation(rep)
    return img
}

/// 안내 창의 틀: 제목 · 설명 · 내용 · 아래 단추 줄(뒤로 · 그 밖 · 주 단추)
struct WizardFrame<Body: View, Extra: View>: View {
    let title: String
    var text: String = ""
    var error: String?
    var back: (() -> Void)?
    let close: () -> Void
    var primary: (label: String, busy: Bool, disabled: Bool, run: () -> Void)?
    @ViewBuilder var content: () -> Body
    @ViewBuilder var extra: () -> Extra

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(title).font(.system(size: 16, weight: .semibold))
            if !text.isEmpty { Text(text).font(.system(size: 12.5)).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true) }
            content()
            if let error { Text(error).font(.system(size: 12.5)).foregroundStyle(.red).fixedSize(horizontal: false, vertical: true) }
            HStack(spacing: 8) {
                if let back { Button("뒤로", action: back) }
                extra()
                Spacer()
                Button("닫기", action: close).keyboardShortcut(.cancelAction)
                if let p = primary {
                    Button(p.busy ? "하는 중…" : p.label, action: p.run).buttonStyle(.borderedProminent).keyboardShortcut(.defaultAction).disabled(p.busy || p.disabled)
                }
            }
            .padding(.top, 4)
        }
        .padding(22)
        .frame(width: 600)
    }
}

func wizField(_ label: String, note: String? = nil, _ text: Binding<String>, placeholder: String = "") -> some View {
    VStack(alignment: .leading, spacing: 4) {
        Text(label).font(.system(size: 12, weight: .medium)).foregroundStyle(.secondary)
        TextField(placeholder, text: text).textFieldStyle(.roundedBorder)
        if let note { Text(note).font(.system(size: 11.5)).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true) }
    }
}

let pairWarn = "이 코드를 가진 기기는 이 Mac 에 들어올 수 있어요. 메신저로 보냈다면 쓰고 나서 지우고, 필요 없어지면 기기 목록에서 [거두기] 해요."
/// 연결한 기기(휴대폰·중계·같은 망)는 앱 터미널을 열 수 있어 사실상 이 Mac 을 다 쓸 수 있다
let trustWarn = "연결한 기기는 이 Mac 에서 터미널을 열어 무엇이든 할 수 있어요. 내 기기만 연결해요."

// MARK: - 다른 Mac 더하기

@MainActor final class AddPeerState: ObservableObject {
    @Published var code = ""
    @Published var addr = ""
    @Published var pid: String?
    @Published var used = ""
    @Published var via = ""
    @Published var shown = ""
    @Published var failed = false
    @Published var busy = false
    @Published var error: String?
    @Published var done = false
}

struct AddPeerSheet: View {
    @EnvironmentObject var wb: WB
    @ObservedObject var m: RemoteModel
    @StateObject private var s = AddPeerState()

    var body: some View {
        if !s.done {
            WizardFrame(title: "연결 코드를 붙여 넣어요",
                        text: "그 Mac 의 hudson-fleet → 설정 → 다른 컴퓨터 → [기기 연결하기] 에서 만든 연결 코드예요. 붙으면 그 Mac 의 세션·터미널·작업을 이 앱에서 열어요.",
                        error: s.error, close: { m.wizard = nil },
                        primary: (s.failed ? "다시 붙기" : "붙기", s.busy, false, { Task { await run() } })) {
                VStack(alignment: .leading, spacing: 4) {
                    Text("연결 코드").font(.system(size: 12, weight: .medium)).foregroundStyle(.secondary)
                    TextEditor(text: $s.code).font(.system(size: 12, design: .monospaced)).frame(height: 84).padding(4)
                        .overlay(RoundedRectangle(cornerRadius: 6).stroke(Color.secondary.opacity(0.35)))
                }
                if s.failed, s.via == "gate" {
                    Text("같은 망 코드는 그 Mac 과 같은 와이파이·회사망에서만 붙어요. 밖에서 붙으려면 그 Mac 에서 중계 서버로 연결 코드를 만들어요.").font(.system(size: 12)).foregroundStyle(.secondary)
                }
                if s.failed, s.via != "url", s.via != "gate" {
                    wizField("그 Mac 의 주소", note: "밖에서 붙으면 같은 네트워크 이름(.local)이 안 닿아요. 공유기·VPN 주소로 바꿔 다시 붙어 보세요", $s.addr)
                }
            } extra: { EmptyView() }
        } else {
            WizardFrame(title: "붙었어요", text: "\(s.shown.isEmpty ? "그 Mac" : s.shown) 의 세션·작업이 이 앱 목록에 함께 보여요. 그 Mac 의 화면은 설정 → 다른 컴퓨터에서 [열기] 를 눌러 열어요.",
                        close: { m.wizard = nil },
                        primary: ("그 Mac 현황 열기", false, s.pid == nil, { if let p = s.pid { wb.openWeb(tagDevice("#live", p)) }; m.wizard = nil })) {
                EmptyView()
            } extra: { EmptyView() }
        }
    }

    func run() async {
        s.busy = true
        s.error = nil
        defer { s.busy = false }
        do {
            let code = s.code.trimmingCharacters(in: .whitespacesAndNewlines)
            if code.isEmpty { throw NSError(domain: "hf", code: 0, userInfo: [NSLocalizedDescriptionKey: "연결 코드를 붙여 넣어 주세요"]) }
            // 코드를 바꿨으면 새로 더하고, 주소만 바꿨으면 그 주소로
            if let pid = s.pid, s.used != code {
                try await m.op(["op": "remove", "id": pid])
                s.pid = nil; s.failed = false; s.addr = ""
            }
            if s.pid == nil {
                let p = try await m.op(["op": "add", "name": "", "target": code])
                let routes = p["routes"] as? [[String: Any]] ?? []
                let wan = routes.first { $0["kind"] as? String == "wan" }
                s.pid = p["id"] as? String
                s.used = code
                s.via = p["via"] as? String ?? "direct"
                s.shown = p["name"] as? String ?? ""
                if s.via == "gate" {
                    s.addr = wan.map { "\($0["host"] as? String ?? ""):\($0["port"] as? Int ?? 0)" } ?? ""
                } else {
                    let t = p["target"] as? String ?? ""
                    s.addr = (p["ssh_port"] as? Int).map { "\(t):\($0)" } ?? t
                }
            } else if !s.addr.trimmingCharacters(in: .whitespaces).isEmpty, let pid = s.pid {
                try await m.op(["op": "update", "id": pid, "target": s.addr.trimmingCharacters(in: .whitespaces)])
            }
            do {
                try await m.op(["op": "connect", "id": s.pid ?? ""])
                s.done = true
                await m.load()
            } catch {
                s.failed = true
                throw error
            }
        } catch {
            s.error = error.localizedDescription
        }
    }
}

// MARK: - 기기 연결하기

@MainActor final class HostState: ObservableObject {
    /// 0 방법 · 3 같은 망 연결 코드 · 4 중계 서버 적기 · 5 서버 설정 · 6 중계 연결 코드
    @Published var step = 0
    @Published var way = ""
    @Published var busy = false
    @Published var error: String?
    @Published var dname = ""
    @Published var code: [String: Any]?
    @Published var rt = ""
    @Published var rd = ""
    @Published var rp = "18770"
    var filled = false
}

struct HostSheet: View {
    @ObservedObject var m: RemoteModel
    let start: Int
    @StateObject private var s = HostState()

    var body: some View {
        Group {
            switch s.step {
            case 3: gateCode
            case 4: relayServer
            case 5: relaySetup
            case 6: relayCode
            default: choose
            }
        }
        .onAppear {
            guard !s.filled else { return }
            s.filled = true
            s.step = start
            if start >= 4 { s.way = "relay" }
            if let r = m.relay {
                s.rt = (r["target"] as? String ?? "") + ((r["ssh_port"] as? Int).map { ":\($0)" } ?? "")
                s.rd = r["domain"] as? String ?? ""
                s.rp = String(r["relay_port"] as? Int ?? 18770)
            }
        }
    }

    /// 중계 단계 번호: 붙어 있으면 연결 코드, 적어 뒀으면 서버 설정, 아니면 서버 적기
    var relayStep: Int { m.relay?["state"] as? String == "on" ? 6 : m.relay != nil ? 5 : 4 }
    func go(_ n: Int) { s.error = nil; s.step = n }
    /// 뒤로: 중계 단계 사이에서만 (방법 → 같은 망·중계)
    func back() { go(s.step == 3 || s.step == 4 ? 0 : s.step - 1) }

    func run(_ f: @escaping () async throws -> Void) {
        Task {
            s.busy = true
            s.error = nil
            do { try await f() } catch { s.error = error.localizedDescription }
            s.busy = false
        }
    }

    var choose: some View {
        let G = m.gate, rs = m.relayState()
        return WizardFrame(title: "그 기기가 이 Mac 에 어떻게 닿나요?",
                           text: "다른 Mac(노트북)의 hudson-fleet 이나 휴대폰에서 이 Mac 의 세션·터미널·작업을 열게 해요. 연결 코드를 만들어 그 기기에 붙여 넣으면 끝이에요.",
                           error: s.error, close: { m.wizard = nil }, primary: nil) {
            Text(trustWarn).font(.system(size: 12)).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
            VStack(spacing: 10) {
                choice("같은 망", "같은 와이파이·회사망 안에서 붙어요. 이 앱이 입구를 열어서 원격 로그인도, 공유기 설정도 필요 없어요.", G["state"] as? String == "on" ? "지금: 켜짐" : "지금: 꺼짐") {
                    run {
                        try await m.op(["op": "gate_on"])
                        // 같은 망만: 바깥 길(공유기 포트)은 쓰지 않는다
                        try await m.op(["op": "gate_save", "upnp": false, "wan_host": "", "wan_port": 0])
                        s.way = "gate"
                        await m.load()
                        go(3)
                    }
                }
                choice("중계 서버 (밖에서도)", "카페·핫스팟·회사 어디서든 붙어요. 밖의 서버를 거쳐서 공유기는 건드리지 않아요. 휴대폰도 돼요.", rs.map { "지금: \($0.1)" } ?? "지금: 쓰지 않음") {
                    s.way = "relay"
                    go(relayStep)
                }
            }
            .disabled(s.busy)
        } extra: { EmptyView() }
    }

    func choice(_ name: String, _ desc: String, _ now: String, _ action: @escaping () -> Void) -> some View {
        Button(action: action) {
            VStack(alignment: .leading, spacing: 4) {
                HStack { Text(name).font(.system(size: 13.5, weight: .semibold)); Spacer(); Text(now).font(.system(size: 11.5)).foregroundStyle(.secondary) }
                Text(desc).font(.system(size: 12)).foregroundStyle(.secondary).multilineTextAlignment(.leading).fixedSize(horizontal: false, vertical: true)
            }
            .padding(12)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(Color.primary.opacity(0.05), in: RoundedRectangle(cornerRadius: 10))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }

    @ViewBuilder var gateCode: some View {
        if let r = s.code {
            WizardFrame(title: "연결 코드를 그 기기에 붙여 넣어요",
                        text: "붙을 Mac 의 hudson-fleet → 설정 → 다른 컴퓨터 → [다른 Mac 더하기] 에 붙여 넣어요. \"\(r["name"] as? String ?? "")\" 전용 코드예요.",
                        close: { m.wizard = nil }, primary: ("완료", false, false, { m.wizard = nil })) {
                CodeBox(label: "연결 코드", text: r["text"] as? String ?? "", m: m)
                Text("같은 망: \(r["lan"] as? String ?? "없음")").font(.system(size: 12, design: .monospaced))
                Text("같은 와이파이·회사망에서 붙어요. 밖에서도 붙으려면 [기기 연결하기] → 중계 서버로 코드를 만들어요.").font(.system(size: 12)).foregroundStyle(.secondary)
                Text(trustWarn).font(.system(size: 12)).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
                Text(pairWarn).font(.system(size: 12)).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
            } extra: {
                Button("다른 기기 하나 더") { s.code = nil; s.dname = "" }
            }
        } else {
            WizardFrame(title: "연결 코드를 만들어요", text: "그 기기 전용 열쇠가 담긴 코드를 만들어요. 기기마다 따로 만들면 나중에 하나씩 끊을 수 있어요.",
                        error: s.error, back: back, close: { m.wizard = nil },
                        primary: ("연결 코드 만들기", s.busy, false, { run { s.code = try await m.op(["op": "pair_gate", "name": s.dname]); await m.load() } })) {
                wizField("그 기기 이름", $s.dname, placeholder: "예: 노트북")
            } extra: { EmptyView() }
        }
    }

    var relayServer: some View {
        WizardFrame(title: "중계 서버를 적어요",
                    text: "밖에서 SSH 로 닿는 리눅스 서버(VPS·회사 서버)의 계정이에요. 이 Mac 이 그 서버로 연결을 열어 두고, 다른 기기는 그 서버를 거쳐 들어와요. 원격 로그인은 필요 없어요.",
                    error: s.error, back: back, close: { m.wizard = nil },
                    primary: ("다음", s.busy, false, {
                        run {
                            let t = s.rt.trimmingCharacters(in: .whitespaces)
                            if t.isEmpty { throw NSError(domain: "hf", code: 0, userInfo: [NSLocalizedDescriptionKey: "서버 주소를 적어 주세요"]) }
                            try await m.op(["op": "relay_save", "target": t, "relay_port": Int(s.rp) ?? 0, "domain": s.rd.trimmingCharacters(in: .whitespaces)])
                            await m.load()
                            go(5)
                        }
                    })) {
            wizField("서버 주소", note: "포트가 22 가 아니면 :2222 처럼", $s.rt, placeholder: "user@relay.example.com")
            HStack(alignment: .top, spacing: 12) {
                wizField("도메인 (선택)", note: "휴대폰으로도 열려면. 그 서버의 Caddy 가 https 로 받아요", $s.rd, placeholder: "studio.example.com")
                wizField("중계 포트", note: "그 서버 안에서만 열려요", $s.rp, placeholder: "18770")
            }
        } extra: {
            if m.relay != nil {
                Button("중계 그만 쓰기") {
                    Task {
                        // 묻는 창은 안내 창을 닫고 띄운다 (창 위에 창을 겹쳐 띄울 수 없어서)
                        m.wizard = nil
                        try? await Task.sleep(nanoseconds: 400_000_000)
                        guard await m.asker.ask("중계 서버를 그만 쓸까요?", "연결을 끊고 설정을 지워요. 중계로 연결한 기기는 더 들어오지 못해요. 중계 서버에 넣은 줄은 그 서버에서 지워 주세요.", ok: "그만 쓰기", danger: true) != nil else { return }
                        await m.act("clear") { try await m.op(["op": "relay_clear"]) }
                    }
                }
            }
        }
    }

    var relaySetup: some View {
        let r = m.relay, L = r?["lines"] as? [String: Any], rs = m.relayState()
        let setup = L?["setup"] as? String
        return WizardFrame(title: "중계 서버에 명령을 한 번 붙여 넣어요",
                           text: "중계 서버에 SSH 로 들어가 아래 명령을 그대로 붙여 넣어요. 이 Mac 의 키와, 연결한 기기들이 함께 쓸 키가 들어가요 (둘 다 그 서버의 셸은 못 열고 중계 포트로만).",
                           error: s.error, back: back, close: { m.wizard = nil },
                           primary: ("붙여 넣었어요", s.busy, setup == nil, {
                               run {
                                   try await m.op(["op": "relay_on"])
                                   for _ in 0..<30 {
                                       try await Task.sleep(nanoseconds: 500_000_000)
                                       await m.load()
                                       let st = m.relay?["state"] as? String
                                       if st == "on" { go(6); return }
                                       if st == "retry" { throw NSError(domain: "hf", code: 0, userInfo: [NSLocalizedDescriptionKey: m.relay?["error"] as? String ?? "중계 서버에 붙지 못했어요"]) }
                                   }
                                   throw NSError(domain: "hf", code: 0, userInfo: [NSLocalizedDescriptionKey: "아직 붙지 않았어요. 잠시 뒤 다시 눌러 주세요"])
                               }
                           })) {
            if let setup {
                CodeBox(label: "서버 터미널에 붙여 넣을 명령", text: setup, m: m)
                if r?["on"] as? Bool == true, let rs {
                    HStack(spacing: 6) {
                        Circle().fill(rs.0 == "on" ? Color.green : rs.0 == "warn" ? Color.orange : Color.secondary.opacity(0.5)).frame(width: 8, height: 8)
                        Text("중계 \(rs.1)").font(.system(size: 12.5))
                    }
                    if let e = rs.2 { Text(e).font(.system(size: 12)).foregroundStyle(.red).fixedSize(horizontal: false, vertical: true) }
                }
                if let caddy = L?["caddy"] as? String {
                    DisclosureGroup("휴대폰으로도 열려면: Caddy 설정") { CodeBox(label: "/etc/caddy/Caddyfile 에 더하고 Caddy 다시 읽기", text: caddy, m: m) }.font(.system(size: 12.5))
                }
                if let sshd = L?["sshd"] as? String {
                    DisclosureGroup("권장: 끊긴 연결을 빨리 정리") { CodeBox(label: "/etc/ssh/sshd_config 에 더하고 sshd 다시 읽기", text: sshd, m: m) }.font(.system(size: 12.5))
                }
            } else {
                Text("먼저 서버를 적어 주세요.").font(.system(size: 12.5)).foregroundStyle(.secondary)
            }
        } extra: { EmptyView() }
    }

    @ViewBuilder var relayCode: some View {
        if let p = s.code {
            WizardFrame(title: "연결 코드를 그 기기에 붙여 넣어요",
                        text: "노트북: 그 앱의 설정 → 다른 컴퓨터 → [다른 Mac 더하기] 에 붙여 넣어요. \"\(p["name"] as? String ?? "")\" 전용 코드예요.",
                        close: { m.wizard = nil }, primary: ("완료", false, false, { m.wizard = nil })) {
                CodeBox(label: "연결 코드", text: p["text"] as? String ?? "", m: m)
                if let url = p["url"] as? String {
                    HStack(alignment: .top, spacing: 14) {
                        if let img = qrImage(url) { Image(nsImage: img).interpolation(.none).resizable().frame(width: 150, height: 150).accessibilityLabel("휴대폰으로 찍을 QR") }
                        VStack(alignment: .leading, spacing: 6) {
                            Text("휴대폰 — 카메라로 찍어 열어요. 30일 동안 기억해요.").font(.system(size: 12.5))
                            CodeBox(label: "휴대폰용 주소", text: url, m: m)
                        }
                    }
                }
                Text(trustWarn).font(.system(size: 12)).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
                Text(pairWarn).font(.system(size: 12)).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
            } extra: {
                Button("다른 기기 하나 더") { s.code = nil; s.dname = "" }
            }
        } else {
            WizardFrame(title: "연결 코드를 만들어요", text: "기기마다 따로 만들면 나중에 하나씩 끊을 수 있어요.",
                        error: s.error, back: back, close: { m.wizard = nil },
                        primary: ("연결 코드 만들기", s.busy, false, { run { s.code = try await m.op(["op": "pair_relay", "name": s.dname]); await m.load() } })) {
                if m.relay?["state"] as? String != "on" {
                    Text("중계가 아직 연결되지 않았어요. 코드는 만들 수 있지만 붙으려면 연결돼 있어야 해요.").font(.system(size: 12)).foregroundStyle(.red)
                }
                wizField("그 기기 이름", $s.dname, placeholder: "예: 노트북 · 휴대폰")
            } extra: { EmptyView() }
        }
    }
}
