// 맡긴 일 하나(#assign-N) — 네이티브. 웹 현황의 맡긴 일 자세히와 같은 내용.
// 상태·진행 기록 보기, 답이 필요하면 질문과 답 칸, 작업·방식·권한·폴더·복사본(Finder)·회차·실행, 결과 한 줄·한 일·보낸 의견,
// 바뀐 내용(통계·새 파일·바뀐 줄), 승인(원래 폴더에 넣기)·돌려보내기·브랜치로 남기기·그만두기·앱 터미널에서 이어 하기.
import SwiftUI

let assignStateName = ["running": "도는 중", "review": "확인 대기", "done": "승인함", "cancelled": "그만둠"]

func assignPill(_ state: String, ask: Bool) -> some View {
    let (bg, ink): (Color, Color) = switch state {
    case "running": (.workBg, .workInk)
    case "review": (.waitBg, .waitInk)
    case "done": (.dyn(0xE9F7EE, 0x16A34A, 1, 0.16), .dyn(0x15803D, 0x86EFAC))
    default: (.idleBg, .idleInk)
    }
    return HStack(spacing: 5) {
        Circle().fill(ink).frame(width: 6, height: 6)
        Text(ask && state == "review" ? "답이 필요해요" : assignStateName[state] ?? state).font(.system(size: 11.5, weight: .semibold))
    }
    .foregroundStyle(ink).padding(.horizontal, 8).padding(.vertical, 2).background(bg, in: Capsule())
}

@MainActor final class AssignModel: ObservableObject {
    var device: String?
    @Published var d: [String: Any]?
    @Published var error: String?
    @Published var toast: String?
    @Published var answer = ""
    @Published var showDiff = false
    let asker = Asker()
    private var sig = ""

    func load(_ id: Int) async {
        do {
            let data = try await Server.shared.raw("/api/assignments/\(id)", timeout: 30, device: device)
            guard let o = try JSONSerialization.jsonObject(with: data) as? [String: Any] else { return }
            if let e = o["error"] as? String { error = e; d = nil; return }
            let s = String(decoding: data, as: UTF8.self)
            guard s != sig else { return }
            sig = s; d = o; error = nil
        } catch { if d == nil { self.error = error.localizedDescription } }
    }
    func say(_ t: String) { toast = t; DispatchQueue.main.asyncAfter(deadline: .now() + 4) { [weak self] in if self?.toast == t { self?.toast = nil } } }

    var questions: [String] {
        if let q = d?["questions"] as? [String] { return q }
        if let s = d?.str("questions"), let data = s.data(using: .utf8), let q = try? JSONSerialization.jsonObject(with: data) as? [String] { return q }
        return []
    }
}

struct AssignView: View {
    @EnvironmentObject var wb: WB
    let id: Int
    var device: String? = nil
    @StateObject private var m = AssignModel()

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                Button("← 현황") { wb.openWeb(tagDevice("#live", device)) }.buttonStyle(.link).font(.system(size: 12.5))
                if let e = m.error { Text(e).foregroundStyle(.red).font(.system(size: 13)) }
                if let d = m.d { content(d) } else if m.error == nil { Text("불러오는 중…").font(.system(size: 13)).foregroundStyle(Color.uiInk3) }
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
                try? await Task.sleep(nanoseconds: (m.d?.str("state") == "running" ? 4 : 15) * 1_000_000_000)
                await m.load(id)
            }
        }
    }

    func tilde(_ p: String?) -> String { (p ?? "").replacingOccurrences(of: NSHomeDirectory(), with: "~") }

    @ViewBuilder func content(_ d: [String: Any]) -> some View {
        let state = d.str("state") ?? ""
        let qs = m.questions
        let copy: [String: Any]? = d.dict("wt").flatMap { $0.bool("gone") == true ? nil : $0 }
        HStack(alignment: .firstTextBaseline, spacing: 10) {
            Text(d.str("text") ?? "맡긴 일").font(.system(size: 21, weight: .bold)).foregroundStyle(Color.uiInk).fixedSize(horizontal: false, vertical: true)
            assignPill(state, ask: !qs.isEmpty)
            Spacer()
            if let rid = d.int("run_id") { Button("진행 기록 보기") { wb.openWeb(tagDevice("#run-\(rid)", device)) } }
        }
        if state == "review", !qs.isEmpty {
            VStack(alignment: .leading, spacing: 8) {
                Text("답이 필요해요").font(.system(size: 14, weight: .semibold)).foregroundStyle(Color.waitInk)
                ForEach(qs.indices, id: \.self) { i in Text("\(i + 1). \(qs[i])").font(.system(size: 13)).fixedSize(horizontal: false, vertical: true) }
                TextField("답을 적어요. 같은 대화로 이어서 해요", text: $m.answer, axis: .vertical).lineLimit(3...6).textFieldStyle(.roundedBorder)
                HStack { Spacer(); Button("답하고 이어서") { Task { await decide(d, "answer", text: m.answer) } }.buttonStyle(.borderedProminent) }
            }
            .padding(14)
            .background(Color.waitBg.opacity(0.6), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(Color.waitC, lineWidth: 1.5))
        }
        uiCard {
            Grid(alignment: .leading, horizontalSpacing: 16, verticalSpacing: 6) {
                gridRow("작업", "#\(d.int("task_id") ?? 0)\(d.str("project").map { ", \($0)" } ?? "")")
                gridRow("방식", d.str("mode") == "continue" ? "그 일을 남긴 세션 이어서" : "새로 시작")
                gridRow("권한", d.str("power") == "edit" ? "고치기" : "조사만")
                gridRow("폴더", tilde(d.str("folder")))
                if let c = copy {
                    GridRow {
                        Text("복사본").font(.system(size: 12.5)).foregroundStyle(Color.uiInk3)
                        HStack(spacing: 8) {
                            Text(tilde(c.str("dir"))).font(.system(size: 12.5)).textSelection(.enabled)
                            Button("Finder") { Task { do { try await Server.shared.post("/api/assignments/\(id)/open", [:], device: device) } catch { m.say(error.localizedDescription) } } }
                                .controlSize(.small).help("맡긴 일이 일하는 복사본 폴더를 Finder 에서 열어요 (직접 돌려 볼 수 있어요)")
                        }
                    }
                }
                gridRow("회차", "\(d.int("rounds") ?? 1)번째")
                if let rs = d.str("run_status") { gridRow("실행", ["running": "도는 중", "success": "끝남", "failed": "실패", "stopped": "멈춤"][rs] ?? rs) }
            }
        }
        if let r = d.str("result") {
            (Text("결과 ").bold() + Text(r)).font(.system(size: 13.5)).foregroundStyle(Color.uiInk).textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
        } else if state == "running" {
            Text("도는 중이에요. 끝나면 결과가 여기에 나오고 알림이 와요.").font(.system(size: 12.5)).foregroundStyle(Color.uiInk3)
        } else if state == "review" {
            Text("결과 한 줄을 받지 못했어요. 진행 기록에서 마지막 답을 확인하세요.").font(.system(size: 12.5)).foregroundStyle(Color.uiInk3)
        }
        let details = d["details"] as? [String] ?? []
        if !details.isEmpty {
            VStack(alignment: .leading, spacing: 4) { ForEach(details.indices, id: \.self) { i in Text("· \(details[i])").font(.system(size: 13)) } }
        }
        if let fb = d.str("feedback") {
            detailSection("보낸 의견") {
                VStack(alignment: .leading, spacing: 3) { ForEach(fb.split(separator: "\n").map(String.init), id: \.self) { Text("· \($0)").font(.system(size: 12.5)) } }
            }
        }
        if !(state == "running" && (d.int("rounds") ?? 1) == 1) { changes(d.dict("changes")) }
        actions(d, state: state, copy: copy != nil)
    }

    func gridRow(_ k: String, _ v: String) -> some View {
        GridRow {
            Text(k).font(.system(size: 12.5)).foregroundStyle(Color.uiInk3)
            Text(v).font(.system(size: 12.5)).foregroundStyle(Color.uiInk).textSelection(.enabled)
        }
    }

    @ViewBuilder func changes(_ ch: [String: Any]?) -> some View {
        if ch == nil || ch?.bool("git") != true {
            Text("git 저장소가 아니라 바뀐 내용을 비교할 수 없어요. 진행 기록에서 확인하세요.").font(.system(size: 12.5)).foregroundStyle(Color.uiInk3)
        } else if let ch {
            let isCopy = ch.bool("copy") == true
            detailSection(ch.bool("gone") == true ? "바뀐 내용" : isCopy ? "바뀐 내용 (복사본, 원래 폴더에는 승인할 때 들어가요)" : "바뀐 내용 (맡긴 뒤, 아직 커밋 안 됨)") {
                if ch.bool("gone") == true { Text("복사본은 정리했어요.").font(.system(size: 12.5)).foregroundStyle(Color.uiInk3) }
                else if let e = ch.str("error") { Text("바뀐 내용을 읽지 못했어요: \(e)").font(.system(size: 12.5)).foregroundStyle(.red) }
                else {
                    if let st = ch.str("stat") { preBlock(st) } else { Text("고친 파일이 없어요.").font(.system(size: 12.5)).foregroundStyle(Color.uiInk3) }
                    let nf = ch.strs("new_files")
                    if !nf.isEmpty { (Text("새 파일 ").bold() + Text(nf.joined(separator: ", "))).font(.system(size: 12.5)) }
                    if let diff = ch.str("diff") {
                        DisclosureGroup("바뀐 줄 보기", isExpanded: $m.showDiff) {
                            diffView(diff)
                            if ch.bool("truncated") == true { Text("너무 길어서 앞부분만 보여요.").font(.system(size: 12)).foregroundStyle(Color.uiInk3) }
                        }
                        .font(.system(size: 12.5))
                    }
                    if !isCopy { Text("맡긴 뒤 이 폴더에서 직접 바꾼 것도 섞여 보일 수 있어요.").font(.system(size: 12)).foregroundStyle(Color.uiInk3) }
                }
            }
        }
    }

    /// 바뀐 줄: 더한 줄 초록, 뺀 줄 빨강, 머리 회색
    func diffView(_ diff: String) -> some View {
        let lines = diff.split(separator: "\n", omittingEmptySubsequences: false).map(String.init)
        return LazyVStack(alignment: .leading, spacing: 0) {
            ForEach(lines.indices, id: \.self) { i in
                let l = lines[i]
                let head = l.hasPrefix("+++") || l.hasPrefix("---") || l.hasPrefix("diff ")
                let color: Color = head ? Color.uiInk2 : l.hasPrefix("+") ? Color.dyn(0x15803D, 0x86EFAC) : l.hasPrefix("-") ? Color.dyn(0xB91C1C, 0xFCA5A5) : l.hasPrefix("@@") ? Color.workInk : Color.uiInk
                let bg: Color = head ? Color.clear : l.hasPrefix("+") ? Color.dyn(0xE9F7EE, 0x16A34A, 1, 0.12) : l.hasPrefix("-") ? Color.dyn(0xFEECEC, 0xDC2626, 1, 0.12) : Color.clear
                Text(l.isEmpty ? " " : l).font(.system(size: 11.5, weight: head ? .semibold : .regular, design: .monospaced)).foregroundStyle(color)
                    .frame(maxWidth: .infinity, alignment: .leading).padding(.horizontal, 8).background(bg)
            }
        }
        .textSelection(.enabled)
        .padding(.vertical, 6)
        .background(Color.uiChip, in: RoundedRectangle(cornerRadius: 8, style: .continuous))
    }

    @ViewBuilder func actions(_ d: [String: Any], state: String, copy: Bool) -> some View {
        if state == "review" || state == "running" {
            HStack(spacing: 8) {
                if state == "review" {
                    Button(copy ? "승인 (원래 폴더에 넣기)" : "승인") { Task { await decide(d, "approve") } }.buttonStyle(.borderedProminent)
                    Button("돌려보내기") { Task { await decide(d, "return") } }
                    if copy { Button("브랜치로 남기기") { Task { await decide(d, "branch") } } }
                    Button("그만두기") { Task { await decide(d, "cancel") } }
                } else {
                    Button("멈추고 그만두기") { Task { await decide(d, "cancel") } }
                }
                Button("앱 터미널에서 이어 하기") { Task { await takeover(d) } }.help("이 맡긴 일의 대화를 앱 터미널에서 열어 직접 묻고 답해요")
            }
        }
    }

    func branchAsk(_ d: [String: Any], _ why: String) async -> Bool {
        let t = d.int("task_id") ?? 0
        return await m.asker.ask("브랜치로 남길까요?", "\(why)복사본의 지금 모습을 브랜치 hudson/task-\(t) 로 남기고 작업 #\(t) 을 완료로 닫아요. 원래 폴더는 그대로 두니, 브랜치를 보고 직접 합치세요. 맡길 때 커밋하지 않았던 변경도 그 브랜치에 함께 들어가요.", ok: "브랜치로 남기기") != nil
    }

    /// 승인·브랜치로 남기기·돌려보내기·답하기·그만두기 (웹과 같은 확인 창)
    func decide(_ d: [String: Any], _ action0: String, text: String = "") async {
        var action = action0
        var feedback: String? = nil
        let copy = d.dict("wt").map { $0.bool("gone") != true } ?? false
        let t = d.int("task_id") ?? 0
        switch action {
        case "answer":
            let a = text.trimmingCharacters(in: .whitespacesAndNewlines)
            if a.isEmpty { m.say("답을 적어 주세요"); return }
            feedback = a
        case "approve":
            let body = copy ? "바뀐 내용을 원래 폴더(\(tilde(d.str("folder"))))에 넣고 작업 #\(t) 을 완료로 닫아요. 커밋은 직접 하세요." : "작업 #\(t) 을 완료로 닫고 결과를 비고로 남겨요. 바뀐 내용은 직접 커밋하세요."
            guard await m.asker.ask("승인할까요?", body, ok: "승인") != nil else { return }
        case "branch":
            guard await branchAsk(d, "") else { return }
        case "return":
            guard let r = await m.asker.ask("돌려보낼까요?", "의견을 붙여 같은 대화를 이어 다시 맡겨요.", ok: "돌려보내기", fields: [AskField(label: "의견", value: "", kind: .multiline, placeholder: "예: 버튼 색은 그대로 두고 글자만 바꿔 줘")]) else { return }
            feedback = r.first
        default:
            let body = "\(d.str("state") == "running" ? "도는 실행을 멈춰요. " : "")작업은 남은 일로 그대로 둬요. \(copy ? "복사본에서 바꾼 내용은 버리고, 원래 폴더는 그대로예요. 남기려면 먼저 [브랜치로 남기기]를 쓰세요." : "바뀐 파일은 되돌리지 않아요.")"
            guard await m.asker.ask("그만둘까요?", body, ok: "그만두기", danger: true) != nil else { return }
        }
        do {
            var b: [String: Any] = ["action": action]
            if let feedback { b["feedback"] = feedback }
            var r = try await Server.shared.post("/api/assignments/\(id)/decide", b, device: device)
            if r["conflict"] as? Bool == true {
                let files = (r["files"] as? [String] ?? []).joined(separator: ", ")
                guard await branchAsk(d, "그사이 원래 폴더에서 같은 곳이 바뀌어 바뀐 내용을 넣지 못했어요\(files.isEmpty ? "" : " (\(files))"). 아무것도 바꾸지 않았어요.\n\n") else { return }
                action = "branch"
                r = try await Server.shared.post("/api/assignments/\(id)/decide", ["action": action], device: device)
            }
            let applied = r["applied"] as? Int ?? 0
            m.say([
                "approve": applied > 0 ? "승인했어요. 바뀐 파일 \(applied)개를 원래 폴더에 넣고 작업을 완료로 닫았어요" : "승인했어요. 작업을 완료로 닫았어요",
                "branch": "브랜치 \(r["branch"] as? String ?? "") 로 남기고 작업을 완료로 닫았어요",
                "return": "돌려보냈어요. 다시 돌아요", "answer": "답을 보냈어요. 같은 대화로 이어서 돌아요", "cancel": "그만뒀어요",
            ][action] ?? "")
            if action == "answer" { m.answer = "" }
            await m.load(id)
        } catch { m.say(error.localizedDescription) }
    }

    /// 앱 터미널에서 이어 하기: 그 대화를 앱 터미널로 열고 맡긴 일은 그만둔다 (그 세션이 작업 기록을 닫음)
    func takeover(_ d: [String: Any]) async {
        let copy = d.dict("wt").map { $0.bool("gone") != true } ?? false
        let t = d.int("task_id") ?? 0
        let body = "이 맡긴 일의 대화를 앱 터미널에서 열어 직접 묻고 답해요. \(d.str("state") == "running" ? "도는 실행은 멈추고, " : "")\(copy ? "복사본에서 바꾼 내용을 원래 폴더에 넣고, 원래 폴더에서 대화를 이어 열어요. " : "")맡긴 일은 그만두고 그 세션이 이어서 해요. 끝나면 그 세션이 작업 #\(t) 을 완료로 기록해요."
        guard await m.asker.ask("앱 터미널에서 이어 할까요?", body, ok: "앱 터미널에서 열기") != nil else { return }
        do {
            let q = try await Server.shared.post("/api/assignments/\(id)/takeover", [:], device: device)
            m.say("앱 터미널에서 이어서 열었어요")
            if let sid = q["sid"] as? String { wb.openSession(sid) }
        } catch { m.say(error.localizedDescription) }
        await m.load(id)
    }
}
